//! Pembaruan dari GitHub Releases. Repo diisi saat build rilis lewat env NEVA_REPO (otomatis oleh release.yml).
//!
//! Alur (setiap tahap tercatat di `Run` dan dibaca UI lewat `GET /api/update/status`):
//!   cek rilis -> unduh SHA256SUMS.txt -> unduh NeVa-Agents-Setup-X.exe -> cocokkan SHA256 -> jalankan installer
//!   (dengan /LOG) -> aplikasi menutup, installer memasang berkas, NeVa terbuka lagi.
//! Setiap galat membawa pesan, detail teknis (URL, kode HTTP, rantai galat OS) dan saran, supaya penyebabnya
//! terbaca langsung dan tidak perlu ditebak. Hasil terakhir disimpan di `last.json` agar versi baru bisa
//! menampilkan daftar berkas dari log installer (atau alasan gagal bila versi tidak berubah).

use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering as AO};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

use crate::server::{AppState, VERSION};

pub const REPO: Option<&str> = option_env!("NEVA_REPO");

/// Lama aplikasi tetap hidup setelah installer dijalankan, supaya UI sempat menampilkan log installer.
/// Setelah itu aplikasi menutup sendiri agar berkasnya bisa diganti.
const EXIT_GRACE: Duration = Duration::from_secs(6);
/// Unduhan dianggap macet bila tidak ada data masuk selama ini.
const STALL: Duration = Duration::from_secs(30);

// ------------------------------------------------------------------ galat

/// Galat dengan penjelasan lengkap: `message` (apa yang gagal), `detail` (data teknis), `hint` (saran).
#[derive(Debug)]
pub struct Fail {
    pub message: String,
    pub detail: String,
    pub hint: String,
    cancelled: bool,
}

impl Fail {
    fn new(m: impl Into<String>) -> Self {
        Self { message: m.into(), detail: String::new(), hint: String::new(), cancelled: false }
    }
    fn detail(mut self, d: impl Into<String>) -> Self {
        self.detail = d.into();
        self
    }
    fn hint(mut self, h: impl Into<String>) -> Self {
        self.hint = h.into();
        self
    }
}

