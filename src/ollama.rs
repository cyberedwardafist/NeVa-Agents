//! Ollama yang dipasang dan dijalankan NeVa sendiri (port `engine/ollama.js` + bagian Ollama dari `engine/index.js`).
//!
//! Rilis resmi ollama/ollama dari GitHub dibongkar ke folder data (tanpa installer, tanpa hak admin), lalu
//! `ollama serve` dijalankan saat dibutuhkan dan dihentikan saat NeVa ditutup. Ollama milik pengguna tidak disentuh.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::extract::State;
use axum::routing::{get, post};
use axum::{Json, Router};
use regex::Regex;
use serde_json::{json, Value};
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::{Child, Command};

use crate::config::atomic_write;
use crate::engine::{self, Phase, Target};
use crate::error::ApiError;
use crate::home::s;
use crate::models;
use crate::registry;
use crate::server::AppState;
use crate::tidy::{Pre, PreProg};

type Res = Result<Json<Value>, ApiError>;

pub const OLLAMA_BIN: &str = if cfg!(windows) { "ollama.exe" } else { "ollama" };
const INFO_FILE: &str = "ollama.json";

fn parse(b: &Bytes) -> Value {
    serde_json::from_slice(b).unwrap_or_else(|_| json!({}))
}

/// Alamat API GitHub (bisa dialihkan lewat `NEVA_GH_API`, dipakai tes).
pub fn gh_api() -> String {
    std::env::var("NEVA_GH_API").unwrap_or_else(|_| "https://api.github.com".into()).trim_end_matches('/').to_string()
}

// ---------------------------------------------------------------- memilih berkas rilis

/// Pilih berkas rilis Ollama untuk OS/arsitektur ini. `assets` = [{name, browser_download_url, size}].
/// `platform`: win32 | darwin | linux; `arch`: x64 | arm64.
pub fn pick_ollama_asset(assets: &[Value], platform: &str, arch: &str) -> Option<Value> {
    let cpu = match arch {
        "arm64" => "arm64",
        "x64" => "amd64",
        _ => return None,
    };
    let pack = Regex::new(r"(?i)\.(zip|tgz|tar\.gz|tar\.zst)$").unwrap();
    let skip = Regex::new(r"(?i)(rocm|jetpack|sha256|\.sig)").unwrap();
    let want = match platform {
        "win32" => Regex::new(&format!(r"(?i)^ollama-windows-{cpu}\.zip$")).unwrap(),
        "darwin" => Regex::new(r"(?i)^ollama-darwin\.(tgz|tar\.gz)$").unwrap(),
        _ => Regex::new(&format!(r"(?i)^ollama-linux-{cpu}\.(tgz|tar\.gz|tar\.zst)$")).unwrap(),
    };
    let mut hits: Vec<&Value> = assets
        .iter()
        .filter(|a| {
            let n = a["name"].as_str().unwrap_or("");
            pack.is_match(n) && !skip.is_match(n) && want.is_match(n)
        })
        .collect();
    // tgz dulu (bisa dibuka tanpa alat tambahan), tar.zst terakhir; sort_by_key stabil
    hits.sort_by_key(|a| a["name"].as_str().unwrap_or("").to_lowercase().ends_with("zst"));
    hits.first().map(|v| (*v).clone())
}

pub fn host_platform() -> &'static str {
    match std::env::consts::OS {
        "windows" => "win32",
        "macos" => "darwin",
        o => o,
    }
}

pub fn host_arch() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        a => a,
    }
}

// ---------------------------------------------------------------- mendeteksi & memasang

pub struct Found {
    pub bin: PathBuf,
    /// true bila hasil pasangan NeVa (di folder "Mesin & alat"), false bila dari PATH.
    pub managed: bool,
    pub tag: Option<String>,
}

pub fn find_ollama(engine_dir: Option<&Path>) -> Option<Found> {
    if let Some(ed) = engine_dir {
        if let Ok(t) = fs::read_to_string(ed.join(INFO_FILE)) {
            if let Ok(v) = serde_json::from_str::<Value>(t.trim_start_matches('\u{feff}')) {
                if let Some(b) = v["bin"].as_str() {
                    if Path::new(b).exists() {
                        return Some(Found { bin: PathBuf::from(b), managed: true, tag: v["tag"].as_str().map(String::from) });
                    }
                }
            }
        }
    }
    let p = engine::which_on_path("ollama.exe").or_else(|| engine::which_on_path("ollama"))?;
    Some(Found { bin: p, managed: false, tag: None })
}

/// Rilis Ollama terbaru + berkas yang cocok untuk sistem ini → (tag, asset).
pub async fn latest_release() -> Result<(String, Value), String> {
    let client = reqwest::Client::builder().user_agent("NeVaAgents").build().map_err(|e| e.to_string())?;
    let r = client
        .get(format!("{}/repos/ollama/ollama/releases/latest", gh_api()))
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| format!("GitHub tidak bisa dihubungi: {e}. Coba lagi sebentar, atau pasang Ollama dari ollama.com."))?;
    if !r.status().is_success() {
        return Err(format!("GitHub membalas {}. Coba lagi sebentar, atau pasang Ollama dari ollama.com.", r.status().as_u16()));
    }
    let j: Value = r.json().await.map_err(|e| e.to_string())?;
    let assets: Vec<Value> = j["assets"].as_array().cloned().unwrap_or_default();
    let asset = pick_ollama_asset(&assets, host_platform(), host_arch())
        .ok_or_else(|| "Tidak ada build Ollama yang cocok untuk sistem ini. Pasang dari ollama.com.".to_string())?;
    Ok((j["tag_name"].as_str().unwrap_or("").to_string(), asset))
}

