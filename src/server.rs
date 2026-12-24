//! Server HTTP lokal (axum). Port dari `server/index.js`: keamanan, penyimpanan, pengaturan, memori, berkas, chat, model, MCP, skill, vault.
//! Modul lain mendaftarkan rutenya lewat `routes()` (suara, Ollama, graphify, pindah data, model API, katalog). Path `/api/*` yang tidak dikenal membalas 501 NOT_PORTED.

use std::collections::HashMap;
use std::convert::Infallible;
use std::io;
use std::ops::Deref;
use std::path::{Path as FsPath, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::extract::{DefaultBodyLimit, Path, Query, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode, Uri};
use axum::middleware::{self, Next};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use futures_util::StreamExt;
use rust_embed::RustEmbed;
use serde_json::{json, Map, Value};
use tokio::net::TcpListener;
use tokio::sync::broadcast;
use tokio_stream::wrappers::BroadcastStream;

use crate::config::Store;
use crate::error::{json_error, ApiError};
use crate::home::{self, resolve, s};
use crate::{engine, fsbrowse, hf, jobs, mcp, models, registry, runs, safety, sandbox, skills, storage, store, updater, vault};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const MASK: &str = "••••••••";
const CSP: &str = "default-src 'self'; img-src 'self' data: blob: https://tile.openstreetmap.org; media-src 'self' blob:; style-src 'self' 'unsafe-inline'; script-src 'self' 'wasm-unsafe-eval'; connect-src 'self'; frame-ancestors 'none'";
const FILE_CSP: &str = "default-src 'none'; style-src 'unsafe-inline'; img-src data:";
const FILE_EXT: [&str; 15] = ["png", "jpg", "jpeg", "gif", "webp", "svg", "bmp", "mp3", "wav", "ogg", "mp4", "webm", "txt", "md", "json"];
const SECRETS: [&[&str]; 7] = [
    &["lan", "key"],
    &["lan", "helper"],
    &["hfToken"],
    &["engine", "openaiKey"],
    &["connectors", "anythingllm", "apiKey"],
    &["voice", "stt", "apiKey"],
    &["voice", "tts", "apiKey"],
];

#[derive(RustEmbed)]
#[folder = "web/"]
pub(crate) struct Web;

pub struct Inner {
    pub store: Store,
    pub port: u16,
    pub llama: engine::Llama,
    pub runs: runs::Runs,
    pub jobs: jobs::Jobs,
    pub mcp: mcp::Mcp,
    pub skills: skills::Skills,
    // --- bagian 4 ---
    pub storage_move: crate::storage_move::StorageMove,
    pub ollama: crate::ollama::Ollama,
    pub graphify: crate::graphify::Graphify,
    /// Kanal SSE global (job, engine, ...): (nama kejadian, data).
    pub bus: engine::Bus,
    /// Bagian 3: whisper-server, sidecar F5-TTS/distil-whisper, pekerjaan suara.
    pub voice: Arc<crate::voice::Voice>,
}

#[derive(Clone)]
pub struct AppState(pub Arc<Inner>);

impl Deref for AppState {
    type Target = Inner;
    fn deref(&self) -> &Inner {
        &self.0
    }
}

pub struct Running {
    pub url: String,
    pub port: u16,
    #[allow(dead_code)]
    pub token: String,
    pub app: AppState,
}

type Res = Result<Json<Value>, ApiError>;

// ---------------------------------------------------------------- util

fn platform() -> &'static str {
    match std::env::consts::OS {
        "windows" => "win32",
        "macos" => "darwin",
        o => o,
    }
}

fn arch() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        a => a,
    }
}

fn hostname() -> String {
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_else(|_| "localhost".to_string())
}

fn parse(b: &Bytes) -> Value {
    serde_json::from_slice(b).unwrap_or_else(|_| json!({}))
}

fn ct_eq(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn host_ok(h: Option<&str>, port: u16) -> bool {
    let Some(h) = h else { return false };
    if h.is_empty() {
        return false;
    }
    let (name, p): (String, Option<&str>) = if let Some(rest) = h.strip_prefix('[') {
        match rest.split_once(']') {
            Some((n, r)) => (format!("[{n}]"), r.strip_prefix(':')),
            None => return false,
        }
    } else {
        match h.split_once(':') {
            Some((n, p)) => (n.to_string(), Some(p)),
            None => (h.to_string(), None),
        }
    };
    let name_ok = matches!(name.as_str(), "127.0.0.1" | "localhost" | "[::1]");
    name_ok && p.map(|p| p.parse::<u16>().map(|n| n == port).unwrap_or(false)).unwrap_or(true)
}

fn cookie_token(h: &HeaderMap) -> Option<String> {
    let c = h.get(header::COOKIE)?.to_str().ok()?;
    c.split(';')
        .filter_map(|p| p.trim().split_once('='))
        .find(|(k, _)| *k == "neva_token")
        .map(|(_, v)| v.to_string())
}

fn authed(h: &HeaderMap, token: &str) -> bool {
    if let Some(c) = cookie_token(h) {
        if ct_eq(&c, token) {
            return true;
        }
    }
    h.get("x-neva-token").and_then(|v| v.to_str().ok()).map(|v| ct_eq(v, token)).unwrap_or(false)
}

fn query_get(q: Option<&str>, key: &str) -> Option<String> {
    q?.split('&')
        .filter_map(|kv| kv.split_once('='))
        .find(|(k, _)| *k == key)
        .map(|(_, v)| v.to_string())
}

fn query_without(q: Option<&str>, key: &str) -> String {
    q.unwrap_or("")
        .split('&')
        .filter(|kv| !kv.is_empty() && kv.split('=').next() != Some(key))
        .collect::<Vec<_>>()
        .join("&")
}

fn truthy_str(v: &Value) -> bool {
    v.as_str().map(|t| !t.is_empty()).unwrap_or(false)
}

fn get_mut_path<'a>(v: &'a mut Value, p: &[&str]) -> Option<&'a mut Value> {
    let mut cur = v;
    for k in p {
        cur = cur.get_mut(*k)?;
    }
    Some(cur)
}

fn mask_settings(src: &Value) -> Value {
    let mut c = src.clone();
    for p in SECRETS.iter() {
        if let Some(v) = get_mut_path(&mut c, p) {
            if truthy_str(v) {
                *v = Value::String(MASK.to_string());
            }
        }
    }
    crate::sdcpp::strip_keys(&mut c); // kunci API model gambar tidak pernah dikirim ke layar
    c
}

fn drop_masked(patch: &Value) -> Value {
    let mut c = patch.clone();
    for p in SECRETS.iter() {
        let (last, parent) = p.split_last().expect("path tidak kosong");
        if let Some(o) = get_mut_path(&mut c, parent).and_then(Value::as_object_mut) {
            if o.get(*last).and_then(Value::as_str) == Some(MASK) {
                o.remove(*last);
            }
        }
    }
    c
}

async fn open_target(target: String) -> Result<(), ApiError> {
    // Sama dengan Node (`openTarget` di tools/computer.js): lewat PowerShell/open/xdg-open; kode keluar tidak dijadikan galat.
    crate::computer::open_target_ok(&target).await?;
    Ok(())
}

// ---------------------------------------------------------------- middleware

/// Anti DNS-rebinding + anti-CSRF: server ini bisa menjalankan perintah, jadi harus ketat.
async fn security(State(st): State<AppState>, req: Request, next: Next) -> Response {
    let host = req.headers().get(header::HOST).and_then(|v| v.to_str().ok());
    if !host_ok(host, st.port) {
        return (StatusCode::FORBIDDEN, "Host tidak diizinkan.").into_response();
    }
    if let Some(origin) = req.headers().get(header::ORIGIN).and_then(|v| v.to_str().ok()) {
        if req.method() != Method::GET && req.method() != Method::HEAD {
            let after = origin.split_once("://").map(|x| x.1).unwrap_or(origin);
            let h = after.split('/').next().unwrap_or("");
            if !host_ok(Some(h), st.port) {
                return json_error(StatusCode::FORBIDDEN, "Origin tidak diizinkan.");
            }
        }
    }
    let mut res = next.run(req).await;
    let h = res.headers_mut();
    h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    h.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    if !h.contains_key(header::CONTENT_SECURITY_POLICY) {
        h.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(CSP));
    }
    res
}

fn needs_setup_ok(path: &str) -> bool {
    let rest = path.strip_prefix("/api").unwrap_or(path);
    rest.starts_with("/health") || rest.starts_with("/state") || rest.starts_with("/setup/") || rest.starts_with("/fs/")
}

/// Token (cookie/header), tautan `?t=`, dan gerbang "lokasi penyimpanan belum dipilih".
async fn gate(State(st): State<AppState>, req: Request, next: Next) -> Response {
    let path = req.uri().path().to_string();
    let token = st.store.token();
    let is_api = path == "/api" || path.starts_with("/api/");

    if req.method() == Method::GET && !is_api {
        if let Some(t) = query_get(req.uri().query(), "t") {
            if ct_eq(&t, &token) {
                let rest = query_without(req.uri().query(), "t");
                let loc = if rest.is_empty() { path.clone() } else { format!("{path}?{rest}") };
                let cookie = format!("neva_token={token}; HttpOnly; SameSite=Strict; Path=/; Max-Age=31536000");
                return Response::builder()
                    .status(StatusCode::FOUND)
                    .header(header::LOCATION, loc)
                    .header(header::SET_COOKIE, cookie)
                    .body(Body::empty())
                    .unwrap_or_else(|_| Response::new(Body::empty()));
            }
        }
    }

    let ok = authed(req.headers(), &token);
    if is_api {
        if !ok {
            return json_error(StatusCode::UNAUTHORIZED, "Tidak diizinkan. Buka NeVa lewat aplikasi atau tautan dari terminal.");
        }
        if !st.store.is_configured() && !needs_setup_ok(&path) {
            return ApiError::new(StatusCode::CONFLICT, "Pilih lokasi penyimpanan dulu.")
                .with_code("NEEDS_SETUP")
                .into_response();
        }
    } else if path == "/" && !ok {
        return (
            StatusCode::UNAUTHORIZED,
            [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
            "<meta charset=utf-8><body style=\"font:16px system-ui;padding:3rem;max-width:36rem;margin:auto\"><h2>Akses ditolak</h2><p>Buka NeVa Agents lewat aplikasinya, atau pakai tautan lengkap (dengan <code>?t=…</code>) yang dicetak di terminal saat server dijalankan.</p>",
        )
            .into_response();
    }
    next.run(req).await
}

// ---------------------------------------------------------------- umum

static WIDGETS: std::sync::OnceLock<std::sync::Mutex<HashMap<String, String>>> = std::sync::OnceLock::new();

/// Widget interaktif dari chat: HTML disimpan sementara lalu dilayani dengan CSP ketat
/// (sandbox opaque, hanya skrip inline, tanpa jaringan sama sekali).
async fn widget_put(Json(b): Json<Value>) -> Response {
    let html = b["html"].as_str().unwrap_or("");
    if html.is_empty() || html.len() > 500_000 {
        return json_error(StatusCode::BAD_REQUEST, "html tidak valid");
    }
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    html.hash(&mut h);
    let id = format!("{:x}", h.finish());
    let mut g = WIDGETS.get_or_init(Default::default).lock().unwrap();
    if g.len() > 200 {
        g.clear();
    }
    g.insert(id.clone(), html.to_string());
    Json(json!({ "id": id })).into_response()
}

async fn widget_get(Path(id): Path<String>) -> Response {
    let html = WIDGETS.get().and_then(|m| m.lock().unwrap().get(&id).cloned());
    match html {
        Some(h) => {
            let mut r = Response::new(Body::from(h));
            let hd = r.headers_mut();
            hd.insert(header::CONTENT_TYPE, HeaderValue::from_static("text/html; charset=utf-8"));
            hd.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static("sandbox allow-scripts; default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data:; frame-ancestors 'self'"));
            r
        }
        None => json_error(StatusCode::NOT_FOUND, "widget tidak ditemukan"),
    }
}

async fn media_list(State(st): State<AppState>) -> Response {
    let installed = st.store.locations().dir("engine").as_deref().and_then(crate::runtimes::sdcpp_exe).is_some();
    let s = st.store.load_settings();
    Json(json!({
        "installed": installed,
        "models": crate::sdcpp::public_models(&s),
        "active": { "image": crate::sdcpp::active_id(&s, "image"), "video": crate::sdcpp::active_id(&s, "video") },
        "ask": crate::sdcpp::ask_first(&s),
        "engine": media_engine_json(),
        "comfy": { "installed": crate::comfy::installed(&st.store) },
    }))
    .into_response()
}

async fn media_presets() -> Response {
    Json(crate::sdcpp::presets_json()).into_response()
}

async fn media_add(State(st): State<AppState>, body: Bytes) -> Res {
    let b = parse(&body);
    let m = crate::sdcpp::validate(&b).map_err(|e| ApiError::bad(e))?;
    if m["via"].as_str() == Some("api") {
        // Alamat dan kunci diperiksa seperti model API chat (mis. kunci tidak dikirim lewat http polos).
        let base = crate::apimodels::clean_base(m["baseUrl"].as_str().unwrap_or(""))?;
        crate::apimodels::gate_api(&base, m["apiKey"].as_str().is_some_and(|k| !k.is_empty()), b["force"].as_bool() == Some(true))?;
    }
    let mut m = m;
    // Model ComfyUI: berkas dari komputer disalin ke folder model ComfyUI (satu per satu); ComfyUI dipasang otomatis bila belum ada.
    if m["via"].as_str() == Some("comfy") {
        let items: Vec<(String, String)> = m["copy"].as_array().into_iter().flatten().filter_map(|c| Some((c["path"].as_str()?.to_string(), c["type"].as_str()?.to_string()))).collect();
        if let Some(o) = m.as_object_mut() {
            o.remove("copy");
        }
        if !crate::comfy::installed(&st.store) {
            let _ = crate::comfy::start_install(&st);
        }
        let app = st.clone();
        tokio::spawn(async move {
            for (path, ty) in items {
                loop {
                    match crate::comfy::add_local(&app.store, &path, &ty, false) {
                        Err(e) if e.contains("Masih ada model") => tokio::time::sleep(std::time::Duration::from_millis(500)).await,
                        _ => break, // berhasil, atau berkasnya sudah ada di ComfyUI
                    }
                }
                while crate::comfy::transfer_running() {
                    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                }
            }
        });
    }
    let before = st.store.load_settings();
    let kind = if m["kind"].as_str() == Some("video") { "video" } else { "image" };
    // Model pertama untuk sebuah jenis langsung terpilih; berikutnya pengguna yang memilih.
    let first_of_kind = crate::sdcpp::active_id(&before, kind).is_none();
    let mut list = crate::sdcpp::models(&before);
    list.push(m.clone());
    st.store.save_settings(&json!({ "media": { "models": list } }))?;
    if first_of_kind || b["makeActive"].as_bool() == Some(true) {
        st.store.save_settings(&json!({ "media": { "active": { kind: m["id"].clone() } } }))?;
    }
    // Mesin dipasang saat instalasi; bila belum ada (mis. pemasangan dilewati), dipasang di latar begitu model pertama masuk.
    ensure_media_engine(&st);
    Ok(Json(crate::sdcpp::public_model(&m)))
}