/// "galat ← penyebab ← penyebab terdalam"
fn chain(e: &(dyn std::error::Error + 'static)) -> String {
    let mut s = e.to_string();
    let mut cur = e.source();
    while let Some(c) = cur {
        s.push_str(" ← ");
        s.push_str(&c.to_string());
        cur = c.source();
    }
    s
}

fn io_fail(what: &str, path: &Path, e: &std::io::Error) -> Fail {
    let hint = match e.kind() {
        std::io::ErrorKind::PermissionDenied => "Akses ditolak. Antivirus atau izin folder sementara mungkin memblokir. Coba tutup antivirus sebentar atau jalankan lagi.",
        std::io::ErrorKind::NotFound => "Folder sementara tidak ditemukan. Coba lagi.",
        _ if e.raw_os_error() == Some(112) || e.raw_os_error() == Some(28) => "Disk penuh. Kosongkan ruang pada drive tempat folder sementara (TEMP) berada.",
        _ => "",
    };
    Fail::new(format!("{what}: {e}"))
        .detail(format!("Berkas: {}\nJenis: {:?}\nKode OS: {:?}", path.display(), e.kind(), e.raw_os_error()))
        .hint(hint)
}

fn net_fail(what: &str, url: &str, e: &reqwest::Error) -> Fail {
    let mut kinds = Vec::new();
    if e.is_timeout() {
        kinds.push("timeout");
    }
    if e.is_connect() {
        kinds.push("gagal terhubung");
    }
    if e.is_request() {
        kinds.push("galat permintaan");
    }
    if e.is_body() {
        kinds.push("galat saat membaca data");
    }
    if e.is_decode() {
        kinds.push("data tidak bisa dibaca");
    }
    let hint = if e.is_connect() {
        "Tidak bisa terhubung ke server. Periksa internet, firewall/antivirus, atau proxy; pastikan github.com bisa dibuka di peramban."
    } else if e.is_timeout() {
        "Server terlalu lama menjawab. Coba lagi sebentar lagi."
    } else {
        ""
    };
    Fail::new(format!("{what}: koneksi gagal"))
        .detail(format!("URL: {url}\nJenis: {}\nRantai galat: {}", if kinds.is_empty() { "lainnya".into() } else { kinds.join(", ") }, chain(e)))
        .hint(hint)
}

async fn check_status(what: &str, url: &str, resp: reqwest::Response) -> Result<reqwest::Response, Fail> {
    let st = resp.status();
    if st.is_success() {
        return Ok(resp);
    }
    let h = |n: &str| resp.headers().get(n).and_then(|v| v.to_str().ok()).unwrap_or("-").to_string();
    let (remaining, reset) = (h("x-ratelimit-remaining"), h("x-ratelimit-reset"));
    let body: String = resp.text().await.unwrap_or_default().chars().take(400).collect();
    let hint = match st.as_u16() {
        403 | 429 if remaining == "0" => "GitHub membatasi jumlah permintaan tanpa login (60 per jam per alamat IP). Tunggu sekitar satu jam atau ganti jaringan, lalu coba lagi.",
        403 | 429 => "GitHub menolak permintaan (kemungkinan dibatasi). Coba lagi nanti.",
        404 => "Repo atau berkas tidak ditemukan. Kalau repo-nya privat, pembaruan otomatis tidak bisa membacanya; jadikan publik atau unduh manual.",
        500..=599 => "Server GitHub sedang bermasalah. Coba lagi nanti.",
        _ => "",
    };
    Err(Fail::new(format!("{what}: server menjawab HTTP {}", st.as_u16()))
        .detail(format!(
            "URL: {url}\nStatus: {st}\n{}Isi jawaban: {body}",
            if remaining == "-" { String::new() } else { format!("x-ratelimit-remaining: {remaining}\nx-ratelimit-reset: {reset}\n") }
        ))
        .hint(hint))
}

fn client() -> Result<reqwest::Client, Fail> {
    reqwest::Client::builder()
        .user_agent(format!("NeVaAgents/{VERSION}"))
        .connect_timeout(Duration::from_secs(15))
        .build()
        .map_err(|e| Fail::new("Tidak bisa menyiapkan klien jaringan").detail(chain(&e)))
}

async fn get(c: &reqwest::Client, what: &str, url: &str, accept: Option<&str>) -> Result<reqwest::Response, Fail> {
    let mut rq = c.get(url);
    if let Some(a) = accept {
        rq = rq.header("Accept", a);
    }
    let resp = tokio::time::timeout(Duration::from_secs(30), rq.send())
        .await
        .map_err(|_| Fail::new(format!("{what}: tidak ada jawaban dalam 30 detik")).detail(format!("URL: {url}")).hint("Periksa koneksi internet lalu coba lagi."))?
        .map_err(|e| net_fail(what, url, &e))?;
    check_status(what, url, resp).await
}

// ------------------------------------------------------------------ versi

fn parse(v: &str) -> ([u64; 3], Option<String>) {
    let v = v.trim().trim_start_matches('v');
    let (core, pre) = match v.split_once('-') {
        Some((c, p)) => (c, Some(p.to_string())),
        None => (v, None),
    };
    let mut n = [0u64; 3];
    for (i, p) in core.split('.').take(3).enumerate() {
        n[i] = p.parse().unwrap_or(0);
    }
    (n, pre)
}

fn seg_cmp(a: &str, b: &str) -> Ordering {
    match (a.parse::<u64>(), b.parse::<u64>()) {
        (Ok(x), Ok(y)) => x.cmp(&y),
        (Ok(_), Err(_)) => Ordering::Less,
        (Err(_), Ok(_)) => Ordering::Greater,
        _ => a.cmp(b),
    }
}

/// `candidate` lebih baru dari `current`? (semver sederhana; rilis penuh > pra-rilis dengan angka sama)
pub fn is_newer(candidate: &str, current: &str) -> bool {
    let (cn, cp) = parse(candidate);
    let (un, up) = parse(current);
    match cn.cmp(&un) {
        Ordering::Greater => true,
        Ordering::Less => false,
        Ordering::Equal => match (cp, up) {
            (None, None) => false,
            (None, Some(_)) => true,
            (Some(_), None) => false,
            (Some(a), Some(b)) => {
                for (x, y) in a.split('.').zip(b.split('.')) {
                    match seg_cmp(x, y) {
                        Ordering::Equal => continue,
                        o => return o == Ordering::Greater,
                    }
                }
                a.split('.').count() > b.split('.').count()
            }
        },
    }
}

// ------------------------------------------------------------------ cari rilis

#[derive(Clone)]
struct Found {
    tag: String,
    notes: String,
    page: String,
    asset_name: String,
    asset_url: String,
    asset_size: u64,
    sums_url: Option<String>,
    sums_size: u64,
}

struct Scan {
    /// Rilis terbaru yang terlihat (apa pun statusnya), untuk ditampilkan ke pengguna.
    newest: Option<String>,
    found: Option<Found>,
    /// Ada rilis lebih baru tetapi tidak bisa dipasang otomatis: alasannya.
    problem: Option<String>,
    scanned: usize,
}

/// Murni (tanpa jaringan) supaya bisa diuji: pilih rilis terbaru yang lebih baru dari `current`.
fn choose(rels: &[Value], current: &str) -> Scan {
    let allow_pre = current.contains('-');
    let mut scan = Scan { newest: None, found: None, problem: None, scanned: 0 };
    let mut best: Option<&Value> = None;
    for r in rels {
        if r["draft"].as_bool() == Some(true) {
            continue;
        }
        if r["prerelease"].as_bool() == Some(true) && !allow_pre {
            continue;
        }
        scan.scanned += 1;
        let tag = r["tag_name"].as_str().unwrap_or("");
        if scan.newest.as_deref().map(|n| is_newer(tag, n)).unwrap_or(true) {
            scan.newest = Some(tag.to_string());
        }
        if !is_newer(tag, current) {
            continue;
        }
        if best.map(|b| is_newer(tag, b["tag_name"].as_str().unwrap_or(""))).unwrap_or(true) {
            best = Some(r);
        }
    }
    let Some(r) = best else { return scan };
    let tag = r["tag_name"].as_str().unwrap_or("").to_string();
    let assets = r["assets"].as_array().cloned().unwrap_or_default();
    let names: Vec<String> = assets.iter().filter_map(|a| a["name"].as_str().map(String::from)).collect();
    let setup = assets.iter().find(|a| {
        let n = a["name"].as_str().unwrap_or("");
        n.starts_with("NeVa-Agents-Setup-") && n.ends_with(".exe")
    });
    let Some(setup) = setup else {
        scan.problem = Some(format!(
            "Rilis {tag} ada di GitHub, tetapi tidak punya berkas NeVa-Agents-Setup-*.exe (aset yang ada: {}). Mungkin workflow Release masih berjalan atau gagal; cek tab Actions di GitHub.",
            if names.is_empty() { "tidak ada".to_string() } else { names.join(", ") }
        ));
        return scan;
    };
    let sums = assets.iter().find(|a| a["name"].as_str() == Some("SHA256SUMS.txt"));
    scan.found = Some(Found {
        tag,
        notes: r["body"].as_str().unwrap_or("").to_string(),
        page: r["html_url"].as_str().unwrap_or("").to_string(),
        asset_name: setup["name"].as_str().unwrap_or("").to_string(),
        asset_url: setup["browser_download_url"].as_str().unwrap_or("").to_string(),
        asset_size: setup["size"].as_u64().unwrap_or(0),
        sums_url: sums.and_then(|a| a["browser_download_url"].as_str()).map(String::from),
        sums_size: sums.and_then(|a| a["size"].as_u64()).unwrap_or(0),
    });
    scan
}

async fn scan() -> Result<Scan, Fail> {
    let repo = REPO.ok_or_else(|| Fail::new("Pembaruan otomatis hanya aktif pada build rilis dari GitHub.").hint("Build ini tidak membawa alamat repo (NEVA_REPO kosong), misalnya hasil cargo run. Pasang versi dari halaman Releases."))?;
    let url = format!("https://api.github.com/repos/{repo}/releases?per_page=30");
    let c = client()?;
    let resp = get(&c, "Memeriksa rilis di GitHub", &url, Some("application/vnd.github+json")).await?;
    let rels: Value = resp
        .json()
        .await
        .map_err(|e| Fail::new("Jawaban GitHub bukan JSON yang valid").detail(format!("URL: {url}\n{}", chain(&e))))?;
    let arr = rels.as_array().cloned().unwrap_or_default();
    Ok(choose(&arr, VERSION))
}

pub async fn check() -> Result<Value, Fail> {
    let Some(repo) = REPO else {
        return Ok(json!({
            "current": VERSION, "repo": null, "available": false, "canApply": false,
            "unsupported": "Build ini tidak punya alamat repo GitHub (NEVA_REPO kosong), jadi tidak bisa memeriksa pembaruan. Ini normal untuk cargo run; build dari workflow Release sudah terisi.",
            "checkedAt": chrono::Local::now().to_rfc3339(),
        }));
    };
    let s = scan().await?;
    let can_apply = cfg!(windows);
    let checked = chrono::Local::now().to_rfc3339();
    Ok(match s.found {
        Some(f) => json!({
            "current": VERSION, "repo": repo, "available": true, "latest": f.tag.trim_start_matches('v'),
            "notes": f.notes, "page": f.page, "size": f.asset_size, "assetName": f.asset_name,
            "hasSums": f.sums_url.is_some(), "canApply": can_apply, "checkedAt": checked,
            "problem": if f.sums_url.is_none() { json!("Rilis ini tidak punya SHA256SUMS.txt, jadi pembaruan otomatis akan menolak memasangnya.") } else { Value::Null },
        }),
        None => json!({
            "current": VERSION, "repo": repo, "available": false, "newest": s.newest, "scanned": s.scanned,
            "problem": s.problem, "canApply": can_apply, "checkedAt": checked,
        }),
    })
}

// ------------------------------------------------------------------ status proses

#[derive(Clone, Serialize)]
struct Step {
    id: &'static str,
    label: &'static str,
    /// pending | run | ok | err
    state: &'static str,
    detail: String,
    ms: u64,
    #[serde(skip)]
    t0: Option<Instant>,
}

#[derive(Clone, Serialize)]
struct FileRow {
    name: String,
    size: u64,
    done: u64,
    /// pending | run | ok | err
    state: &'static str,
    note: String,
}

#[derive(Clone, Serialize)]
struct LogLine {
    /// Nomor urut menaik; UI memakainya untuk menambah baris baru tanpa menggambar ulang.
    n: u64,
    t: String,
    level: &'static str,
    msg: String,
}

#[derive(Clone, Serialize)]
struct ErrInfo {
    step: String,
    message: String,
    detail: String,
    hint: String,
}

#[derive(Clone, Serialize)]
struct Run {
    /// idle | running | installing | error | cancelled
    phase: &'static str,
    from: String,
    to: String,
    steps: Vec<Step>,
    files: Vec<FileRow>,
    /// Berkas yang dilaporkan installer saat dipasang (dari log Inno Setup).
    installed: Vec<String>,
    log: Vec<LogLine>,
    #[serde(skip)]
    log_n: u64,
    error: Option<ErrInfo>,
    bps: u64,
    pid: Option<u32>,
    #[serde(rename = "startedAt")]
    started_at: String,
    #[serde(rename = "workDir")]
    work_dir: String,
}

const STEPS: [(&str, &str); 6] = [
    ("cek", "Memeriksa rilis di GitHub"),
    ("sums", "Mengunduh daftar checksum (SHA256SUMS.txt)"),
    ("unduh", "Mengunduh installer"),
    ("verif", "Memverifikasi checksum SHA256"),
    ("jalan", "Menjalankan installer"),
    ("pasang", "Memasang berkas dan membuka ulang NeVa"),
];

impl Run {
    fn idle() -> Self {
        Self {
            phase: "idle",
            from: VERSION.into(),
            to: String::new(),
            steps: STEPS.iter().map(|(id, label)| Step { id, label, state: "pending", detail: String::new(), ms: 0, t0: None }).collect(),
            files: vec![],
            installed: vec![],
            log: vec![],
            log_n: 0,
            error: None,
            bps: 0,
            pid: None,
            started_at: String::new(),
            work_dir: work_dir().display().to_string(),
        }
    }
}

fn state() -> &'static Mutex<Run> {
    static R: OnceLock<Mutex<Run>> = OnceLock::new();
    R.get_or_init(|| Mutex::new(Run::idle()))
}

