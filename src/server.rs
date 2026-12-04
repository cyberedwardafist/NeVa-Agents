//! Server HTTP lokal (axum). Port dari `server/index.js` — FASE 1: keamanan, penyimpanan, pengaturan, memori, berkas.
//! Rute lain (chat, model, MCP, skill, suara, vault) membalas 501 NOT_PORTED sampai dipindahkan; lihat docs/PORTING.md.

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
use axum::routing::{get, post, put};
use axum::{Json, Router};
use futures_util::StreamExt;
use rust_embed::RustEmbed;
use serde_json::{json, Map, Value};
use tokio::net::TcpListener;

use crate::config::Store;
use crate::error::{json_error, ApiError};
use crate::home::{self, resolve, s};
use crate::{fsbrowse, storage, updater};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const MASK: &str = "••••••••";
const CSP: &str = "default-src 'self'; img-src 'self' data: blob:; media-src 'self' blob:; style-src 'self' 'unsafe-inline'; script-src 'self'; connect-src 'self'; frame-ancestors 'none'";
const FILE_CSP: &str = "default-src 'none'; style-src 'unsafe-inline'; img-src data:";
const FILE_EXT: [&str; 15] = ["png", "jpg", "jpeg", "gif", "webp", "svg", "bmp", "mp3", "wav", "ogg", "mp4", "webm", "txt", "md", "json"];
const SECRETS: [&[&str]; 5] = [
    &["hfToken"],
    &["engine", "openaiKey"],
    &["connectors", "anythingllm", "apiKey"],
    &["voice", "stt", "apiKey"],
    &["voice", "tts", "apiKey"],
];

#[derive(RustEmbed)]
#[folder = "web/"]
struct Web;

pub struct Inner {
    pub store: Store,
    pub port: u16,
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
    pub token: String,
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
    tokio::task::spawn_blocking(move || open::that(target)).await??;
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
        o.insert("job".into(), Value::Null);
    }
    // FASE 1: model, unduhan, mesin, skill, MCP, dan run belum dipindah — bentuknya dijaga supaya UI bisa tampil.
    Ok(Json(json!({
        "version": VERSION,
        "home": loc.root.as_ref().map(|r| s(r)),
        "platform": platform(), "arch": arch(), "hostname": hostname(),
        "settings": mask_settings(&settings),
        "modelsDir": models_dir.as_ref().map(|p| s(p)),
        "ollamaDir": loc.dir("ollamaGguf").map(|p| s(&p)),
        "storage": storage_v,
        "vault": { "path": loc.dir("vault").map(|p| s(&p)) },
        "models": [],
        "jobs": [],
        "engine": {
            "kind": settings["engine"]["kind"], "ollamaModelId": null,
            "state": "idle", "modelId": null, "port": null, "pid": null, "binary": null,
            "nvidia": false,
            "disk": models_dir.as_deref().and_then(storage::disk_free),
        },
        "skills": [],
        "mcp": [],
        "runs": [],
    })))
}

async fn put_settings(State(st): State<AppState>, body: Bytes) -> Res {
    let mut patch = drop_masked(&parse(&body));
    if let Some(o) = patch.as_object_mut() {
        o.remove("force");
        o.remove("modelsDir"); // model selalu disimpan di dalam folder data
    }
    // TODO fase keamanan: gerbang pemeriksaan konektor & alamat API (409 UNSAFE) seperti di legacy/node/server/index.js.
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
        if !falsy && !matches!(m.as_str(), Some("tanya" | "auto-edit" | "penuh")) {
            return Err(ApiError::bad("Mode izin tidak valid."));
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
    let parts = tokio::task::spawn_blocking(move || {
        kinds
            .into_iter()
            .map(|(k, p)| json!({ "key": k, "bytes": storage::dir_size(&p), "path": s(&p), "disk": storage::disk_info(&p) }))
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
    out.insert("job".into(), Value::Null);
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
    Ok(Json(fsbrowse::browse(&p)?))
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

/// SSE global. FASE 1: hanya "hello" + detak; kanal job/engine/mcp/storage menyusul.
async fn events() -> Sse<impl futures_util::stream::Stream<Item = Result<Event, Infallible>>> {
    let hello = futures_util::stream::once(async { Ok::<Event, Infallible>(Event::default().event("hello").data(r#"{"ok":true}"#)) });
    let rest = futures_util::stream::pending::<Result<Event, Infallible>>();
    Sse::new(hello.chain(rest)).keep_alive(KeepAlive::new().interval(Duration::from_secs(20)).text("hb"))
}

// ---------------------------------------------------------------- pembaruan (GitHub Releases)

async fn update_check() -> Res {
    Ok(Json(updater::check().await?))
}

async fn update_apply() -> Res {
    updater::apply().await?;
    // Installer senyap sudah berjalan dan akan menutup/menjalankan ulang aplikasi; keluar sebentar lagi.
    tokio::spawn(async {
        tokio::time::sleep(Duration::from_millis(1500)).await;
        std::process::exit(0);
    });
    Ok(Json(json!({ "ok": true })))
}

// ---------------------------------------------------------------- memori bersama

fn mem_file(dir: &FsPath, topic: &str) -> PathBuf {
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
    let base = raw.rsplit(|c: char| c == '/' || c == '\\').next().unwrap_or("berkas");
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

fn in_workspace(st: &AppState, p: &FsPath) -> bool {
    let settings = st.store.load_settings();
    let mut roots: Vec<PathBuf> = settings["workspaces"]
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_str).map(PathBuf::from).collect())
        .unwrap_or_default();
    roots.extend(st.store.locations().all_dirs());
    roots.iter().any(|r| storage::inside(p, r))
}

async fn file_get(State(st): State<AppState>, Query(q): Query<HashMap<String, String>>) -> Response {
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
    match tokio::fs::read(&p).await {
        Ok(data) => {
            // TODO: dukungan Range untuk media besar (express.sendFile mendukungnya).
            let mime = mime_guess::from_path(&p).first_or_octet_stream().to_string();
            let mut res = Response::new(Body::from(data));
            let h = res.headers_mut();
            h.insert(
                header::CONTENT_TYPE,
                HeaderValue::from_str(&mime).unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream")),
            );
            h.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(FILE_CSP));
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

    let st = AppState(Arc::new(Inner { store: Store::new(), port }));
    let token = st.store.token();

    let app = Router::new()
        .route("/api/health", get(health))
        .route("/api/state", get(state))
        .route("/api/settings", put(put_settings))
        .route("/api/storage", get(storage_get))
        .route("/api/setup/info", get(setup_info))
        .route("/api/setup/storage", post(setup_storage))
        .route("/api/fs/mkdir", post(fs_mkdir))
        .route("/api/fs/browse", get(fs_browse))
        .route("/api/open-dir", post(open_dir))
        .route("/api/open-home", post(open_home))
        .route("/api/events", get(events))
        .route("/api/update/check", get(update_check))
        .route("/api/update/apply", post(update_apply))
        .route("/api/memory", get(mem_list))
        .route("/api/memory/:topic", put(mem_put).delete(mem_delete))
        .route("/api/upload", post(upload))
        .route("/api/file", get(file_get))
        .fallback(fallback)
        .layer(DefaultBodyLimit::max(320 * 1024 * 1024))
        .layer(middleware::from_fn_with_state(st.clone(), gate))
        .layer(middleware::from_fn_with_state(st.clone(), security))
        .with_state(st.clone());

    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    Ok(Running { url: format!("http://127.0.0.1:{port}/?t={token}"), port, token })
}