/// Keadaan pemasangan mesin gambar & video: (sedang jalan, keterangan, galat terakhir).
static MEDIA_ENGINE: std::sync::Mutex<(bool, String, String)> = std::sync::Mutex::new((false, String::new(), String::new()));

fn media_engine_json() -> Value {
    let g = MEDIA_ENGINE.lock().unwrap();
    json!({ "running": g.0, "detail": g.1, "error": g.2 })
}

/// Pasang mesin stable-diffusion.cpp di latar belakang bila belum ada. Aman dipanggil berulang.
pub(crate) fn ensure_media_engine(st: &AppState) {
    let Some(eng) = st.store.locations().dir("engine") else { return };
    if crate::runtimes::sdcpp_exe(&eng).is_some() {
        return;
    }
    {
        let mut g = MEDIA_ENGINE.lock().unwrap();
        if g.0 {
            return;
        }
        *g = (true, "Menyiapkan…".into(), String::new());
    }
    tokio::spawn(async move {
        let r = crate::runtimes::ensure_sdcpp(&eng, &|l: String| MEDIA_ENGINE.lock().unwrap().1 = l).await;
        *MEDIA_ENGINE.lock().unwrap() = (false, String::new(), r.err().unwrap_or_default());
    });
}

/// Pasang (atau coba lagi) mesin gambar & video dari layar Model.
async fn media_engine_install(State(st): State<AppState>) -> Response {
    ensure_media_engine(&st);
    Json(media_engine_json()).into_response()
}

async fn media_del(State(st): State<AppState>, Path(id): Path<String>) -> Response {
    let mut list = crate::sdcpp::models(&st.store.load_settings());
    list.retain(|m| m["id"].as_str() != Some(id.as_str()));
    let _ = st.store.save_settings(&json!({ "media": { "models": list } }));
    Json(json!({ "ok": true })).into_response()
}

/// Pilih model yang dipakai untuk satu jenis: { kind: "image"|"video", id }.
async fn media_active(State(st): State<AppState>, body: Bytes) -> Res {
    let b = parse(&body);
    let kind = match b["kind"].as_str() {
        Some(k @ ("image" | "video")) => k,
        _ => return Err(ApiError::bad("Jenis harus image atau video.")),
    };
    let id = b["id"].as_str().unwrap_or("");
    let s = st.store.load_settings();
    let ok = crate::sdcpp::models(&s).iter().any(|m| m["id"].as_str() == Some(id) && (m["kind"].as_str() == Some("video")) == (kind == "video"));
    if !ok {
        return Err(ApiError::bad("Model itu tidak ada di daftar."));
    }
    st.store.save_settings(&json!({ "media": { "active": { kind: id } } }))?;
    Ok(Json(json!({ "ok": true, "active": { "image": crate::sdcpp::active_id(&st.store.load_settings(), "image"), "video": crate::sdcpp::active_id(&st.store.load_settings(), "video") } })))
}

/// Cara NeVa memilih model saat gambar/video diminta di chat: { ask: true } = tanya dulu, false = langsung model terpilih.
async fn media_config(State(st): State<AppState>, body: Bytes) -> Res {
    let b = parse(&body);
    if let Some(a) = b["ask"].as_bool() {
        st.store.save_settings(&json!({ "media": { "ask": if a { "tanya" } else { "otomatis" } } }))?;
    }
    Ok(Json(json!({ "ok": true, "ask": crate::sdcpp::ask_first(&st.store.load_settings()) })))
}

/// Unduh satu berkas model (utama atau pendamping) dari tautan ke folder model NeVa/media.
async fn media_fetch(State(st): State<AppState>, body: Bytes) -> Res {
    let b = parse(&body);
    let dir = models_dir(&st)?.join("media");
    let token = st.store.load_settings()["hfToken"].as_str().unwrap_or("").to_string();
    let e = crate::sdcpp::start_download(dir, b["url"].as_str().unwrap_or(""), token).map_err(|e| ApiError::bad(e))?;
    Ok(Json(e))
}

/// Rencana pemasangan: jenis model dikenali dari isi berkasnya, berkas pendamping dicari lewat API Hugging Face,
/// dan ruang disk diperiksa. Tanpa AI; tidak mengunduh apa pun.
async fn media_plan(State(st): State<AppState>, body: Bytes) -> Res {
    let b = parse(&body);
    let dir = models_dir(&st)?.join("media");
    let token = st.store.load_settings()["hfToken"].as_str().unwrap_or("").to_string();
    let v = crate::mediaplan::plan(b["source"].as_str().unwrap_or(""), &dir, &token).await.map_err(ApiError::bad)?;
    Ok(Json(v))
}

async fn media_downloads() -> Response {
    Json(json!({ "downloads": crate::sdcpp::downloads() })).into_response()
}

async fn media_download_cancel(Path(id): Path<String>) -> Response {
    crate::sdcpp::download_cancel(&id);
    Json(json!({ "ok": true })).into_response()
}

async fn health() -> Json<Value> {
    Json(json!({ "ok": true, "version": VERSION }))
}

async fn state(State(st): State<AppState>) -> Res {
    let loc = st.store.locations();
    if !loc.configured {
        return Ok(Json(json!({
            "needsSetup": true, "version": VERSION, "platform": platform(), "arch": arch(),
            "hostname": hostname(), "storage": storage::describe(&loc),
        })));
    }
    let settings = st.store.load_settings();
    let models_dir = loc.dir("models");
    let mut storage_v = storage::describe(&loc);
    if let Some(o) = storage_v.as_object_mut() {
        o.insert("job".into(), st.storage_move.current().unwrap_or(Value::Null));
    }
    let reg: Vec<Value> = models_dir.as_deref().map(registry::list).unwrap_or_default();
    // Penanda "sudah di Ollama" di daftar hanya catatan; cocokkan dengan isi Ollama NeVa bila sedang hidup.
    // (Ollama mati → tidak bisa dipastikan, penanda dibiarkan apa adanya.)
    let ollama_tags: Option<Vec<String>> = if reg.iter().any(|m| m["source"].as_str() == Some("local") && m["inOllama"].as_bool() == Some(true)) {
        st.ollama.tags(&settings).await.ok().map(|t| t.iter().filter_map(|x| x["name"].as_str().map(String::from)).collect())
    } else {
        None
    };
    let models: Vec<Value> = reg
        .iter()
        .map(|m| {
            let id = m["id"].as_str().unwrap_or("");
            let loaded = models::via_of(m, &settings) == "llama.cpp" && st.llama.is_ready(id);
            let mut m = m.clone();
            if let (Some(tags), true) = (&ollama_tags, m["source"].as_str() == Some("local") && m["inOllama"].as_bool() == Some(true)) {
                let name = format!("neva-{id}");
                let have = tags.iter().any(|n| *n == name || *n == format!("{name}:latest"));
                if !have {
                    m["inOllama"] = json!(false);
                    if let Some(d) = models_dir.as_deref() {
                        let _ = registry::update(d, id, &json!({ "inOllama": false }));
                    }
                }
            }
            models::public_model(&m, &settings, loaded)
        })
        .collect();
    let bin = engine::find_binary(&settings, &loc.app_root, loc.dir("engine").as_deref());
    let mut eng = st.llama.status();
    eng["kind"] = settings["engine"]["kind"].clone();
    eng["ollamaModelId"] = json!(st.ollama.loaded_id());
    eng["binary"] = bin.as_ref().map(|b| json!(s(b))).unwrap_or(Value::Null);
    eng["nvidia"] = json!(false);
    eng["disk"] = json!(models_dir.as_deref().and_then(storage::disk_free));
    let needs_prov = crate::provision::needs(&st);
    Ok(Json(json!({
        "version": VERSION,
        "upgrade": crate::upgrade::report(),
        "needsProvision": needs_prov,
        "home": loc.root.as_ref().map(|r| s(r)),
        "platform": platform(), "arch": arch(), "hostname": hostname(),
        "settings": mask_settings(&settings),
        "modelsDir": models_dir.as_ref().map(|p| s(p)),
        "ollamaDir": loc.dir("ollamaGguf").map(|p| s(&p)),
        "storage": storage_v,
        "vault": { "path": loc.dir("vault").map(|p| s(&p)) },
        "models": models,
        "mediaModels": crate::sdcpp::public_models(&settings),
        "jobs": st.jobs.list(),
        "engine": eng,
        "skills": loc.dir("skills").map(|d| skills::list_skills(&d).into_iter().map(strip_dir).collect::<Vec<_>>()).unwrap_or_default(),
        "mcp": loc.dir("mcp").map(|d| st.mcp.status(&d)).unwrap_or_default(),
        "runs": st.runs.active(),
    })))
}

async fn put_settings(State(st): State<AppState>, body: Bytes) -> Res {
    let mut patch = drop_masked(&parse(&body));
    let force = patch["force"].as_bool() == Some(true);
    if let Some(o) = patch.as_object_mut() {
        o.remove("force");
        o.remove("modelsDir"); // model selalu disimpan di dalam folder data
    }
    // Gerbang keamanan (409 UNSAFE): konektor yang menyala lewat sini tetap diperiksa (tidak ada jalan pintas).
    let cur_settings = st.store.load_settings();
    if let Some(conns) = patch.get("connectors").and_then(Value::as_object) {
        for (cid, vals) in conns {
            let Some(app) = crate::apps::find_app(cid) else { continue };
            let mut merged = cur_settings["connectors"][cid.as_str()].as_object().cloned().unwrap_or_default();
            if let Some(v) = vals.as_object() {
                for (k, x) in v {
                    merged.insert(k.clone(), x.clone());
                }
            }
            let merged = Value::Object(merged);
            if app["kind"].as_str() == Some("builtin") && merged["enabled"].as_bool() == Some(true) {
                safety::gate(&crate::safety_api::scan_connector_report(&app, &json!({}), &merged), force, None)?;
            }
        }
    }
    // Alamat/kunci server OpenAI global: simpan ulang tanpa perubahan tidak perlu bertanya lagi.
    if let Some(eng) = patch.get("engine").and_then(Value::as_object) {
        if eng.contains_key("openaiUrl") || eng.contains_key("openaiKey") {
            let cur = &cur_settings["engine"];
            let url = eng.get("openaiUrl").and_then(Value::as_str).unwrap_or_else(|| cur["openaiUrl"].as_str().unwrap_or("")).to_string();
            let key_is_str = eng.get("openaiKey").map(Value::is_string).unwrap_or(false);
            let key = eng.get("openaiKey").and_then(Value::as_str).unwrap_or_else(|| cur["openaiKey"].as_str().unwrap_or("")).to_string();
            let changed = url != cur["openaiUrl"].as_str().unwrap_or("") || key_is_str;
            if !url.is_empty() && changed {
                crate::apimodels::gate_api(&crate::apimodels::clean_base(&url)?, !key.is_empty(), force)?;
            }
        }
    }
    if let Some(ws) = patch.get("workspaces").and_then(Value::as_array) {
        let v: Vec<Value> = ws
            .iter()
            .filter_map(Value::as_str)
            .filter(|w| !w.is_empty())
            .map(|w| Value::String(s(&resolve(w))))
            .collect();
        patch["workspaces"] = Value::Array(v);
    }
    if let Some(m) = patch.get("permissionMode") {
        let falsy = m.is_null() || m.as_str() == Some("");
        if !falsy && !matches!(m.as_str(), Some("tanya" | "auto-edit" | "penuh" | "sandbox")) {
            return Err(ApiError::bad("Mode izin tidak valid."));
        }
    }
    if let Some(m) = patch.get("skillMode") {
        if !matches!(m.as_str(), Some("otomatis" | "tanya")) {
            return Err(ApiError::bad("Mode skill tidak valid."));
        }
    }
    if let Some(m) = patch.get("promptMode") {
        if !matches!(m.as_str(), Some("otomatis" | "ringan" | "penuh")) {
            return Err(ApiError::bad("Mode prompt tidak valid."));
        }
    }
    let saved = st.store.save_settings(&patch)?;
    Ok(Json(mask_settings(&saved)))
}