fn upd<R>(f: impl FnOnce(&mut Run) -> R) -> R {
    let mut g = state().lock().unwrap_or_else(|p| p.into_inner());
    f(&mut g)
}

static CANCEL: AtomicBool = AtomicBool::new(false);

fn work_dir() -> PathBuf {
    std::env::temp_dir().join("neva-update")
}

fn log(level: &'static str, msg: impl Into<String>) {
    let msg = msg.into();
    let t = chrono::Local::now().format("%H:%M:%S").to_string();
    // Salinan ke berkas, supaya tetap ada walau aplikasi menutup di tengah jalan.
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(work_dir().join("update.log")) {
        use std::io::Write;
        let _ = writeln!(f, "{t} [{level}] {msg}");
    }
    upd(|r| {
        r.log_n += 1;
        let n = r.log_n;
        r.log.push(LogLine { n, t, level, msg });
        if r.log.len() > 400 {
            r.log.remove(0);
        }
    });
}

fn step(id: &str, state: &'static str, detail: impl Into<String>) {
    let d = detail.into();
    upd(|r| {
        if let Some(s) = r.steps.iter_mut().find(|s| s.id == id) {
            if state == "run" && s.t0.is_none() {
                s.t0 = Some(Instant::now());
            }
            if (state == "ok" || state == "err") && s.t0.is_some() {
                s.ms = s.t0.map(|t| t.elapsed().as_millis() as u64).unwrap_or(0);
            }
            s.state = state;
            if !d.is_empty() {
                s.detail = d;
            }
        }
    });
}