/// Bongkar arsip rilis ke `dest` (blocking). Mendukung .zip, .tgz/.tar.gz, dan .tar.zst (butuh perintah `zstd`).
pub fn extract(archive: &Path, dest: &Path) -> Result<(), String> {
    fs::create_dir_all(dest).map_err(|e| e.to_string())?;
    let name = archive.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    if name.ends_with(".zip") {
        let f = fs::File::open(archive).map_err(|e| e.to_string())?;
        let mut z = zip::ZipArchive::new(f).map_err(|e| e.to_string())?;
        return z.extract(dest).map_err(|e| e.to_string());
    }
    if name.ends_with(".zst") {
        let tarf = PathBuf::from(format!("{}.tar", archive.display()));
        let ok = std::process::Command::new("zstd")
            .args(["-d", "-f"])
            .arg(archive)
            .arg("-o")
            .arg(&tarf)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|st| st.success())
            .unwrap_or(false);
        if !ok {
            return Err("Rilis Ollama untuk Linux berformat .tar.zst dan perintah `zstd` tidak ada. Pasang zstd (mis. sudo apt install zstd) lalu coba lagi, atau pasang Ollama dari ollama.com.".into());
        }
        let r = fs::File::open(&tarf).map_err(|e| e.to_string()).and_then(|f| tar::Archive::new(f).unpack(dest).map_err(|e| e.to_string()));
        let _ = fs::remove_file(&tarf);
        return r;
    }
    let f = fs::File::open(archive).map_err(|e| e.to_string())?;
    tar::Archive::new(flate2::read::GzDecoder::new(f)).unpack(dest).map_err(|e| e.to_string())
}

/// Setelah arsip dibongkar ke `dir`: cari biner, beri izin eksekusi, tulis `ollama.json`.
pub fn finish_install(engine_dir: &Path, tag: &str, dir: &Path) -> Result<Value, String> {
    let bin = engine::walk_find(dir, OLLAMA_BIN, 0).ok_or_else(|| format!("{OLLAMA_BIN} tidak ada di dalam paket yang diunduh."))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&bin, fs::Permissions::from_mode(0o755));
    }
    let info = json!({ "tag": tag, "bin": s(&bin), "installedAt": crate::store::now_ms() });
    atomic_write(&engine_dir.join(INFO_FILE), &serde_json::to_string_pretty(&info).unwrap_or_default()).map_err(|e| e.to_string())?;
    Ok(info)
}

// ---------------------------------------------------------------- proses `ollama serve` + model termuat

#[derive(Default)]
pub struct Ollama {
    child: Mutex<Option<Child>>,
    /// Model yang dimuat di Ollama lewat NeVa: (id model NeVa, nama di Ollama).
    loaded: Mutex<Option<(String, String)>>,
    last_used: Mutex<Option<Instant>>,
    local_busy: AtomicUsize,
    watching: AtomicBool,
}

/// Penanda "ada jawaban yang sedang memakai model lokal"; saat dilepas, waktu pakai terakhir dicatat.
pub struct BusyGuard<'a> {
    o: Option<&'a Ollama>,
}

impl Drop for BusyGuard<'_> {
    fn drop(&mut self) {
        if let Some(o) = self.o {
            o.local_busy.fetch_sub(1, Ordering::SeqCst);
            o.touch();
        }
    }
}

/// Port Ollama milik NeVa sendiri. Sengaja bukan 11434 supaya Ollama bawaan sistem (yang menyimpan model di
/// `C:\\Users\\<nama>\\.ollama`) tidak pernah terpakai atau terganggu.
pub const NEVA_URL: &str = "http://127.0.0.1:11435";

pub fn url_of(settings: &Value) -> String {
    let u = settings["engine"]["ollamaUrl"].as_str().unwrap_or("").trim().trim_end_matches('/');
    // kosong atau nilai bawaan lama (11434) → alamat Ollama NeVa
    if u.is_empty() || u == "http://127.0.0.1:11434" || u == "http://localhost:11434" {
        return NEVA_URL.to_string();
    }
    u.to_string()
}

/// `host:port` untuk `OLLAMA_HOST`.
fn host_of(url: &str) -> String {
    reqwest::Url::parse(url)
        .ok()
        .map(|u| format!("{}:{}", u.host_str().unwrap_or("127.0.0.1"), u.port().unwrap_or(11435)))
        .unwrap_or_else(|| "127.0.0.1:11435".into())
}

/// Folder data Ollama (blob + manifest model) di dalam folder penyimpanan NeVa → `OLLAMA_MODELS`.
pub fn data_dir(app: &AppState) -> Result<PathBuf, String> {
    let d = app.store.dir("models").ok_or("Pilih lokasi penyimpanan dulu.")?.join("ollama-data");
    fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    Ok(d)
}

