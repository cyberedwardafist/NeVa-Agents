//! Mode dua laptop lewat LAN.
//!
//! - **Mode 1 (sendiri)**: semua berjalan di laptop utama, seperti biasa.
//! - **Mode 2 (dibantu)**: laptop 2 terdeteksi di LAN → perintah/build/skrip agen, ComfyUI, dan suara dikerjakan
//!   di sana. Model AI, percakapan, dan berkas asli tetap di laptop utama.
//!
//! Perpindahan mode otomatis. Server utama tetap hanya 127.0.0.1; laptop 2 membuka pintu terpisah (bawaan 8899).
//! Setiap permintaan dan balasan ditandatangani HMAC-SHA256 (kunci tidak pernah lewat jaringan), hanya alamat
//! jaringan pribadi, dan mati secara bawaan. Isi tidak dienkripsi: pakai di jaringan sendiri.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{Cursor, Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use axum::body::{Body, Bytes};
use axum::extract::{ConnectInfo, DefaultBodyLimit, Query, Request, State};
use axum::http::{header, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::io::AsyncReadExt;
use tokio::net::TcpListener;
use tokio::sync::oneshot;

use crate::error::{json_error, ApiError};
use crate::lan_net::{self, Adapter};
use crate::server::AppState;
use crate::tools::{ToolCtx, ToolOut};
use crate::{config, connectors, voice};

pub const DEFAULT_PORT: u16 = 8899;
const MAX_FILES: usize = 20_000;
const MAX_BYTES: u64 = 300 * 1024 * 1024;
const MAX_BODY: usize = 400 * 1024 * 1024;
/// Folder berat/khusus mesin: tidak disalin. Laptop 2 punya salinannya sendiri.
const SKIP: [&str; 6] = [".git", "node_modules", "target", ".venv", "venv", "__pycache__"];

type Res = Result<Json<Value>, ApiError>;
type Manifest = BTreeMap<String, String>;

/// Rute di server UTAMA (halaman Pengaturan → Perangkat).
pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/lan", get(status).post(set_share))
        .route("/api/lan/reset-key", post(reset_key))
        .route("/api/lan/helper", post(set_helper).delete(remove_helper))
        // v2.5.0 (Bagian 3): jaringan kabel, uji kecepatan, dan pemasangan kelengkapan di laptop 2.
        .route("/api/lan/net", get(lan_net::api_net))
        .route("/api/lan/net/speed", post(lan_net::api_speed))
        .route("/api/lan/helper/provision", get(lan_net::api_prov_status).post(lan_net::api_prov_start))
        .route("/api/lan/helper/provision/cancel", post(lan_net::api_prov_cancel))
        // v2.5.2: kirim model suara dari laptop utama ke laptop 2 lewat LAN (tanpa unduh ulang dari internet).
        .route("/api/lan/helper/model", get(crate::lan_model::api_status).post(crate::lan_model::api_start))
        .route("/api/lan/helper/model/cancel", post(crate::lan_model::api_cancel))
}

// ---------------------------------------------------------------- alamat & tanda tangan

pub(crate) fn private_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => {
            let o = v.octets();
            v.is_private() || v.is_loopback() || v.is_link_local() || (o[0] == 100 && (64..128).contains(&o[1]))
        }
        IpAddr::V6(v) => {
            let s = v.segments()[0];
            v.is_loopback() || (s & 0xfe00) == 0xfc00 || (s & 0xffc0) == 0xfe80
        }
    }
}

/// Pecah kode `IP:port#kunci`.
fn parse_code(code: &str) -> Result<(SocketAddr, String), String> {
    let Some((addr, key)) = code.trim().split_once('#') else {
        return Err("Kode sambungan tidak lengkap. Salin seluruh kode dari laptop 2 (ada tanda #).".into());
    };
    let addr = addr.trim();
    let sa = addr
        .parse::<SocketAddr>()
        .or_else(|_| addr.parse::<IpAddr>().map(|ip| SocketAddr::new(ip, DEFAULT_PORT)))
        .map_err(|_| "Alamat di kode sambungan tidak valid.".to_string())?;
    if !private_ip(sa.ip()) {
        return Err("Alamat harus alamat LAN, bukan alamat internet.".into());
    }
    let key = key.trim();
    if key.len() < 32 || !key.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err("Kunci di kode sambungan tidak lengkap.".into());
    }
    Ok((sa, key.to_string()))
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 {
        return None;
    }
    (0..s.len() / 2).map(|i| u8::from_str_radix(s.get(i * 2..i * 2 + 2)?, 16).ok()).collect()
}

fn sha(data: &[u8]) -> String {
    hex(&Sha256::digest(data))
}

fn hmac(key: &str, parts: &[&[u8]]) -> String {
    let mut k = [0u8; 64];
    let kb = key.as_bytes();
    if kb.len() > 64 {
        k[..32].copy_from_slice(&Sha256::digest(kb));
    } else {
        k[..kb.len()].copy_from_slice(kb);
    }
    let mut inner = Sha256::new();
    inner.update(k.map(|b| b ^ 0x36));
    for p in parts {
        inner.update(p);
    }
    let mut outer = Sha256::new();
    outer.update(k.map(|b| b ^ 0x5c));
    outer.update(inner.finalize());
    hex(&outer.finalize())
}

fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn now_s() -> u64 {
    crate::store::now_ms() as u64 / 1000
}

fn sign_req(key: &str, method: &str, path: &str, ts: &str, nonce: &str, body: &[u8]) -> String {
    hmac(key, &[format!("req\n{method}\n{path}\n{ts}\n{nonce}\n{}", sha(body)).as_bytes()])
}

/// Tanda tangan kepala: dicek SEBELUM badan dibaca, supaya pihak tanpa kunci tidak bisa membuat laptop 2 menampung data.
fn sign_pre(key: &str, method: &str, path: &str, ts: &str, nonce: &str, len: usize) -> String {
    hmac(key, &[format!("pre\n{method}\n{path}\n{ts}\n{nonce}\n{len}").as_bytes()])
}

fn sign_res(key: &str, nonce: &str, status: u16, body: &[u8]) -> String {
    hmac(key, &[format!("res\n{nonce}\n{status}\n").as_bytes(), body])
}

/// Alamat LAN laptop ini yang bisa dipakai di kode sambungan, diurutkan menurut `lan.prefer`
/// (bawaan kabel dulu, lalu WiFi, lalu lain). Hanya adaptor `up` dengan IPv4 pribadi/link-local.
/// Memblokir saat cache adaptor kosong (PowerShell), jadi dari kode async panggil lewat `spawn_blocking`.
fn addresses(prefer: &str) -> Vec<Adapter> {
    let default = if prefer == "auto" { lan_net::default_ip() } else { None };
    lan_net::order_adapters(lan_net::adapters(), prefer, default)
}

// ---------------------------------------------------------------- berkas

/// Jalur relatif yang aman: tidak bisa keluar dari folder cermin.
fn safe_rel(rel: &str) -> bool {
    !rel.is_empty() && !rel.contains(['\\', ':', '\0']) && rel.split('/').all(|p| !p.is_empty() && p != "." && p != "..")
}

/// Daftar berkas (jalur → SHA-256). Galat bila folder terlalu besar untuk disalin.
fn manifest(root: &Path) -> Result<Manifest, String> {
    let mut out = Manifest::new();
    let mut total = 0u64;
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for e in std::fs::read_dir(&dir).map_err(|e| e.to_string())? {
            let e = e.map_err(|e| e.to_string())?;
            let kind = e.file_type().map_err(|e| e.to_string())?;
            let name = e.file_name().to_string_lossy().into_owned();
            if kind.is_dir() {
                if !SKIP.contains(&name.as_str()) {
                    stack.push(e.path());
                }
            } else if kind.is_file() {
                total += e.metadata().map_err(|e| e.to_string())?.len();
                if out.len() >= MAX_FILES || total > MAX_BYTES {
                    return Err("Folder kerja terlalu besar untuk disalin.".into());
                }
                let p = e.path();
                let rel = p.strip_prefix(root).map_err(|e| e.to_string())?.to_string_lossy().replace('\\', "/");
                if safe_rel(&rel) {
                    out.insert(rel, sha(&std::fs::read(&p).map_err(|e| e.to_string())?));
                }
            }
        }
    }
    Ok(out)
}