async fn storage_get(State(st): State<AppState>) -> Res {
    let loc = st.store.locations();
    let root = loc.root.clone().ok_or_else(|| ApiError::bad("Pilih lokasi penyimpanan dulu."))?;
    let kinds: Vec<(String, PathBuf)> = home::KINDS
        .iter()
        .filter_map(|k| loc.kinds.get(k.key).map(|p| (k.key.to_string(), p.clone())))
        .collect();
    let ollama_data = st.store.dir("models").map(|d| d.join("ollama-data")).filter(|d| d.exists());
    let parts = tokio::task::spawn_blocking(move || {
        kinds
            .into_iter()
            .map(|(k, p)| {
                let mut bytes = storage::dir_size(&p);
                let mut linked = 0u64;
                if k == "models" {
                    // blob Ollama yang berupa hard link ke GGUF asli tidak memakan ruang tambahan
                    if let Some(d) = &ollama_data {
                        linked = crate::tidy::linked_bytes(d);
                        bytes = bytes.saturating_sub(linked);
                    }
                }
                json!({ "key": k, "bytes": bytes, "linked": linked, "path": s(&p), "disk": storage::disk_info(&p) })
            })
            .collect::<Vec<Value>>()
    })
    .await?;
    let di = storage::disk_info(&root);
    let mut out = match storage::describe(&loc) {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    out.insert("free".into(), di["free"].clone());
    out.insert("size".into(), di["size"].clone());
    out.insert("parts".into(), Value::Array(parts));
    out.insert("job".into(), st.storage_move.current().unwrap_or(Value::Null));
    Ok(Json(Value::Object(out)))
}

async fn setup_info(State(st): State<AppState>) -> Res {
    let loc = st.store.locations();
    Ok(Json(storage::setup_info(&loc, &fsbrowse::roots())))
}

async fn setup_storage(State(st): State<AppState>, body: Bytes) -> Res {
    let input = parse(&body);
    let cur = st.store.locations();
    let loc = storage::first_setup(&input, &cur)?;
    st.store.activate(loc.clone());
    st.store.persist_token();
    crate::upgrade::mark_fresh(&st.store, VERSION);
    vault_init(&st);
    // Pemasangan pertama: layar "Instalasi tahap 2" (alat dasar + mesin) muncul setelah ini.
    let _ = st.store.save_settings(&json!({ "provision": { "pending": true, "done": false } }));
    Ok(Json(json!({ "ok": true, "storage": storage::describe(&loc) })))
}

async fn fs_mkdir(body: Bytes) -> Res {
    let b = parse(&body);
    let parent = resolve(b["parent"].as_str().unwrap_or(""));
    let name = b["name"].as_str().unwrap_or("").trim().to_string();
    let bad_char = name.chars().any(|c| "\\/:*?\"<>|".contains(c));
    if name.is_empty() || bad_char || name == "." || name == ".." {
        return Err(ApiError::bad("Nama folder tidak valid."));
    }
    let dir = parent.join(&name);
    std::fs::create_dir_all(&dir)?;
    Ok(Json(json!({ "path": s(&dir) })))
}

async fn fs_browse(Query(q): Query<HashMap<String, String>>) -> Res {
    let p = q.get("path").cloned().unwrap_or_default();
    let exts = q.get("ext").map(String::as_str).unwrap_or("gguf");
    Ok(Json(fsbrowse::browse(&p, &exts.split(',').collect::<Vec<_>>())?))
}

async fn comfy_status(State(st): State<AppState>) -> Res {
    Ok(Json(crate::comfy::status(&st.store).await?))
}

async fn comfy_action(State(st): State<AppState>, Path(action): Path<String>, body: Bytes) -> Res {
    Ok(Json(crate::comfy::action(&st, &action, &parse(&body)).await?))
}

async fn open_dir(State(st): State<AppState>, body: Bytes) -> Res {
    let kind = parse(&body)["kind"].as_str().unwrap_or("home").to_string();
    let p = st.store.dir(&kind).ok_or_else(|| ApiError::bad("Jenis folder tidak dikenal."))?;
    std::fs::create_dir_all(&p)?;
    open_target(s(&p)).await?;
    Ok(Json(json!({ "ok": true })))
}

async fn open_home(State(st): State<AppState>) -> Res {
    let p = st.store.root().ok_or_else(|| ApiError::bad("Pilih lokasi penyimpanan dulu."))?;
    open_target(s(&p)).await?;
    Ok(Json(json!({ "ok": true })))
}

/// SSE global: "hello" + kejadian dari bus (engine, job, ...).
async fn events(State(st): State<AppState>) -> Response {
    let rx = st.bus.subscribe();
    let hello = futures_util::stream::once(async { Ok::<Event, Infallible>(Event::default().event("hello").data(r#"{"ok":true}"#)) });
    let live = BroadcastStream::new(rx).filter_map(|r| async move {
        r.ok().map(|(name, data)| Ok::<Event, Infallible>(Event::default().event(name).data(data.to_string())))
    });
    Sse::new(hello.chain(live)).keep_alive(KeepAlive::new().interval(Duration::from_secs(20)).text("hb")).into_response()
}

// ---------------------------------------------------------------- pembaruan (GitHub Releases)

fn upd_err(status: StatusCode, f: updater::Fail) -> ApiError {
    ApiError::new(status, f.message).with_extra("detail", json!(f.detail)).with_extra("hint", json!(f.hint))
}

async fn update_check() -> Res {
    updater::check().await.map(Json).map_err(|f| upd_err(StatusCode::BAD_GATEWAY, f))
}

/// Mulai pembaruan di latar belakang dan kembali segera; kemajuan dibaca lewat GET /api/update/status.
async fn update_apply(State(st): State<AppState>) -> Res {
    updater::start(st).map_err(|f| upd_err(StatusCode::BAD_REQUEST, f))?;
    Ok(Json(json!({ "ok": true, "started": true })))
}

async fn update_status() -> Res {
    Ok(Json(updater::status()))
}

async fn update_cancel() -> Res {
    Ok(Json(json!({ "ok": updater::cancel() })))
}

async fn update_last() -> Res {
    Ok(Json(updater::last()))
}

async fn update_last_dismiss() -> Res {
    updater::dismiss_last();
    Ok(Json(json!({ "ok": true })))
}

// ---------------------------------------------------------------- memori bersama

pub fn mem_file(dir: &FsPath, topic: &str) -> PathBuf {
    let mut out = String::new();
    let mut last_invalid = false;
    for ch in topic.to_lowercase().chars() {
        if ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_' || ch == '-' {
            out.push(ch);
            last_invalid = false;
        } else if !last_invalid {
            out.push('-');
            last_invalid = true;
        }
    }
    let t = out.strip_prefix('-').unwrap_or(&out);
    let t = t.strip_suffix('-').unwrap_or(t);
    let t = if t.is_empty() { "umum" } else { t };
    dir.join(format!("{t}.md"))
}

fn memory_dir(st: &AppState) -> Result<PathBuf, ApiError> {
    st.store.dir("memory").ok_or_else(|| ApiError::bad("Pilih lokasi penyimpanan dulu."))
}

async fn mem_list(State(st): State<AppState>) -> Res {
    let dir = memory_dir(&st)?;
    let mut out: Vec<Value> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(&dir) {
        let mut names: Vec<String> = rd
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(".md"))
            .collect();
        names.sort();
        for n in names {
            let text = std::fs::read_to_string(dir.join(&n)).unwrap_or_default();
            out.push(json!({ "topic": n.trim_end_matches(".md"), "text": text }));
        }
    }
    Ok(Json(Value::Array(out)))
}

async fn mem_put(State(st): State<AppState>, Path(topic): Path<String>, body: Bytes) -> Res {
    let dir = memory_dir(&st)?;
    std::fs::create_dir_all(&dir)?;
    let b = parse(&body);
    let text = match &b["text"] {
        Value::Null => String::new(),
        Value::String(t) => t.clone(),
        other => other.to_string(),
    };
    std::fs::write(mem_file(&dir, &topic), text)?;
    Ok(Json(json!({ "ok": true })))
}

async fn mem_delete(State(st): State<AppState>, Path(topic): Path<String>) -> Res {
    let dir = memory_dir(&st)?;
    let _ = std::fs::remove_file(mem_file(&dir, &topic));
    Ok(Json(json!({ "ok": true })))
}

// ---------------------------------------------------------------- berkas

async fn upload(State(st): State<AppState>, Query(q): Query<HashMap<String, String>>, body: Bytes) -> Res {
    let raw = q.get("name").map(String::as_str).unwrap_or("berkas");
    let base = raw.rsplit(['/', '\\']).next().unwrap_or("berkas");
    let mut name: String = base
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || "_.- ()".contains(c) { c } else { '_' })
        .collect();
    if name.is_empty() {
        name = "berkas".into();
    }
    let ws = st.store.dir("workspace").ok_or_else(|| ApiError::bad("Pilih lokasi penyimpanan dulu."))?;
    let dir = ws.join("unggahan");
    std::fs::create_dir_all(&dir)?;
    let mut dest = dir.join(&name);
    if dest.exists() {
        let ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        dest = dir.join(format!("{ms}-{name}"));
    }
    std::fs::write(&dest, &body)?;
    let final_name = dest.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or(name);
    Ok(Json(json!({ "path": s(&dest), "name": final_name, "size": body.len() })))
}

/// Rekaman video dari mode Live (webm/mp4): disimpan di <workspace>/rekaman, bisa diputar lewat /api/file dan dipakai fitur lain.
async fn rec_save(State(st): State<AppState>, Query(q): Query<HashMap<String, String>>, body: Bytes) -> Res {
    let raw = q.get("name").map(String::as_str).unwrap_or("rekaman");
    let base = raw.rsplit(['/', '\\']).next().unwrap_or("rekaman");
    let mut name: String = base.chars().map(|c| if c.is_ascii_alphanumeric() || "_.- ()".contains(c) { c } else { '_' }).collect();
    if name.is_empty() {
        name = "rekaman".into();
    }
    let low = name.to_lowercase();
    if !(low.ends_with(".webm") || low.ends_with(".mp4")) {
        name.push_str(".webm");
    }
    if body.is_empty() {
        return Err(ApiError::bad("Rekaman kosong."));
    }
    let dir = st.store.dir("workspace").ok_or_else(|| ApiError::bad("Pilih lokasi penyimpanan dulu."))?.join("rekaman");
    std::fs::create_dir_all(&dir)?;
    let mut dest = dir.join(&name);
    if dest.exists() {
        let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
        dest = dir.join(format!("{ms}-{name}"));
    }
    std::fs::write(&dest, &body)?;
    let final_name = dest.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or(name);
    Ok(Json(json!({ "path": s(&dest), "name": final_name, "size": body.len(), "dir": s(&dir) })))
}

async fn rec_list(State(st): State<AppState>) -> Res {
    let dir = st.store.dir("workspace").ok_or_else(|| ApiError::bad("Pilih lokasi penyimpanan dulu."))?.join("rekaman");
    let mut items: Vec<(u128, Value)> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for e in rd.flatten() {
            let p = e.path();
            let ext = p.extension().and_then(|x| x.to_str()).unwrap_or("").to_lowercase();
            if !p.is_file() || !(ext == "webm" || ext == "mp4") {
                continue;
            }
            let m = e.metadata().ok();
            let ts = m.as_ref().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis()).unwrap_or(0);
            items.push((ts, json!({ "name": e.file_name().to_string_lossy(), "path": s(&p), "size": m.map(|m| m.len()).unwrap_or(0), "ts": ts as u64 })));
        }
    }
    items.sort_by(|a, b| b.0.cmp(&a.0));
    Ok(Json(json!({ "dir": s(&dir), "items": items.into_iter().map(|x| x.1).collect::<Vec<_>>() })))
}

fn in_workspace(st: &AppState, p: &FsPath) -> bool {
    let settings = st.store.load_settings();
    let mut roots: Vec<PathBuf> = settings["workspaces"]
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_str).map(PathBuf::from).collect())
        .unwrap_or_default();
    roots.extend(st.store.locations().all_dirs());
    roots.iter().any(|r| storage::inside(p, r))
}

/// Folder yang boleh diunduh sebagai berkas hasil kerja: hanya folder kerja (bukan folder data/pengaturan NeVa).
pub(crate) fn in_download_roots(st: &AppState, p: &FsPath) -> bool {
    let settings = st.store.load_settings();
    let mut roots: Vec<PathBuf> = settings["workspaces"]
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_str).map(PathBuf::from).collect())
        .unwrap_or_default();
    if let Some(w) = st.store.locations().dir("workspace") {
        roots.push(w);
    }
    roots.iter().any(|r| storage::inside(p, r))
}

/// Unduh berkas hasil kerja (tipe apa pun) dari folder kerja; dipakai kartu `present_files` di chat.
async fn download_get(State(st): State<AppState>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> Response {
    let p = resolve(q.get("path").map(String::as_str).unwrap_or(""));
    if !in_download_roots(&st, &p) {
        return json_error(StatusCode::FORBIDDEN, "Di luar folder kerja yang diizinkan.");
    }
    match tokio::fs::metadata(&p).await {
        Ok(m) if m.is_file() => {}
        _ => return json_error(StatusCode::NOT_FOUND, "Tidak ada."),
    }
    let mime = mime_guess::from_path(&p).first_or_octet_stream().to_string();
    match crate::rangefile::serve(&p, &headers, &mime).await {
        Ok(mut res) => {
            let name: String = p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "berkas".into())
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_' { c } else { '_' })
                .collect();
            // `inline=1` hanya dihormati untuk PDF (panel samping menampilkannya di iframe); selain itu selalu diunduh.
            let pdf_inline = q.get("inline").map(String::as_str) == Some("1") && mime == "application/pdf";
            let disp = if pdf_inline { "inline".to_string() } else { format!("attachment; filename=\"{name}\"") };
            if let Ok(v) = HeaderValue::from_str(&disp) {
                res.headers_mut().insert(header::CONTENT_DISPOSITION, v);
            }
            let csp = if pdf_inline { "frame-ancestors 'self'" } else { "sandbox; default-src 'none'" };
            res.headers_mut().insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(csp));
            res
        }
        Err(e) => json_error(StatusCode::BAD_REQUEST, &e.to_string()),
    }
}

const PREVIEW_MAX_ENTRIES: usize = 2000;

