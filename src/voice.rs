//! Suara: pengenalan ucapan (STT) dan suara balasan (TTS). Port dari `server/voice/index.js` + rute di `server/index.js`.
//!  STT: distil-whisper (sidecar Python, lihat `f5.rs`) · whisper.cpp (`whisper.rs`) · server kompatibel OpenAI · browser (cadangan)
//!  TTS: F5-TTS (sidecar Python) · browser (bawaan, tanpa server) · Piper (biner lokal) · server kompatibel OpenAI
//! Semua jalur folder suara dibaca ulang dari `Store::dir("voice")` setiap dipakai (tidak ada yang disimpan di variabel statis),
//! supaya folder “Suara” bisa dipindah (bagian 4) tanpa merusak suara kloning.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path as AxPath, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::Response;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use regex::Regex;
use serde_json::{json, Value};
use tokio::io::AsyncWriteExt;

use crate::config::Store;
use crate::error::ApiError;
use crate::server::AppState;
use crate::store::now_ms;
use crate::{f5, whisper};

// ---------------------------------------------------------------- keadaan bersama

/// Satu field di `AppState` (`voice`): proses whisper-server, sidecar F5, pekerjaan, status pemasangan.
#[derive(Default)]
pub struct Voice {
    pub whisper: whisper::Whisper,
    pub f5: f5::F5,
}

impl Voice {
    /// Hentikan semua proses anak suara (dipanggil dari `server::shutdown`).
    pub async fn shutdown(&self) {
        self.f5.cancel_install();
        self.whisper.stop().await;
        self.f5.stop_sidecar().await;
    }

    /// Ada unduhan model whisper atau pemasangan F5-TTS yang sedang berjalan (dipakai `storage_move::busy`).
    pub fn installing(&self) -> bool {
        self.whisper.install_view()["state"] == "downloading" || self.f5.install_view()["state"] == "running"
    }

    /// Hentikan whisper-server dan sidecar F5 supaya tidak memegang berkas di folder Suara (dipakai `storage_move::before`).
    pub async fn stop_all(&self) {
        self.whisper.stop().await;
        self.f5.stop_sidecar().await;
    }
}

/// Galat internal: `code` dipakai untuk memetakan status HTTP (NO_STT/NO_F5/BROWSER_TTS → 501, lainnya 502).
#[derive(Debug)]
pub struct E {
    pub code: Option<&'static str>,
    pub msg: String,
}

impl E {
    pub fn msg(m: impl Into<String>) -> Self {
        E { code: None, msg: m.into() }
    }
    pub fn coded(code: &'static str, m: impl Into<String>) -> Self {
        E { code: Some(code), msg: m.into() }
    }
}

impl From<String> for E {
    fn from(m: String) -> Self {
        E::msg(m)
    }
}

fn e_response(e: E, not_impl: &[&str]) -> ApiError {
    let status = if e.code.map(|c| not_impl.contains(&c)).unwrap_or(false) { StatusCode::NOT_IMPLEMENTED } else { StatusCode::BAD_GATEWAY };
    let mut a = ApiError::new(status, e.msg);
    if let Some(c) = e.code {
        a = a.with_code(c);
    }
    a
}

// ---------------------------------------------------------------- util

pub fn exe(n: &str) -> String {
    if cfg!(windows) {
        format!("{n}.exe")
    } else {
        n.to_string()
    }
}

/// Folder jenis data “Suara” saat ini (dibaca ulang setiap dipakai).
pub fn voice_dir(st: &Store) -> Option<PathBuf> {
    st.dir("voice")
}

pub fn voice_dir_or_empty(st: &Store) -> PathBuf {
    voice_dir(st).unwrap_or_default()
}

pub fn need_dir(st: &Store) -> Result<PathBuf, String> {
    voice_dir(st).ok_or_else(|| "Pilih lokasi penyimpanan dulu.".to_string())
}

pub fn vcfg(st: &Store) -> Value {
    st.load_settings()["voice"].clone()
}

/// Seperti `a || b` di JS untuk string: kosong/tidak ada → bawaan.
pub fn or(v: &Value, dflt: &str) -> String {
    match v.as_str() {
        Some(s) if !s.is_empty() => s.to_string(),
        _ => dflt.to_string(),
    }
}