fn zip_make(entries: &[(String, Vec<u8>)]) -> Result<Vec<u8>, String> {
    let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opt = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for (name, data) in entries {
        z.start_file(name.as_str(), opt).map_err(|e| e.to_string())?;
        z.write_all(data).map_err(|e| e.to_string())?;
    }
    Ok(z.finish().map_err(|e| e.to_string())?.into_inner())
}

fn zip_read(data: &[u8]) -> Result<Vec<(String, Vec<u8>)>, String> {
    let mut z = zip::ZipArchive::new(Cursor::new(data)).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    let mut total = 0u64;
    for i in 0..z.len() {
        let f = z.by_index(i).map_err(|e| e.to_string())?;
        let name = f.name().to_string();
        let mut buf = Vec::new();
        f.take(MAX_BYTES + 1).read_to_end(&mut buf).map_err(|e| e.to_string())?;
        total += buf.len() as u64;
        if total > MAX_BYTES {
            return Err("Kiriman terlalu besar.".into());
        }
        out.push((name, buf));
    }
    Ok(out)
}

fn put_file(root: &Path, rel: &str, data: &[u8]) -> Result<(), String> {
    if !safe_rel(rel) {
        return Err(format!("Jalur ditolak: {rel}"));
    }
    let p = root.join(rel);
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    std::fs::write(p, data).map_err(|e| e.to_string())
}

// ================================================================ LAPTOP 2 (pembantu)

/// Catatan kegiatan di laptop 2: siapa terakhir terhubung dan tugas apa yang sedang/sudah dikerjakan.
#[derive(Default)]
struct Activity {
    since: Option<Instant>,
    seen: Option<(Instant, IpAddr)>,
    running: Vec<(u64, &'static str, Instant)>,
    done: u64,
    failed: u64,
    last: Option<(&'static str, Instant, bool)>,
    next_id: u64,
    /// Catatan proses terbaru (paling lama di depan), ditampilkan di layar mode pembantu.
    log: std::collections::VecDeque<LogLine>,
    /// Sudah dicatat bahwa sambungan terputus (supaya tidak berulang tiap polling).
    lost_logged: bool,
}

struct LogLine {
    at: Instant,
    level: &'static str, // "info" | "ok" | "err"
    text: String,
}

impl Activity {
    fn note(&mut self, level: &'static str, text: impl Into<String>) {
        if self.log.len() >= 60 {
            self.log.pop_front();
        }
        self.log.push_back(LogLine { at: Instant::now(), level, text: text.into() });
    }
}

fn activity() -> &'static Mutex<Activity> {
    static A: OnceLock<Mutex<Activity>> = OnceLock::new();
    A.get_or_init(Default::default)
}

/// Tulis satu baris ke catatan proses yang tampil di layar mode pembantu (level: "info" | "ok" | "err").
pub(crate) fn log_note(level: &'static str, text: impl Into<String>) {
    activity().lock().unwrap().note(level, text);
}

/// Menandai satu tugas dari laptop utama; selesai (berhasil atau gagal) saat dilepas.
pub(crate) struct Job {
    id: u64,
    kind: &'static str,
    /// Isi `true` bila tugas berhasil sebelum Job dilepas.
    pub(crate) ok: bool,
    started: Instant,
    /// Alasan gagal (bila ada), ikut dicatat di log.
    pub(crate) note: Option<String>,
}

impl Job {
    pub(crate) fn begin(kind: &'static str) -> Job {
        let mut a = activity().lock().unwrap();
        a.next_id += 1;
        let id = a.next_id;
        a.running.push((id, kind, Instant::now()));
        a.note("info", format!("Mulai: {kind}"));
        Job { id, kind, ok: false, started: Instant::now(), note: None }
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        let mut a = activity().lock().unwrap();
        a.running.retain(|r| r.0 != self.id);
        if self.ok { a.done += 1 } else { a.failed += 1 }
        a.last = Some((self.kind, Instant::now(), self.ok));
        let secs = self.started.elapsed().as_secs_f32();
        if self.ok {
            a.note("ok", format!("Selesai: {} ({secs:.1} dtk)", self.kind));
        } else {
            let why = self.note.take().map(|n| format!(" — {}", n.chars().take(160).collect::<String>())).unwrap_or_default();
            a.note("err", format!("Gagal: {} ({secs:.1} dtk){why}", self.kind));
        }
    }
}

/// Selama mode pembantu menyala, cegah Windows tidur sendiri (layar boleh mati/ditutup bila
/// pengaturan daya "saat penutup ditutup" = tidak melakukan apa-apa).
#[cfg(windows)]
mod awake {
    use std::sync::{mpsc, Mutex, OnceLock};

    #[link(name = "kernel32")]
    extern "system" {
        fn SetThreadExecutionState(flags: u32) -> u32;
    }
    const CONTINUOUS: u32 = 0x8000_0000;
    const SYSTEM_REQUIRED: u32 = 0x0000_0001;

    fn slot() -> &'static Mutex<Option<mpsc::Sender<()>>> {
        static S: OnceLock<Mutex<Option<mpsc::Sender<()>>>> = OnceLock::new();
        S.get_or_init(Default::default)
    }

    pub fn set(on: bool) {
        let mut g = slot().lock().unwrap();
        if on && g.is_none() {
            let (tx, rx) = mpsc::channel::<()>();
            // Status ini melekat pada thread-nya, jadi memakai thread khusus yang menunggu sampai dimatikan.
            std::thread::spawn(move || {
                unsafe { SetThreadExecutionState(CONTINUOUS | SYSTEM_REQUIRED) };
                let _ = rx.recv();
                unsafe { SetThreadExecutionState(CONTINUOUS) };
            });
            *g = Some(tx);
        } else if !on {
            if let Some(tx) = g.take() {
                let _ = tx.send(());
            }
        }
    }
}

#[cfg(not(windows))]
mod awake {
    pub fn set(_on: bool) {}
}

struct Door {
    stop: oneshot::Sender<()>,
    udp: tokio::task::JoinHandle<()>,
    port: u16,
}

fn door() -> &'static Mutex<Option<Door>> {
    static D: OnceLock<Mutex<Option<Door>>> = OnceLock::new();
    D.get_or_init(Default::default)
}

fn stop_door() {
    if let Some(d) = door().lock().unwrap().take() {
        d.udp.abort();
        let _ = d.stop.send(());
    }
    awake::set(false);
    *activity().lock().unwrap() = Activity::default();
}

pub(crate) fn port_of(s: &Value) -> u16 {
    s["lan"]["port"].as_u64().and_then(|p| u16::try_from(p).ok()).filter(|p| *p >= 1024).unwrap_or(DEFAULT_PORT)
}

fn share_key(st: &AppState) -> Option<String> {
    let s = st.store.load_settings();
    let key = s["lan"]["key"].as_str().unwrap_or("");
    (s["lan"]["share"].as_bool() == Some(true) && key.len() >= 32).then(|| key.to_string())
}