fn file_set(name: &str, f: impl FnOnce(&mut FileRow)) {
    upd(|r| {
        if let Some(x) = r.files.iter_mut().find(|x| x.name == name) {
            f(x);
        }
    });
}

fn cancelled() -> Result<(), Fail> {
    if CANCEL.load(AO::SeqCst) {
        let mut f = Fail::new("Pembaruan dibatalkan.");
        f.cancelled = true;
        return Err(f);
    }
    Ok(())
}

/// Teks ringkas yang bisa ditempel ke pesan bug: semua yang perlu untuk memperbaiki tanpa menebak.
fn report_text(r: &Run) -> String {
    let mut s = format!(
        "Laporan pembaruan NeVa Agents\nVersi terpasang: {}\nTarget: {}\nOS: {} {}\nRepo: {}\nFase: {}\nFolder kerja: {}\nMulai: {}\n\nTahap:\n",
        r.from,
        if r.to.is_empty() { "-" } else { &r.to },
        std::env::consts::OS,
        std::env::consts::ARCH,
        REPO.unwrap_or("(kosong)"),
        r.phase,
        r.work_dir,
        r.started_at,
    );
    for st in &r.steps {
        s.push_str(&format!("  [{}] {}{}\n", st.state, st.label, if st.detail.is_empty() { String::new() } else { format!(" — {}", st.detail) }));
    }
    if !r.files.is_empty() {
        s.push_str("\nBerkas:\n");
        for f in &r.files {
            s.push_str(&format!("  [{}] {} ({}/{} byte){}\n", f.state, f.name, f.done, f.size, if f.note.is_empty() { String::new() } else { format!(" — {}", f.note) }));
        }
    }
    if let Some(e) = &r.error {
        s.push_str(&format!("\nGALAT pada tahap \"{}\":\n{}\n", e.step, e.message));
        if !e.detail.is_empty() {
            s.push_str(&format!("Detail:\n{}\n", e.detail));
        }
        if !e.hint.is_empty() {
            s.push_str(&format!("Saran: {}\n", e.hint));
        }
    }
    s.push_str("\nLog:\n");
    for l in &r.log {
        s.push_str(&format!("  {} [{}] {}\n", l.t, l.level, l.msg));
    }
    s
}

pub fn status() -> Value {
    upd(|r| {
        let mut v = serde_json::to_value(&*r).unwrap_or(Value::Null);
        if let Some(o) = v.as_object_mut() {
            o.insert("current".into(), json!(VERSION));
            o.insert("report".into(), json!(report_text(r)));
        }
        v
    })
}

pub fn cancel() -> bool {
    let running = upd(|r| r.phase == "running");
    if running {
        CANCEL.store(true, AO::SeqCst);
    }
    running
}

// ------------------------------------------------------------------ proses pembaruan

fn find_sum(sums: &str, name: &str) -> Option<String> {
    for l in sums.lines() {
        let mut it = l.split_whitespace();
        let (Some(h), Some(n)) = (it.next(), it.next()) else { continue };
        if n.trim_start_matches('*') == name && h.len() == 64 && h.chars().all(|c| c.is_ascii_hexdigit()) {
            return Some(h.to_lowercase());
        }
    }
    None
}

/// Mulai pembaruan di latar belakang. Kembali segera; kemajuan dibaca lewat `status()`.
pub fn start(app: AppState) -> Result<(), Fail> {
    if !cfg!(windows) {
        return Err(Fail::new("Pembaruan otomatis saat ini hanya untuk Windows.").hint("Di sistem lain, unduh versi baru dari halaman Releases."));
    }
    if REPO.is_none() {
        return Err(Fail::new("Pembaruan otomatis hanya aktif pada build rilis dari GitHub.").hint("Build ini tidak membawa alamat repo (NEVA_REPO kosong)."));
    }
    let busy = upd(|r| matches!(r.phase, "running" | "installing"));
    if busy {
        return Err(Fail::new("Pembaruan sedang berjalan."));
    }
    CANCEL.store(false, AO::SeqCst);
    let _ = std::fs::create_dir_all(work_dir());
    upd(|r| {
        *r = Run::idle();
        r.phase = "running";
        r.started_at = chrono::Local::now().to_rfc3339();
    });
    log("info", format!("Mulai pembaruan dari versi {VERSION}"));
    tokio::spawn(async move {
        if let Err(f) = execute(&app).await {
            record_fail(f);
        }
    });
    Ok(())
}

fn record_fail(f: Fail) {
    let label = upd(|r| r.steps.iter().find(|s| s.state == "run").map(|s| s.label.to_string()).unwrap_or_else(|| "-".into()));
    let running_id = upd(|r| r.steps.iter().find(|s| s.state == "run").map(|s| s.id));
    if let Some(id) = running_id {
        step(id, "err", f.message.clone());
    }
    log(if f.cancelled { "warn" } else { "error" }, format!("{} — {}", label, f.message));
    for l in f.detail.lines() {
        log("detail", l.to_string());
    }
    if !f.hint.is_empty() {
        log("warn", format!("Saran: {}", f.hint));
    }
    let cancelled = f.cancelled;
    upd(|r| {
        r.phase = if cancelled { "cancelled" } else { "error" };
        r.bps = 0;
        r.error = Some(ErrInfo { step: label, message: f.message, detail: f.detail, hint: f.hint });
        for x in r.files.iter_mut().filter(|x| x.state == "run") {
            x.state = "err";
        }
    });
}

