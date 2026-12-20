//! Model lewat API kompatibel-OpenAI (OpenAI, OpenRouter, Groq, Gemini, LM Studio, dll.) — port dari
//! `server/index.js` baris ~417–476 dan `POST /api/models/:id/relink`. Kunci API disimpan di registri, tidak pernah dibalas ke UI.

use std::collections::BTreeSet;
use std::path::{Path as FsPath, PathBuf};
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::post;
use axum::{Json, Router};
use serde_json::{json, Value};

use crate::error::ApiError;
use crate::home::{resolve, s};
use crate::safety::gate;
use crate::safety_api::{host_of, scan_api_report};
use crate::server::AppState;
use crate::{caps, models, registry, storage};

type Res = Result<Json<Value>, ApiError>;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/models/api-list", post(api_list))
        .route("/api/models/add-api", post(add_api))
        .route("/api/models/import-external", post(import_external))
        .route("/api/models/:id/test", post(test_api))
        .route("/api/models/:id/caps", post(caps_check))
        .route("/api/models/:id/caps/probe-image", post(caps_probe_image))
        .route("/api/models/:id/relink", post(relink))
}

fn parse(b: &Bytes) -> Value {
    serde_json::from_slice(b).unwrap_or_else(|_| json!({}))
}

fn not_found(msg: &str) -> ApiError {
    ApiError::new(StatusCode::NOT_FOUND, msg)
}

fn models_dir(st: &AppState) -> Result<PathBuf, ApiError> {
    st.store.dir("models").ok_or_else(|| ApiError::bad("Pilih lokasi penyimpanan dulu."))
}

/// Bersihkan alamat dasar API: tanpa garis miring akhir, harus http(s). Pesan sama dengan Node.
pub fn clean_base(u: &str) -> Result<String, ApiError> {
    let v = u.trim().trim_end_matches('/').to_string();
    let Ok(x) = reqwest::Url::parse(&v) else {
        return Err(ApiError::bad("Alamat API tidak valid. Contoh: https://api.openai.com/v1"));
    };
    if x.scheme() != "http" && x.scheme() != "https" {
        return Err(ApiError::bad("Alamat API harus diawali http:// atau https://"));
    }
    Ok(v)
}

/// Pemeriksaan keamanan alamat API (kunci dikirim ke sana): http:// ke host luar, IP langsung, kredensial di alamat, dsb.
pub fn gate_api(base: &str, has_key: bool, force: bool) -> Result<(), ApiError> {
    gate(&scan_api_report(base, has_key), force, None)
}

fn truthy(v: &Value) -> bool {
    v.as_str().map(|t| !t.is_empty()).unwrap_or(false)
}

fn force_of(b: &Value) -> bool {
    b["force"].as_bool() == Some(true)
}

struct FetchErr {
    msg: String,
    /// Server terhubung, hanya saja daftar model tidak disediakan.
    reachable: bool,
}

fn client(secs: u64) -> reqwest::Client {
    reqwest::Client::builder().timeout(Duration::from_secs(secs)).build().unwrap_or_default()
}

async fn fetch_api_models(base: &str, key: &str) -> Result<Vec<String>, FetchErr> {
    let host = {
        let h = host_of(base);
        if h.is_empty() { base.to_string() } else { h }
    };
    let mut rb = client(10).get(format!("{base}/models"));
    if !key.is_empty() {
        rb = rb.bearer_auth(key);
    }
    let r = rb.send().await.map_err(|e| {
        let why = if e.is_timeout() {
            "waktu habis".to_string()
        } else if e.is_connect() {
            "sambungan gagal (server mati atau alamat salah)".to_string()
        } else {
            e.to_string()
        };
        FetchErr { msg: format!("Tidak bisa menghubungi {host}: {why}"), reachable: false }
    })?;
    let status = r.status().as_u16();
    if status == 401 || status == 403 {
        return Err(FetchErr { msg: format!("Kunci API ditolak ({status}). Periksa kunci dan hak aksesnya."), reachable: false });
    }
    if !r.status().is_success() {
        return Err(FetchErr { msg: format!("Server membalas {status}. Daftar model mungkin tidak disediakan — ketik nama modelnya secara manual."), reachable: true });
    }
    let j: Value = r.json().await.unwrap_or_else(|_| json!({}));
    let arr = j["data"].as_array().or_else(|| j["models"].as_array()).cloned().unwrap_or_default();
    let set: BTreeSet<String> = arr
        .iter()
        .filter_map(|m| m.as_str().map(String::from).or_else(|| m["id"].as_str().map(String::from)).or_else(|| m["name"].as_str().map(String::from)))
        .filter(|x| !x.is_empty())
        .collect();
    Ok(set.into_iter().collect())
}