async fn start_door(st: &AppState, port: u16) -> Result<(), String> {
    if door().lock().unwrap().as_ref().map(|d| d.port) == Some(port) {
        return Ok(());
    }
    stop_door();
    let listener = TcpListener::bind(("0.0.0.0", port)).await.map_err(|e| format!("Port {port} tidak bisa dibuka: {e}"))?;
    let udp = tokio::net::UdpSocket::bind(("0.0.0.0", port)).await.map_err(|e| format!("Port UDP {port} tidak bisa dibuka: {e}"))?;
    // Aturan firewall masuk (butuh Administrator). Gagal bukan galat: UI menampilkan perintah yang bisa disalin.
    match tokio::time::timeout(Duration::from_secs(30), tokio::task::spawn_blocking(move || lan_net::ensure_firewall(port))).await {
        Ok(Ok("ok")) => log_note("ok", "Firewall: aturan masuk NeVa LAN siap"),
        Ok(Ok("manual")) => log_note("err", "Firewall: aturan belum bisa dibuat otomatis (butuh Administrator). Salin perintahnya dari layar ini"),
        _ => {}
    }
    // Menjawab pencarian dari laptop utama, supaya IP laptop 2 boleh berubah.
    let app = st.clone();
    let udp = tokio::spawn(async move {
        let mut buf = [0u8; 128];
        while let Ok((n, from)) = udp.recv_from(&mut buf).await {
            let msg = String::from_utf8_lossy(&buf[..n]);
            if let (true, Some(nonce), Some(key)) = (private_ip(from.ip()), msg.strip_prefix("NEVA? "), share_key(&app)) {
                let reply = format!("NEVA! {}", hmac(&key, &[b"udp\n", nonce.as_bytes()]));
                let _ = udp.send_to(reply.as_bytes(), from).await;
            }
        }
    });
    let router = Router::new()
        .route("/lan/ping", get(h_ping))
        .route("/lan/sync/plan", post(h_plan))
        .route("/lan/sync/put", post(h_put))
        .route("/lan/exec", post(h_exec))
        .route("/lan/media", post(h_media))
        .route("/lan/stt", post(h_stt))
        .route("/lan/tts", post(h_tts))
        .route("/lan/f5/warm", post(h_f5_warm))
        .route("/lan/f5/log", get(h_f5_log))
        // Titik sambung fondasi v2.5.0 (jangan diubah urutannya): tiap bagian mengisi modulnya sendiri.
        .merge(crate::lan_mcp::routes())
        .merge(crate::lan_box::routes())
        .merge(crate::lan_net::routes())
        .merge(crate::lan_model::routes())
        .layer(DefaultBodyLimit::disable())
        .layer(middleware::from_fn_with_state(st.clone(), guard))
        .with_state(st.clone());
    let (tx, rx) = oneshot::channel::<()>();
    tokio::spawn(async move {
        let _ = axum::serve(listener, router.into_make_service_with_connect_info::<SocketAddr>())
            .with_graceful_shutdown(async move {
                let _ = rx.await;
            })
            .await;
    });
    *door().lock().unwrap() = Some(Door { stop: tx, udp, port });
    activity().lock().unwrap().since = Some(Instant::now());
    awake::set(true);
    Ok(())
}

/// Laptop utama mengecek laptop 2 tiap beberapa detik, supaya laptop 2 tahu ia sedang terhubung
/// dan perpindahan Mode 1 ⇄ Mode 2 terdeteksi tanpa menunggu ada tugas.
fn start_heartbeat(st: &AppState) {
    static ONCE: OnceLock<()> = OnceLock::new();
    if ONCE.set(()).is_err() {
        return;
    }
    let st = st.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(8)).await;
            if st.store.is_configured() {
                let _ = helper(&st).await;
            }
        }
    });
}

pub async fn autostart(st: &AppState) {
    // Titik sambung fondasi v2.5.0: lan_mcp menyimpan AppState supaya mcp.rs bisa memakai `lan::helper`.
    crate::lan_mcp::bind(st);
    start_heartbeat(st);
    if st.store.is_configured() && share_key(st).is_some() {
        if let Err(e) = start_door(st, port_of(&st.store.load_settings())).await {
            eprintln!("Mode pembantu gagal dinyalakan: {e}");
        }
    }
}

fn nonce_fresh(nonce: &str) -> bool {
    static SEEN: OnceLock<Mutex<HashMap<String, u64>>> = OnceLock::new();
    let mut g = SEEN.get_or_init(Default::default).lock().unwrap();
    let now = now_s();
    g.retain(|_, t| now.saturating_sub(*t) < 1300);
    g.insert(nonce.to_string(), now).is_none()
}

async fn guard(State(st): State<AppState>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request, next: Next) -> Response {
    let deny = || json_error(StatusCode::UNAUTHORIZED, "Ditolak: kunci salah, jam kedua laptop beda jauh, atau mode pembantu mati.");
    let Some(key) = share_key(&st) else { return deny() };
    if !private_ip(peer.ip()) || req.headers().contains_key(header::ORIGIN) {
        return deny();
    }
    let [ts, nonce, sig] = ["x-neva-ts", "x-neva-nonce", "x-neva-sig"].map(|n| req.headers().get(n).and_then(|v| v.to_str().ok()).unwrap_or("").to_string());
    let method = req.method().to_string();
    let path = req.uri().path_and_query().map(|p| p.to_string()).unwrap_or_default();
    if ts.parse::<u64>().map_or(true, |t| now_s().abs_diff(t) > 600) || nonce.len() < 32 {
        return deny();
    }
    let [len, pre] = ["x-neva-len", "x-neva-pre"].map(|n| req.headers().get(n).and_then(|v| v.to_str().ok()).unwrap_or("").to_string());
    let Some(len) = len.parse::<usize>().ok().filter(|n| *n <= MAX_BODY) else { return deny() };
    if !same(&pre, &sign_pre(&key, &method, &path, &ts, &nonce, len)) || !nonce_fresh(&nonce) {
        return deny();
    }
    let (parts, body) = req.into_parts();
    let Ok(body) = axum::body::to_bytes(body, len).await else { return deny() };
    if !same(&sig, &sign_req(&key, &method, &path, &ts, &nonce, &body)) {
        return deny();
    }
    {
        let mut a = activity().lock().unwrap();
        let was_live = a.seen.as_ref().is_some_and(|(t, ip)| t.elapsed().as_secs() <= 30 && *ip == peer.ip());
        if !was_live {
            a.note("ok", format!("Laptop utama tersambung ({})", peer.ip()));
        }
        a.lost_logged = false;
        a.seen = Some((Instant::now(), peer.ip()));
    }
    let res = next.run(Request::from_parts(parts, Body::from(body))).await;
    let (mut parts, body) = res.into_parts();
    let Ok(body) = axum::body::to_bytes(body, MAX_BODY).await else { return deny() };
    if let Ok(v) = sign_res(&key, &nonce, parts.status.as_u16(), &body).parse() {
        parts.headers.insert("x-neva-sig", v);
    }
    Response::from_parts(parts, Body::from(body))
}

async fn h_ping(State(st): State<AppState>) -> Json<Value> {
    Json(caps(&st).await)
}

/// Apa saja yang siap dikerjakan laptop ini sebagai pembantu.
async fn caps(st: &AppState) -> Value {
    let s = st.store.load_settings();
    let c = &s["connectors"]["comfyui"];
    // ComfyUI bawaan NeVa (dipasang dari Model → Gambar & video) menyala sendiri saat diminta, jadi cukup terpasang.
    let comfy = c["enabled"].as_bool() == Some(true) && (crate::comfy::installed(&st.store) || {
        let url = c["url"].as_str().unwrap_or("").trim_end_matches('/').to_string();
        let cl = reqwest::Client::builder().no_proxy().timeout(Duration::from_millis(500)).build().unwrap_or_default();
        cl.get(format!("{url}/system_stats")).send().await.is_ok()
    });
    // Kesiapan komponen (Python, Node, uv, Git, WSL, ...). Membaca berkas, jadi lewat thread terpisah.
    let st2 = st.clone();
    let ready = tokio::task::spawn_blocking(move || lan_net::readiness_cached(&st2)).await.unwrap_or(Value::Null);
    json!({
        "neva": true,
        "comfy": comfy,
        "stt": voice::stt_kind(&st.store) != "browser",
        "tts": s["voice"]["tts"]["kind"].as_str().unwrap_or("browser") != "browser",
        // v2.5.2: F5-TTS terpasang = bisa menyintesis untuk laptop utama walau mesin suara di sini masih "browser"; rekaman referensinya
        // dikirim laptop utama, jadi tidak perlu ada profil suara di sini.
        "ttsF5": crate::f5::engine_installed(&st.store),
        // v2.5.0: versi protokol + kemampuan baru (MCP jarak jauh, ruang kerja WSL di laptop ini).
        "v": 2,
        // v2.5.2: laptop ini bisa menerima model suara (cache Hugging Face) dari laptop utama.
        "modelXfer": true,
        // v2.5.3: laptop ini bisa memuat/memeriksa model F5-TTS atas permintaan laptop utama dan mengirim balik log nyatanya.
        "f5Warm": crate::f5::engine_installed(&st.store),
        "mcp": crate::lan_mcp::available(),
        "box": crate::lan_box::available(st.store.root().as_deref()),
        "ready": ready,
    })
}