async fn execute(app: &AppState) -> Result<(), Fail> {
    let c = client()?;

    // 1. cek rilis
    step("cek", "run", "");
    log("info", "Memeriksa rilis terbaru…");
    let sc = scan().await?;
    cancelled()?;
    let f = match (sc.found, sc.problem) {
        (Some(f), _) => f,
        (None, Some(p)) => return Err(Fail::new(p)),
        (None, None) => return Err(Fail::new("Tidak ada rilis yang lebih baru dari versi terpasang.").detail(format!("Terpasang: {VERSION}\nRilis terbaru yang terlihat: {}", sc.newest.unwrap_or_else(|| "-".into())))),
    };
    if !f.asset_url.starts_with("https://github.com/") {
        return Err(Fail::new("Alamat unduhan tidak dipercaya; pembaruan dibatalkan.").detail(format!("URL: {}", f.asset_url)));
    }
    let Some(sums_url) = f.sums_url.clone() else {
        return Err(Fail::new("Rilis ini tidak punya SHA256SUMS.txt; pembaruan dibatalkan.").hint("Tanpa checksum, berkas tidak bisa diverifikasi. Pastikan workflow Release menerbitkan SHA256SUMS.txt."));
    };
    let to = f.tag.trim_start_matches('v').to_string();
    upd(|r| {
        r.to = to.clone();
        r.files = vec![
            FileRow { name: "SHA256SUMS.txt".into(), size: f.sums_size, done: 0, state: "pending", note: "daftar checksum".into() },
            FileRow { name: f.asset_name.clone(), size: f.asset_size, done: 0, state: "pending", note: "installer".into() },
        ];
    });
    step("cek", "ok", format!("{VERSION} → {to}"));
    log("ok", format!("Rilis {} ditemukan: {} ({} byte)", f.tag, f.asset_name, f.asset_size));

    // 2. checksum
    step("sums", "run", "");
    file_set("SHA256SUMS.txt", |x| x.state = "run");
    log("info", "Mengunduh SHA256SUMS.txt…");
    let sums = get(&c, "Mengunduh SHA256SUMS.txt", &sums_url, None)
        .await?
        .text()
        .await
        .map_err(|e| Fail::new("Gagal membaca SHA256SUMS.txt").detail(format!("URL: {sums_url}\n{}", chain(&e))))?;
    cancelled()?;
    let Some(expected) = find_sum(&sums, &f.asset_name) else {
        let head: String = sums.lines().take(8).collect::<Vec<_>>().join("\n");
        return Err(Fail::new(format!("{} tidak tercantum di SHA256SUMS.txt", f.asset_name)).detail(format!("Isi SHA256SUMS.txt (8 baris pertama):\n{head}")).hint("Nama installer dan isi SHA256SUMS.txt harus sama persis."));
    };
    file_set("SHA256SUMS.txt", |x| {
        x.state = "ok";
        x.done = x.size.max(sums.len() as u64);
    });
    step("sums", "ok", format!("SHA256 yang diharapkan: {}…", &expected[..12]));
    log("ok", format!("Checksum diharapkan: {expected}"));

    // 3. unduh
    step("unduh", "run", "");
    file_set(&f.asset_name, |x| x.state = "run");
    let dir = work_dir();
    let final_path = dir.join(&f.asset_name);
    let part = dir.join(format!("{}.part", f.asset_name));
    let _ = std::fs::remove_file(&final_path);
    let _ = std::fs::remove_file(&part);
    log("info", format!("Mengunduh {} → {}", f.asset_name, part.display()));
    let (got, bytes) = download(&c, &f.asset_url, &part, &f.asset_name, f.asset_size).await?;
    file_set(&f.asset_name, |x| {
        x.state = "ok";
        x.done = bytes;
    });
    step("unduh", "ok", format!("{} MB", bytes / 1_048_576));
    log("ok", format!("Unduhan selesai: {bytes} byte"));

    // 4. verifikasi
    step("verif", "run", "");
    cancelled()?;
    if got != expected {
        let _ = std::fs::remove_file(&part);
        file_set(&f.asset_name, |x| {
            x.state = "err";
            x.note = "checksum tidak cocok".into();
        });
        return Err(Fail::new("Checksum installer tidak cocok; pembaruan dibatalkan dan berkas dihapus.")
            .detail(format!("Diharapkan: {expected}\nDidapat  : {got}\nUkuran   : {bytes} byte"))
            .hint("Unduhan rusak atau diubah di tengah jalan. Coba lagi; kalau berulang, mungkin antivirus/proxy mengubah berkas atau rilisnya salah unggah."));
    }
    std::fs::rename(&part, &final_path).map_err(|e| io_fail("Tidak bisa memberi nama akhir pada installer", &final_path, &e))?;
    step("verif", "ok", "cocok");
    log("ok", format!("SHA256 cocok: {got}"));

    // 5. jalankan installer
    step("jalan", "run", "");
    cancelled()?;
    let log_path = dir.join("installer.log");
    let _ = std::fs::remove_file(&log_path);
    let rec = json!({
        "from": VERSION, "to": to, "asset": f.asset_name, "sha256": got,
        "log": log_path.display().to_string(), "startedAt": chrono::Local::now().to_rfc3339(),
    });
    let _ = std::fs::write(dir.join("last.json"), rec.to_string());
    let mut child = std::process::Command::new(&final_path)
        .args(["/SILENT", "/CLOSEAPPLICATIONS", "/SP-", "/NORESTART"])
        .arg(format!("/LOG={}", log_path.display()))
        .spawn()
        .map_err(|e| {
            let _ = std::fs::remove_file(dir.join("last.json"));
            let hint = if e.raw_os_error() == Some(740) {
                "Installer meminta hak administrator. Jalankan installer itu secara manual dari folder kerja."
            } else if e.kind() == std::io::ErrorKind::PermissionDenied {
                "Akses ditolak saat menjalankan installer. Antivirus/SmartScreen mungkin memblokirnya; coba jalankan installer manual dari folder kerja."
            } else {
                ""
            };
            Fail::new(format!("Tidak bisa menjalankan installer: {e}"))
                .detail(format!("Berkas: {}\nJenis: {:?}\nKode OS: {:?}", final_path.display(), e.kind(), e.raw_os_error()))
                .hint(hint)
        })?;
    let pid = child.id();
    upd(|r| r.pid = Some(pid));
    step("jalan", "ok", format!("PID {pid}"));
    log("ok", format!("Installer berjalan (PID {pid}); log: {}", log_path.display()));

    // 6. pantau installer; aplikasi akan ditutup installer (atau menutup sendiri setelah jeda singkat)
    step("pasang", "run", "menunggu installer");
    upd(|r| r.phase = "installing");
    log("info", "Aplikasi akan menutup dan terbuka lagi sendiri setelah berkas terpasang.");
    let t0 = Instant::now();
    let mut offset = 0usize;
    loop {
        tokio::time::sleep(Duration::from_millis(400)).await;
        tail_installer_log(&log_path, &mut offset);
        match child.try_wait() {
            Ok(Some(st)) => {
                tail_installer_log(&log_path, &mut offset);
                if st.success() {
                    step("pasang", "ok", "installer selesai");
                    log("ok", "Installer selesai tanpa galat. NeVa ditutup; versi baru terbuka sendiri.");
                    tokio::time::sleep(Duration::from_millis(1200)).await; // beri UI satu putaran polling lagi
                    crate::server::shutdown(app).await;
                    std::process::exit(0);
                }
                let code = st.code();
                let (meaning, hint) = inno_exit(code);
                return Err(Fail::new(format!("Installer berhenti dengan kode {}: {meaning}", code.map(|c| c.to_string()).unwrap_or_else(|| "?".into())))
                    .detail(format!("Log installer: {}\n{}", log_path.display(), tail_text(&log_path, 25)))
                    .hint(hint));
            }
            Ok(None) => {}
            Err(e) => return Err(Fail::new(format!("Tidak bisa memantau installer: {e}")).detail(format!("PID {pid}"))),
        }
        if t0.elapsed() >= EXIT_GRACE {
            log("info", "Menutup NeVa agar installer bisa mengganti berkas…");
            tokio::time::sleep(Duration::from_millis(900)).await; // beri UI satu putaran polling lagi
            crate::server::shutdown(app).await;
            std::process::exit(0);
        }
    }
}