/// Daftar isi folder atau arsip zip untuk panel samping.
fn list_entries(p: &FsPath) -> Result<Value, String> {
    let meta = std::fs::metadata(p).map_err(|_| "Tidak ada.".to_string())?;
    let mut out: Vec<Value> = Vec::new();
    let mut truncated = false;
    if meta.is_dir() {
        let mut stack = vec![p.to_path_buf()];
        while let Some(dir) = stack.pop() {
            let mut kids: Vec<std::fs::DirEntry> = std::fs::read_dir(&dir).map_err(|e| e.to_string())?.filter_map(Result::ok).collect();
            kids.sort_by_key(|e| e.file_name());
            for e in kids {
                if out.len() >= PREVIEW_MAX_ENTRIES {
                    truncated = true;
                    break;
                }
                let name = e.file_name().to_string_lossy().into_owned();
                if matches!(name.as_str(), "node_modules" | ".git" | "target" | "__pycache__") {
                    continue;
                }
                let path = e.path();
                let ft = match e.file_type() {
                    Ok(t) => t,
                    Err(_) => continue,
                };
                if ft.is_symlink() {
                    continue;
                }
                let rel = path.strip_prefix(p).map(|r| r.to_string_lossy().replace('\\', "/")).unwrap_or_else(|_| name.clone());
                if ft.is_dir() {
                    out.push(json!({ "name": rel, "dir": true, "size": 0 }));
                    stack.push(path);
                } else {
                    out.push(json!({ "name": rel, "dir": false, "size": e.metadata().map(|m| m.len()).unwrap_or(0) }));
                }
            }
            if truncated {
                break;
            }
        }
        return Ok(json!({ "kind": "dir", "entries": out, "truncated": truncated }));
    }
    let f = std::fs::File::open(p).map_err(|e| e.to_string())?;
    let mut z = zip::ZipArchive::new(f).map_err(|e| format!("Bukan arsip zip: {e}"))?;
    for i in 0..z.len() {
        if i >= PREVIEW_MAX_ENTRIES {
            truncated = true;
            break;
        }
        let e = z.by_index(i).map_err(|e| e.to_string())?;
        out.push(json!({ "name": e.name(), "dir": e.is_dir(), "size": e.size() }));
    }
    Ok(json!({ "kind": "zip", "entries": out, "truncated": truncated }))
}

/// Baca satu entri dari zip (dipotong `cap` byte).
fn read_zip_entry(p: &FsPath, entry: &str, cap: usize) -> Result<(Vec<u8>, String), String> {
    use std::io::Read;
    let f = std::fs::File::open(p).map_err(|e| e.to_string())?;
    let mut z = zip::ZipArchive::new(f).map_err(|e| format!("Bukan arsip zip: {e}"))?;
    let mut e = z.by_name(entry).map_err(|_| "Entri tidak ada di arsip.".to_string())?;
    if e.is_dir() {
        return Err("Ini folder.".into());
    }
    let mut buf: Vec<u8> = Vec::new();
    (&mut e).take(cap as u64).read_to_end(&mut buf).map_err(|e| e.to_string())?;
    let mime = mime_guess::from_path(entry).first_or_octet_stream().to_string();
    Ok((buf, mime))
}

async fn preview_list(State(st): State<AppState>, Query(q): Query<HashMap<String, String>>) -> Response {
    let p = resolve(q.get("path").map(String::as_str).unwrap_or(""));
    if !in_download_roots(&st, &p) {
        return json_error(StatusCode::FORBIDDEN, "Di luar folder kerja yang diizinkan.");
    }
    match tokio::task::spawn_blocking(move || list_entries(&p)).await {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err(e)) => json_error(StatusCode::BAD_REQUEST, &e),
        Err(e) => json_error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
}

async fn preview_zipentry(State(st): State<AppState>, Query(q): Query<HashMap<String, String>>) -> Response {
    let p = resolve(q.get("path").map(String::as_str).unwrap_or(""));
    if !in_download_roots(&st, &p) {
        return json_error(StatusCode::FORBIDDEN, "Di luar folder kerja yang diizinkan.");
    }
    let entry = q.get("entry").cloned().unwrap_or_default();
    let cap: usize = q.get("cap").and_then(|c| c.parse().ok()).unwrap_or(400_000).min(64_000_000);
    match tokio::task::spawn_blocking(move || read_zip_entry(&p, &entry, cap)).await {
        Ok(Ok((bytes, mime))) => {
            let mut res = Response::new(Body::from(bytes));
            let h = res.headers_mut();
            h.insert(header::CONTENT_TYPE, HeaderValue::from_str(&mime).unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream")));
            h.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static("sandbox; default-src 'none'"));
            res
        }
        Ok(Err(e)) => json_error(StatusCode::BAD_REQUEST, &e),
        Err(e) => json_error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
}

async fn file_get(State(st): State<AppState>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> Response {
    let p = resolve(q.get("path").map(String::as_str).unwrap_or(""));
    if !in_workspace(&st, &p) {
        return json_error(StatusCode::FORBIDDEN, "Di luar folder yang diizinkan.");
    }
    match tokio::fs::metadata(&p).await {
        Ok(m) if m.is_file() => {}
        _ => return json_error(StatusCode::NOT_FOUND, "Tidak ada."),
    }
    let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
    if !FILE_EXT.contains(&ext.as_str()) && ext != "pdf" {
        return json_error(StatusCode::UNSUPPORTED_MEDIA_TYPE, "Tipe tidak ditampilkan.");
    }
    // Mendukung header Range (206 Partial Content) seperti `res.sendFile`: audio/video besar bisa diputar dan di-seek.
    let mime = mime_guess::from_path(&p).first_or_octet_stream().to_string();
    match crate::rangefile::serve(&p, &headers, &mime).await {
        Ok(mut res) => {
            res.headers_mut().insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(FILE_CSP));
            res
        }
        Err(e) => json_error(StatusCode::BAD_REQUEST, &e.to_string()),
    }
}

// ---------------------------------------------------------------- statis + rute belum dipindah

async fn fallback(uri: Uri) -> Response {
    let path = uri.path();
    if path == "/api" || path.starts_with("/api/") {
        return ApiError::new(StatusCode::NOT_IMPLEMENTED, "Fitur ini belum dipindahkan ke versi Rust (lihat docs/PORTING.md).")
            .with_code("NOT_PORTED")
            .into_response();
    }
    let rel = path.trim_start_matches('/');
    let rel = if rel.is_empty() { "index.html" } else { rel };
    match Web::get(rel) {
        Some(file) => {
            let mime = mime_guess::from_path(rel).first_or_octet_stream().to_string();
            let mut res = Response::new(Body::from(file.data.into_owned()));
            let h = res.headers_mut();
            h.insert(
                header::CONTENT_TYPE,
                HeaderValue::from_str(&mime).unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream")),
            );
            h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
            res
        }
        None => (StatusCode::NOT_FOUND, "Tidak ada.").into_response(),
    }
}

// ---------------------------------------------------------------- chat

type ResR = Result<Response, ApiError>;

fn chats_dir(st: &AppState) -> Result<PathBuf, ApiError> {
    st.store.dir("chats").ok_or_else(|| ApiError::bad("Pilih lokasi penyimpanan dulu."))
}

fn models_dir(st: &AppState) -> Result<PathBuf, ApiError> {
    st.store.dir("models").ok_or_else(|| ApiError::bad("Pilih lokasi penyimpanan dulu."))
}

fn not_found(msg: &str) -> ApiError {
    ApiError::new(StatusCode::NOT_FOUND, msg)
}

fn accepted(v: Value) -> Response {
    (StatusCode::ACCEPTED, Json(v)).into_response()
}

async fn chats_list(State(st): State<AppState>) -> Res {
    Ok(Json(Value::Array(store::list_chats(&chats_dir(&st)?))))
}

async fn chats_search(State(st): State<AppState>, Query(q): Query<HashMap<String, String>>) -> Res {
    let needle = q.get("q").cloned().unwrap_or_default();
    Ok(Json(Value::Array(store::search_chats(&chats_dir(&st)?, &needle))))
}

async fn chats_create(State(st): State<AppState>, body: Bytes) -> Res {
    let b = parse(&body);
    let settings = st.store.load_settings();
    let model_id = match b["modelId"].as_str().filter(|m| !m.is_empty()) {
        Some(m) => json!(m),
        None => settings["activeModel"].clone(),
    };
    let cwd = match b["cwd"].as_str().filter(|c| !c.is_empty()) {
        Some(c) => json!(c),
        None => settings["workspaces"][0].clone(),
    };
    Ok(Json(store::create_chat(&chats_dir(&st)?, model_id, cwd)))
}

async fn chat_get(State(st): State<AppState>, Path(id): Path<String>) -> Res {
    let mut c = store::get_chat(&chats_dir(&st)?, &id).ok_or_else(|| not_found("Tidak ada."))?;
    c["run"] = st
        .runs
        .get(&id)
        .filter(|r| r.state() != "finished")
        .map(|r| json!({ "state": r.state(), "seq": r.seq() }))
        .unwrap_or(Value::Null);
    strip_vers(&mut c);
    Ok(Json(c))
}

async fn chat_patch(State(st): State<AppState>, Path(id): Path<String>, body: Bytes) -> Res {
    let dir = chats_dir(&st)?;
    let mut c = store::get_chat(&dir, &id).ok_or_else(|| not_found("Tidak ada."))?;
    let b = parse(&body);
    for k in ["title", "pinned", "modelId", "cwd"] {
        if let Some(v) = b.get(k) {
            c[k] = v.clone();
        }
    }
    store::save(&dir, &mut c)?;
    vault_sync(&st, &c);
    strip_vers(&mut c);
    Ok(Json(c))
}

async fn chat_delete(State(st): State<AppState>, Path(id): Path<String>) -> Res {
    st.runs.stop(&id);
    if let Some(v) = st.store.dir("vault") {
        vault::remove_chat(&v, &id);
    }
    let ok = store::delete_chat(&chats_dir(&st)?, &id);
    Ok(Json(json!({ "ok": ok })))
}

fn opt_str(v: &Value) -> Option<String> {
    v.as_str().map(String::from)
}

async fn chat_run(State(st): State<AppState>, Path(id): Path<String>, body: Bytes) -> ResR {
    let b = parse(&body);
    let out = runs::start_run(
        &st,
        &id,
        runs::StartArgs { text: opt_str(&b["text"]), model_id: opt_str(&b["modelId"]), cwd: opt_str(&b["cwd"]), mode: opt_str(&b["mode"]), skills: str_list(&b["skills"]), images: str_list(&b["images"]), source: opt_str(&b["source"]) },
    )?;
    Ok(accepted(out))
}

fn str_list(v: &Value) -> Option<Vec<String>> {
    v.as_array().map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect())
}

fn ensure_idle(st: &AppState, id: &str) -> Result<(), ApiError> {
    if let Some(r) = st.runs.get(id) {
        if r.state() != "finished" {
            return Err(ApiError::bad("Percakapan ini sedang dijawab.").with_code("BUSY"));
        }
    }
    Ok(())
}

// ---- versi pesan (cabang), seperti edit di Claude -------------------------------------------
// Pesan pengguna di titik cabang menyimpan `vers: { all: [ujung0, ujung1, ...], i: aktif }`.
// Tiap "ujung" adalah daftar pesan dari pesan pengguna itu sampai akhir percakapan.
// Ujung aktif ada di `messages` (salinannya di `all[i]` baru disegarkan saat berpindah/bercabang).

fn take_vers(m: &mut Value) -> (Vec<Value>, usize) {
    match m.as_object_mut().and_then(|o| o.remove("vers")) {
        Some(v) => (v["all"].as_array().cloned().unwrap_or_default(), v["i"].as_u64().unwrap_or(0) as usize),
        None => (Vec::new(), 0),
    }
}

/// Untuk layar: buang isi versi lama, sisakan `ver: { n, i }` pada pesan yang punya lebih dari satu versi.
fn strip_vers(c: &mut Value) {
    if let Some(a) = c["messages"].as_array_mut() {
        for m in a.iter_mut() {
            if let Some(v) = m.as_object_mut().and_then(|o| o.remove("vers")) {
                let n = v["all"].as_array().map(|x| x.len()).unwrap_or(0);
                if n > 1 {
                    m["ver"] = json!({ "n": n, "i": v["i"].as_u64().unwrap_or(0) });
                }
            }
        }
    }
}

fn user_pos(c: &Value, mid: Option<&str>) -> Result<usize, ApiError> {
    let a = c["messages"].as_array().ok_or_else(|| not_found("Tidak ada."))?;
    let is_user = |m: &Value| m["role"].as_str() == Some("user");
    let found = match mid {
        Some(mid) => a.iter().position(|m| m["id"].as_str() == Some(mid) && is_user(m)),
        None => a.iter().rposition(|m| is_user(m)),
    };
    found.ok_or_else(|| not_found("Pesan tidak ditemukan."))
}

/// Simpan ujung percakapan (dari pesan pengguna ke-`pos`) sebagai versi lama, lalu mulai versi baru
/// berisi satu pesan pengguna: salinan pesan itu, atau `text` bila diedit.
fn branch_at(c: &mut Value, pos: usize, text: Option<&str>) -> Result<(), ApiError> {
    let a = c["messages"].as_array_mut().ok_or_else(|| not_found("Tidak ada."))?;
    if pos >= a.len() {
        return Err(not_found("Pesan tidak ditemukan."));
    }
    let mut tail: Vec<Value> = a.split_off(pos);
    let (mut all, idx) = take_vers(&mut tail[0]);
    if all.len() <= idx {
        all.resize(idx + 1, Value::Null);
    }
    let mut nm = tail[0].clone();
    all[idx] = Value::Array(tail);
    nm["id"] = json!(store::uid("m_"));
    nm["ts"] = json!(store::now_ms());
    if let Some(t) = text {
        nm["content"] = json!(t);
        if let Some(o) = nm.as_object_mut() {
            o.remove("images");
        }
    }
    all.push(Value::Array(vec![nm.clone()]));
    nm["vers"] = json!({ "all": all.clone(), "i": all.len() - 1 });
    a.push(nm);
    Ok(())
}

/// Ulangi jawaban. Tanpa `messageId`: dari pesan pengguna terakhir. Jawaban lama tetap tersimpan sebagai versi sebelumnya.
async fn chat_retry(State(st): State<AppState>, Path(id): Path<String>, body: Bytes) -> ResR {
    let dir = chats_dir(&st)?;
    ensure_idle(&st, &id)?;
    let mut c = store::get_chat(&dir, &id).ok_or_else(|| not_found("Tidak ada."))?;
    let b = parse(&body);
    let pos = user_pos(&c, b["messageId"].as_str())?;
    branch_at(&mut c, pos, None)?;
    store::save(&dir, &mut c)?;
    let out = runs::start_run(&st, &id, runs::StartArgs { model_id: opt_str(&b["modelId"]), ..Default::default() })?;
    Ok(accepted(out))
}