fn work_dir(st: &AppState, ws: &str) -> Result<PathBuf, String> {
    if ws.len() != 32 || !ws.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err("Id folder kerja tidak valid.".into());
    }
    Ok(st.store.root().ok_or("Laptop 2 belum memilih lokasi penyimpanan.")?.join("lan-work").join(ws))
}

fn fail(e: impl std::fmt::Display) -> Response {
    json_error(StatusCode::BAD_REQUEST, &e.to_string())
}

/// Samakan folder cermin: hapus yang sudah hilang di laptop utama, minta berkas yang beda.
fn plan(dir: &Path, want: &Manifest) -> Result<Vec<String>, String> {
    let files = dir.join("files");
    std::fs::create_dir_all(&files).map_err(|e| e.to_string())?;
    let have = manifest(&files)?;
    let synced: HashSet<String> = std::fs::read(dir.join("synced.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    // Hanya hapus yang dulu berasal dari laptop utama; hasil build milik laptop 2 dibiarkan.
    for rel in synced.iter().filter(|r| safe_rel(r) && !want.contains_key(*r)) {
        let _ = std::fs::remove_file(files.join(rel));
    }
    let list: Vec<&String> = want.keys().collect();
    std::fs::write(dir.join("synced.json"), serde_json::to_vec(&list).unwrap_or_default()).map_err(|e| e.to_string())?;
    Ok(want.iter().filter(|(rel, h)| safe_rel(rel) && have.get(*rel) != Some(*h)).map(|(r, _)| r.clone()).collect())
}

async fn h_plan(State(st): State<AppState>, Json(b): Json<Value>) -> Response {
    let dir = match work_dir(&st, b["ws"].as_str().unwrap_or("")) {
        Ok(d) => d,
        Err(e) => return fail(e),
    };
    let want: Manifest = serde_json::from_value(b["files"].clone()).unwrap_or_default();
    match plan(&dir, &want) {
        Ok(need) => Json(json!({ "need": need })).into_response(),
        Err(e) => fail(e),
    }
}

async fn h_put(State(st): State<AppState>, Query(q): Query<HashMap<String, String>>, body: Bytes) -> Response {
    let done = work_dir(&st, q.get("ws").map_or("", String::as_str)).and_then(|d| {
        for (rel, data) in zip_read(&body)? {
            put_file(&d.join("files"), &rel, &data)?;
        }
        Ok(())
    });
    match done {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err(e) => fail(e),
    }
}

/// Mematikan seluruh pohon proses bila dibatalkan / waktu habis.
struct KillOnDrop(Option<u32>);

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        let Some(pid) = self.0 else { return };
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            let _ = std::process::Command::new("taskkill").args(["/pid", &pid.to_string(), "/T", "/F"]).creation_flags(0x0800_0000).spawn();
        }
        #[cfg(unix)]
        {
            let _ = std::process::Command::new("sh").arg("-c").arg(format!("kill -KILL -- -{pid} 2>/dev/null")).status();
        }
    }
}

async fn run_shell(cwd: &Path, shell: &str, command: &str, timeout_s: u64) -> Result<(Option<i32>, String), String> {
    let (bin, args) = crate::tools::shell_for(shell, command);
    let mut cmd = tokio::process::Command::new(bin);
    cmd.args(&args).current_dir(cwd).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000);
    #[cfg(unix)]
    cmd.process_group(0);
    let mut child = cmd.spawn().map_err(|e| format!("Tidak bisa menjalankan {bin}: {e}"))?;
    let mut guard = KillOnDrop(child.id());
    let (mut o, mut e) = (child.stdout.take().ok_or("stdout")?, child.stderr.take().ok_or("stderr")?);
    let out = Mutex::new(Vec::<u8>::new());
    async fn drain(r: &mut (impl tokio::io::AsyncRead + Unpin), out: &Mutex<Vec<u8>>) {
        let mut buf = [0u8; 8192];
        while let Ok(n @ 1..) = r.read(&mut buf).await {
            let mut g = out.lock().unwrap();
            g.extend_from_slice(&buf[..n]);
            let extra = g.len().saturating_sub(60_000);
            g.drain(..extra);
        }
    }
    let work = async {
        let (status, _, _) = tokio::join!(child.wait(), drain(&mut o, &out), drain(&mut e, &out));
        status.ok().and_then(|s| s.code())
    };
    let code = tokio::time::timeout(Duration::from_secs(timeout_s), work).await;
    if code.is_ok() {
        guard.0 = None;
    }
    let text = String::from_utf8_lossy(&out.lock().unwrap()).trim().to_string();
    match code {
        Ok(c) => Ok((c, text)),
        Err(_) => Ok((None, format!("{text}\n[TIMEOUT ({timeout_s} dtk)]"))),
    }
}

async fn h_exec(State(st): State<AppState>, Json(b): Json<Value>) -> Response {
    static ONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _one = ONE.lock().await;
    let mut job = Job::begin("perintah");
    let run = async {
        let files = work_dir(&st, b["ws"].as_str().unwrap_or(""))?.join("files");
        let rel = b["cwd"].as_str().unwrap_or("");
        if !rel.is_empty() && !safe_rel(rel) {
            return Err("Folder kerja tidak valid.".to_string());
        }
        let cwd = files.join(rel);
        std::fs::create_dir_all(&cwd).map_err(|e| e.to_string())?;
        let before = manifest(&files)?;
        let (code, output) = run_shell(&cwd, b["shell"].as_str().unwrap_or(""), b["command"].as_str().unwrap_or(""), b["timeout_s"].as_u64().unwrap_or(120).clamp(1, 1800)).await?;
        let after = manifest(&files)?;
        let deleted: Vec<&String> = before.keys().filter(|k| !after.contains_key(*k)).collect();
        let mut entries = vec![("result.json".to_string(), serde_json::to_vec(&json!({ "code": code, "output": output, "deleted": deleted })).unwrap_or_default())];
        for (rel, h) in &after {
            if before.get(rel) != Some(h) {
                entries.push((format!("f/{rel}"), std::fs::read(files.join(rel)).map_err(|e| e.to_string())?));
            }
        }
        zip_make(&entries)
    };
    match run.await {
        Ok(z) => { job.ok = true; z.into_response() }
        Err(e) => { job.note = Some(e.clone()); fail(e) }
    }
}

async fn h_media(State(st): State<AppState>, Json(a): Json<Value>) -> Response {
    let mut job = Job::begin("gambar/video");
    let run = async {
        let tmp = st.store.root().ok_or("Laptop 2 belum memilih lokasi penyimpanan.")?.join("lan-work").join("media").join(config::new_token());
        let (_keep, mut abort) = tokio::sync::watch::channel(false);
        let mut images = Vec::new();
        crate::comfy::global().ensure_running(&st.store, &mut abort.clone()).await?;
        let out = connectors::comfy_generate(&st.store.load_settings(), Some(&tmp), &a, &mut abort, &mut images).await;
        let mut entries = Vec::new();
        for p in &images {
            let name = Path::new(p).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            entries.push((name, std::fs::read(p).map_err(|e| e.to_string())?));
        }
        let _ = std::fs::remove_dir_all(&tmp);
        out?;
        zip_make(&entries)
    };
    match run.await {
        Ok(z) => { job.ok = true; z.into_response() }
        Err(e) => { job.note = Some(e.clone()); fail(e) }
    }
}