pub fn trunc(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// Angka seperti dicetak JS (12 bukan 12.0).
pub fn jsnum(v: &Value) -> String {
    match v.as_f64() {
        Some(f) if f.fract() == 0.0 && f.abs() < 1e15 => format!("{}", f as i64),
        Some(f) => format!("{f}"),
        None => v.as_str().map(String::from).unwrap_or_else(|| v.to_string()),
    }
}

/// Jangan memunculkan jendela konsol di Windows.
pub fn quiet(cmd: &mut tokio::process::Command) {
    #[cfg(windows)]
    {
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    #[cfg(not(windows))]
    {
        let _ = cmd;
    }
}

pub async fn free_port() -> std::io::Result<u16> {
    let l = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
    Ok(l.local_addr()?.port())
}

/// Hentikan proses beserta anak-anaknya (Windows: taskkill /T).
pub fn kill_tree(pid: Option<u32>) {
    let Some(pid) = pid else { return };
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("taskkill").args(["/pid", &pid.to_string(), "/T", "/F"]).creation_flags_quiet().status();
    }
    #[cfg(not(windows))]
    {
        let _ = pid;
    }
}

#[cfg(windows)]
trait QuietStd {
    fn creation_flags_quiet(&mut self) -> &mut Self;
}
#[cfg(windows)]
impl QuietStd for std::process::Command {
    fn creation_flags_quiet(&mut self) -> &mut Self {
        use std::os::windows::process::CommandExt;
        self.creation_flags(0x0800_0000)
    }
}

/// Simpan ekor keluaran proses (maks. `cap` karakter) tanpa memotong di tengah karakter.
pub fn push_tail(buf: &Mutex<String>, line: &str, cap: usize) {
    let mut g = buf.lock().unwrap();
    g.push_str(line);
    g.push('\n');
    if g.len() > cap {
        let mut cut = g.len() - cap;
        while cut < g.len() && !g.is_char_boundary(cut) {
            cut += 1;
        }
        *g = g[cut..].to_string();
    }
}

/// Baca aliran proses baris demi baris (CR juga dianggap pemisah, seperti keluaran progres pip).
pub async fn pump<R: tokio::io::AsyncRead + Unpin>(mut r: R, f: Arc<dyn Fn(String) + Send + Sync>) {
    use tokio::io::AsyncReadExt;
    let mut buf = [0u8; 4096];
    let mut acc: Vec<u8> = Vec::new();
    loop {
        match r.read(&mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                acc.extend(buf[..n].iter().map(|&b| if b == b'\r' { b'\n' } else { b }));
                while let Some(i) = acc.iter().position(|&b| b == b'\n') {
                    let line = String::from_utf8_lossy(&acc[..i]).trim().to_string();
                    acc.drain(..=i);
                    if !line.is_empty() {
                        f(line);
                    }
                }
            }
        }
    }
    let rest = String::from_utf8_lossy(&acc).trim().to_string();
    if !rest.is_empty() {
        f(rest);
    }
}

/// Jalankan proses anak dengan keluaran dicatat ke `log`. Proses ikut mati bila objeknya dibuang.
pub fn spawn_logged(mut cmd: tokio::process::Command) -> std::io::Result<(tokio::process::Child, Arc<Mutex<String>>)> {
    cmd.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).kill_on_drop(true);
    quiet(&mut cmd);
    let mut child = cmd.spawn()?;
    let log = Arc::new(Mutex::new(String::new()));
    for r in [child.stdout.take().map(|s| Box::new(s) as Box<dyn tokio::io::AsyncRead + Unpin + Send>), child.stderr.take().map(|s| Box::new(s) as Box<dyn tokio::io::AsyncRead + Unpin + Send>)].into_iter().flatten() {
        let l = log.clone();
        tokio::spawn(pump(r, Arc::new(move |line| push_tail(&l, &line, 4000))));
    }
    Ok((child, log))
}

pub fn last_lines(log: &Mutex<String>, n: usize) -> String {
    let g = log.lock().unwrap();
    let v: Vec<&str> = g.lines().filter(|l| !l.trim().is_empty()).collect();
    v[v.len().saturating_sub(n)..].join(" ")
}

/// Klien untuk server di komputer ini: tanpa proxy sistem.
pub fn local_client() -> reqwest::Client {
    reqwest::Client::builder().no_proxy().build().unwrap_or_default()
}