/// Kurung semua jejak Ollama ke folder NeVa: model (`OLLAMA_MODELS`), temp, dan profil palsu supaya kunci
/// `id_ed25519` (`~/.ollama`) serta log (`%LOCALAPPDATA%\\Ollama`) tidak menulis ke drive C.
fn confine(cmd: &mut Command, app: &AppState, url: &str) -> Result<(), String> {
    let data = data_dir(app)?;
    let home = data.parent().map(|p| p.join("ollama-home")).unwrap_or_else(|| data.join("home"));
    let tmp = home.join("tmp");
    let local = home.join("AppData").join("Local");
    let roam = home.join("AppData").join("Roaming");
    for d in [&tmp, &local, &roam] {
        fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    cmd.env("OLLAMA_HOST", host_of(url))
        .env("OLLAMA_MODELS", &data)
        .env("OLLAMA_TMPDIR", &tmp)
        .env("USERPROFILE", &home)
        .env("HOME", &home)
        .env("LOCALAPPDATA", &local)
        .env("APPDATA", &roam)
        .env("TMP", &tmp)
        .env("TEMP", &tmp)
        .env("TMPDIR", &tmp);
    Ok(())
}

/// Pembersih saat `create` tidak selesai (dibatalkan/gagal): berhenti menghash/menyalin dan membuang sisa.
struct CancelGuard {
    prs: Vec<Arc<PreProg>>,
    data: PathBuf,
    mf: PathBuf,
    done: bool,
}

impl Drop for CancelGuard {
    fn drop(&mut self) {
        if self.done {
            return;
        }
        let _ = fs::remove_file(&self.mf);
        for pr in &self.prs {
            pr.cancel.store(true, Ordering::Relaxed);
            let hex = pr.hex.lock().unwrap().clone();
            crate::tidy::drop_blob_if_unreferenced(&self.data, &hex);
        }
    }
}

/// Teruskan keluaran proses (stdout/stderr) potongan demi potongan; progres Ollama memakai `\r` tanpa `\n`.
fn feed<R: AsyncRead + Unpin + Send + 'static>(mut r: R, tx: tokio::sync::mpsc::UnboundedSender<String>) {
    tokio::spawn(async move {
        let mut buf = [0u8; 4096];
        loop {
            match r.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if tx.send(String::from_utf8_lossy(&buf[..n]).into_owned()).is_err() {
                        break;
                    }
                }
            }
        }
    });
}

/// Buang kode warna/kursor ANSI lalu pecah jadi segmen (pemisah `\r` dan `\n`) yang tidak kosong.
fn progress_segments(chunk: &str) -> Vec<String> {
    static ANSI: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    let re = ANSI.get_or_init(|| Regex::new(r"\x1b\[[0-9;?]*[A-Za-z]").unwrap());
    let clean = re.replace_all(chunk, "");
    clean.split(['\r', '\n']).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()
}

/// Baris keluaran `ollama create` → tahap yang sedang berjalan (persen hanya bila Ollama menyebutnya).
pub fn parse_create_line(line: &str) -> Option<Phase> {
    static PCT: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    let re = PCT.get_or_init(|| Regex::new(r"(\d{1,3})\s*%").unwrap());
    let l = line.to_lowercase();
    let pct = re.captures(&l).and_then(|c| c[1].parse::<u64>().ok());
    let with = |p: Phase| Some(match pct {
        Some(n) => p.pct(n),
        None => p,
    });
    if l.contains("gathering model components") {
        return Some(Phase::new("daftar", "Mengumpulkan komponen model"));
    }
    if l.contains("copying file") {
        return with(Phase::new("daftar", "Ollama membaca & memverifikasi berkas"));
    }
    if l.contains("parsing gguf") {
        return Some(Phase::new("daftar", "Membaca struktur GGUF"));
    }
    if l.contains("using existing layer") {
        return Some(Phase::new("daftar", "Memakai lapisan yang sudah ada"));
    }
    if l.contains("creating new layer") || l.contains("creating") && l.contains("layer") {
        return Some(Phase::new("daftar", "Membuat lapisan baru"));
    }
    if l.contains("quantizing") {
        return with(Phase::new("daftar", "Kuantisasi model"));
    }
    if l.contains("writing manifest") {
        return Some(Phase::new("daftar", "Menulis manifest model"));
    }
    if l.trim() == "success" {
        return Some(Phase::new("daftar", "Terdaftar di Ollama").pct(100));
    }
    None
}

/// Nama model Ollama yang aman dari nama dasar (dipakai untuk varian `neva-ctx<N>-<nama>`).
pub fn safe_name(base: &str) -> String {
    let safe: String = base.chars().map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-' { c } else { '-' }).collect();
    safe.trim_matches('-').to_string()
}

/// Ollama pasangan NeVa saja (bukan dari PATH sistem).
fn find_managed(engine_dir: Option<&Path>) -> Option<Found> {
    find_ollama(engine_dir).filter(|f| f.managed)
}

impl Ollama {
    fn touch(&self) {
        *self.last_used.lock().unwrap() = Some(Instant::now());
    }