async fn h_stt(State(st): State<AppState>, Query(q): Query<HashMap<String, String>>, body: Bytes) -> Response {
    let get = |k: &str| q.get(k).map_or("", String::as_str);
    let mut job = Job::begin("mendengar (STT)");
    match voice::transcribe(&st, body, get("mime"), get("wake") == "1", get("engine")).await {
        Ok(v) => { job.ok = true; Json(v).into_response() }
        Err(e) => { job.note = Some(e.msg.clone()); fail(e.msg) }
    }
}

async fn h_tts(State(st): State<AppState>, Json(b): Json<Value>) -> Response {
    // Bila laptop utama mengirim rekaman referensinya (refHex + refText), F5-TTS memakainya: suara cukup diunggah di laptop utama.
    // Tanpa itu (laptop utama lama/belum punya suara), dipakai suara pilihan laptop ini.
    let mut job = Job::begin("berbicara (TTS)");
    let (text, speed, engine) = (b["text"].as_str().unwrap_or(""), b["speed"].as_f64(), b["engine"].as_str());
    let shared = if engine == Some("f5tts") { b["refHex"].as_str().zip(b["refText"].as_str()).filter(|(h, t)| !h.is_empty() && !t.trim().is_empty()) } else { None };
    let res = match shared {
        Some((hx, rt)) => match unhex(hx) {
            Some(wav) => crate::f5::synthesize_ref(&st, text, &wav, rt, speed).await,
            None => Err(voice::E::msg("Rekaman suara dari laptop utama rusak di perjalanan. Coba lagi.")),
        },
        None => voice::synthesize(&st, text, None, speed, engine).await,
    };
    match res {
        Ok(t) => { job.ok = true; Json(json!({ "mime": t.mime, "ms": t.ms, "sec": t.audio_sec, "hex": hex(&t.audio) })).into_response() }
        Err(e) => { job.note = Some(e.msg.clone()); fail(e.msg) }
    }
}

/// Laptop 2: muat (dan bila perlu unduh/perbaiki) model F5-TTS atas permintaan laptop utama. Lamanya bisa menit; lognya dibaca lewat /lan/f5/log.
async fn h_f5_warm(State(st): State<AppState>) -> Response {
    let mut job = Job::begin("memuat model suara (F5-TTS)");
    match crate::f5::warm_tts(&st).await {
        Ok(ms) => { job.ok = true; Json(json!({ "ms": ms })).into_response() }
        Err(e) => { job.note = Some(e.msg.clone()); fail(e.msg) }
    }
}

async fn h_f5_log(State(st): State<AppState>, Query(q): Query<HashMap<String, String>>) -> Response {
    Json(crate::f5::log_since(&st, q.get("since").and_then(|v| v.parse().ok()).unwrap_or(0))).into_response()
}

// ================================================================ LAPTOP 1 (utama)

#[derive(Clone)]
pub(crate) struct Helper {
    pub(crate) addr: SocketAddr,
    pub(crate) key: String,
    pub(crate) caps: Value,
    pub(crate) ms: u64,
}

/// Alasan terakhir sebuah tugas suara dari laptop utama gagal di laptop 2 lalu dikerjakan di laptop ini.
fn fallback() -> &'static Mutex<Option<(String, Instant)>> {
    static F: OnceLock<Mutex<Option<(String, Instant)>>> = OnceLock::new();
    F.get_or_init(Default::default)
}

fn note_fallback(what: &str, why: &str) {
    *fallback().lock().unwrap() = Some((format!("{what}: {why}"), Instant::now()));
}

fn cache() -> &'static Mutex<Option<(String, Instant, Option<Helper>)>> {
    static C: OnceLock<Mutex<Option<(String, Instant, Option<Helper>)>>> = OnceLock::new();
    C.get_or_init(Default::default)
}

/// Jalur yang isinya JSON (diberi `content-type: application/json`). Sisanya biner (audio, zip) atau kosong (ping).
pub(crate) fn is_json_path(path: &str) -> bool {
    let p = path.split('?').next().unwrap_or(path);
    !["/lan/ping", "/lan/sync/put", "/lan/stt", "/lan/box/import", "/lan/model/put"].contains(&p)
}

/// Kirim permintaan bertanda tangan; balasan juga harus bertanda tangan dengan kunci yang sama.
pub(crate) async fn call(addr: SocketAddr, key: &str, method: reqwest::Method, path: &str, body: Vec<u8>, timeout: Duration) -> Result<Vec<u8>, String> {
    call_timed(addr, key, method, path, body, timeout).await.map(|(data, _)| data)
}

/// Seperti `call`, ditambah lama pengiriman badan balasan (dari header diterima sampai badan selesai dibaca),
/// dipakai uji kecepatan supaya waktu laptop 2 membuat dan menandatangani muatan tidak ikut terhitung.
pub(crate) async fn call_timed(addr: SocketAddr, key: &str, method: reqwest::Method, path: &str, body: Vec<u8>, timeout: Duration) -> Result<(Vec<u8>, Duration), String> {
    let client = reqwest::Client::builder().no_proxy().connect_timeout(Duration::from_millis(1200)).timeout(timeout).build().map_err(|e| e.to_string())?;
    let (ts, nonce) = (now_s().to_string(), config::new_token());
    let sig = sign_req(key, method.as_str(), path, &ts, &nonce, &body);
    let pre = sign_pre(key, method.as_str(), path, &ts, &nonce, body.len());
    let len = body.len().to_string();
    let mut rb = client.request(method, format!("http://{addr}{path}")).header("x-neva-ts", ts).header("x-neva-nonce", &nonce).header("x-neva-sig", sig).header("x-neva-len", len).header("x-neva-pre", pre);
    if is_json_path(path) {
        rb = rb.header("content-type", "application/json");
    }
    let r = rb.body(body).send().await.map_err(|_| "Laptop 2 tidak bisa dihubungi.".to_string())?;
    let t_head = Instant::now();
    let status = r.status().as_u16();
    let got = r.headers().get("x-neva-sig").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    let data = r.bytes().await.map_err(|e| e.to_string())?.to_vec();
    let xfer = t_head.elapsed();
    if !same(&got, &sign_res(key, &nonce, status, &data)) {
        return Err(if status == 401 { "Ditolak laptop 2: kode sudah diganti, mode pembantu mati, atau jam kedua laptop beda jauh." } else { "Balasan bukan dari laptop 2 yang dikenal." }.into());
    }
    if status != 200 {
        let j: Value = serde_json::from_slice(&data).unwrap_or(Value::Null);
        return Err(j["error"].as_str().map(String::from).unwrap_or_else(|| format!("Laptop 2 membalas {status}.")));
    }
    Ok((data, xfer))
}

async fn ping(addr: SocketAddr, key: &str) -> Result<Helper, String> {
    let t0 = Instant::now();
    let data = call(addr, key, reqwest::Method::GET, "/lan/ping", Vec::new(), Duration::from_millis(2500)).await?;
    let ms = t0.elapsed().as_millis() as u64;
    let caps: Value = serde_json::from_slice(&data).map_err(|e| e.to_string())?;
    Ok(Helper { addr, key: key.to_string(), caps, ms })
}