pub fn find_in(dir: &Path, names: &[String], depth: u32) -> Option<PathBuf> {
    let rd = std::fs::read_dir(dir).ok()?;
    let mut dirs: Vec<PathBuf> = Vec::new();
    let mut entries: Vec<_> = rd.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let p = e.path();
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_file() && names.iter().any(|n| *n == e.file_name().to_string_lossy().to_lowercase()) {
            return Some(p);
        }
        if ft.is_dir() && depth > 0 {
            dirs.push(p);
        }
    }
    dirs.into_iter().find_map(|d| find_in(&d, names, depth - 1))
}

/// Cari biner: lokasi kustom → folder engine (data dan folder aplikasi) → folder suara → PATH.
pub fn find_bin(st: &Store, custom: &str, name: &str) -> Option<PathBuf> {
    if !custom.is_empty() && Path::new(custom).exists() {
        return Some(PathBuf::from(custom));
    }
    let names = vec![exe(name)];
    let loc = st.locations();
    if let Some(ed) = st.dir("engine") {
        if let Some(p) = find_in(&ed.join(name), &names, 3) {
            return Some(p);
        }
    }
    if let Some(p) = find_in(&loc.app_root.join("engine").join(name), &names, 3) {
        return Some(p);
    }
    if let Some(vd) = voice_dir(st) {
        if let Some(p) = find_in(&vd, &names, 3) {
            return Some(p);
        }
    }
    crate::engine::which_on_path(&exe(name)).or_else(|| crate::engine::which_on_path(name))
}

pub fn find_whisper_model(st: &Store, custom: &str) -> Option<PathBuf> {
    if !custom.is_empty() && Path::new(custom).exists() {
        return Some(PathBuf::from(custom));
    }
    let dir = voice_dir(st)?;
    let mut f: Vec<String> = std::fs::read_dir(&dir)
        .ok()?
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| {
            let l = n.to_lowercase();
            l.starts_with("ggml-") && l.ends_with(".bin")
        })
        .collect();
    f.sort();
    let pref = f.iter().find(|n| n.to_lowercase().contains("small")).or_else(|| f.first())?;
    Some(dir.join(pref))
}

pub fn find_piper_voice(st: &Store, custom: &str) -> Option<PathBuf> {
    // piper butuh berkas konfigurasi <nama>.onnx.json di sebelah modelnya
    let has_cfg = |p: &Path| Path::new(&format!("{}.json", p.display())).exists();
    if !custom.is_empty() && Path::new(custom).exists() {
        return Some(PathBuf::from(custom)).filter(|p| has_cfg(p));
    }
    let dir = voice_dir(st)?;
    let mut f: Vec<String> = std::fs::read_dir(&dir).ok()?.flatten().filter_map(|e| e.file_name().into_string().ok()).filter(|n| n.to_lowercase().ends_with(".onnx") && has_cfg(&dir.join(n))).collect();
    f.sort();
    f.first().map(|n| dir.join(n))
}

/// Badan multipart/form-data buatan sendiri (supaya tidak perlu fitur `multipart` reqwest).
pub fn multipart(fields: &[(&str, String)], file_field: &str, filename: &str, mime: &str, data: &[u8]) -> (String, Vec<u8>) {
    let boundary = format!("----NeVa{:x}{:08x}", now_ms(), rand::random::<u32>());
    let mut body: Vec<u8> = Vec::with_capacity(data.len() + 512);
    body.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{file_field}\"; filename=\"{filename}\"\r\nContent-Type: {mime}\r\n\r\n").as_bytes());
    body.extend_from_slice(data);
    body.extend_from_slice(b"\r\n");
    for (k, v) in fields {
        body.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{k}\"\r\n\r\n{v}\r\n").as_bytes());
    }
    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    (format!("multipart/form-data; boundary={boundary}"), body)
}

// ---------------------------------------------------------------- STT

fn api_base(url: &str) -> String {
    let u = url.trim().trim_end_matches('/');
    u.strip_suffix("/v1").unwrap_or(u).to_string()
}

pub fn stt_kind(st: &Store) -> String {
    let c = vcfg(st);
    let s = &c["stt"];
    let k = s["kind"].as_str().unwrap_or("auto");
    if k != "auto" {
        return k.to_string();
    }
    if f5::engine_installed(st) {
        return "distil-whisper".into();
    }
    if find_bin(st, s["binary"].as_str().unwrap_or(""), "whisper-server").is_some() && find_whisper_model(st, s["model"].as_str().unwrap_or("")).is_some() {
        return "whisper.cpp".into();
    }
    if !s["url"].as_str().unwrap_or("").is_empty() {
        return "openai".into();
    }
    "browser".into()
}

