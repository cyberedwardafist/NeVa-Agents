//! Kirim model suara (cache Hugging Face) dari laptop utama ke laptop 2 lewat LAN (v2.5.2).
//!
//! Kenapa: unduhan model F5-TTS (±1,3 GB) lewat internet bisa berjam-jam, sedangkan laptop utama sudah punya
//! modelnya. Lewat LAN (apalagi kabel) cukup beberapa detik sampai beberapa menit, dan hasilnya menetap di cache laptop 2.
//!
//! Sisi laptop 2 (di belakang `guard` di `lan.rs`): `/lan/model/plan`, `/lan/model/put`, `/lan/model/commit`.
//! Sisi laptop utama: `api_status` / `api_start` / `api_cancel` (`/api/lan/helper/model`).
//!
//! Aturan penting:
//! - Yang dikirim adalah berkas nyata di `snapshots/<rev>/...` (tautan simbolik diikuti), bukan tautan.
//! - Berkas ditulis ke `<nama>.neva-part`, diperiksa sha256, baru diganti nama. Putus di tengah jalan = lanjut dari byte terakhir.
//! - `refs/main` ditulis PALING AKHIR (`commit`), jadi repo yang belum lengkap tidak pernah dianggap ada oleh sidecar suara.

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::error::{json_error, ApiError};
use crate::lan;
use crate::server::AppState;

type Res = Result<Json<Value>, ApiError>;

/// Ukuran satu potongan. `guard` di laptop 2 menampung seluruh badan di memori dan menandatanganinya, jadi jangan terlalu besar.
const CHUNK: usize = 16 * 1024 * 1024;
const PART_EXT: &str = "neva-part";

// ================================================================ validasi (dipakai kedua sisi, murni)

fn ok_chars(s: &str, extra: &[char]) -> bool {
    s.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-' || extra.contains(&c))
}

/// `pemilik/nama` di Hugging Face.
pub(crate) fn valid_repo(s: &str) -> bool {
    let mut it = s.split('/');
    let (Some(a), Some(b), None) = (it.next(), it.next(), it.next()) else { return false };
    [a, b].iter().all(|p| !p.is_empty() && p.len() <= 96 && *p != "." && *p != ".." && p.chars().next().is_some_and(|c| c.is_ascii_alphanumeric()) && ok_chars(p, &[]))
}

/// Hash commit (hex). HF memakai 40 karakter.
pub(crate) fn valid_rev(s: &str) -> bool {
    (7..=64).contains(&s.len()) && s.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}

/// Jalur relatif di dalam repo: tanpa `..`, tanpa jalur absolut, tanpa `\` atau `:`.
pub(crate) fn valid_rel(s: &str) -> bool {
    !s.is_empty() && s.len() <= 300 && s.split('/').all(|c| !c.is_empty() && c.len() <= 128 && c != "." && c != ".." && ok_chars(c, &['+', '=']))
}

fn valid_sha(s: &str) -> bool {
    s.len() == 64 && s.chars().all(|c| c.is_ascii_hexdigit())
}

fn repo_dir(cache: &Path, repo: &str) -> PathBuf {
    cache.join(format!("models--{}", repo.replace('/', "--")))
}

fn snap_file(cache: &Path, repo: &str, rev: &str, rel: &str) -> PathBuf {
    let mut p = repo_dir(cache, repo).join("snapshots").join(rev);
    for c in rel.split('/') {
        p.push(c);
    }
    p
}

fn part_of(target: &Path) -> PathBuf {
    let mut s = target.as_os_str().to_owned();
    s.push(format!(".{PART_EXT}"));
    PathBuf::from(s)
}

fn cache_root(st: &AppState) -> PathBuf {
    crate::f5::cache_dir(&st.store)
}