/// Satu siaran penemuan: soket diikat ke IP adaptor (kalau ada) supaya paket keluar lewat adaptor itu.
async fn probe(bind: Option<Ipv4Addr>, to: Ipv4Addr, port: u16, nonce: String, want: String) -> Option<SocketAddr> {
    let s = tokio::net::UdpSocket::bind(SocketAddr::new(IpAddr::V4(bind.unwrap_or(Ipv4Addr::UNSPECIFIED)), 0)).await.ok()?;
    s.set_broadcast(true).ok()?;
    s.send_to(format!("NEVA? {nonce}").as_bytes(), (to, port)).await.ok()?;
    let mut buf = [0u8; 128];
    tokio::time::timeout(Duration::from_millis(600), async {
        loop {
            let (n, from) = s.recv_from(&mut buf).await.ok()?;
            if buf[..n] == *want.as_bytes() && private_ip(from.ip()) {
                return Some(from);
            }
        }
    })
    .await
    .ok()?
}

/// IP laptop 2 berubah → cari lewat siaran UDP di LAN. Siaran terarah dikirim per adaptor (kabel dulu), jadi laptop 2
/// tetap ketemu lewat kabel walau WiFi juga aktif; siaran lama ke 255.255.255.255 dipertahankan sebagai cadangan.
async fn discover(port: u16, key: &str) -> Option<SocketAddr> {
    let list = tokio::task::spawn_blocking(lan_net::adapters).await.unwrap_or_default();
    let nonce = config::new_token();
    let want = format!("NEVA! {}", hmac(key, &[b"udp\n", nonce.as_bytes()]));
    let mut targets: Vec<(Option<Ipv4Addr>, Ipv4Addr)> = lan_net::broadcast_targets(list).into_iter().map(|(from, to)| (Some(from), to)).collect();
    targets.push((None, Ipv4Addr::BROADCAST));
    let found = futures_util::future::join_all(targets.into_iter().map(|(bind, to)| probe(bind, to, port, nonce.clone(), want.clone()))).await;
    // Urutan hasil = urutan adaptor, jadi jawaban lewat kabel menang atas WiFi.
    found.into_iter().flatten().next()
}

/// `Some` = mode 2 (laptop 2 terdeteksi), `None` = mode 1. Hasil disimpan 5 detik.
pub(crate) async fn helper(st: &AppState) -> Option<Helper> {
    let code = st.store.load_settings()["lan"]["helper"].as_str().unwrap_or("").to_string();
    if code.is_empty() {
        return None;
    }
    if let Some((c, at, h)) = cache().lock().unwrap().as_ref() {
        if *c == code && at.elapsed() < Duration::from_secs(5) {
            return h.clone();
        }
    }
    let (addr, key) = parse_code(&code).ok()?;
    let mut found = ping(addr, &key).await.ok();
    if found.is_none() {
        if let Some(a) = discover(addr.port(), &key).await {
            found = ping(a, &key).await.ok();
        }
    }
    *cache().lock().unwrap() = Some((code, Instant::now(), found.clone()));
    found
}

pub(crate) fn enabled(st: &AppState, what: &str) -> bool {
    st.store.load_settings()["lan"][what].as_bool() != Some(false)
}

/// Perintah yang harus tetap di laptop utama: git (riwayat tidak disalin), membuka aplikasi, jalur absolut.
fn stays_local(command: &str, root: &Path) -> bool {
    let c = command.to_lowercase().replace('\\', "/");
    let words: Vec<&str> = c.split(|ch: char| !(ch.is_alphanumeric() || ch == '-')).collect();
    c.contains(&root.to_string_lossy().to_lowercase().replace('\\', "/")) || words.iter().any(|w| ["git", "gh", "start", "start-process", "explorer", "invoke-item", "xdg-open"].contains(w))
}

/// Dipanggil agen sebelum menjalankan tool. `None` = kerjakan di laptop ini seperti biasa.
pub async fn offload(st: &AppState, name: &str, a: &Value, ctx: &mut ToolCtx) -> Option<Result<ToolOut, String>> {
    // Titik sambung fondasi v2.5.0: tool ruang kerja WSL (box_*) diurus lan_box (Bagian 2).
    if crate::wslbox::is_tool(name) {
        return crate::lan_box::offload(st, name, a, ctx).await;
    }
    let exec = name == "run_command" && enabled(st, "exec");
    let media = name == "comfyui_generate" && enabled(st, "media");
    if (!exec && !media) || a["on"].as_str() == Some("local") || a["background"].as_bool() == Some(true) {
        return None;
    }
    let h = helper(st).await?;
    let mut abort = ctx.abort.clone();
    let work = async {
        if exec {
            remote_exec(&h, a, &ctx.cwd).await
        } else if h.caps["comfy"].as_bool() == Some(true) {
            remote_media(st, &h, a, &mut ctx.images).await
        } else {
            None
        }
    };
    tokio::select! {
        r = work => r,
        _ = crate::chatstream::wait_abort(&mut abort) => Some(Err("Dibatalkan".into())),
    }
}

async fn remote_exec(h: &Helper, a: &Value, root: &Path) -> Option<Result<ToolOut, String>> {
    let command = a["command"].as_str().unwrap_or("");
    let cwd = crate::tools::resolve_in(root, a["cwd"].as_str().unwrap_or("."));
    let rel = cwd.strip_prefix(crate::home::resolve(root)).ok()?.to_string_lossy().replace('\\', "/");
    if command.trim().is_empty() || !cwd.is_dir() || stays_local(command, root) {
        return None;
    }
    // Sebelum perintah terkirim, kegagalan apa pun = aman dikerjakan di laptop ini.
    let sent = manifest(root).ok()?;
    let ws = sha(format!("{}|{}", std::env::var("COMPUTERNAME").unwrap_or_default(), root.display()).as_bytes())[..32].to_string();
    let t = Duration::from_secs(300);
    let body = serde_json::to_vec(&json!({ "ws": ws, "files": sent })).ok()?;
    let r = call(h.addr, &h.key, reqwest::Method::POST, "/lan/sync/plan", body, t).await.ok()?;
    let r: Value = serde_json::from_slice(&r).ok()?;
    let mut entries = Vec::new();
    for rel in r["need"].as_array()?.iter().filter_map(Value::as_str) {
        if sent.contains_key(rel) {
            entries.push((rel.to_string(), std::fs::read(root.join(rel)).ok()?));
        }
    }
    if !entries.is_empty() {
        call(h.addr, &h.key, reqwest::Method::POST, &format!("/lan/sync/put?ws={ws}"), zip_make(&entries).ok()?, t).await.ok()?;
    }
    // Sejak di sini perintah mungkin sudah jalan: JANGAN diulang otomatis di laptop ini.
    let timeout_s = a["timeout_s"].as_u64().unwrap_or(120).clamp(1, 1800);
    let body = serde_json::to_vec(&json!({ "ws": ws, "cwd": rel, "command": command, "shell": a["shell"], "timeout_s": timeout_s })).ok()?;
    Some(
        match call(h.addr, &h.key, reqwest::Method::POST, "/lan/exec", body, Duration::from_secs(timeout_s + 120)).await {
            Ok(z) => apply(root, &sent, &z),
            Err(e) => Err(format!("{e} Perintah mungkin sudah berjalan sebagian di laptop 2; periksa dulu sebelum mengulang.")),
        },
    )
}