fn noise_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"(?i)\[[A-Z_ ]+\]|\(.*?(musik|suara|tepuk).*?\)").unwrap())
}

/// Bersihkan teks hasil STT: buang penanda seperti [BLANK_AUDIO] dan (musik), rapikan spasi.
pub fn clean_stt_text(t: &str) -> String {
    let t = noise_re().replace_all(t, " ");
    t.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub async fn transcribe(app: &AppState, buf: Bytes, mime: &str, wake: bool, engine: &str) -> Result<Value, E> {
    let c = vcfg(&app.store);
    let s = &c["stt"];
    let kind = if engine == "distil" { "distil-whisper".to_string() } else { stt_kind(&app.store) };
    let t0 = std::time::Instant::now();
    if kind == "browser" {
        return Err(E::coded("NO_STT", "Pengenalan suara lokal belum disiapkan (whisper.cpp atau server OpenAI-kompatibel)."));
    }
    if kind == "distil-whisper" {
        return f5::transcribe(app, &buf, wake).await;
    }
    let lang = or(&s["lang"], "id");
    let wake_word = c["wakeWord"].as_str().unwrap_or("");
    let hint: String = [s["hint"].as_str().unwrap_or("").to_string(), if wake { format!("Hai {wake_word}. Hei {wake_word}.") } else { String::new() }]
        .into_iter()
        .filter(|x| !x.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .trim()
        .to_string();
    let mut fields: Vec<(&str, String)> = vec![("language", lang), ("response_format", "json".into()), ("temperature", "0".into())];
    if !hint.is_empty() {
        fields.push(("prompt", hint));
    }
    let filename = if mime.contains("wav") { "rekaman.wav" } else { "rekaman.webm" };
    let resp = if kind == "whisper.cpp" {
        let port = app.voice.whisper.ensure(&app.store).await.map_err(E::msg)?;
        let (ct, body) = multipart(&fields, "file", filename, mime, &buf);
        local_client().post(format!("http://127.0.0.1:{port}/inference")).header(header::CONTENT_TYPE, ct).body(body).timeout(Duration::from_secs(120)).send().await
    } else {
        fields.push(("model", or(&s["openaiModel"], "whisper-1")));
        let (ct, body) = multipart(&fields, "file", filename, mime, &buf);
        let url = api_base(s["url"].as_str().unwrap_or(""));
        let mut rb = reqwest::Client::new().post(format!("{url}/v1/audio/transcriptions")).header(header::CONTENT_TYPE, ct).body(body).timeout(Duration::from_secs(120));
        if let Some(k) = s["apiKey"].as_str().filter(|k| !k.is_empty()) {
            rb = rb.bearer_auth(k);
        }
        rb.send().await
    };
    let r = resp.map_err(|e| E::msg(format!("STT gagal: {e}")))?;
    let status = r.status();
    let text = r.text().await.map_err(|e| E::msg(format!("STT gagal: {e}")))?;
    if !status.is_success() {
        return Err(E::msg(format!("STT gagal ({}): {}", status.as_u16(), trunc(&text, 160))));
    }
    let j: Value = serde_json::from_str(&text).map_err(|_| E::msg(format!("STT gagal ({}): balasan bukan JSON", status.as_u16())))?;
    let out = clean_stt_text(j["text"].as_str().unwrap_or(""));
    Ok(json!({ "text": out, "ms": t0.elapsed().as_millis() as u64, "engine": kind }))
}

// ---------------------------------------------------------------- TTS

pub struct Tts {
    pub audio: Vec<u8>,
    pub mime: String,
    pub ms: u64,
    pub audio_sec: f64,
}

pub async fn synthesize(app: &AppState, text: &str, voice_id: Option<&str>, speed: Option<f64>, engine: Option<&str>) -> Result<Tts, E> {
    let c = vcfg(&app.store);
    let t = &c["tts"];
    let clean = text.trim();
    if clean.is_empty() {
        return Err(E::msg("Teks kosong."));
    }
    let kind = t["kind"].as_str().unwrap_or("browser");
    if engine.filter(|e| !e.is_empty()).unwrap_or(kind) == "f5tts" {
        return f5::synthesize(app, clean, voice_id, speed).await;
    }
    if kind == "openai" {
        let url = api_base(t["url"].as_str().unwrap_or(""));
        if url.is_empty() {
            return Err(E::msg("Alamat server suara belum diisi."));
        }
        let body = json!({ "model": or(&t["openaiModel"], "tts-1"), "input": clean, "voice": or(&t["voice"], "alloy"), "response_format": "wav", "speed": t["rate"].as_f64().filter(|r| *r != 0.0).unwrap_or(1.0) });
        let mut rb = reqwest::Client::new().post(format!("{url}/v1/audio/speech")).json(&body).timeout(Duration::from_secs(120));
        if let Some(k) = t["apiKey"].as_str().filter(|k| !k.is_empty()) {
            rb = rb.bearer_auth(k);
        }
        let r = rb.send().await.map_err(|e| E::msg(format!("TTS gagal: {e}")))?;
        let status = r.status();
        let mime = r.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("audio/wav").to_string();
        let bytes = r.bytes().await.map_err(|e| E::msg(format!("TTS gagal: {e}")))?;
        if !status.is_success() {
            return Err(E::msg(format!("TTS gagal ({}): {}", status.as_u16(), trunc(&String::from_utf8_lossy(&bytes), 160))));
        }
        return Ok(Tts { audio: bytes.to_vec(), mime, ms: 0, audio_sec: 0.0 });
    }
    if kind == "piper" {
        let bin = find_bin(&app.store, t["binary"].as_str().unwrap_or(""), "piper");
        let voice = find_piper_voice(&app.store, t["model"].as_str().unwrap_or(""));
        let Some(bin) = bin else { return Err(E::msg("Perintah piper tidak ditemukan. Isi lokasinya di Pengaturan → Suara.")) };
        let Some(voice) = voice else { return Err(E::msg("Suara Piper belum lengkap: butuh berkas .onnx dan .onnx.json.")) };
        let out = std::env::temp_dir().join(format!("neva-tts-{}-{}.wav", std::process::id(), now_ms()));
        let r = run_piper(&bin, &voice, &out, clean).await;
        let data = match r {
            Ok(()) => std::fs::read(&out).map_err(|e| E::msg(e.to_string())),
            Err(e) => Err(E::msg(e)),
        };
        let _ = std::fs::remove_file(&out);
        return data.map(|audio| Tts { audio, mime: "audio/wav".into(), ms: 0, audio_sec: 0.0 });
    }
    Err(E::coded("BROWSER_TTS", "Suara browser dipakai (tanpa server)."))
}

async fn run_piper(bin: &Path, voice: &Path, out: &Path, text: &str) -> Result<(), String> {
    let mut cmd = tokio::process::Command::new(bin);
    cmd.arg("--model").arg(voice).arg("--output_file").arg(out).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::piped()).kill_on_drop(true);
    quiet(&mut cmd);
    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    if let Some(mut si) = child.stdin.take() {
        let _ = si.write_all(format!("{text}\n").as_bytes()).await;
        drop(si);
    }
    let o = tokio::time::timeout(Duration::from_secs(120), child.wait_with_output()).await.map_err(|_| "piper tidak selesai dalam 2 menit.".to_string())?.map_err(|e| e.to_string())?;
    if o.status.success() {
        return Ok(());
    }
    let err = String::from_utf8_lossy(&o.stderr);
    let tail = err.trim().lines().last().unwrap_or("").to_string();
    Err(format!("piper gagal: {tail}"))
}

// ---------------------------------------------------------------- status

pub const WH_SIZES: [(&str, u64); 6] = [("tiny", 78), ("base", 148), ("small", 488), ("small-q5_1", 190), ("medium", 1530), ("large-v3-turbo-q5_0", 574)];

fn opt_path(p: Option<PathBuf>) -> Value {
    p.map(|x| Value::String(crate::home::s(&x))).unwrap_or(Value::Null)
}

pub async fn status(app: &AppState) -> Value {
    let st = &app.store;
    let c = vcfg(st);
    let sk = stt_kind(st);
    let bin = find_bin(st, c["stt"]["binary"].as_str().unwrap_or(""), "whisper-server");
    let model = find_whisper_model(st, c["stt"]["model"].as_str().unwrap_or(""));
    let stt_ready = match sk.as_str() {
        "distil-whisper" => f5::engine_installed(st),
        "whisper.cpp" => bin.is_some() && model.is_some(),
        "openai" => !c["stt"]["url"].as_str().unwrap_or("").is_empty(),
        _ => false,
    };
    let tkind = c["tts"]["kind"].as_str().unwrap_or("browser").to_string();
    let piper_voice = find_piper_voice(st, c["tts"]["model"].as_str().unwrap_or(""));
    let f5st = app.voice.f5.status(app).await;
    let tts_ready = match tkind.as_str() {
        "browser" => true,
        "f5tts" => f5::f5_ready(st),
        "piper" => find_bin(st, c["tts"]["binary"].as_str().unwrap_or(""), "piper").is_some() && piper_voice.is_some(),
        _ => !c["tts"]["url"].as_str().unwrap_or("").is_empty(),
    };
    let mut sizes = serde_json::Map::new();
    for (k, v) in WH_SIZES {
        sizes.insert(k.to_string(), json!(v));
    }
    json!({
        "stt": { "kind": sk, "configured": c["stt"]["kind"], "ready": stt_ready, "binary": opt_path(bin), "model": opt_path(model), "running": app.voice.whisper.running().await, "lang": c["stt"]["lang"] },
        "tts": { "kind": tkind, "ready": tts_ready, "voice": opt_path(piper_voice) },
        "wakeWord": c["wakeWord"], "dir": crate::home::s(&voice_dir_or_empty(st)), "sizes": Value::Object(sizes),
        "install": app.voice.whisper.install_view(), "f5": f5st,
    })
}

// ---------------------------------------------------------------- rute

fn parse(b: &Bytes) -> Value {
    serde_json::from_slice(b).unwrap_or_else(|_| json!({}))
}

async fn h_status(State(app): State<AppState>) -> Json<Value> {
    Json(status(&app).await)
}

async fn h_stt(State(app): State<AppState>, Query(q): Query<HashMap<String, String>>, headers: HeaderMap, body: Bytes) -> Result<Json<Value>, ApiError> {
    if body.len() < 800 {
        return Ok(Json(json!({ "text": "", "ms": 0 })));
    }
    let mime = headers.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("audio/wav").to_string();
    let wake = q.get("wake").map(String::as_str) == Some("1");
    let engine = q.get("engine").cloned().unwrap_or_default();
    if let Some(v) = crate::lan::remote_stt(&app, &body, &mime, wake, &engine).await {
        return Ok(Json(v));
    }
    transcribe(&app, body, &mime, wake, &engine).await.map(Json).map_err(|e| e_response(e, &["NO_STT", "NO_F5"]))
}

async fn h_tts(State(app): State<AppState>, body: Bytes) -> Result<Response, ApiError> {
    let b = parse(&body);
    let text = match &b["text"] {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    };
    let voice_id = b["voiceId"].as_str().filter(|s| !s.is_empty()).map(String::from);
    let speed = b["speed"].as_f64().or_else(|| b["speed"].as_str().and_then(|s| s.parse().ok())).filter(|s| *s != 0.0);
    let engine = if b["engine"].as_str() == Some("f5tts") { Some("f5tts") } else { None };
    let r = match crate::lan::remote_tts(&app, &text, speed, engine, voice_id.as_deref()).await {
        Some(r) => r,
        None => synthesize(&app, &text, voice_id.as_deref(), speed, engine).await.map_err(|e| e_response(e, &["BROWSER_TTS", "NO_F5"]))?,
    };
    let mut res = Response::new(axum::body::Body::from(r.audio));
    let h = res.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_str(&r.mime).unwrap_or_else(|_| HeaderValue::from_static("audio/wav")));
    if r.ms > 0 {
        h.insert("x-neva-ms", HeaderValue::from(r.ms));
    }
    if r.audio_sec > 0.0 {
        if let Ok(v) = HeaderValue::from_str(&format!("{}", r.audio_sec)) {
            h.insert("x-neva-audio-sec", v);
        }
    }
    Ok(res)
}

