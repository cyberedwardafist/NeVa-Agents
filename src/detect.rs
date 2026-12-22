//! Mesin deteksi tambahan Live: proxy + cache model Hugging Face (daftar tetap) dan pilihan GPU/CPU
//! mengikuti penataan sumber daya.
use axum::{extract::{Path, Query, State}, http::{header, StatusCode}, response::{IntoResponse, Response}, Json};
use serde_json::{json, Value};
use std::collections::HashMap;

use crate::{resources, server::AppState};

/// (repo, perkiraan VRAM dalam MiB)
const MODELS: [(&str, u64); 6] = [
    ("yolox/nano", 250),
    ("yolox/tiny", 350),
    ("onnx-community/dfine_n_coco-ONNX", 350),
    ("onnx-community/dfine_s_coco-ONNX", 600),
    ("onnx-community/rtdetr_v2_r18vd-ONNX", 900),
    ("Xenova/yolos-tiny", 500),
];

pub async fn plan(State(st): State<AppState>, Query(q): Query<HashMap<String, String>>) -> Json<Value> {
    let need = MODELS.iter().find(|m| Some(m.0) == q.get("repo").map(String::as_str)).map_or(600, |m| m.1) << 20;
    let cfg = resources::Cfg::from_settings(&st.store.load_settings());
    let hw = resources::detect(None, cfg.vram_manual).await;
    let fits = resources::gpu_budgets(&hw, &cfg, true).iter().any(|(_, b)| *b >= need);
    // Tanpa GPU khusus (grafis terintegrasi) tetap coba WebGPU; Worker jatuh ke CPU bila gagal.
    let device = if hw.gpus.is_empty() || fits { "webgpu" } else { "wasm" };
    Json(json!({ "device": device }))
}

/// GET /detect-hf/{owner}/{name}/resolve/{rev}/{file..}
pub async fn model_file(Path(path): Path<String>) -> Response {
    let p: Vec<&str> = path.split('/').collect();
    let safe = p.iter().all(|s| !s.is_empty() && *s != ".." && !s.contains(['\\', ':', '?', '#', '%']));
    if p.len() < 5 || !safe || p[2] != "resolve" || !MODELS.iter().any(|m| m.0 == format!("{}/{}", p[0], p[1])) {
        return StatusCode::NOT_FOUND.into_response();
    }
    match cached(&path).await {
        Ok(data) => {
            let mime = if path.ends_with(".json") { "application/json" } else { "application/octet-stream" };
            ([(header::CONTENT_TYPE, mime)], data).into_response()
        }
        Err(code) => code.into_response(),
    }
}

const FILES: [&str; 4] = ["config.json", "preprocessor_config.json", "onnx/model.onnx", "onnx/model_quantized.onnx"];

/// Lokasi lama (selalu di drive sistem).
fn old_root() -> std::path::PathBuf {
    dirs::data_local_dir().unwrap_or_default().join("neva-agents")
}

/// Ikut folder data pilihan pengguna (NEVA_HOME diisi `confine_env`).
fn root() -> std::path::PathBuf {
    std::env::var("NEVA_HOME").ok().filter(|h| !h.trim().is_empty()).map(std::path::PathBuf::from).unwrap_or_else(old_root)
}

fn under(base: std::path::PathBuf, path: &str) -> std::path::PathBuf {
    path.split('/').fold(base.join("detect-models"), |d, s| d.join(s))
}

fn local(path: &str) -> std::path::PathBuf {
    under(root(), path)
}

async fn cached(path: &str) -> Result<Vec<u8>, StatusCode> {
    let file = local(path);
    if let Ok(d) = tokio::fs::read(&file).await {
        return Ok(d);
    }
    // Model yang terlanjur ada di lokasi lama dipindahkan, tidak diunduh ulang.
    let old = under(old_root(), path);
    if old != file {
        if let Ok(d) = tokio::fs::read(&old).await {
            if store(&file, &d).await { let _ = tokio::fs::remove_file(&old).await; }
            return Ok(d);
        }
    }
    // YOLOX diambil dari rilis resmi GitHub, sisanya dari Hugging Face.
    let url = if path.starts_with("yolox/") {
        let name = path.rsplit('/').next().unwrap_or_default();
        format!("https://github.com/Megvii-BaseDetection/YOLOX/releases/download/0.1.1rc0/{name}")
    } else {
        format!("https://huggingface.co/{path}")
    };
    let d = download(&url).await?;
    store(&file, &d).await;
    Ok(d)
}