async fn download(c: &reqwest::Client, url: &str, dest: &Path, name: &str, expected_size: u64) -> Result<(String, u64), Fail> {
    let mut resp = get(c, "Mengunduh installer", url, None).await?;
    let total = resp.content_length().unwrap_or(expected_size);
    if total > 0 {
        file_set(name, |x| x.size = total);
    }
    let mut file = tokio::fs::File::create(dest).await.map_err(|e| io_fail("Tidak bisa membuat berkas unduhan", dest, &e))?;
    let mut hasher = Sha256::new();
    let mut done = 0u64;
    let (mut win_t, mut win_b) = (Instant::now(), 0u64);
    loop {
        cancelled()?;
        let chunk = match tokio::time::timeout(STALL, resp.chunk()).await {
            Err(_) => {
                return Err(Fail::new(format!("Unduhan macet: tidak ada data selama {} detik", STALL.as_secs()))
                    .detail(format!("URL: {url}\nTerunduh: {done} dari {total} byte"))
                    .hint("Koneksi terputus atau diblokir di tengah jalan. Coba lagi."))
            }
            Ok(Err(e)) => {
                let mut f = net_fail("Unduhan terputus", url, &e);
                f.detail.push_str(&format!("\nTerunduh: {done} dari {total} byte"));
                return Err(f);
            }
            Ok(Ok(c)) => c,
        };
        let Some(chunk) = chunk else { break };
        hasher.update(&chunk);
        file.write_all(&chunk).await.map_err(|e| io_fail("Gagal menulis berkas unduhan", dest, &e))?;
        done += chunk.len() as u64;
        win_b += chunk.len() as u64;
        file_set(name, |x| x.done = done);
        if win_t.elapsed() >= Duration::from_millis(700) {
            let bps = (win_b as f64 / win_t.elapsed().as_secs_f64()) as u64;
            upd(|r| r.bps = bps);
            win_t = Instant::now();
            win_b = 0;
        }
    }
    file.flush().await.map_err(|e| io_fail("Gagal menyimpan berkas unduhan", dest, &e))?;
    drop(file);
    upd(|r| r.bps = 0);
    if total > 0 && done != total {
        return Err(Fail::new("Ukuran unduhan tidak sama dengan yang dijanjikan GitHub").detail(format!("Terunduh: {done} byte\nSeharusnya: {total} byte")).hint("Unduhan terpotong. Coba lagi."));
    }
    let hex: String = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect();
    Ok((hex, done))
}

// ------------------------------------------------------------------ log installer (Inno Setup)

fn inno_exit(code: Option<i32>) -> (&'static str, &'static str) {
    match code {
        Some(1) => ("Setup gagal diinisialisasi", "Coba jalankan installer manual dari folder kerja untuk melihat pesannya."),
        Some(2) | Some(5) => ("Pemasangan dibatalkan", "Pemasangan dibatalkan sebelum selesai."),
        Some(3) => ("Galat fatal saat bersiap memasang", "Biasanya kehabisan memori atau sumber daya Windows."),
        Some(4) => ("Galat fatal saat memasang berkas", "Lihat log installer di bawah: biasanya berkas terkunci (aplikasi lain memakainya), disk penuh, atau antivirus memblokir."),
        Some(6) => ("Setup dihentikan paksa", "Proses installer dimatikan (mis. oleh antivirus atau Task Manager)."),
        Some(7) | Some(8) => ("Tahap persiapan memutuskan pemasangan tidak bisa dilanjutkan", "Biasanya ada aplikasi yang tidak bisa ditutup otomatis. Tutup NeVa dan jalankan installer manual."),
        _ => ("kode tidak dikenal", "Lihat log installer di bawah."),
    }
}