async fn h_f5_status(State(app): State<AppState>) -> Json<Value> {
    Json(app.voice.f5.status(&app).await)
}

async fn h_f5_install(State(app): State<AppState>) -> Result<Json<Value>, ApiError> {
    Ok(Json(f5::start_install(&app)?))
}

async fn h_f5_install_cancel(State(app): State<AppState>) -> Json<Value> {
    app.voice.f5.cancel_install();
    Json(json!({ "ok": true }))
}

async fn h_f5_voice_new(State(app): State<AppState>, Query(q): Query<HashMap<String, String>>, body: Bytes) -> Result<Json<Value>, ApiError> {
    if body.len() < 2000 {
        return Err(ApiError::bad("Rekaman kosong atau terlalu kecil."));
    }
    let name = q.get("name").cloned().unwrap_or_default();
    let text = q.get("text").cloned().unwrap_or_default();
    let filename = q.get("filename").map(|f| f.rsplit(['/', '\\']).next().unwrap_or("rekaman").to_string()).filter(|f| !f.is_empty()).unwrap_or_else(|| "rekaman".into());
    f5::start_voice_job(&app, body, &name, &text, &filename).map(Json).map_err(|e| {
        let status = if e.code == Some("NO_F5") { StatusCode::NOT_IMPLEMENTED } else { StatusCode::CONFLICT };
        let mut a = ApiError::new(status, e.msg);
        if let Some(c) = e.code {
            a = a.with_code(c);
        }
        a
    })
}