/// Terapkan hasil dari laptop 2 ke folder asli. Berkas yang kamu ubah sementara itu tidak ditimpa.
fn apply(root: &Path, sent: &Manifest, z: &[u8]) -> Result<ToolOut, String> {
    let entries = zip_read(z)?;
    let res: Value = entries.iter().find(|e| e.0 == "result.json").and_then(|e| serde_json::from_slice(&e.1).ok()).ok_or("Balasan laptop 2 tidak lengkap.")?;
    let untouched = |rel: &str| std::fs::read(root.join(rel)).ok().map(|d| sha(&d)) == sent.get(rel).cloned();
    let mut skipped = Vec::new();
    for (name, data) in &entries {
        let Some(rel) = name.strip_prefix("f/") else { continue };
        if !safe_rel(rel) {
            continue;
        }
        if untouched(rel) {
            put_file(root, rel, data)?;
        } else {
            skipped.push(rel.to_string());
        }
    }
    for rel in res["deleted"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        if safe_rel(rel) && sent.contains_key(rel) && untouched(rel) {
            let _ = std::fs::remove_file(root.join(rel));
        }
    }
    let code = res["code"].as_i64();
    let out = res["output"].as_str().filter(|o| !o.is_empty()).unwrap_or("(tanpa keluaran)");
    let mut text = format!("{out}\n[kode keluar {} · dijalankan di laptop 2]", code.map_or("?".into(), |c| c.to_string()));
    if !skipped.is_empty() {
        text.push_str(&format!("\nTidak ditimpa karena berubah di laptop utama: {}", skipped.join(", ")));
    }
    Ok(ToolOut { text, is_error: code != Some(0), tasks: None })
}

async fn remote_media(st: &AppState, h: &Helper, a: &Value, images: &mut Vec<String>) -> Option<Result<ToolOut, String>> {
    let ws = st.store.dir("workspace")?;
    let z = match call(h.addr, &h.key, reqwest::Method::POST, "/lan/media", serde_json::to_vec(a).ok()?, Duration::from_secs(3700)).await {
        Ok(z) => z,
        Err(e) => return Some(Err(format!("{e} (ComfyUI di laptop 2). Ulangi dengan on=\"local\" untuk memakai laptop ini."))),
    };
    let save = || -> Result<Vec<String>, String> {
        let mut out = Vec::new();
        for (name, data) in zip_read(&z)? {
            let name = Path::new(&name).file_name().ok_or("Nama berkas tidak valid.")?.to_string_lossy().into_owned();
            put_file(&ws.join("gambar"), &name, &data)?;
            out.push(ws.join("gambar").join(name).to_string_lossy().into_owned());
        }
        Ok(out)
    };
    Some(save().map(|files| {
        images.extend(files.iter().cloned());
        ToolOut { text: format!("Dibuat di laptop 2:\n{}", files.join("\n")), is_error: false, tasks: None }
    }))
}

/// `None` = pakai suara di laptop ini.
pub async fn remote_stt(st: &AppState, audio: &[u8], mime: &str, wake: bool, engine: &str) -> Option<Value> {
    if !enabled(st, "voice") {
        return None;
    }
    let h = helper(st).await.filter(|h| h.caps["stt"].as_bool() == Some(true))?;
    let url = reqwest::Url::parse_with_params("http://x/lan/stt", [("mime", mime), ("wake", if wake { "1" } else { "0" }), ("engine", engine)]).ok()?;
    let path = format!("{}?{}", url.path(), url.query().unwrap_or(""));
    match call(h.addr, &h.key, reqwest::Method::POST, &path, audio.to_vec(), Duration::from_secs(90)).await {
        Ok(r) => serde_json::from_slice(&r).ok(),
        Err(e) => {
            note_fallback("Mendengar (STT) di laptop 2 gagal, dikerjakan di laptop ini", &e);
            None
        }
    }
}

/// Laptop utama: minta laptop 2 memuat model F5-TTS sambil menyalin log nyatanya ke `sink` (diberi awalan “[Laptop 2]”).
/// `None` = laptop 2 tidak dipakai (mati, tidak terhubung, belum memasang F5, atau versi lama): kerjakan di laptop ini.
/// `Some(Err)` = laptop 2 sudah dicoba tapi gagal (pesan galatnya); pemanggil boleh jatuh ke laptop ini.
pub async fn remote_f5_warm(st: &AppState, sink: std::sync::Arc<dyn Fn(String) + Send + Sync>) -> Option<Result<f64, String>> {
    if !enabled(st, "voice") {
        return None;
    }
    let h = helper(st).await.filter(|h| h.caps["f5Warm"].as_bool() == Some(true))?;
    sink(format!("Laptop 2 ({}) dipakai untuk memuat model suara.", h.addr.ip()));
    let (addr, key) = (h.addr, h.key.clone());
    let task = tokio::spawn(async move { call(addr, &key, reqwest::Method::POST, "/lan/f5/warm", b"{}".to_vec(), Duration::from_secs(3600)).await });
    let mut since = 0u64;
    loop {
        tokio::time::sleep(Duration::from_millis(900)).await;
        let finished = task.is_finished();
        let path = format!("/lan/f5/log?since={since}");
        if let Ok(r) = call(h.addr, &h.key, reqwest::Method::GET, &path, Vec::new(), Duration::from_secs(5)).await {
            if let Ok(j) = serde_json::from_slice::<Value>(&r) {
                for l in j["lines"].as_array().into_iter().flatten() {
                    if let Some(m) = l["m"].as_str() {
                        sink(format!("[Laptop 2] {m}"));
                    }
                    since = since.max(l["t"].as_u64().unwrap_or(0));
                }
            }
        }
        if finished {
            break;
        }
    }
    let res = match task.await {
        Ok(r) => r,
        Err(e) => Err(e.to_string()),
    };
    Some(res.and_then(|b| serde_json::from_slice::<Value>(&b).map_err(|e| e.to_string())).map(|j| j["ms"].as_f64().unwrap_or(0.0)))
}

pub async fn remote_tts(st: &AppState, text: &str, speed: Option<f64>, engine: Option<&str>, voice_id: Option<&str>) -> Option<voice::Tts> {
    if !enabled(st, "voice") {
        return None;
    }
    // Mesin yang sebenarnya dipakai: pilihan di permintaan, kalau kosong pilihan di Pengaturan laptop ini.
    let kind = voice::vcfg(&st.store)["tts"]["kind"].as_str().unwrap_or("browser").to_string();
    let is_f5 = engine.filter(|e| !e.is_empty()).unwrap_or(kind.as_str()) == "f5tts";
    // Laptop 2 versi lama tidak punya `ttsF5`: untuk F5 pakai `tts` seperti dulu.
    let h = helper(st).await.filter(|h| if is_f5 { h.caps["ttsF5"].as_bool().or(h.caps["tts"].as_bool()) == Some(true) } else { h.caps["tts"].as_bool() == Some(true) })?;
    let mut b = json!({ "text": text, "speed": speed, "engine": if is_f5 { Some("f5tts") } else { engine } });
    if is_f5 {
        // Suara cukup diunggah di laptop ini: rekaman referensinya ikut dikirim (laptop 2 menyimpannya di cache).
        if let Some((wav, ref_text)) = crate::f5::ref_for_lan(&st.store, voice_id) {
            b["refHex"] = json!(hex(&wav));
            b["refText"] = json!(ref_text);
        }
    }
    let body = serde_json::to_vec(&b).ok()?;
    let r = match call(h.addr, &h.key, reqwest::Method::POST, "/lan/tts", body, Duration::from_secs(120)).await {
        Ok(r) => r,
        Err(e) => {
            note_fallback("Berbicara (TTS) di laptop 2 gagal, dikerjakan di laptop ini", &e);
            return None;
        }
    };
    let j: Value = serde_json::from_slice(&r).ok()?;
    let hx = j["hex"].as_str()?;
    let audio = (0..hx.len() / 2).map(|i| u8::from_str_radix(hx.get(i * 2..i * 2 + 2)?, 16).ok()).collect::<Option<Vec<u8>>>()?;
    Some(voice::Tts { audio, mime: j["mime"].as_str()?.to_string(), ms: j["ms"].as_u64().unwrap_or(0), audio_sec: j["sec"].as_f64().unwrap_or(0.0) })
}

// ---------------------------------------------------------------- API halaman Pengaturan