fn read_lossy(p: &Path) -> String {
    std::fs::read(p).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default()
}

fn tail_text(p: &Path, n: usize) -> String {
    let t = read_lossy(p);
    let lines: Vec<&str> = t.lines().collect();
    lines[lines.len().saturating_sub(n)..].join("\n")
}

/// Berkas tujuan dari satu baris log Inno ("... Dest filename: C:\...").
fn dest_file(line: &str) -> Option<&str> {
    line.split_once("Dest filename:").map(|(_, f)| f.trim()).filter(|f| !f.is_empty())
}

fn notable(line: &str) -> bool {
    let l = line.to_lowercase();
    ["installation process", "exception", "fail", "error", "restart manager", "closing", "terminat", "starting the installation"].iter().any(|k| l.contains(k))
}

/// Baca bagian baru log installer, tambahkan berkas yang dipasang dan baris penting ke status.
fn tail_installer_log(p: &Path, offset: &mut usize) {
    let Ok(bytes) = std::fs::read(p) else { return };
    if bytes.len() <= *offset {
        return;
    }
    let Some(end) = bytes[*offset..].iter().rposition(|&b| b == b'\n').map(|i| *offset + i + 1) else { return };
    let chunk = String::from_utf8_lossy(&bytes[*offset..end]).into_owned();
    *offset = end;
    for line in chunk.lines() {
        if let Some(f) = dest_file(line) {
            let f = f.to_string();
            upd(|r| {
                if !r.installed.contains(&f) && r.installed.len() < 2000 {
                    r.installed.push(f);
                }
            });
        } else if notable(line) {
            let msg = line.trim().to_string();
            let level = if msg.to_lowercase().contains("error") || msg.to_lowercase().contains("fail") || msg.to_lowercase().contains("exception") { "error" } else { "installer" };
            log(level, format!("[installer] {msg}"));
        }
    }
}

// ------------------------------------------------------------------ hasil pembaruan terakhir (dibaca versi baru)

fn parse_inno(logtxt: &str) -> (Vec<String>, bool) {
    let mut files: Vec<String> = vec![];
    for l in logtxt.lines() {
        if let Some(f) = dest_file(l) {
            if !files.iter().any(|x| x == f) {
                files.push(f.to_string());
            }
        }
    }
    (files, logtxt.contains("Installation process succeeded"))
}

/// Hasil pembaruan terakhir yang dijalankan dari aplikasi, atau `null` bila tidak ada / sudah ditutup pengguna.
pub fn last() -> Value {
    let Ok(txt) = std::fs::read_to_string(work_dir().join("last.json")) else { return Value::Null };
    let Ok(rec): Result<Value, _> = serde_json::from_str(&txt) else { return Value::Null };
    let to = rec["to"].as_str().unwrap_or("");
    let log_path = PathBuf::from(rec["log"].as_str().unwrap_or(""));
    let logtxt = read_lossy(&log_path);
    let (files, succeeded) = parse_inno(&logtxt);
    let success = !to.is_empty() && !is_newer(to, VERSION);
    let lines: Vec<&str> = logtxt.lines().collect();
    let tail = lines[lines.len().saturating_sub(40)..].join("\n");
    let mut out = json!({
        "from": rec["from"], "to": to, "current": VERSION, "success": success,
        "installerSucceeded": succeeded, "asset": rec["asset"], "sha256": rec["sha256"],
        "startedAt": rec["startedAt"], "logPath": log_path.display().to_string(),
        "fileCount": files.len(), "files": files.iter().take(300).collect::<Vec<_>>(),
    });
    if !success {
        out["logTail"] = json!(tail);
        out["note"] = json!(if logtxt.is_empty() {
            "Versi belum berubah dan tidak ada log installer: installer mungkin tidak sempat berjalan (diblokir antivirus/SmartScreen?)."
        } else {
            "Versi belum berubah. Lihat log installer di bawah untuk penyebabnya."
        });
    }
    out
}