fn sha_file(p: &Path) -> std::io::Result<String> {
    let mut f = std::fs::File::open(p)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1024 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

// ================================================================ pindai cache (laptop utama)

#[derive(Clone, Debug)]
pub(crate) struct RepoInfo {
    pub repo: String,
    pub rev: String,
    /// (jalur relatif, ukuran)
    pub files: Vec<(String, u64)>,
    pub size: u64,
    pub complete: bool,
}

fn walk(base: &Path, dir: &Path, out: &mut Vec<(String, u64)>, ok: &mut bool, depth: u8) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        *ok = false;
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        // `metadata` mengikuti tautan simbolik; tautan putus = repo tidak utuh.
        let Ok(md) = std::fs::metadata(&p) else {
            *ok = false;
            continue;
        };
        if md.is_dir() {
            if depth < 6 {
                walk(base, &p, out, ok, depth + 1);
            }
        } else if md.is_file() {
            let rel = p.strip_prefix(base).map(|r| r.to_string_lossy().replace('\\', "/")).unwrap_or_default();
            let name = rel.rsplit('/').next().unwrap_or("");
            if name.ends_with(&format!(".{PART_EXT}")) {
                continue;
            }
            if !valid_rel(&rel) {
                *ok = false;
                continue;
            }
            out.push((rel, md.len()));
        }
    }
}

/// Semua repo model di cache HF (`models--pemilik--nama`) yang punya `refs/main` dan snapshot-nya.
pub(crate) fn scan(cache: &Path) -> Vec<RepoInfo> {
    let mut list = Vec::new();
    let Ok(rd) = std::fs::read_dir(cache) else { return list };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        let Some(rest) = name.strip_prefix("models--") else { continue };
        let Some((org, nm)) = rest.split_once("--") else { continue };
        let repo = format!("{org}/{nm}");
        if !valid_repo(&repo) {
            continue;
        }
        let root = e.path();
        let rev = std::fs::read_to_string(root.join("refs").join("main")).map(|s| s.trim().to_string()).unwrap_or_default();
        if !valid_rev(&rev) {
            continue;
        }
        let snap = root.join("snapshots").join(&rev);
        if !snap.is_dir() {
            continue;
        }
        let mut files = Vec::new();
        let mut ok = true;
        walk(&snap, &snap, &mut files, &mut ok, 0);
        // Unduhan yang belum selesai meninggalkan *.incomplete di blobs.
        if std::fs::read_dir(root.join("blobs")).map(|d| d.flatten().any(|f| f.file_name().to_string_lossy().ends_with(".incomplete"))).unwrap_or(false) {
            ok = false;
        }
        files.sort();
        let size = files.iter().map(|f| f.1).sum();
        list.push(RepoInfo { complete: ok && !files.is_empty(), repo, rev, files, size });
    }
    list.sort_by(|a, b| a.repo.cmp(&b.repo));
    list
}

// ================================================================ sisi laptop 2

pub fn routes() -> Router<AppState> {
    Router::new().route("/lan/model/plan", post(h_plan)).route("/lan/model/put", post(h_put)).route("/lan/model/commit", post(h_commit))
}

fn bad(msg: &str) -> Response {
    json_error(StatusCode::BAD_REQUEST, msg)
}

fn ok_json(v: Value) -> Response {
    Json(v).into_response()
}

/// Per berkas: sudah ada utuh (`done`) atau sudah berapa byte yang masuk (`part`).
async fn h_plan(State(st): State<AppState>, body: Bytes) -> Response {
    let b: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let cache = cache_root(&st);
    let Some(repos) = b["repos"].as_array() else { return bad("Daftar repo kosong.") };
    let mut out = Vec::new();
    for r in repos.iter().take(32) {
        let (repo, rev) = (r["repo"].as_str().unwrap_or(""), r["rev"].as_str().unwrap_or(""));
        if !valid_repo(repo) || !valid_rev(rev) {
            return bad("Nama repo atau revisi tidak valid.");
        }
        let mut files = Vec::new();
        for f in r["files"].as_array().map(|a| a.as_slice()).unwrap_or(&[]).iter().take(2000) {
            let (rel, size) = (f["path"].as_str().unwrap_or(""), f["size"].as_u64().unwrap_or(0));
            if !valid_rel(rel) {
                return bad("Jalur berkas tidak valid.");
            }
            let t = snap_file(&cache, repo, rev, rel);
            let done = std::fs::metadata(&t).map(|m| m.is_file() && m.len() == size).unwrap_or(false);
            let part = if done { 0 } else { std::fs::metadata(part_of(&t)).map(|m| m.len()).unwrap_or(0).min(size) };
            files.push(json!({ "path": rel, "done": done, "part": part }));
        }
        out.push(json!({ "repo": repo, "files": files }));
    }
    ok_json(json!({ "ok": true, "repos": out }))
}