    /// Hitung satu jawaban yang memakai model lokal selama `local` true.
    pub fn busy_guard(&self, local: bool) -> BusyGuard<'_> {
        if local {
            self.local_busy.fetch_add(1, Ordering::SeqCst);
            BusyGuard { o: Some(self) }
        } else {
            BusyGuard { o: None }
        }
    }

    pub fn local_in_use(&self) -> bool {
        self.local_busy.load(Ordering::SeqCst) > 0
    }

    pub fn loaded_id(&self) -> Option<String> {
        self.loaded.lock().unwrap().as_ref().map(|l| l.0.clone())
    }

    /// Apakah proses `ollama serve` yang dijalankan NeVa masih hidup?
    pub fn managed(&self) -> bool {
        let mut g = self.child.lock().unwrap();
        let alive = match g.as_mut() {
            Some(c) => matches!(c.try_wait(), Ok(None)),
            None => false,
        };
        if !alive {
            *g = None;
        }
        alive
    }

    /// Hanya menghentikan proses yang NeVa jalankan sendiri; Ollama milik pengguna dibiarkan.
    pub fn stop(&self) -> bool {
        if !self.managed() {
            return false;
        }
        let child = self.child.lock().unwrap().take();
        if let Some(mut c) = child {
            #[cfg(windows)]
            {
                if let Some(pid) = c.id() {
                    let _ = std::process::Command::new("taskkill").args(["/pid", &pid.to_string(), "/T", "/F"]).stdout(Stdio::null()).stderr(Stdio::null()).status();
                }
            }
            let _ = c.start_kill();
        }
        *self.loaded.lock().unwrap() = None;
        true
    }

    /// Server Ollama menjawab di alamat pengaturan?
    pub async fn up(&self, url: &str, timeout: Duration) -> bool {
        let c = reqwest::Client::new();
        matches!(c.get(format!("{url}/api/tags")).timeout(timeout).send().await, Ok(r) if r.status().is_success())
    }

    /// Pastikan Ollama berjalan; kalau belum, jalankan dari yang terpasang.
    pub async fn start(&self, app: &AppState) -> Result<Value, String> {
        let settings = app.store.load_settings();
        let url = url_of(&settings);
        if self.up(&url, Duration::from_millis(1500)).await {
            return Ok(json!({ "started": false }));
        }
        let eng = app.store.dir("engine");
        let f = find_managed(eng.as_deref()).ok_or("Ollama NeVa belum terpasang. Pasang dulu dari Pengaturan → Mesin & model.")?;
        if !self.managed() {
            let mut cmd = Command::new(&f.bin);
            confine(&mut cmd, app, &url)?;
            // Batas GPU/VRAM dari Pengaturan → Sumber daya (kosong bila fitur mati).
            for (k, v) in crate::resources::ollama_env(&settings).await {
                cmd.env(k, v);
            }
            cmd.arg("serve")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .kill_on_drop(true);
            #[cfg(windows)]
            cmd.creation_flags(0x0800_0000);
            if let Ok(c) = cmd.spawn() {
                *self.child.lock().unwrap() = Some(c);
            }
        }
        for _ in 0..40 {
            if self.up(&url, Duration::from_millis(1500)).await {
                return Ok(json!({ "started": true }));
            }
            if !self.managed() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        Err(format!("Ollama tidak berjalan di {url} dan gagal dijalankan otomatis. Cek apakah port-nya dipakai program lain, atau jalankan Ollama sendiri."))
    }

    /// Daftar model di server Ollama (`/api/tags`).
    pub async fn tags(&self, settings: &Value) -> Result<Vec<Value>, String> {
        let url = url_of(settings);
        let r = reqwest::Client::new()
            .get(format!("{url}/api/tags"))
            .timeout(Duration::from_secs(3))
            .send()
            .await
            .map_err(|_| format!("Ollama tidak berjalan di {url}"))?;
        if !r.status().is_success() {
            return Err(format!("Ollama membalas {}", r.status().as_u16()));
        }
        let j: Value = r.json().await.map_err(|e| e.to_string())?;
        Ok(j["models"].as_array().cloned().unwrap_or_default())
    }

    /// Lepaskan model yang dimuat lewat NeVa dari memori Ollama (`keep_alive: 0`).
    pub async fn release(&self, settings: &Value) {
        let cur = self.loaded.lock().unwrap().take();
        let Some((_, name)) = cur else { return };
        let url = url_of(settings);
        let _ = reqwest::Client::new()
            .post(format!("{url}/api/generate"))
            .timeout(Duration::from_secs(5))
            .json(&json!({ "model": name, "keep_alive": 0 }))
            .send()
            .await;
    }

    /// Pastikan ada varian `base` dengan `PARAMETER num_ctx <ctx>` dan kembalikan namanya (dibuat lewat `/api/create`).
    async fn with_ctx(&self, url: &str, tags: &[Value], base: &str, ctx: u64) -> Result<String, String> {
        let safe = safe_name(base);
        let derived = format!("neva-ctx{ctx}-{safe}");
        let exists = tags.iter().any(|t| {
            let n = t["name"].as_str().unwrap_or("");
            n == derived || n == format!("{derived}:latest")
        });
        if exists {
            return Ok(derived);
        }
        let r = reqwest::Client::new()
            .post(format!("{url}/api/create"))
            .timeout(Duration::from_secs(180))
            .json(&json!({ "model": derived, "from": base, "parameters": { "num_ctx": ctx }, "stream": false }))
            .send()
            .await
            .map_err(|e| e.to_string())?;
        if !r.status().is_success() {
            let code = r.status().as_u16();
            let body: String = r.text().await.unwrap_or_default().chars().take(200).collect();
            return Err(format!("{code} {body}").trim().to_string());
        }
        // Varian konteks lama dari model yang sama tidak dipakai lagi → buang (hanya manifest; bobotnya dipakai bersama).
        let stale_prefix = "neva-ctx";
        let tail = format!("-{safe}");
        for t in tags {
            let n = t["name"].as_str().unwrap_or("");
            let plain = n.strip_suffix(":latest").unwrap_or(n);
            if plain != derived && plain.len() > stale_prefix.len() + tail.len() && plain.starts_with(stale_prefix) && plain.ends_with(&tail) {
                let digits = &plain[stale_prefix.len()..plain.len() - tail.len()];
                if !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()) {
                    let _ = reqwest::Client::new()
                        .delete(format!("{url}/api/delete"))
                        .timeout(Duration::from_secs(15))
                        .json(&json!({ "model": n }))
                        .send()
                        .await;
                }
            }
        }
        Ok(derived)
    }

    /// Daftarkan berkas GGUF ke Ollama (`ollama create`), melaporkan tahap NYATA lewat `on_phase`:
    /// hash isi berkas (byte) → tautkan/salin ke folder blob (byte) → `ollama create` (keluarannya dibaca).
    /// `mmproj`: proyektor gambar model vision (mis. Inkling) — didaftarkan BERSAMA modelnya (dua baris `FROM`).
    /// Bila Ollama menolak kombinasi itu, model tetap didaftarkan tanpa proyektor (teks saja) dan pengguna diberi tahu.
    async fn create(&self, app: &AppState, name: &str, gguf: &str, mmproj: Option<&str>, on_stage: &(dyn Fn(&str) + Sync), on_phase: &(dyn Fn(Phase) + Sync)) -> Result<(), String> {
        let eng = app.store.dir("engine");
        let bin = find_managed(eng.as_deref()).map(|f| f.bin).ok_or("Ollama NeVa belum terpasang. Pasang dari Pengaturan → Mesin & model.")?;
        let cur_url = url_of(&app.store.load_settings());
        let mdir = app.store.dir("models").ok_or("Pilih lokasi penyimpanan dulu.")?;
        let mf = mdir.join(format!(".Modelfile-{name}"));
        let data = data_dir(app)?;
        let mut guard = CancelGuard { prs: Vec::new(), data: data.clone(), mf: mf.clone(), done: false };
        // `ollama create` menyalin seluruh GGUF ke folder blob → model tersimpan dua kali. Taruh dulu hard link di
        // folder blob (0 byte tambahan bila satu drive) supaya Ollama melihat blob sudah ada dan tidak menyalin.
        // Beda drive → kita yang menyalin (dengan progres byte), bukan Ollama diam-diam.
        let mut todo: Vec<(&str, &str)> = vec![("model", gguf)];
        if let Some(mm) = mmproj {
            todo.push(("mmproj", mm));
        }
        for (what, file) in &todo {
            let tag = if todo.len() > 1 { format!(" · {what}") } else { String::new() };
            on_stage(&format!("Menautkan {what} ke Ollama tanpa menyalin (memeriksa isi berkas)…"));
            on_phase(Phase::new("periksa", format!("Memeriksa isi berkas (SHA-256){tag}")));
            let pr = Arc::new(PreProg::default());
            guard.prs.push(pr.clone());
            let (pr2, data2, src) = (pr.clone(), data.clone(), PathBuf::from(file));
            let mut job = tokio::task::spawn_blocking(move || crate::tidy::prelink_with(&data2, &src, &pr2));
            let pre = loop {
                tokio::select! {
                    r = &mut job => break r,
                    _ = tokio::time::sleep(Duration::from_millis(250)) => {
                        let (done, total) = (pr.done.load(Ordering::Relaxed), pr.total.load(Ordering::Relaxed));
                        on_phase(match pr.step.load(Ordering::Relaxed) {
                            0 => Phase::new("periksa", format!("Memeriksa isi berkas (SHA-256){tag}")).bytes(done, total),
                            1 => Phase::new("tautan", format!("Menautkan berkas ke folder Ollama{tag}")),
                            _ => Phase::new("tautan", format!("Menyalin berkas ke penyimpanan Ollama (beda drive){tag}")).bytes(done, total),
                        });
                    }
                }
            };
            match pre {
                Ok(Ok(Pre::Copied)) => {
                    on_stage("Berkas ada di drive lain: disalin ke penyimpanan Ollama (butuh ruang sebesar model).");
                    on_phase(Phase::new("tautan", format!("Berkas tersalin ke penyimpanan Ollama{tag}")).pct(100));
                }
                Ok(Ok(Pre::Linked)) => on_phase(Phase::new("tautan", format!("Berkas tertaut tanpa menyalin{tag}")).pct(100)),
                Ok(Ok(Pre::Exists)) => on_phase(Phase::new("tautan", format!("Isi berkas sudah ada di Ollama{tag}")).pct(100)),
                Ok(Err(e)) => on_stage(&format!("Tautan/salinan dilewati ({e}); Ollama akan menyalin berkas…")),
                Err(_) => {}
            }
        }
        let with_proj = format!("FROM {gguf}\n{}", mmproj.map(|m| format!("FROM {m}\n")).unwrap_or_default());
        fs::write(&mf, &with_proj).map_err(|e| e.to_string())?;
        on_stage(if mmproj.is_some() { "Mendaftarkan model + proyektor gambar ke Ollama (ollama create)…" } else { "Mendaftarkan ke Ollama (ollama create)…" });
        let first = self.run_create(app, &bin, &cur_url, name, &mf, on_stage, on_phase).await;
        let res = match (first, mmproj) {
            (Err(e), Some(_)) => {
                // Ollama versi ini tidak menerima mmproj terpisah → daftarkan modelnya saja supaya tetap bisa dipakai.
                on_stage(&format!("Ollama menolak berkas mmproj ({e}). Model didaftarkan tanpa proyektor gambar — chat gambar hanya lewat llama.cpp."));
                fs::write(&mf, format!("FROM {gguf}\n")).map_err(|e| e.to_string())?;
                let r = self.run_create(app, &bin, &cur_url, name, &mf, on_stage, on_phase).await;
                if r.is_ok() {
                    // blob mmproj tidak dipakai manifest mana pun → buang (hard link: 0 byte; salinan: ruang kembali)
                    if let Some(pr) = guard.prs.get(1) {
                        let hex = pr.hex.lock().unwrap().clone();
                        crate::tidy::drop_blob_if_unreferenced(&data, &hex);
                    }
                }
                r
            }
            (r, _) => r,
        };
        let _ = fs::remove_file(&mf);
        res?;
        // Pastikan proyektornya benar-benar terpasang (Ollama melaporkannya di /api/show → projector_info).
        if mmproj.is_some() {
            match self.has_projector(&cur_url, name).await {
                Some(true) => on_stage("Proyektor gambar terdaftar di Ollama — model ini bisa melihat gambar."),
                Some(false) => on_stage("Model terdaftar, tapi Ollama tidak mengenali mmproj sebagai proyektor — chat gambar hanya lewat llama.cpp."),
                None => {}
            }
        }
        on_phase(Phase::new("daftar", "Terdaftar di Ollama").pct(100));
        guard.done = true;
        Ok(())
    }

    /// Satu kali `ollama create`, keluarannya dibaca jadi tahap + persen. Dimatikan bila future-nya dibuang (dibatalkan).
    async fn run_create(&self, app: &AppState, bin: &Path, cur_url: &str, name: &str, mf: &Path, _on_stage: &(dyn Fn(&str) + Sync), on_phase: &(dyn Fn(Phase) + Sync)) -> Result<(), String> {
        let mut cur = Phase::new("daftar", "Mendaftarkan ke Ollama (ollama create)");
        on_phase(cur.clone());
        let mut cmd = Command::new(bin);
        confine(&mut cmd, app, cur_url)?;
        cmd.args(["create", name, "-f"]).arg(mf).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
        #[cfg(windows)]
        cmd.creation_flags(0x0800_0000);
        let mut child = cmd.spawn().map_err(|e| e.to_string())?;
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();
        if let Some(o) = child.stdout.take() {
            feed(o, tx.clone());
        }
        if let Some(e) = child.stderr.take() {
            feed(e, tx.clone());
        }
        drop(tx);
        let mut lines: Vec<String> = Vec::new();
        let status = loop {
            tokio::select! {
                m = rx.recv() => match m {
                    Some(chunk) => {
                        for seg in progress_segments(&chunk) {
                            if let Some(p) = parse_create_line(&seg) {
                                cur = p;
                                on_phase(cur.clone());
                            }
                            lines.push(seg);
                            if lines.len() > 12 {
                                lines.remove(0);
                            }
                        }
                    }
                    None => break child.wait().await,
                },
                // Denyut: tahap yang diam lama (mis. menulis manifest) tetap terlihat hidup + waktu berjalan.
                _ = tokio::time::sleep(Duration::from_secs(1)) => on_phase(cur.clone()),
            }
        };
        let status = status.map_err(|e| e.to_string())?;
        if !status.success() {
            let msg = lines.iter().rev().find(|l| l.to_lowercase().contains("error")).cloned().unwrap_or_else(|| lines.iter().rev().take(3).rev().cloned().collect::<Vec<_>>().join(" | "));
            let tail: String = msg.chars().rev().take(300).collect::<Vec<_>>().into_iter().rev().collect();
            return Err(format!("ollama create gagal: {tail}"));
        }
        Ok(())
    }

    /// Apakah model Ollama ini punya proyektor gambar? `None` bila Ollama tidak bisa ditanya.
    async fn has_projector(&self, url: &str, name: &str) -> Option<bool> {
        let r = reqwest::Client::new().post(format!("{url}/api/show")).timeout(Duration::from_secs(15)).json(&json!({ "model": name })).send().await.ok()?;
        if !r.status().is_success() {
            return None;
        }
        let v: Value = r.json().await.ok()?;
        let has_info = v["projector_info"].as_object().map(|o| !o.is_empty()).unwrap_or(false);
        let cap = v["capabilities"].as_array().map(|a| a.iter().any(|c| c.as_str() == Some("vision"))).unwrap_or(false);
        Some(has_info || cap)
    }

    /// Pastikan model siap dipakai lewat Ollama → alamat dasar API (setara cabang Ollama di `prepare` Node).
    pub async fn prepare(&self, app: &AppState, model: &Value, on_stage: &(dyn Fn(&str) + Sync)) -> Result<Target, String> {
        self.prepare_with(app, model, on_stage, &|_| {}).await
    }

    /// Sama seperti `prepare`, tapi melaporkan tahap + persen NYATA lewat `on_phase`.
    pub async fn prepare_with(&self, app: &AppState, model: &Value, on_stage: &(dyn Fn(&str) + Sync), on_phase: &(dyn Fn(Phase) + Sync)) -> Result<Target, String> {
        self.ensure_idle_watch(app);
        let settings = app.store.load_settings();
        let url = url_of(&settings);
        let source = model["source"].as_str().unwrap_or("local");
        let id = model["id"].as_str().unwrap_or("").to_string();
        let name = if source == "ollama" { model["apiName"].as_str().unwrap_or("").to_string() } else { format!("neva-{id}") };
        // Jalankan `ollama serve` otomatis bila belum hidup (sebelumnya langsung gagal "tidak berjalan").
        on_stage("Menjalankan Ollama…");
        on_phase(Phase::new("ollama", "Menjalankan Ollama"));
        self.start(app).await?;
        let tags = self.tags(&settings).await.map_err(|_| format!("Ollama tidak berjalan di {url}"))?;
        let have = tags.iter().any(|t| {
            let n = t["name"].as_str().unwrap_or("");
            n == name || n == format!("{name}:latest")
        });
        if !have {
            if source == "ollama" {
                return Err(format!("Model \"{name}\" tidak ada di Ollama."));
            }
            let paths: Vec<&str> = model["paths"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
            // Penanda "sudah di Ollama" ternyata basi: Ollama NeVa tidak punya model ini lagi → perbaiki catatannya.
            let was_in = model["inOllama"].as_bool() == Some(true);
            let only = model["ollamaOnly"].as_bool() == Some(true);
            if was_in {
                if let Some(mdir) = app.store.dir("models") {
                    let _ = registry::update(&mdir, &id, &json!({ "inOllama": false }));
                }
            }
            if only && paths.is_empty() {
                return Err(format!("Model ini sudah tidak ada di Ollama NeVa ({url}; data di folder ollama-data), dan file GGUF-nya memang tidak disimpan (hanya terdaftar di Ollama). Tambahkan lagi lewat tautan, atau pilih file GGUF-nya lewat “Cari berkas…”."));
            }
            if let Some(miss) = paths.iter().find(|p| !Path::new(p).exists()) {
                let lead = if was_in {
                    format!("Model ini tidak ada lagi di Ollama NeVa ({url}; data di folder ollama-data) dan berkas GGUF aslinya juga tidak ditemukan: {miss}.")
                } else {
                    format!("Berkas model tidak ditemukan: {miss}.")
                };
                return Err(format!("{lead} Kalau dipindah atau hardisk terlepas, buka Model → “Cari berkas…” untuk menunjuk lokasi barunya; NeVa akan mendaftarkannya ke Ollama lagi."));
            }
            let first = paths.first().ok_or("Model ini tidak punya berkas.")?;
            // Model vision (mis. Inkling): proyektor gambarnya ikut didaftarkan bersama modelnya.
            let mm = model["mmprojPath"].as_str().filter(|p| !p.is_empty());
            if let Some(m) = mm.filter(|m| !Path::new(m).exists()) {
                return Err(format!("Berkas mmproj tidak ditemukan: {m}. Pindahkan kembali, atau lepas mmproj dari model ini (Model → Atur)."));
            }
            self.create(app, &name, first, mm, on_stage, on_phase).await?;
            // Terdaftar ulang dari berkas yang ada: catatan "sudah di Ollama" dipulihkan (tadi dicabut karena basi).
            if let Some(mdir) = app.store.dir("models") {
                let _ = registry::update(&mdir, &id, &json!({ "inOllama": true, "ollamaOnly": false }));
            }
        }
        if source == "local" && model["inOllama"].as_bool() != Some(true) {
            if let Some(mdir) = app.store.dir("models") {
                let _ = registry::update(&mdir, &id, &json!({ "inOllama": true }));
            }
        }
        app.llama.stop().await; // pindah ke Ollama → lepas llama.cpp supaya memori/VRAM bebas
        // Chat lewat /v1 mengabaikan `num_ctx`, jadi konteks yang dipilih di Model → Atur harus "ditanam" ke model
        // Ollama lewat PARAMETER di Modelfile (varian ringan: berkas bobot dipakai bersama, tidak disalin).
        let want_ctx = model["ctx"].as_u64().filter(|c| *c >= 512).unwrap_or(0);
        let mut api_name = name.clone();
        if want_ctx > 0 {
            on_stage(&format!("Menyetel konteks {want_ctx} token…"));
            on_phase(Phase::new("konteks", format!("Menyetel konteks {want_ctx} token")));
            match self.with_ctx(&url, &tags, &name, want_ctx).await {
                Ok(n) => api_name = n,
                Err(e) => on_stage(&format!("Konteks tidak bisa disetel otomatis ({e}); memakai bawaan Ollama.")),
            }
        }
        // Model lain yang masih dimuat (konteks lama / model sebelumnya) dilepas dulu supaya RAM/VRAM tidak terpakai ganda.
        let prev = self.loaded.lock().unwrap().as_ref().map(|(_, n)| n.clone());
        if prev.as_deref().map(|p| p != api_name).unwrap_or(false) {
            self.release(&settings).await;
        }
        *self.loaded.lock().unwrap() = Some((id, api_name.clone()));
        self.touch();
        Ok(Target { base_url: format!("{url}/v1"), api_model: api_name, bearer: None })
    }

    /// Bongkar model Ollama yang menganggur sesuai `idleUnloadMinutes` (sama seperti pemantau idle di Node).
    fn ensure_idle_watch(&self, app: &AppState) {
        if self.watching.swap(true, Ordering::SeqCst) {
            return;
        }
        let app = app.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(30)).await;
                let settings = app.store.load_settings();
                let m = settings["engine"]["idleUnloadMinutes"].as_f64().unwrap_or(0.0);
                if m <= 0.0 || !app.runs.active().is_empty() || app.ollama.local_in_use() {
                    continue;
                }
                let idle = app.ollama.last_used.lock().unwrap().map(|t| t.elapsed().as_secs_f64()).unwrap_or(0.0);
                if app.ollama.loaded_id().is_some() && idle > m * 60.0 {
                    app.ollama.release(&settings).await;
                }
            }
        });
    }
}