fn public(st: &AppState, m: &Value) -> Value {
    models::public_model(m, &st.store.load_settings(), false)
}

async fn api_list(body: Bytes) -> Res {
    let b = parse(&body);
    let base = clean_base(b["baseUrl"].as_str().unwrap_or(""))?;
    let key = b["apiKey"].as_str().unwrap_or("").trim().to_string();
    gate_api(&base, !key.is_empty(), force_of(&b))?;
    let list = fetch_api_models(&base, &key).await.map_err(|e| ApiError::bad(e.msg))?;
    Ok(Json(json!({ "host": host_of(&base), "models": list })))
}

fn js_string(v: &Value) -> String {
    match v {
        Value::String(t) => t.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// `Number(x) || 128000` untuk angka atau teks angka.
fn ctx_from(v: &Value) -> u64 {
    let n = v.as_u64().or_else(|| v.as_f64().filter(|f| *f > 0.0).map(|f| f as u64)).or_else(|| v.as_str().and_then(|t| t.trim().parse::<f64>().ok()).filter(|f| *f > 0.0).map(|f| f as u64));
    n.filter(|n| *n > 0).unwrap_or(128_000)
}

async fn add_api(State(st): State<AppState>, body: Bytes) -> Res {
    let b = parse(&body);
    let mdir = models_dir(&st)?;
    let base = clean_base(b["baseUrl"].as_str().unwrap_or(""))?;
    let key = b["apiKey"].as_str().unwrap_or("").trim().to_string();
    gate_api(&base, !key.is_empty(), force_of(&b))?;
    let mut names: Vec<String> = Vec::new();
    for n in b["names"].as_array().into_iter().flatten() {
        let t = js_string(n).trim().to_string();
        if !t.is_empty() && !names.contains(&t) {
            names.push(t);
        }
    }
    if names.is_empty() {
        return Err(ApiError::bad("Pilih atau ketik minimal satu nama model."));
    }
    let ctx = ctx_from(&b["ctx"]);
    let mut out: Vec<Value> = Vec::new();
    for n in names {
        let dup = registry::list(&mdir).iter().any(|m| {
            m["source"].as_str() == Some("openai") && m["apiName"].as_str() == Some(n.as_str()) && m["baseUrl"].as_str().unwrap_or("").trim_end_matches('/') == base
        });
        if dup {
            continue;
        }
        let mut entry = json!({ "name": n, "source": "openai", "apiName": n, "baseUrl": base, "ctx": ctx });
        if !key.is_empty() {
            entry["apiKey"] = json!(key);
        }
        out.push(registry::add(&mdir, entry)?);
    }
    if out.is_empty() {
        return Err(ApiError::bad("Model-model itu sudah ada di daftar."));
    }
    if b["makeActive"].as_bool() != Some(false) {
        st.store.save_settings(&json!({ "activeModel": out[0]["id"] }))?;
    }
    Ok(Json(Value::Array(out.iter().map(|m| public(&st, m)).collect())))
}

async fn test_api(State(st): State<AppState>, Path(id): Path<String>, body: Bytes) -> Res {
    let b = parse(&body);
    let mdir = models_dir(&st)?;
    let Some(m) = registry::get(&mdir, &id).filter(|m| m["source"].as_str() == Some("openai")) else {
        return Err(not_found("Bukan model API."));
    };
    let settings = st.store.load_settings();
    let eng = &settings["engine"];
    let raw = if truthy(&m["baseUrl"]) { m["baseUrl"].as_str().unwrap_or("") } else { eng["openaiUrl"].as_str().unwrap_or("") };
    let base = clean_base(raw)?;
    let key = if truthy(&m["apiKey"]) { m["apiKey"].as_str().unwrap_or("") } else { eng["openaiKey"].as_str().unwrap_or("") }.to_string();
    gate_api(&base, !key.is_empty(), force_of(&b))?;
    match fetch_api_models(&base, &key).await {
        Ok(list) => {
            let listed = m["apiName"].as_str().map(|n| list.iter().any(|x| x == n)).unwrap_or(false);
            Ok(Json(json!({ "ok": true, "host": host_of(&base), "count": list.len(), "listed": listed })))
        }
        Err(e) if e.reachable => Ok(Json(json!({ "ok": true, "host": host_of(&base), "note": "Server terhubung, tetapi tidak menyediakan daftar model." }))),
        Err(e) => Err(ApiError::bad(e.msg)),
    }
}

async fn import_external(State(st): State<AppState>) -> Res {
    let mdir = models_dir(&st)?;
    let settings = st.store.load_settings();
    let eng = &settings["engine"];
    let url = eng["openaiUrl"].as_str().unwrap_or("");
    if url.is_empty() {
        return Err(ApiError::bad("Isi URL server OpenAI-compatible di Pengaturan → Mesin."));
    }
    let mut rb = client(8).get(format!("{}/models", url.trim_end_matches('/')));
    if truthy(&eng["openaiKey"]) {
        rb = rb.bearer_auth(eng["openaiKey"].as_str().unwrap_or(""));
    }
    let r = rb.send().await.map_err(|e| ApiError::bad(format!("Tidak bisa menghubungi server: {e}")))?;
    if !r.status().is_success() {
        return Err(ApiError::bad(format!("Server membalas {}", r.status().as_u16())));
    }
    let j: Value = r.json().await.map_err(|e| ApiError::bad(e.to_string()))?;
    let mut out: Vec<Value> = Vec::new();
    for m in j["data"].as_array().into_iter().flatten() {
        let Some(id) = m["id"].as_str() else { continue };
        let added = registry::add(&mdir, json!({ "name": id, "source": "openai", "apiName": id, "ctx": 128000 }))?;
        out.push(public(&st, &added));
    }
    Ok(Json(Value::Array(out)))
}

// ───────────────────────── Kemampuan model (gambar/video/SVG) ─────────────────────────
// Dasarnya bukti nyata (lihat caps.rs), disimpan di model sebagai `caps`.

fn api_conn(settings: &Value, m: &Value) -> Result<(String, String), ApiError> {
    let eng = &settings["engine"];
    let raw = if truthy(&m["baseUrl"]) { m["baseUrl"].as_str().unwrap_or("") } else { eng["openaiUrl"].as_str().unwrap_or("") };
    let base = clean_base(raw)?;
    let key = if truthy(&m["apiKey"]) { m["apiKey"].as_str().unwrap_or("") } else { eng["openaiKey"].as_str().unwrap_or("") }.to_string();
    Ok((base, key))
}

/// Kumpulkan bukti kemampuan dari sumber yang tahu: isi berkas (model lokal), Ollama `/api/show`, atau daftar model server API.
/// `None` = tidak ada sumber yang bisa memastikan (bukan berarti "tidak bisa").
pub async fn detect_caps(st: &AppState, m: &Value) -> Option<caps::Finding> {
    let settings = st.store.load_settings();
    match m["source"].as_str() {
        Some("local") => {
            let mut best: Option<caps::Finding> = None;
            for p in m["paths"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                if let Some(f) = caps::inspect_file(FsPath::new(p)) {
                    if f.image == Some(true) || f.video == Some(true) {
                        return Some(f);
                    }
                    best = best.or(Some(f));
                }
            }
            best
        }
        Some("ollama") => {
            let url = crate::ollama::url_of(&settings);
            let name = m["apiName"].as_str()?;
            let r = client(15).post(format!("{url}/api/show")).json(&json!({ "model": name })).send().await.ok()?;
            if !r.status().is_success() {
                return None;
            }
            caps::from_ollama_show(&r.json::<Value>().await.ok()?)
        }
        Some("openai") => {
            let (base, key) = api_conn(&settings, m).ok()?;
            gate_api(&base, !key.is_empty(), false).ok()?;
            let mut rb = client(10).get(format!("{base}/models"));
            if !key.is_empty() {
                rb = rb.bearer_auth(&key);
            }
            let j: Value = rb.send().await.ok()?.json().await.ok()?;
            let name = m["apiName"].as_str()?;
            let e = j["data"].as_array().or_else(|| j["models"].as_array())?.iter().find(|x| x["id"].as_str() == Some(name) || x["name"].as_str() == Some(name))?;
            caps::from_api_entry(e)
        }
        _ => None,
    }
}

/// Simpan temuan baru ke model (sumber lebih kuat tidak ditimpa yang lebih lemah). Kembalian: model terbarui.
pub fn save_caps(st: &AppState, m: &Value, new: &Value) -> Value {
    let merged = caps::merge_caps(&m["caps"], new);
    if let (Ok(mdir), Some(id)) = (models_dir(st), m["id"].as_str()) {
        if let Ok(Some(u)) = registry::update(&mdir, id, &json!({ "caps": merged })) {
            return u;
        }
    }
    let mut o = m.clone();
    o["caps"] = merged;
    o
}

/// Pastikan kemampuan gambar/video model ini sudah dicek dari bukti. Hasil dicatat di model; yang belum bisa
/// dipastikan dicoba lagi paling cepat sejam kemudian (kecuali `force`). Kembalian: model terbarui (atau apa adanya).
pub async fn ensure_caps(st: &AppState, m: &Value, force: bool) -> Value {
    let known = |k: &str| m["caps"][k]["v"].is_boolean();
    if !force && known("image") && known("video") {
        return m.clone();
    }
    let now = crate::store::now_ms() as u64;
    if !force && m["capsTried"].as_u64().is_some_and(|t| now.saturating_sub(t) < 3_600_000) {
        return m.clone();
    }
    match detect_caps(st, m).await {
        Some(f) => save_caps(st, m, &f.to_caps(now)),
        None => {
            if let (Ok(mdir), Some(id)) = (models_dir(st), m["id"].as_str()) {
                if let Ok(Some(u)) = registry::update(&mdir, id, &json!({ "capsTried": now })) {
                    return u;
                }
            }
            m.clone()
        }
    }
}

async fn caps_check(State(st): State<AppState>, Path(id): Path<String>) -> Res {
    let mdir = models_dir(&st)?;
    let Some(m) = registry::get(&mdir, &id) else {
        return Err(not_found("Model tidak ditemukan."));
    };
    let m2 = ensure_caps(&st, &m, true).await;
    Ok(Json(json!({ "caps": m2["caps"], "source": m2["source"], "canProbeImage": m2["source"].as_str() == Some("openai") })))
}

/// Uji NYATA untuk model API: benar-benar meminta satu gambar kecil. Bisa berbiaya di sisi penyedia, jadi hanya
/// dijalankan atas permintaan pengguna (tombol di Model).
async fn caps_probe_image(State(st): State<AppState>, Path(id): Path<String>, body: Bytes) -> Res {
    let b = parse(&body);
    let mdir = models_dir(&st)?;
    let Some(m) = registry::get(&mdir, &id).filter(|m| m["source"].as_str() == Some("openai")) else {
        return Err(not_found("Bukan model API."));
    };
    let settings = st.store.load_settings();
    let (base, key) = api_conn(&settings, &m)?;
    gate_api(&base, !key.is_empty(), force_of(&b))?;
    let api_name = m["apiName"].as_str().unwrap_or("").to_string();
    let mut rb = client(120).post(format!("{base}/images/generations")).json(&json!({ "model": api_name, "prompt": "a simple red circle on a white background", "n": 1, "size": "1024x1024" }));
    if !key.is_empty() {
        rb = rb.bearer_auth(&key);
    }
    let r = rb.send().await.map_err(|e| ApiError::bad(format!("Uji tidak selesai: {e}")))?;
    let status = r.status().as_u16();
    let j: Value = r.json().await.unwrap_or_else(|_| json!({}));
    let msg: String = j["error"]["message"].as_str().unwrap_or("").chars().take(160).collect();
    let low = msg.to_lowercase();
    let ok = status == 200 && j["data"].as_array().is_some_and(|a| !a.is_empty());
    let denied = matches!(status, 404 | 405) || (matches!(status, 400 | 422) && ["not supported", "does not exist", "invalid model", "unknown model", "not found", "only supports", "no such model"].iter().any(|k| low.contains(k)));
    let now = crate::store::now_ms() as u64;
    let (new, note) = if ok {
        (caps::image_probe_caps(true, "uji: server mengembalikan gambar", now), "Lulus: model ini benar membuat gambar.".to_string())
    } else if denied {
        let why = if msg.is_empty() { format!("uji: server menjawab {status}") } else { format!("uji: server menolak ({msg})") };
        (caps::image_probe_caps(false, &why, now), format!("Model ini tidak membuat gambar ({why})."))
    } else {
        return Err(ApiError::bad(format!("Uji belum bisa disimpulkan (server membalas {status}{}). Tidak ada yang diubah.", if msg.is_empty() { String::new() } else { format!(": {msg}") })));
    };
    let m2 = save_caps(&st, &m, &new);
    Ok(Json(json!({ "ok": ok, "note": note, "caps": m2["caps"] })))
}

/// Simpan relatif terhadap folder model bila berada di dalamnya; selain itu absolut (`toStored` di Node).
fn to_stored(models_dir: &FsPath, abs: &FsPath) -> String {
    let a = resolve(abs);
    let d = resolve(models_dir);
    if storage::inside(&a, &d) {
        if let Ok(rel) = a.strip_prefix(&d) {
            return s(rel);
        }
    }
    s(&a)
}

async fn relink(State(st): State<AppState>, Path(id): Path<String>, body: Bytes) -> Res {
    let b = parse(&body);
    let mdir = models_dir(&st)?;
    let Some(m) = registry::get(&mdir, &id).filter(|m| m["source"].as_str() == Some("local")) else {
        return Err(not_found("Model tidak ada."));
    };
    let info = models::inspect_local(b["path"].as_str().unwrap_or(""))?;
    if info["complete"].as_bool() != Some(true) {
        let miss: Vec<&str> = info["missing"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        return Err(ApiError::bad(format!("Pecahan belum lengkap, kurang: {}", miss.join(", "))));
    }
    if st.llama.model_id().as_deref() == Some(id.as_str()) {
        st.llama.stop().await;
    }
    let parts: Vec<PathBuf> = info["parts"].as_array().into_iter().flatten().filter_map(|p| p["path"].as_str()).map(PathBuf::from).collect();
    let files: Vec<Value> = parts.iter().map(|p| json!(to_stored(&mdir, p))).collect();
    let all_outside = parts.iter().all(|p| !storage::inside(&resolve(p), &resolve(&mdir)));
    let quant = if info["quant"].is_null() { m["quant"].clone() } else { info["quant"].clone() };
    let out = registry::update(&mdir, &id, &json!({ "files": files, "size": info["size"], "quant": quant, "linked": all_outside, "ollamaOnly": false }))?
        .ok_or_else(|| not_found("Model tidak ada."))?;
    Ok(Json(public(&st, &out)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_base_menolak_alamat_buruk() {
        assert_eq!(clean_base(" https://api.openai.com/v1/// ").ok().as_deref(), Some("https://api.openai.com/v1"));
        assert!(clean_base("bukan alamat").is_err());
        assert!(clean_base("ftp://contoh.com").is_err());
        assert!(clean_base("").is_err());
    }

    #[test]
    fn ctx_bawaan_128k() {
        assert_eq!(ctx_from(&json!(null)), 128_000);
        assert_eq!(ctx_from(&json!(0)), 128_000);
        assert_eq!(ctx_from(&json!(32000)), 32_000);
        assert_eq!(ctx_from(&json!("16000")), 16_000);
        assert_eq!(ctx_from(&json!("abc")), 128_000);
    }

    #[test]
    fn gerbang_api_menahan_http_luar_dengan_kunci() {
        let e = gate_api("http://api.contoh.com/v1", true, false).err().unwrap();
        assert_eq!(e.status, StatusCode::CONFLICT);
        assert_eq!(e.code.as_deref(), Some("UNSAFE"));
        assert!(gate_api("http://api.contoh.com/v1", true, true).is_ok());
        assert!(gate_api("https://api.openai.com/v1", true, false).is_ok());
    }
}