fn put_lock() -> &'static Mutex<()> {
    static L: OnceLock<Mutex<()>> = OnceLock::new();
    L.get_or_init(Default::default)
}

enum Put {
    Got(u64, bool),
    Bad(String),
    Io(String),
}

fn put_blocking(target: PathBuf, off: u64, total: u64, sha: String, data: Bytes) -> Put {
    let _g = put_lock().lock().unwrap_or_else(|e| e.into_inner());
    if let Ok(m) = std::fs::metadata(&target) {
        if m.is_file() && m.len() == total {
            return Put::Got(total, true);
        }
    }
    if let Some(dir) = target.parent() {
        if let Err(e) = std::fs::create_dir_all(dir) {
            return Put::Io(e.to_string());
        }
    }
    let part = part_of(&target);
    let cur = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
    // Tidak sejajar (kiriman ulang, atau ada sisa unduhan lama): beri tahu posisi sebenarnya, pengirim menyesuaikan.
    if off != cur {
        return Put::Got(cur, false);
    }
    let new_len = cur + data.len() as u64;
    if new_len > total {
        return Put::Io("Kiriman melebihi ukuran berkas.".into());
    }
    let w = (|| -> std::io::Result<()> {
        let mut f = std::fs::OpenOptions::new().create(true).write(true).truncate(false).open(&part)?;
        f.seek(SeekFrom::Start(cur))?;
        f.write_all(&data)?;
        f.flush()
    })();
    if let Err(e) = w {
        return Put::Io(format!("Gagal menulis berkas model (disk penuh?): {e}"));
    }
    if new_len < total {
        return Put::Got(new_len, false);
    }
    if valid_sha(&sha) {
        match sha_file(&part) {
            Ok(h) if h.eq_ignore_ascii_case(&sha) => {}
            Ok(_) => {
                let _ = std::fs::remove_file(&part);
                return Put::Bad("Isi berkas tidak cocok (sha256 beda).".into());
            }
            Err(e) => return Put::Io(e.to_string()),
        }
    }
    let _ = std::fs::remove_file(&target);
    if let Err(e) = std::fs::rename(&part, &target) {
        return Put::Io(format!("Gagal memindahkan berkas model: {e}"));
    }
    Put::Got(total, true)
}

async fn h_put(State(st): State<AppState>, Query(q): Query<HashMap<String, String>>, body: Bytes) -> Response {
    let g = |k: &str| q.get(k).map(String::as_str).unwrap_or("");
    let (repo, rev, rel) = (g("repo"), g("rev"), g("path"));
    if !valid_repo(repo) || !valid_rev(rev) || !valid_rel(rel) {
        return bad("Nama repo, revisi, atau jalur berkas tidak valid.");
    }
    let (Ok(off), Ok(total)) = (g("off").parse::<u64>(), g("total").parse::<u64>()) else { return bad("off/total tidak valid.") };
    if total == 0 || off > total {
        return bad("Ukuran tidak valid.");
    }
    let target = snap_file(&cache_root(&st), repo, rev, rel);
    if off == 0 {
        lan::log_note("info", format!("Menerima model {repo}/{rel} dari laptop utama"));
    }
    let sha = g("sha").to_string();
    let r = tokio::task::spawn_blocking(move || put_blocking(target, off, total, sha, body)).await;
    match r {
        Ok(Put::Got(got, done)) => {
            if done {
                lan::log_note("ok", format!("Model diterima: {repo}/{rel}"));
            }
            ok_json(json!({ "ok": true, "got": got, "done": done }))
        }
        Ok(Put::Bad(m)) => {
            lan::log_note("err", format!("Model {repo}/{rel}: {m}"));
            ok_json(json!({ "ok": false, "bad": true, "got": 0, "error": m }))
        }
        Ok(Put::Io(m)) => json_error(StatusCode::INSUFFICIENT_STORAGE, &m),
        Err(_) => json_error(StatusCode::INTERNAL_SERVER_ERROR, "Gagal menyimpan berkas model."),
    }
}