/// Pilihan mesin untuk model/impor baru: `llama.cpp` atau `ollama` (selain itu ikut pengaturan umum).
pub fn pick_via(settings: &Value, v: Option<&str>) -> &'static str {
    match v {
        Some("ollama") => "ollama",
        Some("llama.cpp") => "llama.cpp",
        _ => {
            if settings["engine"]["kind"].as_str() == Some("ollama") {
                "ollama"
            } else {
                "llama.cpp"
            }
        }
    }
}

// ---------------------------------------------------------------- rute

async fn start_h(State(st): State<AppState>) -> Res {
    Ok(Json(st.ollama.start(&st).await?))
}

async fn stop_h(State(st): State<AppState>) -> Res {
    Ok(Json(json!({ "stopped": st.ollama.stop() })))
}

async fn models_h(State(st): State<AppState>) -> Res {
    let settings = st.store.load_settings();
    let tags = st.ollama.tags(&settings).await?;
    Ok(Json(Value::Array(tags.iter().map(|t| json!({ "name": t["name"], "size": t["size"] })).collect())))
}

async fn import_h(State(st): State<AppState>, body: Bytes) -> Res {
    let b = parse(&body);
    let mdir = st.store.dir("models").ok_or_else(|| ApiError::bad("Pilih lokasi penyimpanan dulu."))?;
    let mut out: Vec<Value> = Vec::new();
    let settings = st.store.load_settings();
    for name in b["names"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        let dup = registry::list(&mdir).iter().any(|m| m["source"].as_str() == Some("ollama") && m["apiName"].as_str() == Some(name));
        if dup {
            continue;
        }
        let m = registry::add(&mdir, json!({ "name": name, "source": "ollama", "apiName": name, "ctx": 8192 }))?;
        out.push(models::public_model(&m, &settings, false));
    }
    if let Some(first) = out.first() {
        if st.store.load_settings()["activeModel"].is_null() {
            st.store.save_settings(&json!({ "activeModel": first["id"] }))?;
        }
    }
    Ok(Json(Value::Array(out)))
}