async fn h_f5_job(State(app): State<AppState>, AxPath(id): AxPath<String>) -> Result<Json<Value>, ApiError> {
    app.voice.f5.job_view(&app, &id).await.map(Json).ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "Pekerjaan tidak ada."))
}

async fn h_f5_audio(State(app): State<AppState>, AxPath((id, which)): AxPath<(String, String)>, headers: HeaderMap) -> Result<Response, ApiError> {
    let p = f5::voice_file(&app.store, &id, if which == "ref" { "ref" } else { "contoh" });
    let Some(p) = p else { return Err(ApiError::new(StatusCode::NOT_FOUND, "Berkas suara tidak ada.")) };
    crate::rangefile::serve(&p, &headers, "audio/wav").await.map_err(|e| ApiError::bad(e.to_string()))
}

async fn h_f5_voice_put(State(app): State<AppState>, AxPath(id): AxPath<String>, body: Bytes) -> Result<Json<Value>, ApiError> {
    f5::update_voice(&app.store, &id, &parse(&body)).map(Json).map_err(|e| ApiError::new(StatusCode::NOT_FOUND, e))
}

async fn h_f5_voice_del(State(app): State<AppState>, AxPath(id): AxPath<String>) -> Json<Value> {
    f5::delete_voice(&app.store, &id);
    Json(json!({ "ok": true }))
}