/// Semua berkas repo sudah utuh → tulis `refs/main` (terakhir), supaya sidecar suara menganggap repo ini ada.
async fn h_commit(State(st): State<AppState>, body: Bytes) -> Response {
    let b: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let (repo, rev) = (b["repo"].as_str().unwrap_or(""), b["rev"].as_str().unwrap_or(""));
    if !valid_repo(repo) || !valid_rev(rev) {
        return bad("Nama repo atau revisi tidak valid.");
    }
    let cache = cache_root(&st);
    for f in b["files"].as_array().map(|a| a.as_slice()).unwrap_or(&[]) {
        let (rel, size) = (f["path"].as_str().unwrap_or(""), f["size"].as_u64().unwrap_or(0));
        if !valid_rel(rel) {
            return bad("Jalur berkas tidak valid.");
        }
        if !std::fs::metadata(snap_file(&cache, repo, rev, rel)).map(|m| m.is_file() && m.len() == size).unwrap_or(false) {
            return bad(&format!("Berkas {rel} belum lengkap di laptop 2."));
        }
    }
    let root = repo_dir(&cache, repo);
    let res = (|| -> std::io::Result<()> {
        std::fs::create_dir_all(root.join("refs"))?;
        std::fs::create_dir_all(root.join("blobs"))?;
        std::fs::write(root.join("refs").join("main"), rev)
    })();
    match res {
        Ok(()) => {
            lan::log_note("ok", format!("Model siap dipakai: {repo}"));
            ok_json(json!({ "ok": true }))
        }
        Err(e) => json_error(StatusCode::INSUFFICIENT_STORAGE, &format!("Gagal menyelesaikan repo model: {e}")),
    }
}

// ================================================================ sisi laptop utama

#[derive(Default, Clone)]
struct Xfer {
    running: bool,
    finished: bool,
    cancelled: bool,
    error: Option<String>,
    total: u64,
    sent: u64,
    file: String,
    note: String,
    started: Option<Instant>,
    ended_secs: f64,
    repos_total: usize,
    repos_done: usize,
}

fn xfer() -> &'static Mutex<Xfer> {
    static X: OnceLock<Mutex<Xfer>> = OnceLock::new();
    X.get_or_init(Default::default)
}

fn cancel_flag() -> &'static AtomicBool {
    static C: AtomicBool = AtomicBool::new(false);
    &C
}

fn upd(f: impl FnOnce(&mut Xfer)) {
    f(&mut xfer().lock().unwrap_or_else(|e| e.into_inner()));
}

fn job_view() -> Value {
    let x = xfer().lock().unwrap_or_else(|e| e.into_inner()).clone();
    let secs = match x.started {
        Some(t) if x.running => t.elapsed().as_secs_f64(),
        _ => x.ended_secs,
    };
    let rate = if secs > 1.0 { (x.sent as f64 / secs) as u64 } else { 0 };
    let eta = if rate > 0 && x.running { Some(x.total.saturating_sub(x.sent) / rate) } else { None };
    let pct = if x.total > 0 { ((x.sent as f64 / x.total as f64) * 100.0).min(100.0) as u8 } else { 0 };
    json!({
        "running": x.running, "finished": x.finished, "cancelled": x.cancelled, "error": x.error,
        "total": x.total, "sent": x.sent, "pct": pct, "file": x.file, "note": x.note,
        "rate": rate, "eta": eta, "elapsed": secs as u64, "reposTotal": x.repos_total, "reposDone": x.repos_done,
    })
}

fn query_path(base: &str, params: &[(&str, &str)]) -> Option<String> {
    let url = reqwest::Url::parse_with_params(&format!("http://x{base}"), params).ok()?;
    Some(format!("{}?{}", url.path(), url.query().unwrap_or("")))
}

fn plan_body(list: &[RepoInfo]) -> Vec<u8> {
    let repos: Vec<Value> = list
        .iter()
        .map(|r| json!({ "repo": r.repo, "rev": r.rev, "files": r.files.iter().map(|(p, s)| json!({ "path": p, "size": s })).collect::<Vec<_>>() }))
        .collect();
    serde_json::to_vec(&json!({ "repos": repos })).unwrap_or_default()
}