/// Server OpenAI-compatible (LM Studio dan sejenisnya) berupa aplikasi desktop: tidak bisa dipasang diam-diam,
/// jadi hanya dibuka halaman resminya.
async fn open_download_h() -> Res {
    crate::computer::open_target_ok("https://lmstudio.ai/download").await?;
    Ok(Json(json!({ "ok": true })))
}

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/ollama/start", post(start_h))
        .route("/api/ollama/stop", post(stop_h))
        .route("/api/ollama/models", get(models_h))
        .route("/api/ollama/import", post(import_h))
        .route("/api/engine/open-download", post(open_download_h))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn baca_keluaran_ollama_create() {
        let p = parse_create_line("copying file sha256:abcdef 42%").unwrap();
        assert_eq!((p.done, p.total), (42, 100));
        assert!(parse_create_line("writing manifest").unwrap().label.contains("manifest"));
        assert_eq!(parse_create_line("success").unwrap().done, 100);
        assert!(parse_create_line("sesuatu yang lain").is_none());
    }

    #[test]
    fn pecah_potongan_progres_dan_buang_ansi() {
        let segs = progress_segments("\x1b[?25l\x1b[2K\x1b[1Gcopying file sha256:ab 7%\r\x1b[2Kcopying file sha256:ab 8%\nsuccess\n");
        assert_eq!(segs, vec!["copying file sha256:ab 7%", "copying file sha256:ab 8%", "success"]);
    }

    fn a(name: &str) -> Value {
        json!({ "name": name, "browser_download_url": format!("http://x/{name}"), "size": 1 })
    }

    fn assets() -> Vec<Value> {
        [
            "ollama-windows-amd64.zip", "ollama-windows-arm64.zip", "ollama-darwin.tgz", "ollama-linux-amd64.tar.zst",
            "ollama-linux-amd64.tgz", "ollama-linux-amd64-rocm.tar.zst", "ollama-linux-arm64.tar.zst", "sha256sum.txt", "OllamaSetup.exe",
        ]
        .iter()
        .map(|n| a(n))
        .collect()
    }

    fn name_of(v: Option<Value>) -> Option<String> {
        v.map(|x| x["name"].as_str().unwrap().to_string())
    }

    #[test]
    fn pilih_berkas_sesuai_os_dan_arsitektur() {
        let all = assets();
        assert_eq!(name_of(pick_ollama_asset(&all, "win32", "x64")).unwrap(), "ollama-windows-amd64.zip");
        assert_eq!(name_of(pick_ollama_asset(&all, "win32", "arm64")).unwrap(), "ollama-windows-arm64.zip");
        assert_eq!(name_of(pick_ollama_asset(&all, "darwin", "arm64")).unwrap(), "ollama-darwin.tgz");
        // Linux: tgz didahulukan karena bisa dibuka tanpa zstd; varian rocm tidak pernah terpilih
        assert_eq!(name_of(pick_ollama_asset(&all, "linux", "x64")).unwrap(), "ollama-linux-amd64.tgz");
        let no_tgz: Vec<Value> = all.iter().filter(|x| !x["name"].as_str().unwrap().ends_with(".tgz")).cloned().collect();
        assert_eq!(name_of(pick_ollama_asset(&no_tgz, "linux", "x64")).unwrap(), "ollama-linux-amd64.tar.zst");
        assert!(pick_ollama_asset(&all, "linux", "ia32").is_none());
    }

    #[test]
    fn pick_via_mengikuti_pengaturan() {
        let st = json!({ "engine": { "kind": "llama.cpp" } });
        assert_eq!(pick_via(&st, Some("ollama")), "ollama");
        assert_eq!(pick_via(&st, None), "llama.cpp");
        assert_eq!(pick_via(&json!({ "engine": { "kind": "ollama" } }), Some("nope")), "ollama");
    }

    #[test]
    fn ekstrak_tgz_dan_cari_biner() {
        let dir = std::env::temp_dir().join(format!("neva-ol-x-{}-{}", std::process::id(), crate::store::now_ms()));
        let src = dir.join("pkg").join("bin");
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join(OLLAMA_BIN), "x").unwrap();
        let arc = dir.join("ollama-linux-amd64.tgz");
        {
            let f = fs::File::create(&arc).unwrap();
            let gz = flate2::write::GzEncoder::new(f, flate2::Compression::fast());
            let mut tb = tar::Builder::new(gz);
            tb.append_dir_all("bin", &src).unwrap();
            tb.into_inner().unwrap().finish().unwrap();
        }
        let out = dir.join("out");
        extract(&arc, &out).unwrap();
        let eng = dir.join("eng");
        fs::create_dir_all(&eng).unwrap();
        let info = finish_install(&eng, "v9.9.9", &out).unwrap();
        assert_eq!(info["tag"], "v9.9.9");
        let f = find_ollama(Some(&eng)).unwrap();
        assert!(f.managed && f.tag.as_deref() == Some("v9.9.9"));
    }
}