async fn h_wh_install(State(app): State<AppState>, body: Bytes) -> Result<Json<Value>, ApiError> {
    let size = parse(&body)["size"].as_str().filter(|s| !s.is_empty()).unwrap_or("small").to_string();
    Ok(Json(app.voice.whisper.start_model_install(&app, &size)?))
}

async fn h_wh_cancel(State(app): State<AppState>) -> Json<Value> {
    app.voice.whisper.cancel_model_install();
    Json(json!({ "ok": true }))
}

async fn h_warmup(State(app): State<AppState>) -> Json<Value> {
    let kind = stt_kind(&app.store);
    let r: Result<(), String> = match kind.as_str() {
        "whisper.cpp" => app.voice.whisper.ensure(&app.store).await.map(|_| ()),
        "distil-whisper" => f5::warm_stt(&app).await.map_err(|e| e.msg),
        _ => Ok(()),
    };
    Json(match r {
        Ok(()) => json!({ "ok": true }),
        Err(e) => json!({ "ok": false, "error": e }),
    })
}

/// Semua rute `/api/voice/*`. Didaftarkan satu kali lewat `.merge(crate::voice::routes())` di `server.rs`.
pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/voice/status", get(h_status))
        .route("/api/voice/stt", post(h_stt).layer(DefaultBodyLimit::max(40 * 1024 * 1024)))
        .route("/api/voice/tts", post(h_tts))
        .route("/api/voice/f5", get(h_f5_status))
        .route("/api/voice/f5/install", post(h_f5_install).delete(h_f5_install_cancel))
        .route("/api/voice/f5/voices", post(h_f5_voice_new).layer(DefaultBodyLimit::max(120 * 1024 * 1024)))
        .route("/api/voice/f5/jobs/:id", get(h_f5_job))
        .route("/api/voice/f5/voices/:id/audio/:which", get(h_f5_audio))
        .route("/api/voice/f5/voices/:id", put(h_f5_voice_put).delete(h_f5_voice_del))
        .route("/api/voice/whisper-model", post(h_wh_install).delete(h_wh_cancel))
        .route("/api/voice/warmup", post(h_warmup))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bersihkan_teks_stt() {
        assert_eq!(clean_stt_text(" Hai Neva, tolong buka folder proyek. [BLANK_AUDIO] (ok)"), "Hai Neva, tolong buka folder proyek. (ok)");
        assert_eq!(clean_stt_text("halo (musik latar) dunia  [MUSIC]"), "halo dunia");
        assert_eq!(clean_stt_text("  "), "");
    }

    #[test]
    fn angka_seperti_js() {
        assert_eq!(jsnum(&json!(12.0)), "12");
        assert_eq!(jsnum(&json!(9.5)), "9.5");
        assert_eq!(jsnum(&json!(31.2)), "31.2");
    }

    #[test]
    fn multipart_berisi_berkas_dan_kolom() {
        let (ct, body) = multipart(&[("language", "id".into())], "file", "rekaman.wav", "audio/wav", b"RIFFdata");
        let b = ct.split("boundary=").nth(1).unwrap();
        let s = String::from_utf8_lossy(&body);
        assert!(s.contains(&format!("--{b}\r\n")));
        assert!(s.contains("name=\"file\"; filename=\"rekaman.wav\""));
        assert!(s.contains("name=\"language\"\r\n\r\nid\r\n"));
        assert!(s.trim_end().ends_with(&format!("--{b}--")));
    }

    #[test]
    fn potong_dan_ekor() {
        assert_eq!(trunc("halo dunia", 4), "halo");
        let m = Mutex::new(String::new());
        for i in 0..2000 {
            push_tail(&m, &format!("baris-{i}-é"), 100);
        }
        assert!(m.lock().unwrap().len() <= 101);
        assert!(m.lock().unwrap().contains("baris-1999"));
    }

    #[test]
    fn prompt_mode_suara_live_standby_sama_dengan_node() {
        let p = |m: &str| crate::agent::build_system_prompt("/tmp", "/h", "/v", "", m, "", "");
        assert!(!p("chat").contains("## Mode"));
        assert!(p("voice").contains("## Mode Suara\nJawabanmu akan DIBACAKAN dengan suara, jadi:"));
        assert!(p("standby").contains("## Mode Standby (suara, ringkas)"));
        let live = p("live");
        assert!(live.contains("## Mode Live (suara + kamera/layar)") && live.contains("adalah tangkapan kamera/layar pengguna."));
        assert!(!p("voice").contains("tangkapan kamera/layar pengguna"));
        assert!(p("voice").contains("Jangan membacakan kode atau path panjang"));
    }

    #[test]
    fn folder_suara_dibaca_ulang_setiap_dipakai() {
        use std::collections::BTreeMap;
        let base = std::env::temp_dir().join(format!("neva-t3-{}-{}", std::process::id(), now_ms()));
        let (root, alt) = (base.join("root"), base.join("SuaraBaru"));
        let st = Store::new();
        st.activate(crate::home::build(&root, &BTreeMap::new(), Default::default()));
        let v1 = root.join("suara").join("referensi").join("v1");
        std::fs::create_dir_all(&v1).unwrap();
        std::fs::write(v1.join("meta.json"), r#"{"id":"v1","name":"Uji","refText":"teks","createdAt":1}"#).unwrap();
        std::fs::write(v1.join("ref.wav"), b"RIFF").unwrap();
        assert_eq!(f5::list_voices(&st).len(), 1);
        assert!(f5::voice_file(&st, "v1", "ref").unwrap().starts_with(&root));
        // folder Suara dipindah (seperti hasil pindah data di bagian 4): lokasi diganti, berkas disalin
        std::fs::create_dir_all(alt.join("referensi")).unwrap();
        std::fs::rename(&v1, alt.join("referensi").join("v1")).unwrap();
        let mut dirs = BTreeMap::new();
        dirs.insert("voice".to_string(), alt.clone());
        st.activate(crate::home::build(&root, &dirs, Default::default()));
        assert_eq!(f5::list_voices(&st).len(), 1, "suara kloning harus ikut terbaca dari lokasi baru");
        assert!(f5::voice_file(&st, "v1", "ref").unwrap().starts_with(&alt));
        assert_eq!(voice_dir(&st).unwrap(), alt);
        let _ = std::fs::remove_dir_all(&base);
    }
}