/// Laptop 2 yang terhubung dan mendukung pengiriman model.
async fn helper_ok(st: &AppState) -> Result<lan::Helper, String> {
    let h = lan::helper(st).await.ok_or("Laptop 2 tidak terhubung.")?;
    if h.caps["modelXfer"].as_bool() != Some(true) {
        return Err("Laptop 2 memakai NeVa versi lama. Perbarui NeVa di laptop 2 ke 2.5.2 untuk menerima model dari sini.".into());
    }
    Ok(h)
}

/// Daftar `(repo, path) → (done, part)` dari jawaban `plan`.
fn parse_plan(v: &Value) -> HashMap<(String, String), (bool, u64)> {
    let mut m = HashMap::new();
    for r in v["repos"].as_array().map(|a| a.as_slice()).unwrap_or(&[]) {
        let repo = r["repo"].as_str().unwrap_or("").to_string();
        for f in r["files"].as_array().map(|a| a.as_slice()).unwrap_or(&[]) {
            m.insert((repo.clone(), f["path"].as_str().unwrap_or("").to_string()), (f["done"].as_bool() == Some(true), f["part"].as_u64().unwrap_or(0)));
        }
    }
    m
}

pub(crate) async fn api_status(State(st): State<AppState>) -> Res {
    let running = xfer().lock().unwrap_or_else(|e| e.into_inner()).running;
    let cache = cache_root(&st);
    let list = tokio::task::spawn_blocking(move || scan(&cache)).await.unwrap_or_default();
    let (mut connected, mut supported, mut note) = (false, false, Value::Null);
    let mut plan = HashMap::new();
    if !running {
        match helper_ok(&st).await {
            Ok(h) => {
                connected = true;
                supported = true;
                let complete: Vec<RepoInfo> = list.iter().filter(|r| r.complete).cloned().collect();
                if !complete.is_empty() {
                    match lan::call(h.addr, &h.key, reqwest::Method::POST, "/lan/model/plan", plan_body(&complete), Duration::from_secs(20)).await {
                        Ok(d) => plan = parse_plan(&serde_json::from_slice(&d).unwrap_or(Value::Null)),
                        Err(e) => note = Value::String(e),
                    }
                }
            }
            Err(e) => {
                connected = lan::helper(&st).await.is_some();
                note = Value::String(e);
            }
        }
    }
    let repos: Vec<Value> = list
        .iter()
        .map(|r| {
            let (mut have, mut part) = (0usize, 0u64);
            for (p, s) in &r.files {
                if let Some((done, pt)) = plan.get(&(r.repo.clone(), p.clone())) {
                    if *done {
                        have += 1;
                    } else {
                        part += (*pt).min(*s);
                    }
                }
            }
            let known = !plan.is_empty() && r.complete;
            json!({
                "repo": r.repo, "size": r.size, "files": r.files.len(), "complete": r.complete,
                "onHelper": if known { Value::Bool(have == r.files.len()) } else { Value::Null },
                "partial": part,
            })
        })
        .collect();
    Ok(Json(json!({ "ok": true, "connected": connected, "supported": supported, "note": note, "repos": repos, "job": job_view() })))
}