/// Edit pesan pengguna: versi lama (beserta jawabannya) disimpan, teks baru dijalankan sebagai versi baru.
async fn chat_edit(State(st): State<AppState>, Path(id): Path<String>, body: Bytes) -> ResR {
    let dir = chats_dir(&st)?;
    ensure_idle(&st, &id)?;
    let b = parse(&body);
    let text = b["text"].as_str().unwrap_or("").trim().to_string();
    if text.is_empty() {
        return Err(ApiError::bad("Pesan tidak boleh kosong."));
    }
    let mut c = store::get_chat(&dir, &id).ok_or_else(|| not_found("Tidak ada."))?;
    let pos = user_pos(&c, Some(b["messageId"].as_str().unwrap_or("")))?;
    branch_at(&mut c, pos, Some(&text))?;
    store::save(&dir, &mut c)?;
    let out = runs::start_run(&st, &id, runs::StartArgs { model_id: opt_str(&b["modelId"]), ..Default::default() })?;
    Ok(accepted(out))
}

/// Pindah ke versi lain dari sebuah pesan pengguna: { messageId, to }.
async fn chat_version(State(st): State<AppState>, Path(id): Path<String>, body: Bytes) -> Res {
    let dir = chats_dir(&st)?;
    ensure_idle(&st, &id)?;
    let mut c = store::get_chat(&dir, &id).ok_or_else(|| not_found("Tidak ada."))?;
    let b = parse(&body);
    let pos = user_pos(&c, Some(b["messageId"].as_str().unwrap_or("")))?;
    let to = b["to"].as_u64().unwrap_or(u64::MAX) as usize;
    let a = c["messages"].as_array_mut().ok_or_else(|| not_found("Tidak ada."))?;
    let mut tail: Vec<Value> = a.split_off(pos);
    let (mut all, idx) = take_vers(&mut tail[0]);
    if to >= all.len() || all.len() < 2 {
        return Err(ApiError::bad("Versi tidak ada."));
    }
    if idx < all.len() {
        all[idx] = Value::Array(tail);
    }
    let mut next: Vec<Value> = all[to].as_array().cloned().unwrap_or_default();
    if next.is_empty() {
        return Err(ApiError::bad("Versi tidak ada."));
    }
    next[0]["vers"] = json!({ "all": all, "i": to });
    a.extend(next);
    store::save(&dir, &mut c)?;
    strip_vers(&mut c);
    Ok(Json(c))
}

async fn chat_stop(State(st): State<AppState>, Path(id): Path<String>) -> Res {
    Ok(Json(json!({ "ok": st.runs.stop(&id) })))
}

async fn chat_approve(State(st): State<AppState>, Path(id): Path<String>, body: Bytes) -> Res {
    let b = parse(&body);
    let ok = st.runs.answer(&id, b["id"].as_str().unwrap_or(""), b["decision"].as_str().unwrap_or("deny"));
    Ok(Json(json!({ "ok": ok })))
}

// ---- ruang aman: laporan hasil kerja -> setujui (terapkan) atau tolak (beri alasan) ----------------

fn pending_review(st: &AppState, id: &str) -> Result<(PathBuf, Value, Value), ApiError> {
    ensure_idle(st, id)?;
    let dir = chats_dir(st)?;
    let c = store::get_chat(&dir, id).ok_or_else(|| not_found("Percakapan tidak ditemukan."))?;
    let rv = c["review"].clone();
    if rv["status"].as_str() != Some("pending") {
        return Err(ApiError::bad("Tidak ada laporan yang menunggu persetujuan.").with_code("NO_REVIEW"));
    }
    Ok((dir, c, rv))
}

/// Setuju: salin berkas dari staging ke folder tujuan (yang ditimpa dicadangkan), kosongkan staging, serahkan hasilnya sebagai kartu berkas.
async fn review_approve(State(st): State<AppState>, Path(id): Path<String>) -> Res {
    let (dir, mut c, mut rv) = pending_review(&st, &id)?;
    let sb = sandbox::Sandbox::from_review(&rv).ok_or_else(|| ApiError::bad("Data laporan rusak; minta NeVa mengerjakan ulang."))?;
    let files: Vec<String> = rv["files"].as_array().into_iter().flatten().filter_map(|f| f["path"].as_str().map(String::from)).collect();
    // Laporan membatasi daftar; terapkan semua berkas yang berubah, bukan hanya yang tampil.
    let files = if rv["more"].as_u64().unwrap_or(0) > 0 {
        match sandbox::build_report(&sb, 0) {
            Some(full) => full["files"].as_array().into_iter().flatten().filter_map(|f| f["path"].as_str().map(String::from)).collect(),
            None => files,
        }
    } else {
        files
    };
    let base = sandbox::staging_base(st.store.locations().dir("workspace").as_deref());
    let backup = base.join("_backup").join(&id).join(store::now_ms().to_string());
    let sb2 = sb.clone();
    let applied = tokio::task::spawn_blocking(move || sandbox::apply(&sb2, &backup, &files))
        .await
        .map_err(|e| ApiError::bad(e.to_string()))?
        .map_err(ApiError::bad)?;
    let entries = sandbox::deliver_entries(&sb, &applied);
    sb.cleanup();
    rv["status"] = json!("approved");
    rv["appliedAt"] = json!(store::now_ms());
    rv["applied"] = json!(applied.len());
    c["review"] = rv;
    let target = sb.target.display().to_string();
    if let Some(a) = c["messages"].as_array_mut() {
        a.push(json!({
            "id": store::uid("m_"),
            "role": "assistant",
            "content": format!("Hasil disetujui: {} berkas diterapkan ke `{}`. Berkas lama yang tertimpa dicadangkan.", applied.len(), target),
            "toolCalls": [{
                "id": store::uid("t_"), "name": "present_files", "args": "{}", "status": "done",
                "result": { "text": format!("{} berkas diserahkan ke pengguna.", entries.len()), "isError": false, "files": entries, "ms": 0 }
            }],
            "ts": store::now_ms(),
        }));
    }
    store::save(&dir, &mut c).map_err(|e| ApiError::bad(e.to_string()))?;
    Ok(Json(json!({ "ok": true, "applied": applied.len(), "target": target })))
}

/// Tolak: simpan alasan, lalu jalankan giliran baru yang memperbaiki staging yang sama ("fix") atau mengulang dari awal ("redo").
async fn review_reject(State(st): State<AppState>, Path(id): Path<String>, body: Bytes) -> ResR {
    let b = parse(&body);
    let (dir, mut c, mut rv) = pending_review(&st, &id)?;
    let note = b["note"].as_str().unwrap_or("").trim().chars().take(4000).collect::<String>();
    let redo = b["mode"].as_str() == Some("redo");
    if redo {
        if let Some(sb) = sandbox::Sandbox::from_review(&rv) {
            sb.cleanup();
        }
    }
    rv["status"] = json!("rejected");
    rv["note"] = json!(note);
    rv["redo"] = json!(redo);
    c["review"] = rv;
    store::save(&dir, &mut c).map_err(|e| ApiError::bad(e.to_string()))?;
    let why = if note.is_empty() { "Tidak ada alasan tertulis; tanyakan dulu bagian mana yang perlu diubah.".to_string() } else { format!("Alasan: {note}") };
    let text = if redo {
        format!("Hasil di ruang aman kutolak. {why}\n\nKerjakan ulang dari awal sesuai alasan itu.")
    } else {
        format!("Hasil di ruang aman kutolak. {why}\n\nPerbaiki hasil yang sudah ada di staging sesuai alasan itu; jangan membuat ulang semuanya.")
    };
    let out = runs::start_run(&st, &id, runs::StartArgs { text: Some(text), model_id: opt_str(&b["modelId"]), ..Default::default() })?;
    Ok(accepted(out))
}

async fn chat_events(State(st): State<AppState>, Path(id): Path<String>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> Response {
    let last: u64 = headers
        .get("last-event-id")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse().ok())
        .or_else(|| q.get("last").and_then(|v| v.parse().ok()))
        .unwrap_or(0);
    let Some(run) = st.runs.get(&id) else {
        let none = futures_util::stream::once(async { Ok::<Event, Infallible>(Event::default().event("none").data("{}")) });
        return Sse::new(none).into_response();
    };
    let (replay, rx) = run.subscribe(last);
    let top = replay.last().and_then(|e| e["seq"].as_u64()).unwrap_or(last);
    let to_ev = |e: Value| -> Result<Event, Infallible> {
        Ok(Event::default().id(e["seq"].to_string()).event("ev").data(e.to_string()))
    };
    let replay_s = futures_util::stream::iter(replay.into_iter().map(to_ev));
    let live = BroadcastStream::new(rx).filter_map(move |r| async move {
        match r {
            Ok(e) if e["seq"].as_u64().unwrap_or(0) > top => Some(to_ev(e)),
            _ => None,
        }
    });
    Sse::new(replay_s.chain(live)).keep_alive(KeepAlive::new().interval(Duration::from_secs(15)).text("hb")).into_response()
}

// ---------------------------------------------------------------- model + mesin

async fn models_inspect_local(State(st): State<AppState>, body: Bytes) -> Res {
    let b = parse(&body);
    let mdir = models_dir(&st)?;
    let mut info = models::inspect_local(b["path"].as_str().unwrap_or(""))?;
    let size = info["size"].as_u64().unwrap_or(0);
    let first = info["parts"][0]["path"].as_str().unwrap_or("").to_string();
    let same = resolve(&first).components().next() == resolve(&mdir).components().next();
    info["sizePretty"] = json!(models::pretty_size(size));
    info["freeBytes"] = json!(storage::disk_free(&mdir));
    info["suggestedName"] = info["name"].clone();
    info["sameVolume"] = json!(same);
    Ok(Json(info))
}

fn cont_of(st: &AppState, b: &Value) -> Option<(String, String)> {
    let cid = b["continuation"]["chatId"].as_str()?;
    let dir = st.store.dir("chats")?;
    store::get_chat(&dir, cid)?;
    Some((cid.to_string(), b["continuation"]["text"].as_str().unwrap_or("").to_string()))
}

fn set_pending(st: &AppState, cont: &Option<(String, String)>, job: &Value) {
    if let (Some((cid, text)), Some(dir)) = (cont, st.store.dir("chats")) {
        if let Some(mut c) = store::get_chat(&dir, cid) {
            c["pending"] = json!({ "text": text, "jobId": job["id"], "ts": store::now_ms() });
            let _ = store::save(&dir, &mut c);
        }
    }
}