/// Tulis ke berkas sementara dulu agar unduhan terputus tidak dianggap utuh.
async fn store(file: &std::path::Path, d: &[u8]) -> bool {
    let tmp = file.with_extension(format!("part{}", rand::random::<u32>()));
    if let Some(dir) = file.parent() { let _ = tokio::fs::create_dir_all(dir).await; }
    tokio::fs::write(&tmp, d).await.is_ok() && tokio::fs::rename(&tmp, file).await.is_ok()
}

fn files(repo: &str) -> Vec<String> {
    match repo.strip_prefix("yolox/") {
        Some(size) => vec![format!("yolox_{size}.onnx")],
        None => FILES.iter().map(|f| f.to_string()).collect(),
    }
}

pub async fn status() -> Json<Value> {
    let list: Vec<Value> = MODELS.iter().map(|m| json!({
        "repo": m.0,
        "installed": files(m.0).iter().all(|f| { let p = format!("{}/resolve/main/{f}", m.0); local(&p).is_file() || under(old_root(), &p).is_file() })
    })).collect();
    Json(json!({ "models": list }))
}

pub async fn install(Json(b): Json<Value>) -> StatusCode {
    let Some(m) = MODELS.iter().find(|m| b["repo"].as_str() == Some(m.0)) else { return StatusCode::NOT_FOUND };
    for f in files(m.0) {
        if let Err(code) = cached(&format!("{}/resolve/main/{f}", m.0)).await { return code; }
    }
    StatusCode::OK
}

// ---------- pustaka benda ----------
static LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn load() -> serde_json::Map<String, Value> {
    std::fs::read(root().join("detect-library.json")).or_else(|_| std::fs::read(old_root().join("detect-library.json"))).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default()
}

pub async fn library() -> Json<Value> {
    Json(Value::Object(load()))
}

pub async fn learn(Json(b): Json<Value>) -> StatusCode {
    let _guard = LOCK.lock().await;
    let mut lib = load();
    for it in b["items"].as_array().into_iter().flatten().take(40) {
        let Some(label) = it["label"].as_str().filter(|l| l.len() <= 60) else { continue };
        if !lib.contains_key(label) && lib.len() >= 500 { continue; }
        let e = lib.entry(label.to_string()).or_insert_with(|| json!({ "seen": 0 }));
        e["seen"] = json!(e["seen"].as_u64().unwrap_or(0) + 1);
        e["ratio"] = it["ratio"].clone();
        if it["thumb"].as_str().is_some_and(|t| t.len() < 20_000) { e["thumb"] = it["thumb"].clone(); }
    }
    let _ = tokio::fs::create_dir_all(root()).await;
    let ok = tokio::fs::write(root().join("detect-library.json"), Value::Object(lib).to_string()).await.is_ok();
    if ok { StatusCode::OK } else { StatusCode::INTERNAL_SERVER_ERROR }
}

/// Ringkasan pendek untuk system prompt mode Live (tanpa gambar, agar hemat konteks).
pub fn summary() -> String {
    let mut v: Vec<(String, u64, f64)> = load().into_iter()
        .map(|(k, e)| (k, e["seen"].as_u64().unwrap_or(0), e["ratio"].as_f64().unwrap_or(1.0))).collect();
    if v.is_empty() { return String::new(); }
    v.sort_by(|a, b| b.1.cmp(&a.1));
    let list: Vec<String> = v.iter().take(25).map(|x| format!("{} (dicatat {}x, lebar/tinggi {:.1})", x.0, x.1, x.2)).collect();
    format!("\n- Pustaka benda dari pendeteksi (riwayat, bisa keliru, belum tentu ada di tampilan sekarang): {}.", list.join("; "))
}

async fn download(url: &str) -> Result<Vec<u8>, StatusCode> {
    let client = reqwest::Client::builder().user_agent("NeVaAgents").build().map_err(|_| StatusCode::BAD_GATEWAY)?;
    let r = client.get(url).send().await.map_err(|_| StatusCode::BAD_GATEWAY)?;
    if !r.status().is_success() {
        return Err(StatusCode::from_u16(r.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY));
    }
    r.bytes().await.map(|b| b.to_vec()).map_err(|_| StatusCode::BAD_GATEWAY)
}