pub(crate) async fn api_start(State(st): State<AppState>, body: Bytes) -> Res {
    let b: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let want: Vec<String> = b["repos"].as_array().map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect()).unwrap_or_default();
    {
        let mut x = xfer().lock().unwrap_or_else(|e| e.into_inner());
        if x.running {
            return Err(ApiError::bad("Pengiriman model sedang berjalan."));
        }
        *x = Xfer { running: true, started: Some(Instant::now()), note: "Menyiapkan…".into(), ..Default::default() };
    }
    cancel_flag().store(false, Ordering::SeqCst);
    let h = match helper_ok(&st).await {
        Ok(h) => h,
        Err(e) => {
            upd(|x| *x = Xfer { error: Some(e.clone()), finished: true, ..Default::default() });
            return Err(ApiError::bad(e));
        }
    };
    let cache = cache_root(&st);
    let list = tokio::task::spawn_blocking(move || scan(&cache)).await.unwrap_or_default();
    let list: Vec<RepoInfo> = list.into_iter().filter(|r| r.complete && (want.is_empty() || want.contains(&r.repo))).collect();
    if list.is_empty() {
        let e = "Tidak ada model yang lengkap untuk dikirim. Selesaikan dulu pemasangan suara di laptop ini (Pengaturan → Suara).".to_string();
        upd(|x| *x = Xfer { error: Some(e.clone()), finished: true, ..Default::default() });
        return Err(ApiError::bad(e));
    }
    let cache = cache_root(&st);
    tokio::spawn(async move {
        let t0 = Instant::now();
        let res = send_all(&cache, &h, list).await;
        upd(|x| {
            x.running = false;
            x.finished = true;
            x.ended_secs = t0.elapsed().as_secs_f64();
            match res {
                Ok(()) => x.note = "Selesai. Model siap dipakai di laptop 2.".into(),
                Err(e) if e == "Dibatalkan." => {
                    x.cancelled = true;
                    x.note = "Dibatalkan. Tekan Kirim lagi untuk melanjutkan.".into();
                }
                Err(e) => x.error = Some(e),
            }
        });
    });
    Ok(Json(json!({ "ok": true, "job": job_view() })))
}

pub(crate) async fn api_cancel() -> Res {
    cancel_flag().store(true, Ordering::SeqCst);
    Ok(Json(json!({ "ok": true, "job": job_view() })))
}

async fn post_helper(h: &lan::Helper, path: &str, body: Vec<u8>, secs: u64) -> Result<Vec<u8>, String> {
    lan::call(h.addr, &h.key, reqwest::Method::POST, path, body, Duration::from_secs(secs)).await
}

fn stop() -> Result<(), String> {
    if cancel_flag().load(Ordering::SeqCst) {
        Err("Dibatalkan.".into())
    } else {
        Ok(())
    }
}

async fn send_all(cache: &Path, h: &lan::Helper, list: Vec<RepoInfo>) -> Result<(), String> {
    upd(|x| {
        x.repos_total = list.len();
        x.total = list.iter().map(|r| r.size).sum();
        x.note = "Memeriksa apa yang sudah ada di laptop 2…".into();
    });
    let d = post_helper(h, "/lan/model/plan", plan_body(&list), 30).await?;
    let plan = parse_plan(&serde_json::from_slice(&d).unwrap_or(Value::Null));
    // Yang sudah utuh di laptop 2 dihitung terkirim; yang separuh dihitung sebesar bagian yang sudah masuk.
    let already: u64 = list.iter().flat_map(|r| r.files.iter().map(move |(p, s)| (r, p, *s))).map(|(r, p, s)| match plan.get(&(r.repo.clone(), p.clone())) {
        Some((true, _)) => s,
        Some((false, part)) => (*part).min(s),
        None => 0,
    }).sum();
    upd(|x| x.sent = already);

    for r in &list {
        for (rel, size) in &r.files {
            stop()?;
            let (done, part) = plan.get(&(r.repo.clone(), rel.clone())).copied().unwrap_or((false, 0));
            if done {
                continue;
            }
            send_file(cache, h, r, rel, *size, part).await?;
        }
        stop()?;
        let files: Vec<Value> = r.files.iter().map(|(p, s)| json!({ "path": p, "size": s })).collect();
        upd(|x| x.note = format!("Menyelesaikan {}…", r.repo));
        post_helper(h, "/lan/model/commit", serde_json::to_vec(&json!({ "repo": r.repo, "rev": r.rev, "files": files })).unwrap_or_default(), 30).await?;
        upd(|x| x.repos_done += 1);
    }
    Ok(())
}