/// Keadaan laptop 2 untuk halaman Pengaturan: terhubung ke laptop utama atau belum, dan sedang mengerjakan apa.
async fn host_view(st: &AppState, share: bool) -> Value {
    if !share {
        return Value::Null;
    }
    let ready = caps(st).await;
    let ads = tokio::task::spawn_blocking(lan_net::adapters).await.unwrap_or_default();
    let port = port_of(&st.store.load_settings());
    let mut a = activity().lock().unwrap();
    if !a.lost_logged && a.seen.as_ref().is_some_and(|(t, _)| t.elapsed().as_secs() > 30) {
        a.lost_logged = true;
        a.note("err", "Sambungan dengan laptop utama terputus");
    }
    let ago = |t: &Instant| t.elapsed().as_secs();
    let seen = a.seen.as_ref().map(|(t, ip)| (ago(t), ip.to_string()));
    // Jalur sambungan: adaptor laptop ini yang satu subnet dengan laptop utama (kabel atau WiFi).
    let link = a.seen.as_ref().and_then(|(_, ip)| lan_net::adapter_for_peer(&ads, *ip)).map(|ad| json!({ "kind": ad.kind, "name": ad.name, "ip": ad.ip }));
    json!({
        // Laptop utama mengecek tiap ±8 detik; lebih dari 30 detik tanpa kabar dianggap putus.
        "connected": seen.as_ref().is_some_and(|(s, _)| *s <= 30),
        "seenAgo": seen.as_ref().map(|(s, _)| *s),
        "from": seen.map(|(_, ip)| ip),
        "uptime": a.since.as_ref().map(ago),
        "busy": a.running.iter().map(|(_, k, t)| json!({ "kind": k, "secs": ago(t) })).collect::<Vec<_>>(),
        "done": a.done, "failed": a.failed,
        "last": a.last.as_ref().map(|(k, t, ok)| json!({ "kind": k, "ago": ago(t), "ok": ok })),
        "awake": cfg!(windows),
        "ready": { "comfy": ready["comfy"], "stt": ready["stt"], "tts": (ready["tts"].as_bool() == Some(true) || ready["ttsF5"].as_bool() == Some(true)), "mcp": ready["mcp"], "box": ready["box"], "tools": ready["ready"] },
        "link": link,
        "firewall": lan_net::firewall_state(),
        "firewallCmd": lan_net::firewall_command(port, &lan_net::exe_path()),
        "log": a.log.iter().rev().take(40).map(|l| json!({ "ago": ago(&l.at), "level": l.level, "text": l.text })).collect::<Vec<_>>(),
    })
}

async fn view(st: &AppState) -> Value {
    let s = st.store.load_settings();
    let port = port_of(&s);
    let share = s["lan"]["share"].as_bool() == Some(true);
    let key = s["lan"]["key"].as_str().unwrap_or("");
    let prefer = lan_net::prefer_of(&s);
    let codes: Vec<Value> = if share {
        let list = tokio::task::spawn_blocking(move || addresses(prefer)).await.unwrap_or_default();
        list.iter()
            .map(|a| json!({ "ip": a.ip, "code": format!("{}:{port}#{key}", a.ip), "kind": a.kind, "name": a.name, "linkLocal": a.link_local, "recommended": a.kind == "kabel" }))
            .collect()
    } else {
        vec![]
    };
    let paired = s["lan"]["helper"].as_str().is_some_and(|c| !c.is_empty());
    let h = helper(st).await;
    json!({
        "share": share, "port": port, "running": door().lock().unwrap().is_some(), "codes": codes,
        "key": if share { key } else { "" },
        "fallback": fallback().lock().unwrap().as_ref().map(|(m, t)| json!({ "msg": m, "ago": t.elapsed().as_secs() })),
        "helperAddr": if paired { s["lan"]["helper"].as_str().and_then(|c| c.split_once('#')).map(|(a, _)| a.to_string()) } else { None },
        "paired": paired, "mode": if h.is_some() { 2 } else { 1 },
        "helper": h.map(|h| json!({ "address": h.addr.to_string(), "ms": h.ms, "comfy": h.caps["comfy"], "stt": h.caps["stt"], "tts": (h.caps["tts"].as_bool() == Some(true) || h.caps["ttsF5"].as_bool() == Some(true)), "mcp": h.caps["mcp"], "box": h.caps["box"], "v": h.caps["v"], "ready": h.caps["ready"] })),
        "host": host_view(st, share).await,
        "exec": s["lan"]["exec"].as_bool() != Some(false),
        "media": s["lan"]["media"].as_bool() != Some(false),
        "voice": s["lan"]["voice"].as_bool() != Some(false),
        "mcp": s["lan"]["mcp"].as_bool() != Some(false),
        // Ruang kerja di laptop 2 = pilihan sadar (data repo ada di sana): mati bawaan.
        "box": s["lan"]["box"].as_bool() == Some(true),
        "prefer": prefer,
    })
}

async fn status(State(st): State<AppState>) -> Res {
    Ok(Json(view(&st).await))
}

async fn set_share(State(st): State<AppState>, body: Bytes) -> Res {
    let b: Value = serde_json::from_slice(&body).unwrap_or_else(|_| json!({}));
    let on = b["share"].as_bool().ok_or_else(|| ApiError::bad("Isi share: true/false."))?;
    let s = st.store.load_settings();
    if on {
        start_door(&st, port_of(&s)).await.map_err(ApiError::bad)?;
        let key = s["lan"]["key"].as_str().filter(|k| k.len() >= 32).map(String::from).unwrap_or_else(config::new_token);
        st.store.save_settings(&json!({ "lan": { "share": true, "key": key } }))?;
    } else {
        st.store.save_settings(&json!({ "lan": { "share": false } }))?;
        stop_door();
    }
    Ok(Json(view(&st).await))
}

async fn reset_key(State(st): State<AppState>) -> Res {
    st.store.save_settings(&json!({ "lan": { "key": config::new_token() } }))?;
    Ok(Json(view(&st).await))
}

async fn set_helper(State(st): State<AppState>, body: Bytes) -> Res {
    let b: Value = serde_json::from_slice(&body).unwrap_or_else(|_| json!({}));
    let code = b["code"].as_str().unwrap_or("").trim().to_string();
    let (addr, key) = parse_code(&code).map_err(ApiError::bad)?;
    ping(addr, &key).await.map_err(|e| ApiError::bad(format!("{e} Pastikan NeVa terbuka di laptop 2, mode pembantu menyala, satu jaringan, dan firewall mengizinkan.")))?;
    st.store.save_settings(&json!({ "lan": { "helper": code } }))?;
    *cache().lock().unwrap() = None;
    Ok(Json(view(&st).await))
}

async fn remove_helper(State(st): State<AppState>) -> Res {
    st.store.save_settings(&json!({ "lan": { "helper": "" } }))?;
    *cache().lock().unwrap() = None;
    Ok(Json(view(&st).await))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_bolak_balik() {
        let b: Vec<u8> = (0..=255u8).collect();
        assert_eq!(unhex(&hex(&b)), Some(b));
        assert_eq!(unhex("abc"), None);
        assert_eq!(unhex("zz"), None);
    }

    #[test]
    fn kode_dan_jalur_aman() {
        let k = "a".repeat(48);
        assert_eq!(parse_code(&format!("192.168.1.5#{k}")).unwrap().0.port(), 8899);
        assert!(parse_code(&format!("8.8.8.8:8899#{k}")).is_err());
        assert!(safe_rel("src/a.rs"));
        for bad in ["", "/etc/passwd", "../a", "a/../b", "C:/x", "a\\b", "a//b"] {
            assert!(!safe_rel(bad), "{bad}");
        }
    }

    #[test]
    fn hmac_sesuai_rfc4231() {
        assert_eq!(hmac("Jefe", &[b"what do ya want for nothing?"]), "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843");
    }

    #[test]
    fn git_dan_buka_aplikasi_tetap_lokal() {
        let r = Path::new("/kerja");
        assert!(stays_local("git status", r));
        assert!(stays_local("Start-Process notepad", r));
        assert!(stays_local("type /kerja/a.txt", r));
        assert!(!stays_local("npm run build", r));
    }
}