fn base_name(p: &str) -> String {
    FsPath::new(p).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn duplicate_of(mdir: &FsPath, names: &[String], repo: Option<&str>) -> Option<Value> {
    registry::list(mdir).into_iter().find(|m| {
        m["source"].as_str() == Some("local")
            && (repo.is_none() || m["repo"].as_str() == repo)
            && m["files"].as_array().into_iter().flatten().filter_map(Value::as_str).any(|f| names.contains(&base_name(f)))
    })
}

async fn models_import_local(State(st): State<AppState>, body: Bytes) -> Res {
    let b = parse(&body);
    let mdir = models_dir(&st)?;
    let info = models::inspect_local(b["path"].as_str().unwrap_or(""))?;
    if info["complete"].as_bool() != Some(true) {
        let miss: Vec<&str> = info["missing"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        return Err(ApiError::bad(format!("Pecahan model tidak lengkap, kurang: {}", miss.join(", "))));
    }
    let via = crate::ollama::pick_via(&st.store.load_settings(), b["via"].as_str());
    let names: Vec<String> = info["parts"].as_array().into_iter().flatten().filter_map(|p| p["path"].as_str()).map(base_name).collect();
    if b["force"].as_bool() != Some(true) {
        if let Some(dup) = duplicate_of(&mdir, &names, None) {
            return Err(ApiError::bad(format!("Model dengan berkas yang sama sudah terpasang sebagai \"{}\".", dup["name"].as_str().unwrap_or(""))).with_code("DUPLICATE"));
        }
    }
    let mode = match b["mode"].as_str() {
        Some(m @ ("link" | "copy" | "move")) => m.to_string(),
        _ if via == "ollama" => "link".to_string(),
        _ => "copy".to_string(),
    };
    let cont = cont_of(&st, &b);
    // Proyektor gambar (mmproj) pilihan pengguna — wajib berkas GGUF yang ada, dan bukan model utamanya sendiri.
    let mmproj: Option<(String, u64)> = match b["mmproj"].as_str().map(str::trim).filter(|x| !x.is_empty()) {
        None => None,
        Some(p) => {
            let abs = resolve(p);
            let md = std::fs::metadata(&abs).map_err(|_| ApiError::bad(format!("Berkas mmproj tidak ditemukan: {}", abs.display())))?;
            if !md.is_file() || !abs.to_string_lossy().to_lowercase().ends_with(".gguf") {
                return Err(ApiError::bad("Berkas mmproj harus berupa file .gguf."));
            }
            let mut head = [0u8; 4];
            let ok = std::fs::File::open(&abs).and_then(|mut f| std::io::Read::read_exact(&mut f, &mut head)).is_ok() && &head == b"GGUF";
            if !ok {
                return Err(ApiError::bad("Berkas mmproj bukan GGUF yang valid (header \"GGUF\" tidak ada)."));
            }
            if names.contains(&base_name(&abs.to_string_lossy())) {
                return Err(ApiError::bad("Berkas mmproj sama dengan berkas modelnya."));
            }
            Some((s(&abs), md.len()))
        }
    };
    let job = jobs::create_local_job(
        &st,
        &info,
        jobs::LocalOpts {
            name: opt_str(&b["name"]),
            mode,
            ctx: b["ctx"].as_u64(),
            gpu_layers: b["gpuLayers"].as_i64(),
            make_active: b["makeActive"].as_bool() != Some(false),
            continuation: cont.clone(),
            via: via.to_string(),
            mmproj,
        },
    )?;
    set_pending(&st, &cont, &job);
    Ok(Json(job))
}

async fn models_inspect(State(st): State<AppState>, body: Bytes) -> Res {
    let b = parse(&body);
    let token = st.store.load_settings()["hfToken"].as_str().unwrap_or("").to_string();
    let plan = hf::plan_from_input(b["input"].as_str().unwrap_or(""), &token, b["quant"].as_str()).await?;
    let free = st.store.dir("models").and_then(|d| storage::disk_free(&d));
    let variants: Vec<Value> = plan.variants.iter().map(|v| hf::variant_json(v, plan.repo.as_deref())).collect();
    Ok(Json(json!({
        "source": plan.source, "repo": plan.repo, "rev": plan.rev, "needsPick": plan.needs_pick, "freeBytes": free,
        "variants": variants, "chosenKey": plan.chosen.as_ref().map(|c| c.key.clone()), "hasMmproj": !plan.mmproj.is_empty(),
    })))
}

async fn models_install(State(st): State<AppState>, body: Bytes) -> Res {
    let b = parse(&body);
    let mdir = models_dir(&st)?;
    let token = st.store.load_settings()["hfToken"].as_str().unwrap_or("").to_string();
    let plan = hf::plan_from_input(b["input"].as_str().unwrap_or(""), &token, None).await?;
    let v = plan
        .variants
        .iter()
        .find(|x| Some(x.key.as_str()) == b["variantKey"].as_str())
        .cloned()
        .or_else(|| plan.chosen.clone())
        .ok_or_else(|| ApiError::bad("Pilih salah satu varian/kuantisasi dulu."))?;
    if !v.complete {
        return Err(ApiError::bad("Berkas pecahan model tidak lengkap di repo ini."));
    }
    let via = crate::ollama::pick_via(&st.store.load_settings(), b["via"].as_str());
    let names: Vec<String> = v.files.iter().map(|f| base_name(&f.path)).collect();
    if b["force"].as_bool() != Some(true) {
        if let Some(dup) = duplicate_of(&mdir, &names, plan.repo.as_deref()) {
            return Err(ApiError::bad(format!("Model ini sudah terpasang sebagai \"{}\".", dup["name"].as_str().unwrap_or(""))).with_code("DUPLICATE"));
        }
    }
    let cont = cont_of(&st, &b);
    let mmproj = if b["withMmproj"].as_bool() == Some(true) { plan.mmproj.first().cloned() } else { None };
    let job = jobs::create_model_job(
        &st,
        &v,
        jobs::ModelOpts {
            name: opt_str(&b["name"]),
            repo: plan.repo.clone(),
            ctx: b["ctx"].as_u64(),
            gpu_layers: b["gpuLayers"].as_i64(),
            make_active: b["makeActive"].as_bool() != Some(false),
            mmproj,
            continuation: cont.clone(),
            via: via.to_string(),
        },
    )?;
    set_pending(&st, &cont, &job);
    Ok(Json(job))
}

async fn models_patch(State(st): State<AppState>, Path(id): Path<String>, body: Bytes) -> Res {
    let mdir = models_dir(&st)?;
    let b = parse(&body);
    let mut patch = serde_json::Map::new();
    for k in ["name", "ctx", "gpuLayers", "extraArgs"] {
        if let Some(v) = b.get(k) {
            patch.insert(k.to_string(), v.clone());
        }
    }
    // Model API: ID model, alamat, dan kunci (kunci kosong = tidak diubah). Alamat/kunci baru diperiksa dulu.
    if let Some(cur) = registry::get(&mdir, &id).filter(|c| c["source"].as_str() == Some("openai")) {
        if let Some(v) = b["apiName"].as_str().map(str::trim).filter(|v| !v.is_empty()) {
            patch.insert("apiName".into(), json!(v));
        }
        if let Some(v) = b["baseUrl"].as_str().map(str::trim).filter(|v| !v.is_empty()) {
            patch.insert("baseUrl".into(), json!(crate::apimodels::clean_base(v)?));
        }
        if let Some(v) = b["apiKey"].as_str().map(str::trim).filter(|v| !v.is_empty()) {
            patch.insert("apiKey".into(), json!(v));
        }
        if b["clearKey"].as_bool() == Some(true) {
            patch.insert("apiKey".into(), Value::Null);
        }
        if b.get("ctx").is_some() {
            patch.insert("ctxSet".into(), json!(true)); // pengguna menentukan sendiri: jangan diganti nilai bawaan API
        }
        let new_url = patch.get("baseUrl").and_then(Value::as_str).map(String::from);
        let new_key = patch.get("apiKey").and_then(Value::as_str).map(String::from);
        if new_url.is_some() || new_key.is_some() {
            let g = st.store.load_settings();
            let eff = new_url.clone().or_else(|| cur["baseUrl"].as_str().filter(|x| !x.is_empty()).map(String::from)).unwrap_or_else(|| g["engine"]["openaiUrl"].as_str().unwrap_or("").to_string());
            let key = new_key.clone().or_else(|| cur["apiKey"].as_str().map(String::from)).unwrap_or_else(|| g["engine"]["openaiKey"].as_str().unwrap_or("").to_string());
            crate::apimodels::gate_api(&crate::apimodels::clean_base(&eff)?, !key.is_empty(), b["force"].as_bool() == Some(true))?;
        }
    }
    if let Some(v) = b.get("via") {
        if !matches!(v.as_str(), Some("llama.cpp" | "ollama")) {
            return Err(ApiError::bad("Mesin tidak valid."));
        }
        patch.insert("via".into(), v.clone());
    }
    let affects = ["ctx", "gpuLayers", "extraArgs", "via"].iter().any(|k| patch.contains_key(*k));
    let m = registry::update(&mdir, &id, &Value::Object(patch))?.ok_or_else(|| not_found("Model tidak ada."))?;
    if affects && st.llama.model_id().as_deref() == Some(id.as_str()) {
        st.llama.stop().await;
    }
    let settings = st.store.load_settings();
    let loaded = models::via_of(&m, &settings) == "llama.cpp" && st.llama.is_ready(&id);
    Ok(Json(models::public_model(&m, &settings, loaded)))
}

/// Pemakaian token per hari dan per model (halaman Token). Model yang tidak ada lagi di daftar ditandai `removed`.
async fn usage_get(State(st): State<AppState>) -> Res {
    let Some(root) = st.store.root() else { return Ok(Json(json!({ "days": [], "models": [] }))) };
    let settings = st.store.load_settings();
    let live: HashMap<String, bool> = st
        .store
        .dir("models")
        .map(|d| registry::list(&d))
        .unwrap_or_default()
        .iter()
        .filter_map(|m| {
            let id = m["id"].as_str()?.to_string();
            let missing = models::public_model(m, &settings, false)["missing"].as_bool().unwrap_or(false);
            Some((id, missing))
        })
        .collect();
    Ok(Json(crate::usage::summary(&root, &live)))
}

async fn models_delete(State(st): State<AppState>, Path(id): Path<String>, Query(q): Query<HashMap<String, String>>) -> Res {
    let mdir = models_dir(&st)?;
    if st.llama.model_id().as_deref() == Some(id.as_str()) {
        st.llama.stop().await;
    }
    let del_files = q.get("files").map(String::as_str) != Some("0");
    if registry::get(&mdir, &id).map(|m| m["source"].as_str() == Some("local")).unwrap_or(false) {
        // salinan/tautan model ini di Ollama NeVa ikut dibuang (dulu tertinggal puluhan GB)
        crate::tidy::drop_model(&st, &id).await;
    }
    let extra: Vec<PathBuf> = if del_files { st.store.dir("ollamaGguf").into_iter().collect() } else { Vec::new() };
    let (ok, locked) = registry::remove_report(&mdir, &id, del_files, &extra);
    if st.store.load_settings()["activeModel"].as_str() == Some(id.as_str()) {
        let next = registry::list(&mdir).first().map(|m| m["id"].clone()).unwrap_or(Value::Null);
        st.store.save_settings(&json!({ "activeModel": next }))?;
    }
    Ok(Json(json!({ "ok": ok, "locked": locked })))
}

/// Hapus model sebagai job (proses terlihat di halaman Tambah & unduhan). `?files=0` = hanya dari daftar.
async fn models_uninstall(State(st): State<AppState>, Path(id): Path<String>, Query(q): Query<HashMap<String, String>>) -> Res {
    Ok(Json(jobs::create_uninstall_job(&st, &id, q.get("files").map(String::as_str) != Some("0"), q.get("save").map(String::as_str) == Some("1"))?))
}

/// Ekstrak model Ollama menjadi berkas .gguf di folder khusus (`_ekstrak`), sebagai job dengan kemajuan.
async fn models_extract(State(st): State<AppState>, Path(id): Path<String>) -> Res {
    Ok(Json(jobs::create_extract_job(&st, &id)?))
}

async fn models_activate(State(st): State<AppState>, Path(id): Path<String>) -> Res {
    if registry::get(&models_dir(&st)?, &id).is_none() {
        return Err(not_found("Model tidak ada."));
    }
    st.store.save_settings(&json!({ "activeModel": id }))?;
    Ok(Json(json!({ "ok": true })))
}

async fn models_load(State(st): State<AppState>, Path(id): Path<String>) -> Res {
    let m = registry::get(&models_dir(&st)?, &id).ok_or_else(|| not_found("Model tidak ada."))?;
    let settings = st.store.load_settings();
    let loc = st.store.locations();
    let bin = engine::find_binary(&settings, &loc.app_root, loc.dir("engine").as_deref());
    let nop = |_: &str| {};
    if models::via_of(&m, &settings) == "ollama" {
        st.ollama.prepare(&st, &m, &nop).await?;
        return Ok(Json(json!({ "ok": true })));
    }
    st.ollama.release(&settings).await;
    match st.llama.ensure(&m, &settings, bin, &nop).await {
        Ok(_) => Ok(Json(json!({ "ok": true }))),
        Err(e) if e == engine::MISSING => Err(ApiError::bad("Mesin llama.cpp tidak ditemukan. Pasang ulang NeVa Agents atau isi lokasi llama-server di Pengaturan → Mesin.")),
        Err(e) => Err(ApiError::bad(e)),
    }
}

async fn engine_unload(State(st): State<AppState>) -> Res {
    st.llama.stop().await;
    st.ollama.release(&st.store.load_settings()).await;
    Ok(Json(json!({ "ok": true })))
}

async fn open_models_dir(State(st): State<AppState>, body: Bytes) -> Res {
    let which = parse(&body)["which"].as_str().unwrap_or("").to_string();
    let dir = if which == "ollama" {
        st.store.dir("ollamaGguf")
    } else if which == "ekstrak" {
        st.store.dir("models").map(|d| d.join(jobs::EXTRACT_DIR))
    } else {
        st.store.dir("models")
    };
    let p = dir.ok_or_else(|| ApiError::bad("Pilih lokasi penyimpanan dulu."))?;
    std::fs::create_dir_all(&p)?;
    open_target(s(&p)).await?;
    Ok(Json(json!({ "ok": true })))
}

async fn jobs_list(State(st): State<AppState>) -> Res {
    Ok(Json(Value::Array(st.jobs.list())))
}

async fn job_action(State(st): State<AppState>, Path((id, act)): Path<(String, String)>, body: Bytes) -> Res {
    let b = parse(&body);
    let ok = match act.as_str() {
        "pause" => jobs::pause(&st, &id),
        "resume" => jobs::resume(&st, &id),
        "dismiss" => jobs::dismiss(&st, &id),
        "cancel" => match jobs::cancel(&st, &id, b["removeFiles"].as_bool() != Some(false)) {
            Some(j) => {
                if let (Some(cid), Some(dir)) = (j["continuation"]["chatId"].as_str(), st.store.dir("chats")) {
                    if let Some(mut c) = store::get_chat(&dir, cid) {
                        if c["pending"]["jobId"] == j["id"] {
                            c["pending"] = Value::Null;
                            let _ = store::save(&dir, &mut c);
                        }
                    }
                }
                true
            }
            None => false,
        },
        _ => return Err(not_found("Aksi tidak dikenal.")),
    };
    Ok(Json(json!({ "ok": ok })))
}

async fn engine_install(State(st): State<AppState>, body: Bytes) -> Res {
    let which = parse(&body)["engine"].as_str().unwrap_or("llama").to_string();
    if which != "llama" && which != "ollama" {
        return Err(ApiError::bad("Mesin tidak dikenal."));
    }
    Ok(Json(jobs::create_engine_job(&st, &which)?))
}

async fn probe_json(client: &reqwest::Client, url: &str, bearer: &str) -> Option<Value> {
    let mut rb = client.get(url).timeout(Duration::from_millis(1500));
    if !bearer.is_empty() {
        rb = rb.bearer_auth(bearer);
    }
    let r = rb.send().await.ok()?;
    if !r.status().is_success() {
        return None;
    }
    Some(r.json::<Value>().await.unwrap_or_else(|_| json!({})))
}

async fn engines_detect(State(st): State<AppState>) -> Res {
    let settings = st.store.load_settings();
    let e = &settings["engine"];
    let ollama_url = crate::ollama::url_of(&settings);
    let oa_url = e["openaiUrl"].as_str().filter(|u| !u.is_empty()).unwrap_or("http://127.0.0.1:1234/v1").trim_end_matches('/').to_string();
    let key = e["openaiKey"].as_str().unwrap_or("").to_string();
    let client = reqwest::Client::new();
    let tags_url = format!("{ollama_url}/api/tags");
    let oa_models_url = format!("{oa_url}/models");
    let (tags, oa) = tokio::join!(probe_json(&client, &tags_url, ""), probe_json(&client, &oa_models_url, &key));
    let loc = st.store.locations();
    let bin = engine::find_binary(&settings, &loc.app_root, loc.dir("engine").as_deref());
    let found = crate::ollama::find_ollama(loc.dir("engine").as_deref()).filter(|f| f.managed);
    Ok(Json(json!({
        "llama": { "binary": bin.as_ref().map(|b| s(b)) },
        "ollama": { "running": tags.is_some(), "models": tags.as_ref().and_then(|t| t["models"].as_array().map(|a| a.len())).unwrap_or(0),
                    "cli": found.is_some(), "managed": found.as_ref().map(|f| f.managed).unwrap_or(false), "started": st.ollama.managed(),
                    "tag": found.as_ref().and_then(|f| f.tag.clone()), "url": ollama_url },
        "openai": { "url": oa_url, "reachable": oa.is_some(), "models": oa.as_ref().and_then(|t| t["data"].as_array().map(|a| a.len())).unwrap_or(0),
                    "configured": e["openaiUrl"].as_str().map(|u| !u.is_empty()).unwrap_or(false) },
    })))
}

// ---------------------------------------------------------------- vault Obsidian

/// Tulis ulang catatan percakapan di vault (dipanggil setelah percakapan berubah).
pub fn vault_sync(st: &AppState, chat: &Value) {
    if let Some(v) = st.store.dir("vault") {
        let md = st.store.dir("models");
        let _ = vault::sync_chat(&v, md.as_deref(), chat);
    }
}

pub fn vault_init(st: &AppState) {
    if let Some(v) = st.store.dir("vault") {
        vault::init_vault(&v);
    }
}

fn vault_dir(st: &AppState) -> Result<PathBuf, ApiError> {
    st.store.dir("vault").ok_or_else(|| ApiError::bad("Pilih lokasi penyimpanan dulu."))
}

fn obsidian_installed() -> bool {
    if cfg!(windows) {
        let la = std::env::var("LOCALAPPDATA").unwrap_or_default();
        return FsPath::new(&la).join("Obsidian").join("Obsidian.exe").exists();
    }
    if cfg!(target_os = "macos") {
        return FsPath::new("/Applications/Obsidian.app").exists();
    }
    engine::which_on_path("obsidian").is_some()
}

async fn vault_status(State(st): State<AppState>) -> Res {
    let v = vault_dir(&st)?;
    let settings = st.store.load_settings();
    let n = tokio::task::spawn_blocking({
        let v = v.clone();
        move || vault::count_notes(&v)
    })
    .await?;
    let gfy = tokio::task::spawn_blocking({
        let app = st.clone();
        move || app.graphify.status(&app)
    })
    .await?;
    Ok(Json(json!({
        "path": s(&v), "notes": n, "obsidian": obsidian_installed(),
        "graphify": gfy,
        "auto": settings["vault"]["autoGraphify"].as_bool().unwrap_or(false),
        "mode": settings["vault"]["graphifyMode"].as_str().unwrap_or("llm"),
        "types": vault::type_map(),
    })))
}

async fn vault_graph(State(st): State<AppState>) -> Res {
    let v = vault_dir(&st)?;
    let gfy = st.graphify.load_graph(&st);
    let mut g = tokio::task::spawn_blocking({
        let v = v.clone();
        move || vault::build_graph_with(&v, gfy.as_ref())
    })
    .await?;
    g["vault"] = json!(s(&v));
    g["types"] = vault::type_map();
    Ok(Json(g))
}

async fn vault_note(State(st): State<AppState>, Query(q): Query<HashMap<String, String>>) -> Res {
    let v = vault_dir(&st)?;
    Ok(Json(vault::read_note(&v, q.get("rel").map(String::as_str).unwrap_or(""))?))
}

async fn vault_search(State(st): State<AppState>, Query(q): Query<HashMap<String, String>>) -> Res {
    let v = vault_dir(&st)?;
    let needle = q.get("q").cloned().unwrap_or_default();
    let r = tokio::task::spawn_blocking(move || vault::search_notes(&v, &needle, 15)).await?;
    Ok(Json(Value::Array(r)))
}

async fn vault_open_obsidian(State(st): State<AppState>, body: Bytes) -> Res {
    let v = vault_dir(&st)?;
    let rel = parse(&body)["rel"].as_str().unwrap_or("").to_string();
    let abs = if rel.is_empty() { v.clone() } else { resolve(v.join(&rel)) };
    if !storage::inside(&abs, &v) {
        return Err(ApiError::bad("Di luar vault."));
    }
    open_target(format!("obsidian://open?path={}", hf::pct_encode(&s(&abs)))).await?;
    Ok(Json(json!({ "ok": true })))
}

async fn vault_sync_all(State(st): State<AppState>) -> Res {
    let dir = chats_dir(&st)?;
    vault_init(&st);
    let mut n = 0;
    for m in store::list_chats(&dir) {
        if let Some(c) = store::get_chat(&dir, m["id"].as_str().unwrap_or("")) {
            vault_sync(&st, &c);
            n += 1;
        }
    }
    Ok(Json(json!({ "chats": n })))
}

async fn vault_settings(State(st): State<AppState>, body: Bytes) -> Res {
    let b = parse(&body);
    let mut patch = serde_json::Map::new();
    if let Some(v) = b.get("autoGraphify") {
        patch.insert("autoGraphify".into(), json!(v.as_bool().unwrap_or(false)));
    }
    if let Some(m) = b["graphifyMode"].as_str().filter(|m| !m.is_empty()) {
        if m != "llm" && m != "kode" {
            return Err(ApiError::bad("Mode tidak valid."));
        }
        patch.insert("graphifyMode".into(), json!(m));
    }
    if let Some(p) = b.get("graphifyPath") {
        patch.insert("graphifyPath".into(), json!(p.as_str().unwrap_or("")));
    }
    st.store.save_settings(&json!({ "vault": Value::Object(patch) }))?;
    Ok(Json(json!({ "ok": true })))
}

// ---------------------------------------------------------------- MCP & skill

/// Hentikan semua proses anak (llama-server, server MCP) — dipanggil saat aplikasi ditutup.
pub async fn shutdown(app: &AppState) {
    app.graphify.cancel();
    app.ollama.stop();
    app.mcp.shutdown().await;
    app.skills.discard_all();
    app.llama.stop().await;
    app.voice.shutdown().await;
    crate::comfy::global().stop().await;
}

fn mcp_dir(st: &AppState) -> Result<PathBuf, ApiError> {
    st.store.dir("mcp").ok_or_else(|| ApiError::bad("Pilih lokasi penyimpanan dulu."))
}

fn skills_dir(st: &AppState) -> Result<PathBuf, ApiError> {
    st.store.dir("skills").ok_or_else(|| ApiError::bad("Pilih lokasi penyimpanan dulu."))
}

async fn mcp_list(State(st): State<AppState>) -> Res {
    let dir = mcp_dir(&st)?;
    Ok(Json(Value::Array(st.mcp.status(&dir))))
}

const DESKDIVE_URL: &str = "https://github.com/lymvista/DeskDive/releases/download/v0.4.2/deskdive-x86_64-pc-windows-msvc.zip";
const DESKDIVE_SHA256: &str = "1f327ca41c5c63f5c1246e41d80a4d2813bb3d4949fbf4a8949c67f90bc01003";

/// Unduh rilis yang dikunci, cocokkan hash milik NeVa, baru diekstrak. Tidak menjalankan skrip dari internet.
fn deskdive_script(home: &str) -> String {
    let dir = crate::computer::ps_quote(home);
    format!(
        "$ErrorActionPreference='Stop'; $ProgressPreference='SilentlyContinue'; $d={dir}; New-Item -ItemType Directory -Force -Path $d | Out-Null; \
         $z=Join-Path $d 'deskdive.zip'; Invoke-WebRequest -UseBasicParsing -Uri '{DESKDIVE_URL}' -OutFile $z; \
         if ((Get-FileHash -Algorithm SHA256 -LiteralPath $z).Hash -ne '{DESKDIVE_SHA256}') {{ Remove-Item -LiteralPath $z; throw 'SHA256 DeskDive tidak cocok, pemasangan dibatalkan.' }}; \
         Expand-Archive -LiteralPath $z -DestinationPath $d -Force; Remove-Item -LiteralPath $z"
    )
}

/// Pasang DeskDive (mesin OpenHand) di folder data NeVa bila belum ada. Dipakai tombol OpenHand dan layar pemasangan.
pub(crate) async fn ensure_deskdive(dir: &std::path::Path) -> Result<PathBuf, String> {
    let home = dir.join("openhand");
    let exe = home.join("deskdive.exe");
    if !exe.is_file() {
        let script = deskdive_script(&crate::home::s(&home));
        let r = crate::computer::run_process("powershell", &crate::computer::ps_args(&script), std::time::Duration::from_secs(600)).await;
        if r.code != 0 || !exe.is_file() {
            return Err(format!("Pemasangan DeskDive gagal. {}", r.out.chars().take(600).collect::<String>()));
        }
    }
    Ok(exe)
}

pub(crate) fn deskdive_installed(st: &AppState) -> bool {
    mcp_dir(st).is_ok_and(|d| d.join("openhand").join("deskdive.exe").is_file())
}

/// Tombol OpenHand: pasang DeskDive (sekali, di folder data NeVa) lalu nyalakan/matikan server MCP-nya.
async fn openhand(State(st): State<AppState>, body: Bytes) -> Res {
    let dir = mcp_dir(&st)?;
    let on = parse(&body)["on"].as_bool() == Some(true);
    let known = mcp::read_config(&dir).contains_key("openhand");
    if on && !known {
        if !cfg!(windows) {
            return Err(ApiError::bad("Pemasangan otomatis OpenHand baru tersedia di Windows."));
        }
        let exe = ensure_deskdive(&dir).await.map_err(|e| ApiError::bad(&e))?;
        let cfg = mcp::normalize_input(&json!({ "name": "openhand", "command": crate::home::s(&exe), "args": ["mcp", "--headless"] }))?;
        st.mcp.save_servers(&dir, cfg).await?;
    } else if known {
        st.mcp.set_disabled(&dir, "openhand", !on).await?;
    }
    crate::instant::HAND_ON.store(on, std::sync::atomic::Ordering::Relaxed);
    Ok(Json(json!({ "on": on })))
}

/// Perintah sederhana tanpa model, tunduk pada izin NeVa. `handled: false` = model yang mengerjakan
/// (dan bila perlu izin, model memunculkan kartu izin seperti biasa).
async fn openhand_instant(State(st): State<AppState>, body: Bytes) -> Res {
    use crate::instant::Instant;
    let no = Ok(Json(json!({ "handled": false })));
    if !crate::instant::HAND_ON.load(std::sync::atomic::Ordering::Relaxed) {
        return no;
    }
    let Some(cmd) = crate::instant::parse(parse(&body)["text"].as_str().unwrap_or("")) else { return no };
    let settings = st.store.load_settings();
    let trusted = |tool: &str| settings["permissionMode"].as_str() == Some("penuh")
        || settings["alwaysAllow"].as_array().is_some_and(|a| a.iter().any(|x| x.as_str() == Some(tool)));
    let done = match cmd {
        Instant::Open(app) => {
            if !cfg!(windows) || !trusted("launch_app") {
                return no;
            }
            let script = crate::computer::launch_script(&app, &[]);
            crate::computer::run_process("powershell", &crate::computer::ps_args(&script), std::time::Duration::from_secs(20)).await.code == 0
        }
        // Membuka situs tidak mengubah apa pun, jadi tidak menunggu izin.
        Instant::Url(url) => {
            if !cfg!(windows) {
                return no;
            }
            let script = format!("Start-Process {}", crate::computer::ps_quote(&url));
            crate::computer::run_process("powershell", &crate::computer::ps_args(&script), std::time::Duration::from_secs(20)).await.code == 0
        }
        Instant::Media(key) => {
            if !cfg!(windows) {
                return no;
            }
            let script = format!("(New-Object -ComObject WScript.Shell).SendKeys([string][char]{key})");
            crate::computer::run_process("powershell", &crate::computer::ps_args(&script), std::time::Duration::from_secs(20)).await.code == 0
        }
        Instant::Play(q) => {
            if !cfg!(windows) {
                return no;
            }
            // Video pertama dari halaman hasil; bila tidak terbaca, buka halaman hasilnya saja.
            let search = format!("https://www.youtube.com/results?search_query={q}");
            let client = reqwest::Client::builder().timeout(std::time::Duration::from_secs(6)).build().ok();
            let page = match client {
                Some(c) => match c.get(&search).header("accept-language", "id").send().await {
                    Ok(r) => r.text().await.unwrap_or_default(),
                    Err(_) => String::new(),
                },
                None => String::new(),
            };
            let id = regex::Regex::new(r#""videoRenderer":\{"videoId":"([A-Za-z0-9_-]{11})""#).ok().and_then(|re| re.captures(&page).map(|c| c[1].to_string()));
            let url = id.map(|i| format!("https://www.youtube.com/watch?v={i}")).unwrap_or(search);
            let script = format!("Start-Process {}", crate::computer::ps_quote(&url));
            crate::computer::run_process("powershell", &crate::computer::ps_args(&script), std::time::Duration::from_secs(20)).await.code == 0
        }
        Instant::Act { action, safe } => {
            if !safe && !trusted("mcp__openhand__desktop_act") {
                return no;
            }
            let (_tx, mut abort) = tokio::sync::watch::channel(false);
            let Ok((seen, false, _)) = st.mcp.call("openhand", "desktop_observe", &json!({ "max_size": [640, 400] }), &mut abort).await else { return no };
            let Some(Ok(meta)) = serde_json::Deserializer::from_str(&seen).into_iter::<Value>().next() else { return no };
            if meta["envelope"].is_null() {
                return no;
            }
            let args = json!({ "envelope": meta["envelope"], "action": action });
            matches!(st.mcp.call("openhand", "desktop_act", &args, &mut abort).await, Ok((_, false, _)))
        }
    };
    Ok(Json(json!({ "handled": done })))
}

/// Menunggu klik di jendela milik proses lain (maksimal 20 detik), supaya pulau Standby bisa mengecil.
async fn outside_click() -> Res {
    #[cfg(windows)]
    {
        #[repr(C)]
        struct Point {
            x: i32,
            y: i32,
        }
        #[link(name = "user32")]
        extern "system" {
            fn GetAsyncKeyState(key: i32) -> i16;
            fn GetCursorPos(p: *mut Point) -> i32;
            fn WindowFromPoint(p: Point) -> isize;
            fn GetAncestor(window: isize, flag: u32) -> isize;
            fn GetWindowThreadProcessId(window: isize, pid: *mut u32) -> u32;
        }
        let mut was = true;
        for _ in 0..660 {
            // SAFETY: fungsi user32 tanpa kepemilikan memori; penunjuk mengarah ke variabel lokal yang valid.
            let down = unsafe { GetAsyncKeyState(1) } < 0;
            if down && !was {
                let outside = unsafe {
                    let mut p = Point { x: 0, y: 0 };
                    let mut pid = 0;
                    GetCursorPos(&mut p) != 0 && GetWindowThreadProcessId(GetAncestor(WindowFromPoint(p), 2), &mut pid) != 0 && pid != std::process::id()
                };
                if outside {
                    return Ok(Json(json!({ "outside": true })));
                }
            }
            was = down;
            tokio::time::sleep(std::time::Duration::from_millis(30)).await;
        }
    }
    #[cfg(not(windows))]
    tokio::time::sleep(std::time::Duration::from_secs(20)).await;
    Ok(Json(json!({ "outside": false })))
}

async fn mcp_add(State(st): State<AppState>, body: Bytes) -> Res {
    let dir = mcp_dir(&st)?;
    let b = parse(&body);
    let src = if b.get("config").map(|c| !c.is_null()).unwrap_or(false) { b["config"].clone() } else { b.clone() };
    let incoming = mcp::normalize_input(&src)?;
    // Server MCP menjalankan program di komputermu: periksa dulu, minta keputusan bila ada temuan.
    safety::gate(&safety::scan_mcp(&incoming), b["force"].as_bool() == Some(true), None)?;
    let added = st.mcp.save_servers(&dir, incoming).await?;
    Ok(Json(json!({ "added": added })))
}

async fn mcp_restart(State(st): State<AppState>, Path(name): Path<String>) -> Res {
    let dir = mcp_dir(&st)?;
    st.mcp.connect(&dir, &name).await;
    Ok(Json(json!({ "ok": true })))
}

async fn mcp_toggle(State(st): State<AppState>, Path(name): Path<String>, body: Bytes) -> Res {
    let dir = mcp_dir(&st)?;
    st.mcp.set_disabled(&dir, &name, parse(&body)["disabled"].as_bool() == Some(true)).await?;
    Ok(Json(json!({ "ok": true })))
}

async fn mcp_remove(State(st): State<AppState>, Path(name): Path<String>) -> Res {
    let dir = mcp_dir(&st)?;
    st.mcp.remove_server(&dir, &name).await?;
    Ok(Json(json!({ "ok": true })))
}

fn strip_dir(mut v: Value) -> Value {
    if let Some(o) = v.as_object_mut() {
        o.remove("dir");
    }
    v
}

async fn skills_list(State(st): State<AppState>) -> Res {
    let base = skills_dir(&st)?;
    let list: Vec<Value> = skills::list_skills(&base).into_iter().map(strip_dir).collect();
    Ok(Json(json!({ "skills": list, "sources": skills::list_sources(&base) })))
}

async fn skills_install(State(st): State<AppState>, body: Bytes) -> Res {
    let base = skills_dir(&st)?;
    let b = parse(&body);
    let token: String = match b["token"].as_str().filter(|t| !t.is_empty()) {
        Some(t) => t.to_string(),
        None => match st.skills.stage_github(b["url"].as_str().unwrap_or("")).await {
            Ok((tk, _)) => {
                // hasil unduhan yang tidak jadi dipasang dibuang setelah 10 menit
                let app = st.clone();
                let tk2 = tk.clone();
                tokio::spawn(async move {
                    tokio::time::sleep(Duration::from_secs(600)).await;
                    app.skills.discard_stage(&tk2);
                });
                tk
            }
            Err((msg, code)) => {
                let mut e = ApiError::bad(msg);
                if let Some(c) = code {
                    e = e.with_code(c);
                }
                return Err(e);
            }
        },
    };
    let report = st.skills.stage_report(&token).ok_or_else(|| ApiError::new(StatusCode::GONE, "Pemeriksaan sudah kedaluwarsa. Ulangi pemasangan."))?;
    safety::gate(&report, b["force"].as_bool() == Some(true), Some(&token))?;
    Ok(Json(st.skills.install_staged(&base, &token)?))
}

async fn skills_discard(State(st): State<AppState>, body: Bytes) -> Res {
    st.skills.discard_stage(parse(&body)["token"].as_str().unwrap_or(""));
    Ok(Json(json!({ "ok": true })))
}

async fn skills_toggle(State(st): State<AppState>, body: Bytes) -> Res {
    let base = skills_dir(&st)?;
    let b = parse(&body);
    skills::set_enabled(&base, b["id"].as_str().unwrap_or(""), b["enabled"].as_bool() == Some(true));
    Ok(Json(json!({ "ok": true })))
}

async fn skills_remove(State(st): State<AppState>, body: Bytes) -> Res {
    let base = skills_dir(&st)?;
    let b = parse(&body);
    let ok = match b["source"].as_str().filter(|x| !x.is_empty()) {
        Some(src) => skills::remove_source(&base, src),
        None => skills::remove_skill(&base, b["id"].as_str().unwrap_or("")),
    };
    Ok(Json(json!({ "ok": ok })))
}

async fn skills_read(State(st): State<AppState>, Query(q): Query<HashMap<String, String>>) -> Res {
    let base = skills_dir(&st)?;
    let sk = skills::read_skill(&base, q.get("id").map(String::as_str).unwrap_or("")).ok_or_else(|| not_found("Tidak ada."))?;
    Ok(Json(strip_dir(sk)))
}

// ---------------------------------------------------------------- start

pub async fn start() -> io::Result<Running> {
    let base: u16 = std::env::var("NEVA_PORT").ok().and_then(|v| v.parse().ok()).unwrap_or(8777);
    let mut bound: Option<(TcpListener, u16)> = None;
    for p in base..=base.saturating_add(20) {
        match TcpListener::bind(("127.0.0.1", p)).await {
            Ok(l) => {
                bound = Some((l, p));
                break;
            }
            Err(e) if e.kind() == io::ErrorKind::AddrInUse => continue,
            Err(e) => return Err(e),
        }
    }
    let Some((listener, port)) = bound else {
        return Err(io::Error::new(io::ErrorKind::AddrInUse, "Port 8777–8797 sudah dipakai semua."));
    };

    let (bus, _) = broadcast::channel::<(String, Value)>(256);
    let st = AppState(Arc::new(Inner { store: Store::new(), port, llama: engine::Llama::new(bus.clone()), runs: runs::Runs::default(), jobs: jobs::Jobs::default(), mcp: mcp::Mcp::new(bus.clone()), skills: skills::Skills::default(), storage_move: Default::default(), ollama: Default::default(), graphify: Default::default(), voice: Arc::new(crate::voice::Voice::default()), bus }));
    // rombak sisa versi lama sebelum ada mesin atau unduhan yang jalan
    crate::upgrade::run(&st.store, VERSION);
    jobs::restore(&st);
    vault_init(&st);
    let token = st.store.token();

    let app = Router::new()
        .route("/api/health", get(health))
        .route("/api/widget", post(widget_put))
        .route("/api/media/models", get(media_list).post(media_add))
        .route("/api/media/models/:id", delete(media_del))
        .route("/api/media/engine", post(media_engine_install))
        .route("/api/media/plan", post(media_plan))
        .route("/api/media/active", put(media_active))
        .route("/api/media/config", put(media_config))
        .route("/api/media/presets", get(media_presets))
        .route("/api/media/fetch", post(media_fetch))
        .route("/api/media/downloads", get(media_downloads))
        .route("/api/media/downloads/:id", delete(media_download_cancel))
        .route("/widget/:id", get(widget_get))
        .route("/api/state", get(state))
        .route("/api/usage", get(usage_get))
        .route("/api/settings", put(put_settings))
        .route("/api/storage", get(storage_get))
        .route("/api/resources", get(crate::resources::get_resources).put(crate::resources::put_resources))
        .route("/api/detect/plan", get(crate::detect::plan))
        .route("/api/detect/status", get(crate::detect::status))
        .route("/api/detect/install", post(crate::detect::install))
        .route("/api/detect/library", get(crate::detect::library).post(crate::detect::learn))
        .route("/detect-hf/*path", get(crate::detect::model_file))
        .route("/api/resources/plan", post(crate::resources::post_plan))
        .route("/api/setup/info", get(setup_info))
        .route("/api/setup/storage", post(setup_storage))
        .route("/api/fs/mkdir", post(fs_mkdir))
        .route("/api/fs/browse", get(fs_browse))
        .route("/api/comfy", get(comfy_status))
        .route("/api/comfy/:action", post(comfy_action))
        .route("/api/open-dir", post(open_dir))
        .route("/api/open-home", post(open_home))
        .route("/api/events", get(events))
        .route("/api/chats", get(chats_list).post(chats_create))
        .route("/api/search", get(chats_search))
        .route("/api/chats/:id", get(chat_get).patch(chat_patch).delete(chat_delete))
        .route("/api/chats/:id/run", post(chat_run))
        .route("/api/chats/:id/retry", post(chat_retry))
        .route("/api/chats/:id/edit", post(chat_edit))
        .route("/api/chats/:id/version", post(chat_version))
        .route("/api/chats/:id/stop", post(chat_stop))
        .route("/api/chats/:id/approve", post(chat_approve))
        .route("/api/chats/:id/review/approve", post(review_approve))
        .route("/api/chats/:id/review/reject", post(review_reject))
        .route("/api/chats/:id/events", get(chat_events))
        .route("/api/models/inspect-local", post(models_inspect_local))
        .route("/api/models/import-local", post(models_import_local))
        .route("/api/models/:id", axum::routing::patch(models_patch).delete(models_delete))
        .route("/api/models/:id/uninstall", post(models_uninstall))
        .route("/api/models/:id/extract", post(models_extract))
        .route("/api/models/:id/activate", post(models_activate))
        .route("/api/models/:id/load", post(models_load))
        .route("/api/engine/unload", post(engine_unload))
        .route("/api/open-models-dir", post(open_models_dir))
        .route("/api/vault/status", get(vault_status))
        .route("/api/vault/graph", get(vault_graph))
        .route("/api/vault/note", get(vault_note))
        .route("/api/vault/search", get(vault_search))
        .route("/api/vault/open-obsidian", post(vault_open_obsidian))
        .route("/api/vault/sync-all", post(vault_sync_all))
        .route("/api/vault/settings", put(vault_settings))
        .route("/api/mcp", get(mcp_list).post(mcp_add))
        .route("/api/openhand", post(openhand))
        .route("/api/outside-click", get(outside_click))
        .route("/api/openhand/instant", post(openhand_instant))
        .route("/api/mcp/:name", delete(mcp_remove))
        .route("/api/mcp/:name/restart", post(mcp_restart))
        .route("/api/mcp/:name/toggle", post(mcp_toggle))
        .route("/api/skills", get(skills_list))
        .route("/api/skills/install", post(skills_install))
        .route("/api/skills/discard", post(skills_discard))
        .route("/api/skills/toggle", post(skills_toggle))
        .route("/api/skills/remove", post(skills_remove))
        .route("/api/skills/read", get(skills_read))
        .route("/api/box", get(crate::box_api::status))
        .route("/api/box/install", post(crate::box_api::install))
        .route("/api/box/stop", post(crate::box_api::stop))
        .route("/api/box/remove", post(crate::box_api::remove))
        .route("/api/box/backups", get(crate::box_api::backups))
        .route("/api/box/backup", post(crate::box_api::backup))
        .route("/api/box/restore", post(crate::box_api::restore))
        .route("/api/box/adopt", post(crate::box_api::adopt))
        .route("/api/box/log", get(crate::box_api::log))
        .route("/api/repos", get(crate::box_api::repos_list).post(crate::box_api::repos_add))
        .route("/api/repos/discard", post(crate::box_api::repos_discard))
        .route("/api/repos/:id", delete(crate::box_api::repos_remove))
        .route("/api/repos/:id/strip", post(crate::box_api::repos_strip))
        .route("/api/repos/:id/rescan", post(crate::box_api::repos_rescan))
        .route("/api/jobs", get(jobs_list))
        .route("/api/jobs/:id/:act", post(job_action))
        .route("/api/models/inspect", post(models_inspect))
        .route("/api/models/install", post(models_install))
        .route("/api/engine/install", post(engine_install))
        .route("/api/engines/detect", get(engines_detect))
        .route("/api/update/check", get(update_check))
        .route("/api/update/apply", post(update_apply))
        .route("/api/update/status", get(update_status))
        .route("/api/update/cancel", post(update_cancel))
        .route("/api/update/last", get(update_last))
        .route("/api/update/last/dismiss", post(update_last_dismiss))
        .route("/api/memory", get(mem_list))
        .route("/api/memory/:topic", put(mem_put).delete(mem_delete))
        .route("/api/upload", post(upload))
        .route("/api/recordings", get(rec_list).post(rec_save))
        .route("/api/file", get(file_get))
        .route("/api/download", get(download_get))
        .route("/api/preview/list", get(preview_list))
        .route("/api/preview/zipentry", get(preview_zipentry))
        .merge(crate::apimodels::routes())
        .merge(crate::apps::routes())
        .merge(crate::voice::routes())
        // --- bagian 4 ---
        .merge(crate::storage_move::routes())
        .merge(crate::ollama::routes())
        .merge(crate::tidy::routes())
        .merge(crate::pets::routes())
        .merge(crate::lan::routes())
        .merge(crate::provision::routes())
        .merge(crate::graphify::routes())
        .fallback(fallback)
        .layer(DefaultBodyLimit::max(320 * 1024 * 1024))
        .layer(middleware::from_fn_with_state(st.clone(), gate))
        .layer(middleware::from_fn_with_state(st.clone(), security))
        .with_state(st.clone());

    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    crate::lan::autostart(&st).await;

    // Sudah ada model gambar/video tapi mesinnya belum ada (mis. pemasangan dilewati): pasang diam-diam di latar belakang.
    if !crate::sdcpp::models(&st.store.load_settings()).is_empty() {
        ensure_media_engine(&st);
    }

    // Sambungkan server MCP di latar belakang (lambat bila perlu mengunduh paket).
    if let Some(dir) = st.store.dir("mcp") {
        let app = st.clone();
        tokio::spawn(async move { app.mcp.connect_all(&dir).await });
    }

    Ok(Running { url: format!("http://127.0.0.1:{port}/?t={token}"), port, token, app: st })
}