async fn send_file(cache: &Path, h: &lan::Helper, r: &RepoInfo, rel: &str, size: u64, start: u64) -> Result<(), String> {
    let src = snap_file(cache, &r.repo, &r.rev, rel);
    upd(|x| {
        x.file = format!("{}/{}", r.repo, rel);
        x.note = "Memeriksa berkas…".into();
    });
    let p2 = src.clone();
    let sha = tokio::task::spawn_blocking(move || sha_file(&p2)).await.map_err(|e| e.to_string())?.map_err(|e| format!("Gagal membaca {rel}: {e}"))?;
    let mut restarted = false;
    let mut off = if start <= size { start } else { 0 };
    let mut sent_here = off; // byte berkas ini yang sudah dihitung di `x.sent`
    'file: loop {
        let mut f = std::fs::File::open(&src).map_err(|e| format!("Gagal membuka {rel}: {e}"))?;
        upd(|x| x.note = "Mengirim ke laptop 2…".into());
        loop {
            stop()?;
            let n = ((size - off) as usize).min(CHUNK);
            let mut buf = vec![0u8; n];
            f.seek(SeekFrom::Start(off)).and_then(|_| f.read_exact(&mut buf)).map_err(|e| format!("Gagal membaca {rel}: {e}"))?;
            let path = query_path("/lan/model/put", &[("repo", &r.repo), ("rev", &r.rev), ("path", rel), ("off", &off.to_string()), ("total", &size.to_string()), ("sha", &sha)]).ok_or("Gagal menyusun alamat kirim.")?;
            let mut tries = 0;
            let reply = loop {
                match lan::call(h.addr, &h.key, reqwest::Method::POST, &path, buf.clone(), Duration::from_secs(180)).await {
                    Ok(d) => break serde_json::from_slice::<Value>(&d).unwrap_or(Value::Null),
                    Err(e) => {
                        tries += 1;
                        if tries >= 3 || e.contains("Ditolak") || e.contains("disk") || e.contains("menulis") {
                            return Err(format!("{e} Tekan Kirim lagi untuk melanjutkan dari bagian yang sudah masuk."));
                        }
                        tokio::time::sleep(Duration::from_secs(2)).await;
                    }
                }
            };
            if reply["bad"].as_bool() == Some(true) {
                if restarted {
                    return Err(format!("Isi {rel} tidak cocok setelah dikirim ulang. Periksa disk atau jaringan."));
                }
                restarted = true;
                upd(|x| x.sent = x.sent.saturating_sub(sent_here));
                off = 0;
                sent_here = 0;
                continue 'file;
            }
            let got = reply["got"].as_u64().unwrap_or(off + n as u64).min(size);
            // `got` = posisi sebenarnya di laptop 2 (bisa lebih maju bila ada kiriman ganda).
            let moved = got.saturating_sub(sent_here);
            sent_here = got.max(sent_here);
            upd(|x| x.sent += moved);
            if got >= size || reply["done"].as_bool() == Some(true) {
                return Ok(());
            }
            off = got;
        }
    }
}