pub fn dismiss_last() {
    let _ = std::fs::remove_file(work_dir().join("last.json"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urutan_versi() {
        assert!(is_newer("v2.0.1", "2.0.0"));
        assert!(is_newer("2.1.0", "2.0.9"));
        assert!(is_newer("v2.1.6", "2.1.5"));
        assert!(!is_newer("v2.1.5", "2.1.6"));
        assert!(is_newer("2.0.0", "2.0.0-alpha.3"));
        assert!(is_newer("2.0.0-alpha.2", "2.0.0-alpha.1"));
        assert!(is_newer("2.0.0-alpha.10", "2.0.0-alpha.9"));
        assert!(!is_newer("2.0.0-alpha.1", "2.0.0"));
        assert!(!is_newer("2.0.0", "2.0.0"));
    }

    fn rel(tag: &str, pre: bool, assets: &[(&str, u64)]) -> Value {
        json!({
            "tag_name": tag, "prerelease": pre, "draft": false, "body": "catatan", "html_url": format!("https://github.com/x/y/releases/tag/{tag}"),
            "assets": assets.iter().map(|(n, s)| json!({ "name": n, "size": s, "browser_download_url": format!("https://github.com/x/y/releases/download/{tag}/{n}") })).collect::<Vec<_>>(),
        })
    }

    #[test]
    fn pilih_rilis_terbaru() {
        let rels = vec![
            rel("v2.1.6", false, &[("NeVa-Agents-Setup-2.1.6.exe", 100), ("SHA256SUMS.txt", 90)]),
            rel("v2.1.5", false, &[("NeVa-Agents-Setup-2.1.5.exe", 100)]),
            rel("v2.2.0-alpha.1", true, &[("NeVa-Agents-Setup-2.2.0-alpha.1.exe", 100)]),
        ];
        let s = choose(&rels, "2.1.5");
        let f = s.found.expect("harus menemukan 2.1.6");
        assert_eq!(f.tag, "v2.1.6");
        assert_eq!(f.asset_name, "NeVa-Agents-Setup-2.1.6.exe");
        assert!(f.sums_url.is_some());
        assert_eq!(s.newest.as_deref(), Some("v2.1.6")); // pra-rilis diabaikan untuk versi stabil
        assert!(choose(&rels, "2.1.6").found.is_none());
    }

    #[test]
    fn rilis_tanpa_installer_dijelaskan() {
        let rels = vec![rel("v2.1.6", false, &[("source.zip", 5)])];
        let s = choose(&rels, "2.1.5");
        assert!(s.found.is_none());
        let p = s.problem.expect("harus ada alasan");
        assert!(p.contains("v2.1.6") && p.contains("source.zip"), "{p}");
    }

    #[test]
    fn cari_checksum() {
        let h = "a".repeat(64);
        let txt = format!("\n{h}  NeVa-Agents-Setup-2.1.6.exe\n{}  lain.zip\n", "b".repeat(64));
        assert_eq!(find_sum(&txt, "NeVa-Agents-Setup-2.1.6.exe").as_deref(), Some(h.as_str()));
        assert!(find_sum(&txt, "tidak-ada.exe").is_none());
        assert!(find_sum("zzz  NeVa.exe", "NeVa.exe").is_none()); // bukan hash 64 heks
    }

    #[test]
    fn log_inno() {
        let l = "2026-12-07 13:00:00.100   Starting the installation process.\n2026-12-07 13:00:01.000   Dest filename: C:\\NeVa\\neva-agents.exe\n2026-12-07 13:00:01.200   Dest filename: C:\\NeVa\\neva-agents.exe\n2026-12-07 13:00:02.000   Dest filename: C:\\NeVa\\icon.png\n2026-12-07 13:00:09.000   Installation process succeeded.\n";
        let (files, ok) = parse_inno(l);
        assert_eq!(files, vec!["C:\\NeVa\\neva-agents.exe", "C:\\NeVa\\icon.png"]);
        assert!(ok);
        assert!(notable("Starting the installation process."));
        assert!(!notable("Dest filename: C:\\x"));
    }

    // Kontrak dengan UI (web/js/settings-update.js): bidang yang dibaca UI harus ada di JSON status.
    #[test]
    fn bentuk_status_untuk_ui() {
        upd(|r| {
            *r = Run::idle();
            r.phase = "error";
            r.files = vec![FileRow { name: "a.exe".into(), size: 10, done: 5, state: "run", note: "installer".into() }];
            r.error = Some(ErrInfo { step: "x".into(), message: "m".into(), detail: "d".into(), hint: "h".into() });
        });
        log("info", "halo");
        let v = status();
        for k in ["phase", "from", "to", "steps", "files", "installed", "log", "error", "bps", "startedAt", "workDir", "current", "report"] {
            assert!(v.get(k).is_some(), "status tanpa bidang {k}");
        }
        for k in ["id", "label", "state", "detail", "ms"] {
            assert!(v["steps"][0].get(k).is_some(), "step tanpa {k}");
        }
        for k in ["name", "size", "done", "state", "note"] {
            assert!(v["files"][0].get(k).is_some(), "file tanpa {k}");
        }
        for k in ["n", "t", "level", "msg"] {
            assert!(v["log"][0].get(k).is_some(), "log tanpa {k}");
        }
        for k in ["step", "message", "detail", "hint"] {
            assert!(v["error"].get(k).is_some(), "error tanpa {k}");
        }
        assert_eq!(v["steps"].as_array().unwrap().len(), 6);
        assert!(v["report"].as_str().unwrap().contains("GALAT pada tahap"));
        upd(|r| *r = Run::idle());
    }

    // Unduhan sungguhan ke server lokal: hash benar, byte terhitung, dan galat HTTP dijelaskan.
    #[tokio::test]
    async fn unduh_dan_galat_http() {
        use axum::{routing::get as aget, Router};
        let body: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
        let want: String = Sha256::digest(&body).iter().map(|b| format!("{b:02x}")).collect();
        let b2 = body.clone();
        let app = Router::new()
            .route("/ok", aget(move || { let b = b2.clone(); async move { b } }))
            .route("/nf", aget(|| async { (axum::http::StatusCode::NOT_FOUND, "nope") }));
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });

        let c = client().unwrap();
        let dir = std::env::temp_dir().join(format!("neva-upd-test-{port}"));
        std::fs::create_dir_all(&dir).unwrap();
        upd(|r| r.files = vec![FileRow { name: "t.bin".into(), size: 0, done: 0, state: "run", note: String::new() }]);
        let (got, n) = download(&c, &format!("http://127.0.0.1:{port}/ok"), &dir.join("t.bin"), "t.bin", 0).await.map_err(|f| f.message).unwrap();
        assert_eq!(got, want);
        assert_eq!(n, body.len() as u64);
        assert_eq!(upd(|r| r.files[0].done), body.len() as u64);

        let e = download(&c, &format!("http://127.0.0.1:{port}/nf"), &dir.join("x.bin"), "t.bin", 0).await.err().expect("harus gagal");
        assert!(e.message.contains("HTTP 404"), "{}", e.message);
        assert!(e.detail.contains("nope") && e.detail.contains("URL:"), "{}", e.detail);
        assert!(!e.hint.is_empty());

        // Port tertutup -> galat koneksi dengan saran
        let e = download(&c, "http://127.0.0.1:1/x", &dir.join("y.bin"), "t.bin", 0).await.err().expect("harus gagal");
        assert!(e.detail.contains("Rantai galat"), "{}", e.detail);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