// ================================================================ tes

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nama_repo_valid_dan_tidak() {
        assert!(valid_repo("Eempostor/F5-TTS-INDO-FINETUNE-V2"));
        assert!(valid_repo("charactr/vocos-mel-24khz"));
        for s in ["", "a", "a/b/c", "../x", "a/..", "/a", "a/", ".a/b", "a b/c", "a\\b/c", "a/b:c"] {
            assert!(!valid_repo(s), "{s}");
        }
    }

    #[test]
    fn revisi_hanya_hex_kecil() {
        assert!(valid_rev("0123456789abcdef0123456789abcdef01234567"));
        assert!(!valid_rev("ABCDEF1"));
        assert!(!valid_rev("abc"));
        assert!(!valid_rev("../../etc"));
    }

    #[test]
    fn jalur_relatif_aman() {
        assert!(valid_rel("f5_tts_indo_v2.pt"));
        assert!(valid_rel("F5TTS_v1_Base/model_1250000.safetensors"));
        assert!(valid_rel(".gitattributes"));
        for s in ["", "/etc/passwd", "../x", "a/../b", "a//b", "a/./b", "C:\\x", "a\\b", "a/b:stream", "a b"] {
            assert!(!valid_rel(s), "{s}");
        }
    }

    #[test]
    fn lokasi_berkas_di_dalam_cache() {
        let c = Path::new("/c");
        let p = snap_file(c, "a/b", "abcdef1", "x/y.pt");
        assert!(p.starts_with("/c/models--a--b/snapshots/abcdef1"));
        assert!(part_of(&p).to_string_lossy().ends_with("y.pt.neva-part"));
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("neva-lan-model-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn pindai_cache_dan_repo_belum_utuh() {
        let c = tmp("scan");
        let rev = "0123456789abcdef0123456789abcdef01234567";
        let good = repo_dir(&c, "o/ok");
        std::fs::create_dir_all(good.join("refs")).unwrap();
        std::fs::create_dir_all(good.join("snapshots").join(rev).join("sub")).unwrap();
        std::fs::create_dir_all(good.join("blobs")).unwrap();
        std::fs::write(good.join("refs").join("main"), rev).unwrap();
        std::fs::write(good.join("snapshots").join(rev).join("a.bin"), b"abc").unwrap();
        std::fs::write(good.join("snapshots").join(rev).join("sub").join("v.txt"), b"xy").unwrap();
        let half = repo_dir(&c, "o/half");
        std::fs::create_dir_all(half.join("refs")).unwrap();
        std::fs::create_dir_all(half.join("snapshots").join(rev)).unwrap();
        std::fs::create_dir_all(half.join("blobs")).unwrap();
        std::fs::write(half.join("refs").join("main"), rev).unwrap();
        std::fs::write(half.join("snapshots").join(rev).join("a.bin"), b"abc").unwrap();
        std::fs::write(half.join("blobs").join("deadbeef.incomplete"), b"..").unwrap();
        let l = scan(&c);
        assert_eq!(l.len(), 2);
        let g = l.iter().find(|r| r.repo == "o/ok").unwrap();
        assert!(g.complete && g.size == 5 && g.files.len() == 2 && g.files[1].0 == "sub/v.txt");
        assert!(!l.iter().find(|r| r.repo == "o/half").unwrap().complete);
        let _ = std::fs::remove_dir_all(&c);
    }

    #[test]
    fn terima_per_potongan_lanjut_dan_verifikasi() {
        let d = tmp("put");
        let target = d.join("snapshots").join("abcdef1").join("m.pt");
        let data: Vec<u8> = (0..1000u32).map(|i| (i % 251) as u8).collect();
        let sha: String = Sha256::digest(&data).iter().map(|b| format!("{b:02x}")).collect();
        // potongan pertama
        assert!(matches!(put_blocking(target.clone(), 0, 1000, sha.clone(), Bytes::copy_from_slice(&data[..400])), Put::Got(400, false)));
        // kiriman ulang dari 0: laptop 2 memberi tahu posisi sebenarnya
        assert!(matches!(put_blocking(target.clone(), 0, 1000, sha.clone(), Bytes::copy_from_slice(&data[..400])), Put::Got(400, false)));
        // lompat terlalu jauh juga disejajarkan
        assert!(matches!(put_blocking(target.clone(), 900, 1000, sha.clone(), Bytes::copy_from_slice(&data[900..])), Put::Got(400, false)));
        // sisa
        assert!(matches!(put_blocking(target.clone(), 400, 1000, sha.clone(), Bytes::copy_from_slice(&data[400..])), Put::Got(1000, true)));
        assert_eq!(std::fs::read(&target).unwrap(), data);
        assert!(!part_of(&target).exists());
        // sudah utuh: kiriman berikutnya dilewati
        assert!(matches!(put_blocking(target.clone(), 0, 1000, sha, Bytes::copy_from_slice(&data[..10])), Put::Got(1000, true)));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn isi_rusak_ditolak_dan_dibuang() {
        let d = tmp("bad");
        let target = d.join("x.pt");
        let data = vec![7u8; 100];
        let wrong = "0".repeat(64);
        assert!(matches!(put_blocking(target.clone(), 0, 100, wrong, Bytes::from(data)), Put::Bad(_)));
        assert!(!target.exists() && !part_of(&target).exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn kelebihan_ukuran_ditolak() {
        let d = tmp("over");
        let r = put_blocking(d.join("y.pt"), 0, 10, String::new(), Bytes::from(vec![1u8; 20]));
        assert!(matches!(r, Put::Io(_)));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn alamat_kirim_memakai_query_aman() {
        let p = query_path("/lan/model/put", &[("repo", "a/b"), ("path", "x y/z.pt"), ("off", "0")]).unwrap();
        assert!(p.starts_with("/lan/model/put?"));
        assert!(!p.contains(' '));
    }
}
