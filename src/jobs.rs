//! Job pemasangan ala Steam: unduh/salin -> verifikasi -> (pasang mesin) -> daftarkan -> muat -> siap.
//! Port dari `server/models/installer.js` + `downloader.js`. Unduhan satu koneksi yang bisa dilanjutkan (Range + .part).
//! Pembaruan job dikirim ke UI lewat kanal SSE global sebagai kejadian "job".

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use regex::Regex;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tokio::sync::watch;

use crate::chatstream::wait_abort;
use crate::config::atomic_write;
use crate::engine;
use crate::error::ApiError;
use crate::hf::{FileRef, Variant};
use crate::home::{resolve, s};
use crate::registry;
use crate::runs;
use crate::server::AppState;
use crate::storage;
use crate::store::{now_ms, uid};

// ---------------------------------------------------------------- galat & util

pub enum JErr {
    Paused,
    Fail(String),
}

// JErr sengaja tidak mengimplementasikan Display (menghindari bentrok dengan `From<T> for T`).
impl<E: std::fmt::Display> From<E> for JErr {
    fn from(e: E) -> Self {
        JErr::Fail(e.to_string())
    }
}

fn fail<T>(m: impl Into<String>) -> Result<T, JErr> {
    Err(JErr::Fail(m.into()))
}

struct Speedo {
    s: VecDeque<(Instant, u64)>,
}

impl Speedo {
    fn new() -> Self {
        Speedo { s: VecDeque::new() }
    }
    fn trim(&mut self) {
        while self.s.front().map(|f| f.0.elapsed() > Duration::from_secs(4)).unwrap_or(false) {
            self.s.pop_front();
        }
    }
    fn add(&mut self, n: u64) {
        self.s.push_back((Instant::now(), n));
        self.trim();
    }
    fn bps(&mut self) -> f64 {
        self.trim();
        let Some(first) = self.s.front() else { return 0.0 };
        let total: u64 = self.s.iter().map(|x| x.1).sum();
        let span = first.0.elapsed().as_secs_f64().max(1.0);
        total as f64 / span
    }
}

pub enum Prog {
    Init { done: u64, size: u64 },
    Bytes(u64),
}

// ---------------------------------------------------------------- penyimpanan job

struct Entry {
    job: Value,
    ctl: Option<watch::Sender<bool>>,
    last_emit: Instant,
}

#[derive(Default)]
pub struct Jobs {
    map: Mutex<HashMap<String, Entry>>,
}

impl Jobs {
    pub fn list(&self) -> Vec<Value> {
        let mut v: Vec<Value> = self.map.lock().unwrap().values().map(|e| e.job.clone()).collect();
        v.sort_by(|a, b| b["createdAt"].as_u64().unwrap_or(0).cmp(&a["createdAt"].as_u64().unwrap_or(0)));
        v
    }
    pub fn get(&self, id: &str) -> Option<Value> {
        self.map.lock().unwrap().get(id).map(|e| e.job.clone())
    }
}

fn emit(app: &AppState, id: &str, force: bool) {
    let job = {
        let mut m = app.jobs.map.lock().unwrap();
        let Some(e) = m.get_mut(id) else { return };
        if !force && e.last_emit.elapsed() < Duration::from_millis(200) {
            return;
        }
        e.last_emit = Instant::now();
        e.job.clone()
    };
    let _ = app.bus.send(("job".into(), job));
}

fn upd(app: &AppState, id: &str, force: bool, f: impl FnOnce(&mut Value)) {
    {
        let mut m = app.jobs.map.lock().unwrap();
        if let Some(e) = m.get_mut(id) {
            f(&mut e.job);
        }
    }
    emit(app, id, force);
}

fn persist(app: &AppState) {
    let Some(dir) = app.store.dir("partial") else { return };
    let list: Vec<Value> = app
        .jobs
        .list()
        .into_iter()
        .filter(|j| !matches!(j["state"].as_str(), Some("ready" | "canceled")))
        .collect();
    let _ = atomic_write(&dir.join("jobs.json"), &serde_json::to_string(&list).unwrap_or_default());
}

/// Dipanggil saat server mulai: job yang terputus dijadikan "dijeda" supaya bisa dilanjutkan.
pub fn restore(app: &AppState) {
    let Some(dir) = app.store.dir("partial") else { return };
    let Ok(t) = std::fs::read_to_string(dir.join("jobs.json")) else { return };
    let Ok(list) = serde_json::from_str::<Vec<Value>>(&t) else { return };
    let mut m = app.jobs.map.lock().unwrap();
    for mut j in list {
        if matches!(j["state"].as_str(), Some("downloading" | "verifying" | "preparing" | "loading" | "queued")) {
            j["state"] = json!("paused");
            j["speed"] = json!(0);
            j["eta"] = Value::Null;
            j["note"] = json!("Dilanjutkan dari sesi sebelumnya — tekan Lanjut.");
        }
        let id = j["id"].as_str().unwrap_or("").to_string();
        if !id.is_empty() {
            m.insert(id, Entry { job: j, ctl: None, last_emit: Instant::now() });
        }
    }
}

fn insert(app: &AppState, job: Value) -> Value {
    let id = job["id"].as_str().unwrap_or("").to_string();
    app.jobs.map.lock().unwrap().insert(id.clone(), Entry { job: job.clone(), ctl: None, last_emit: Instant::now().checked_sub(Duration::from_secs(1)).unwrap_or_else(Instant::now) });
    persist(app);
    emit(app, &id, true);
    spawn_run(app, &id);
    job
}

pub fn spawn_run(app: &AppState, id: &str) {
    let app = app.clone();
    let id = id.to_string();
    tokio::spawn(async move { run(app, id).await });
}

// ---------------------------------------------------------------- pembuatan job

fn models_root(app: &AppState) -> Result<PathBuf, ApiError> {
    app.store.dir("models").ok_or_else(|| ApiError::bad("Pilih lokasi penyimpanan dulu."))
}

/// `reserve` = sisa SSD minimum yang dijaga (Pengaturan → Sumber daya → SSD); 0 = tidak ada.
fn check_free(root: &Path, need: u64, reserve: u64) -> Result<(), ApiError> {
    if let Some(free) = storage::disk_free(root) {
        if need > 0 && (free as f64) < need as f64 * 1.02 + 256.0 * 1024.0 * 1024.0 + reserve as f64 {
            return Err(ApiError::bad(format!(
                "Ruang disk kurang: butuh ± {:.1} GB{}, tersisa {:.1} GB di {}.",
                need as f64 / 1e9,
                if reserve > 0 { format!(" (+ cadangan SSD {:.1} GB)", reserve as f64 / 1e9) } else { String::new() },
                free as f64 / 1e9,
                root.display()
            )));
        }
    }
    Ok(())
}

fn ssd_reserve(app: &AppState) -> u64 {
    crate::resources::ssd_reserve(&app.store.load_settings())
}

pub struct ModelOpts {
    pub name: Option<String>,
    pub repo: Option<String>,
    pub ctx: Option<u64>,
    pub gpu_layers: Option<i64>,
    pub make_active: bool,
    pub mmproj: Option<FileRef>,
    pub continuation: Option<(String, String)>,
    /// "llama.cpp" atau "ollama"
    pub via: String,
}

fn opts_json(o: &ModelOpts) -> Value {
    json!({ "ctx": o.ctx.unwrap_or(8192), "gpuLayers": o.gpu_layers, "makeActive": o.make_active, "via": o.via })
}

fn cont_json(c: &Option<(String, String)>) -> Value {
    match c {
        Some((chat, text)) => json!({ "chatId": chat, "text": text }),
        None => Value::Null,
    }
}

pub fn create_model_job(app: &AppState, v: &Variant, o: ModelOpts) -> Result<Value, ApiError> {
    let name = o.name.clone().filter(|n| !n.trim().is_empty()).unwrap_or_else(|| v.name.clone()).trim().to_string();
    // llama.cpp: folder model NeVa. Ollama: folder GGUF khusus (Ollama menyalin ke penyimpanannya sendiri).
    let root = if o.via == "ollama" { app.store.dir("ollamaGguf").ok_or_else(|| ApiError::bad("Pilih lokasi penyimpanan dulu."))? } else { models_root(app)? };
    check_free(&root, v.size + o.mmproj.as_ref().map(|m| m.size).unwrap_or(0), ssd_reserve(app))?;
    let base = |p: &str| p.rsplit('/').next().unwrap_or("").to_string();
    let files: Vec<Value> = v.files.iter().map(|f| json!({ "name": base(&f.path), "url": f.url, "size": f.size, "sha256": f.sha256, "done": 0 })).collect();
    let mm = o.mmproj.as_ref().map(|m| json!({ "name": base(&m.path), "url": m.url, "size": m.size, "sha256": m.sha256, "done": 0 })).unwrap_or(Value::Null);
    let total: u64 = v.files.iter().map(|f| f.size).sum::<u64>() + o.mmproj.as_ref().map(|m| m.size).unwrap_or(0);
    let job = json!({
        "id": uid("j_"), "kind": "model", "name": name, "repo": o.repo, "quant": v.quant,
        "files": files, "mmproj": mm, "dir": registry::slug(&name), "root": s(&root),
        "total": total, "done": 0, "speed": 0, "eta": null,
        "stages": ["unduh", "verifikasi", "siapkan", "muat", "siap"], "stage": "unduh", "state": "queued",
        "error": null, "note": null, "opts": opts_json(&o), "continuation": cont_json(&o.continuation),
        "modelId": null, "createdAt": now_ms(),
    });
    Ok(insert(app, job))
}

pub struct LocalOpts {
    pub name: Option<String>,
    pub mode: String,
    pub ctx: Option<u64>,
    pub gpu_layers: Option<i64>,
    pub make_active: bool,
    pub continuation: Option<(String, String)>,
    pub via: String,
    /// Proyektor gambar (mmproj) untuk model vision: (path, ukuran). Ikut disalin/ditautkan dan didaftarkan bersama modelnya.
    pub mmproj: Option<(String, u64)>,
}

pub fn create_local_job(app: &AppState, info: &Value, o: LocalOpts) -> Result<Value, ApiError> {
    let name = o.name.clone().filter(|n| !n.trim().is_empty()).or_else(|| info["name"].as_str().map(String::from)).unwrap_or_else(|| "model".into()).trim().to_string();
    let root = models_root(app)?;
    let parts: Vec<(String, u64)> = info["parts"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|p| (p["path"].as_str().unwrap_or("").to_string(), p["size"].as_u64().unwrap_or(0)))
        .collect();
    let total: u64 = parts.iter().map(|p| p.1).sum::<u64>() + o.mmproj.as_ref().map(|m| m.1).unwrap_or(0);
    if o.mode == "copy" {
        check_free(&root, total, ssd_reserve(app)).map_err(|e| ApiError::bad(format!("{} Pilih \"Pakai di tempat\".", e.error)))?;
    }
    let files: Vec<Value> = parts
        .iter()
        .map(|(p, sz)| json!({ "name": Path::new(p).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), "src": p, "size": sz, "sha256": null, "done": 0 }))
        .collect();
    let link = o.mode == "link";
    let opts = ModelOpts { name: None, repo: None, ctx: o.ctx, gpu_layers: o.gpu_layers, make_active: o.make_active, mmproj: None, continuation: o.continuation.clone(), via: o.via.clone() };
    let mm = o.mmproj.as_ref().map(|(p, sz)| json!({ "name": Path::new(p).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), "src": p, "size": sz, "sha256": null, "done": 0 })).unwrap_or(Value::Null);
    let job = json!({
        "id": uid("j_"), "kind": "model", "name": name, "repo": null, "quant": info["quant"],
        "files": files, "mmproj": mm, "local": { "mode": o.mode },
        "dir": if link { Value::Null } else { json!(registry::slug(&name)) }, "root": s(&root),
        "total": total, "done": 0, "speed": 0, "eta": null,
        "stages": if link { json!(["verifikasi", "siapkan", "muat", "siap"]) } else { json!(["salin", "verifikasi", "siapkan", "muat", "siap"]) },
        "stage": if link { "verifikasi" } else { "salin" }, "state": "queued", "error": null, "note": null,
        "opts": opts_json(&opts), "continuation": cont_json(&o.continuation), "modelId": null, "createdAt": now_ms(),
    });
    Ok(insert(app, job))
}

pub fn create_engine_job(app: &AppState, which: &str) -> Result<Value, ApiError> {
    let ollama = which == "ollama";
    let job = json!({
        "id": uid("j_"), "kind": "engine", "engine": if ollama { "ollama" } else { "llama" },
        "name": if ollama { "Ollama" } else { "Mesin llama.cpp" }, "stages": ["mesin", "siap"], "stage": "mesin",
        "state": "queued", "total": 0, "done": 0, "speed": 0, "eta": null, "files": [], "error": null,
        "continuation": null, "createdAt": now_ms(),
    });
    Ok(insert(app, job))
}

/// Nama folder khusus (di dalam folder model) tempat GGUF llama.cpp "dilepas". Tidak terdaftar di NeVa, jadi tidak tampil di aplikasi.
pub const RELEASED_DIR: &str = "_dilepas";

/// True bila berkas model ini dipindah (bukan dihapus) saat dilepas: model llama.cpp lokal yang berkasnya dikelola NeVa.
fn keep_gguf(m: &Value, settings: &Value) -> bool {
    m["source"].as_str() == Some("local") && crate::models::via_of(m, settings) == "llama.cpp" && m["linked"].as_bool() != Some(true)
}

/// Folder khusus (di dalam folder model) tempat GGUF hasil "Ekstrak" / "simpan GGUF saat hapus" disimpan.
/// Tidak terdaftar di NeVa, jadi tidak tampil di daftar model dan tidak berdampak apa pun pada model.
pub const EXTRACT_DIR: &str = "_ekstrak";

/// Nama berkas .gguf yang aman dari nama model.
fn gguf_file_name(name: &str) -> String {
    let cleaned: String = name.chars().map(|c| if c.is_alphanumeric() || matches!(c, '.' | '_' | '-' | ' ') { c } else { '-' }).collect();
    let base: String = cleaned.trim().trim_matches('.').chars().take(100).collect();
    let base = base.trim().to_string();
    let base = if base.is_empty() { "model".to_string() } else { base };
    if base.to_lowercase().ends_with(".gguf") { base } else { format!("{base}.gguf") }
}

/// Model lokal yang dijalankan lewat Ollama NeVa.
fn is_ollama_local(m: &Value, settings: &Value) -> bool {
    m["source"].as_str() == Some("local") && crate::models::via_of(m, settings) == "ollama"
}

/// Job "extract": salin model dari Ollama NeVa menjadi berkas .gguf di folder `_ekstrak` (model tidak diubah).
pub fn create_extract_job(app: &AppState, model_id: &str) -> Result<Value, ApiError> {
    if let Some(j) = app.jobs.list().into_iter().find(|j| {
        j["kind"].as_str() == Some("extract") && j["modelId"].as_str() == Some(model_id) && matches!(j["state"].as_str(), Some("queued" | "downloading" | "paused"))
    }) {
        return Ok(j);
    }
    let mdir = models_root(app)?;
    let m = registry::get(&mdir, model_id).ok_or_else(|| ApiError::bad("Model tidak ada."))?;
    let settings = app.store.load_settings();
    if !(m["source"].as_str() == Some("ollama") || is_ollama_local(&m, &settings)) {
        return Err(ApiError::bad("Ekstrak hanya untuk model yang dijalankan lewat Ollama."));
    }
    let (_, size) = crate::tidy::model_blob(app, &m).ok_or_else(|| ApiError::bad("Model ini tidak ada (lagi) di Ollama NeVa, jadi tidak ada yang bisa diekstrak."))?;
    let name = m["name"].as_str().unwrap_or(model_id).to_string();
    let dest = free_dest(&mdir.join(EXTRACT_DIR), &gguf_file_name(&name));
    check_free(&mdir, size, ssd_reserve(app))?;
    let fname = dest.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let job = json!({
        "id": uid("j_"), "kind": "extract", "name": name, "modelId": model_id, "dest": s(&dest),
        "files": [{ "name": fname, "size": size, "done": 0 }], "mmproj": Value::Null,
        "total": size, "done": 0, "speed": 0, "eta": null,
        "stages": ["salin", "selesai"], "stage": "salin", "state": "queued",
        "error": null, "note": null, "continuation": null, "createdAt": now_ms(),
    });
    Ok(insert(app, job))
}

/// Pindahkan satu berkas; rename dulu (instan di disk yang sama), kalau gagal salin lalu hapus asli.
fn move_file(src: &Path, dest: &Path) -> std::io::Result<()> {
    if let Some(p) = dest.parent() {
        std::fs::create_dir_all(p)?;
    }
    if std::fs::rename(src, dest).is_ok() {
        return Ok(());
    }
    std::fs::copy(src, dest)?;
    if let Err(e) = std::fs::remove_file(src) {
        let _ = std::fs::remove_file(dest);
        return Err(e);
    }
    Ok(())
}

/// Tujuan yang belum dipakai: `base/<nama>`, atau `base/<nama>-2.gguf` dst bila sudah ada.
fn free_dest(base: &Path, rel: &str) -> PathBuf {
    let first = base.join(rel);
    if !first.exists() {
        return first;
    }
    let (stem, ext) = match rel.rsplit_once('.') {
        Some((a, b)) => (a.to_string(), format!(".{b}")),
        None => (rel.to_string(), String::new()),
    };
    for n in 2..1000 {
        let c = base.join(format!("{stem}-{n}{ext}"));
        if !c.exists() {
            return c;
        }
    }
    first
}

/// Job "uninstall": hapus model lewat halaman Tambah & unduhan (bongkar dari memori, hapus dari daftar, hapus berkas).
pub fn create_uninstall_job(app: &AppState, model_id: &str, delete_files: bool, save_gguf: bool) -> Result<Value, ApiError> {
    if let Some(j) = app.jobs.list().into_iter().find(|j| {
        j["kind"].as_str() == Some("uninstall") && j["modelId"].as_str() == Some(model_id) && matches!(j["state"].as_str(), Some("queued" | "preparing"))
    }) {
        return Ok(j);
    }
    let mdir = models_root(app)?;
    let m = registry::get(&mdir, model_id).ok_or_else(|| ApiError::bad("Model tidak ada."))?;
    let name = m["name"].as_str().unwrap_or(model_id).to_string();
    // Model llama.cpp (GGUF terkelola) tidak dihapus: berkasnya dipindah ke folder khusus supaya bisa diurus manual.
    let keep = delete_files && keep_gguf(&m, &app.store.load_settings());
    // Model Ollama: bila diminta, GGUF-nya diekstrak ke folder khusus dulu sebelum modelnya dibuang dari Ollama.
    let save = save_gguf && delete_files && is_ollama_local(&m, &app.store.load_settings());
    let stages = if save { json!(["bongkar", "ekstrak", "daftar", "berkas", "selesai"]) } else { json!(["bongkar", "daftar", "berkas", "selesai"]) };
    let job = json!({
        "id": uid("j_"), "kind": "uninstall", "name": name, "modelId": model_id, "deleteFiles": delete_files, "keepFiles": keep, "saveGguf": save,
        "stages": stages, "stage": "bongkar", "state": "preparing",
        "total": 0, "done": 0, "speed": 0, "eta": null, "files": [], "locked": [], "removed": 0, "error": null,
        "continuation": null, "createdAt": now_ms(),
    });
    Ok(insert(app, job))
}

// ---------------------------------------------------------------- kontrol

pub fn pause(app: &AppState, id: &str) -> bool {
    let mut paused_now = false;
    let found = {
        let mut m = app.jobs.map.lock().unwrap();
        match m.get_mut(id) {
            None => false,
            Some(e) => {
                if let Some(c) = &e.ctl {
                    let _ = c.send(true);
                } else if matches!(e.job["state"].as_str(), Some("queued" | "downloading")) {
                    e.job["state"] = json!("paused");
                    paused_now = true;
                }
                true
            }
        }
    };
    if paused_now {
        emit(app, id, true);
    }
    found
}

pub fn resume(app: &AppState, id: &str) -> bool {
    let ok = {
        let mut m = app.jobs.map.lock().unwrap();
        match m.get_mut(id) {
            Some(e) if e.ctl.is_none() && matches!(e.job["state"].as_str(), Some("paused" | "error")) => {
                e.job["state"] = json!("queued");
                e.job["error"] = Value::Null;
                true
            }
            _ => false,
        }
    };
    if ok {
        emit(app, id, true);
        spawn_run(app, id);
    }
    ok
}

pub fn cancel(app: &AppState, id: &str, remove_files: bool) -> Option<Value> {
    let (job, was_running) = {
        let mut m = app.jobs.map.lock().unwrap();
        let e = m.get_mut(id)?;
        e.job["state"] = json!("canceled");
        e.job["removeFiles"] = json!(remove_files);
        let running = e.ctl.is_some();
        if let Some(c) = &e.ctl {
            let _ = c.send(true);
        }
        (e.job.clone(), running)
    };
    if job["kind"].as_str() == Some("extract") {
        if let Some(d) = job["dest"].as_str() {
            let _ = std::fs::remove_file(format!("{d}.part"));
        }
    }
    let moved = job["local"]["mode"].as_str() == Some("move");
    if remove_files && !moved && job["modelId"].is_null() {
        if let (Some(root), Some(dir)) = (job["root"].as_str(), job["dir"].as_str()) {
            let _ = std::fs::remove_dir_all(Path::new(root).join(dir));
        }
    }
    emit(app, id, true);
    let app2 = app.clone();
    let id2 = id.to_string();
    tokio::spawn(async move {
        // Job yang sedang jalan dibersihkan oleh `run` sendiri (setelah pekerjaannya benar-benar berhenti);
        // job yang dijeda/antre tidak punya `run`, jadi dibersihkan di sini.
        if !was_running {
            rollback_model(&app2, &id2).await;
        }
        tokio::time::sleep(Duration::from_millis(1500)).await;
        // Tunggu `run` selesai membatalkan + membersihkan sebelum job dibuang dari daftar.
        for _ in 0..240 {
            let busy = app2.jobs.map.lock().unwrap().get(&id2).map(|e| e.ctl.is_some()).unwrap_or(false);
            if !busy {
                break;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        app2.jobs.map.lock().unwrap().remove(&id2);
        persist(&app2);
    });
    persist(app);
    Some(job)
}

/// Dibatalkan = dianggap tidak pernah ada: model yang sempat didaftarkan (daftar model, `neva-<id>` di Ollama,
/// blob yatim, berkas hasil unduh/salinan) dibuang. Berkas asli milik pengguna ("dipakai di tempat") tidak pernah disentuh.
async fn rollback_model(app: &AppState, id: &str) {
    let Some(job) = app.jobs.get(id) else { return };
    if !matches!(job["kind"].as_str(), None | Some("model")) {
        return;
    }
    let Some(mid) = job["modelId"].as_str().map(String::from) else { return };
    let Some(mdir) = app.store.dir("models") else { return };
    if app.llama.model_id().as_deref() == Some(mid.as_str()) {
        app.llama.stop().await;
    }
    if registry::get(&mdir, &mid).map(|m| m["source"].as_str() == Some("local")).unwrap_or(false) {
        crate::tidy::drop_model(app, &mid).await;
    }
    let moved = job["local"]["mode"].as_str() == Some("move");
    let del_files = job["removeFiles"].as_bool().unwrap_or(true) && !moved;
    let extra: Vec<PathBuf> = if del_files { app.store.dir("ollamaGguf").into_iter().collect() } else { Vec::new() };
    registry::remove_report(&mdir, &mid, del_files, &extra);
    if del_files {
        if let (Some(root), Some(dir)) = (job["root"].as_str(), job["dir"].as_str()) {
            let _ = std::fs::remove_dir_all(Path::new(root).join(dir));
        }
    }
    if app.store.load_settings()["activeModel"].as_str() == Some(mid.as_str()) {
        let next = registry::list(&mdir).first().map(|m| m["id"].clone()).unwrap_or(Value::Null);
        let _ = app.store.save_settings(&json!({ "activeModel": next }));
    }
    upd(app, id, true, |j| j["modelId"] = Value::Null);
}

pub fn dismiss(app: &AppState, id: &str) -> bool {
    let removed = {
        let mut m = app.jobs.map.lock().unwrap();
        match m.get(id) {
            Some(e) if e.ctl.is_none() => {
                m.remove(id);
                true
            }
            _ => false,
        }
    };
    if removed {
        persist(app);
    }
    removed
}

// ---------------------------------------------------------------- pelaksana

async fn run(app: AppState, id: String) {
    let (tx, rx) = watch::channel(false);
    {
        let mut m = app.jobs.map.lock().unwrap();
        let Some(e) = m.get_mut(&id) else { return };
        if e.ctl.is_some() {
            return;
        }
        e.ctl = Some(tx);
    }
    let kind = app.jobs.get(&id).map(|j| j["kind"].as_str().unwrap_or("model").to_string()).unwrap_or_default();
    let res = match kind.as_str() {
        "engine" => run_engine(&app, &id, rx).await,
        "uninstall" => run_uninstall(&app, &id).await,
        "extract" => run_extract(&app, &id, rx).await,
        _ => run_model(&app, &id, rx).await,
    };
    let canceled = app.jobs.get(&id).map(|j| j["state"].as_str() == Some("canceled")).unwrap_or(true);
    match res {
        Ok(()) => {}
        Err(JErr::Paused) => {
            if !canceled {
                upd(&app, &id, true, |j| {
                    j["state"] = json!("paused");
                    j["speed"] = json!(0);
                    j["eta"] = Value::Null;
                });
            }
        }
        Err(JErr::Fail(m)) => upd(&app, &id, true, |j| {
            j["state"] = json!("error");
            j["error"] = json!(m);
            j["speed"] = json!(0);
            j["eta"] = Value::Null;
        }),
    }
    if canceled {
        rollback_model(&app, &id).await;
    }
    if let Some(e) = app.jobs.map.lock().unwrap().get_mut(&id) {
        e.ctl = None;
    }
    persist(&app);
}

async fn run_uninstall(app: &AppState, id: &str) -> Result<(), JErr> {
    let job = app.jobs.get(id).ok_or_else(|| JErr::Fail("Job tidak ditemukan.".into()))?;
    let model_id = job["modelId"].as_str().unwrap_or("").to_string();
    let delete_files = job["deleteFiles"].as_bool().unwrap_or(true);
    let keep = job["keepFiles"].as_bool().unwrap_or(false);
    let mdir = app.store.dir("models").ok_or_else(|| JErr::Fail("Pilih lokasi penyimpanan dulu.".into()))?;
    upd(app, id, true, |j| {
        j["state"] = json!("preparing");
        j["stage"] = json!("bongkar");
        j["error"] = Value::Null;
    });

    // 1. bongkar dari memori bila model ini sedang dimuat
    if app.llama.model_id().as_deref() == Some(model_id.as_str()) {
        app.llama.stop().await;
    }
    let model = registry::get(&mdir, &model_id); // diambil sebelum hilang dari daftar (tahu berkas mana yang dihapus)
    // 1a. diminta "simpan GGUF": ekstrak dulu dari Ollama ke folder khusus. Bila gagal, modelnya TIDAK dihapus.
    if job["saveGguf"].as_bool() == Some(true) {
        if let Some(m) = model.as_ref() {
            match crate::tidy::model_blob(app, m) {
                Some((src, size)) => {
                    let dest = match job["saveDest"].as_str().filter(|d| !d.is_empty()) {
                        Some(d) => PathBuf::from(d),
                        None => {
                            let d = free_dest(&mdir.join(EXTRACT_DIR), &gguf_file_name(m["name"].as_str().unwrap_or(&model_id)));
                            let ds = s(&d);
                            upd(app, id, true, |j| j["saveDest"] = json!(ds));
                            d
                        }
                    };
                    let done_already = tokio::fs::metadata(&dest).await.map(|md| md.len() == size).unwrap_or(false);
                    if !done_already {
                        check_free(&mdir, size, ssd_reserve(app)).map_err(|e| JErr::Fail(e.error))?;
                        upd(app, id, true, |j| {
                            j["stage"] = json!("ekstrak");
                            j["total"] = json!(size);
                            j["done"] = json!(0u64);
                            j["note"] = json!("Menyimpan GGUF dari Ollama…");
                        });
                        let (_hold, mut rx) = watch::channel(false);
                        let mut on = |p: Prog| {
                            upd(app, id, false, |j| match p {
                                Prog::Init { done, size } => {
                                    j["done"] = json!(done);
                                    j["total"] = json!(size);
                                }
                                Prog::Bytes(n) => {
                                    let cur = j["done"].as_u64().unwrap_or(0);
                                    j["done"] = json!(cur + n);
                                }
                            })
                        };
                        if let Err(e) = copy_file(&src, &dest, &mut rx, &mut on).await {
                            return match e {
                                JErr::Fail(msg) => fail(format!("Gagal menyimpan GGUF, jadi modelnya belum dihapus: {msg}")),
                                other => Err(other),
                            };
                        }
                        if !is_gguf(&dest).await {
                            let _ = tokio::fs::remove_file(&dest).await;
                            return fail("GGUF hasil ekstrak tidak valid, jadi modelnya belum dihapus. Coba lagi.");
                        }
                    }
                    let saved = s(&dest);
                    upd(app, id, true, |j| {
                        j["savedTo"] = json!(saved);
                        j["note"] = Value::Null;
                        j["total"] = json!(0u64);
                        j["done"] = json!(0u64);
                    });
                }
                None => upd(app, id, true, |j| j["note"] = json!("Tidak ada GGUF di Ollama NeVa untuk disimpan (modelnya sudah tidak ada di sana); lanjut menghapus dari daftar.")),
            }
        }
    }
    // 1b. buang juga dari Ollama NeVa (neva-<id> + varian konteks) — dulu blob-nya tertinggal puluhan GB
    if model.as_ref().map(|m| m["source"].as_str() == Some("local")).unwrap_or(false) {
        upd(app, id, true, |j| j["note"] = json!("Menghapus salinan di Ollama…"));
        crate::tidy::drop_model(app, &model_id).await;
        upd(app, id, true, |j| j["note"] = Value::Null);
    }
    let gguf_dir = app.store.dir("ollamaGguf");

    // 2. hapus dari daftar (berkas ditangani di langkah 3 supaya kemajuannya terlihat)
    upd(app, id, true, |j| j["stage"] = json!("daftar"));
    if model.is_some() {
        let (ok, _) = registry::remove_report(&mdir, &model_id, false, &[]);
        if !ok {
            return Err(JErr::Fail("Gagal memperbarui daftar model.".into()));
        }
    }
    if app.store.load_settings()["activeModel"].as_str() == Some(model_id.as_str()) {
        let next = registry::list(&mdir).first().map(|m| m["id"].clone()).unwrap_or(Value::Null);
        let _ = app.store.save_settings(&json!({ "activeModel": next }));
    }

    // 3. hapus berkas terkelola (model "dipakai di tempat" tidak pernah disentuh: berkasnya di luar folder model)
    upd(app, id, true, |j| j["stage"] = json!("berkas"));
    let mut locked: Vec<String> = Vec::new();
    let mut removed = 0u32;
    let released = mdir.join(RELEASED_DIR).join(registry::slug(model.as_ref().and_then(|m| m["name"].as_str()).unwrap_or(&model_id)));
    if let (true, Some(m)) = (delete_files, model.as_ref()) {
        if m["source"].as_str() == Some("local") {
            let mut files: Vec<String> = m["files"].as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect();
            if let Some(mm) = m["mmproj"].as_str() {
                files.push(mm.to_string());
            }
            let mut targets: Vec<(String, PathBuf, u64)> = Vec::new();
            for f in files {
                let abs = resolve(mdir.join(&f));
                // berkas di models/ atau GGUF unduhan untuk Ollama (ollama-gguf/); model "dipakai di tempat" tidak disentuh
                let in_gguf = m["linked"].as_bool() != Some(true) && gguf_dir.as_ref().map(|g| storage::inside(&abs, g)).unwrap_or(false);
                if (storage::inside(&abs, &mdir) || in_gguf) && abs.exists() {
                    let sz = std::fs::metadata(&abs).map(|x| x.len()).unwrap_or(0);
                    targets.push((f, abs, sz));
                }
            }
            let total: u64 = targets.iter().map(|t| t.2).sum();
            upd(app, id, true, |j| {
                j["total"] = json!(total);
                j["done"] = json!(0u64);
            });
            let mut done = 0u64;
            if keep {
                upd(app, id, true, |j| j["movedTo"] = json!(released.to_string_lossy()));
            }
            for (f, abs, sz) in targets {
                let target = abs.clone();
                let r = if keep {
                    // dari "models/<sub>/x.gguf" ke "_dilepas/<model>/x.gguf" (nama bawaan dipertahankan)
                    let name = abs.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| f.clone());
                    let dest = free_dest(&released, &name);
                    tokio::task::spawn_blocking(move || move_file(&target, &dest)).await
                } else {
                    tokio::task::spawn_blocking(move || std::fs::remove_file(&target)).await
                };
                if let Ok(Ok(())) = r {
                    done += sz;
                    removed += 1;
                    if let Some(parent) = abs.parent() {
                        if parent != mdir.as_path() && gguf_dir.as_deref() != Some(parent) {
                            let _ = std::fs::remove_dir(parent); // hanya berhasil bila folder sudah kosong
                        }
                    }
                } else {
                    locked.push(abs.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or(f));
                }
                upd(app, id, true, |j| j["done"] = json!(done));
            }
        }
    }

    // 4. selesai
    let saved_to: Option<String> = app.jobs.get(id).and_then(|j| j["savedTo"].as_str().map(String::from));
    upd(app, id, true, |j| {
        j["stage"] = json!("selesai");
        j["state"] = json!("ready");
        j["locked"] = json!(locked);
        j["removed"] = json!(removed);
        j["note"] = if !locked.is_empty() {
            let verb = if keep { "dipindah" } else { "dihapus" };
            json!(format!("Sudah dilepas dari daftar, tapi {} berkas tidak bisa {} (terkunci atau dipakai program lain): {}", locked.len(), verb, locked.join(", ")))
        } else if keep && removed > 0 {
            json!(format!("Berkas GGUF tidak dihapus — dipindah ke folder khusus (tidak tampil di NeVa): {}", released.to_string_lossy()))
        } else if let Some(p) = saved_to.as_deref() {
            json!(format!("Model dihapus dari Ollama. GGUF-nya disimpan di: {p}"))
        } else {
            Value::Null
        };
    });
    Ok(())
}

fn file_mut(job: &mut Value, idx: usize) -> Option<&mut Value> {
    let n = job["files"].as_array().map(|a| a.len()).unwrap_or(0);
    if idx < n {
        job["files"].get_mut(idx)
    } else if job["mmproj"].is_object() {
        Some(&mut job["mmproj"])
    } else {
        None
    }
}

fn recompute(job: &mut Value, speedo: &mut Speedo) {
    let mut total = 0u64;
    let mut done = 0u64;
    for f in job["files"].as_array().into_iter().flatten().chain(std::iter::once(&job["mmproj"])) {
        total += f["size"].as_u64().unwrap_or(0);
        done += f["done"].as_u64().unwrap_or(0);
    }
    let speed = speedo.bps();
    job["total"] = json!(total);
    job["done"] = json!(done);
    job["speed"] = json!(speed);
    job["eta"] = if speed > 0.0 && total > 0 { json!(total.saturating_sub(done) as f64 / speed) } else { Value::Null };
}

fn apply(job: &mut Value, idx: usize, p: &Prog, speedo: &mut Speedo) {
    if let Some(f) = file_mut(job, idx) {
        match p {
            Prog::Init { done, size } => {
                f["done"] = json!(done);
                if *size > 0 && f["size"].as_u64().unwrap_or(0) == 0 {
                    f["size"] = json!(size);
                }
            }
            Prog::Bytes(n) => {
                let cur = f["done"].as_u64().unwrap_or(0);
                f["done"] = json!(cur + n);
                speedo.add(*n);
            }
        }
    }
    recompute(job, speedo);
}

fn host_is_hf(url: &str) -> bool {
    let Ok(u) = reqwest::Url::parse(url) else { return false };
    let h = u.host_str().unwrap_or("").to_lowercase();
    let base = reqwest::Url::parse(&crate::hf::hf_base()).ok().and_then(|b| b.host_str().map(String::from)).unwrap_or_default();
    h.ends_with("huggingface.co") || h == "hf.co" || (!base.is_empty() && h == base)
}

async fn sleep_or_abort(d: Duration, abort: &mut watch::Receiver<bool>) -> Result<(), JErr> {
    tokio::select! {
        _ = tokio::time::sleep(d) => Ok(()),
        _ = wait_abort(abort) => Err(JErr::Paused),
    }
}

/// Unduh `url` ke `dest` (satu koneksi). Sementara: `dest.part`; bila terputus atau dijeda, dilanjutkan dengan header Range.
async fn download_single(url: &str, dest: &Path, size_hint: u64, token: &str, abort: &mut watch::Receiver<bool>, on: &mut (dyn FnMut(Prog) + Send)) -> Result<(), JErr> {
    let client = reqwest::Client::builder().user_agent("NeVaAgents").build()?;
    if let Some(p) = dest.parent() {
        tokio::fs::create_dir_all(p).await?;
    }
    let part = PathBuf::from(format!("{}.part", dest.display()));
    let mut size = size_hint;
    let mut attempt = 0u32;
    loop {
        if *abort.borrow() {
            return Err(JErr::Paused);
        }
        let mut have = tokio::fs::metadata(&part).await.map(|m| m.len()).unwrap_or(0);
        if size > 0 && have > size {
            let _ = tokio::fs::remove_file(&part).await;
            have = 0;
        }
        if size > 0 && have == size {
            break;
        }
        let mut rb = client.get(url);
        if have > 0 {
            rb = rb.header("Range", format!("bytes={have}-"));
        }
        if !token.is_empty() && host_is_hf(url) {
            rb = rb.bearer_auth(token);
        }
        let sent = tokio::select! {
            r = rb.send() => r,
            _ = wait_abort(abort) => return Err(JErr::Paused),
        };
        let mut resp = match sent {
            Ok(r) => r,
            Err(e) => {
                attempt += 1;
                if attempt > 6 {
                    return fail(format!("Koneksi gagal: {e}"));
                }
                sleep_or_abort(Duration::from_millis((500u64 << attempt).min(8000)), abort).await?;
                continue;
            }
        };
        let st = resp.status().as_u16();
        match st {
            401 | 403 => return fail("Akses ditolak (token Hugging Face / lisensi model?)"),
            404 => return fail("Berkas tidak ditemukan (404)"),
            416 => {
                // Berkas sementara tidak cocok dengan server: mulai ulang.
                let _ = tokio::fs::remove_file(&part).await;
                attempt += 1;
                if attempt > 6 {
                    return fail("Server menolak melanjutkan unduhan (416).");
                }
                continue;
            }
            200 | 206 => {}
            other => {
                attempt += 1;
                if attempt > 6 {
                    return fail(format!("Server membalas {other}"));
                }
                sleep_or_abort(Duration::from_millis((500u64 << attempt).min(8000)), abort).await?;
                continue;
            }
        }
        let append = st == 206 && have > 0;
        let start = if append { have } else { 0 };
        if size == 0 {
            let h = resp.headers();
            let from_range = h.get("content-range").and_then(|v| v.to_str().ok()).and_then(|c| c.rsplit('/').next().and_then(|n| n.parse::<u64>().ok()));
            let from_len = h.get("content-length").and_then(|v| v.to_str().ok()).and_then(|n| n.parse::<u64>().ok()).map(|n| n + start);
            size = from_range.or(from_len).unwrap_or(0);
        }
        let mut file = if append {
            tokio::fs::OpenOptions::new().append(true).open(&part).await?
        } else {
            tokio::fs::File::create(&part).await?
        };
        on(Prog::Init { done: start, size });
        let mut broke = false;
        loop {
            let ch = tokio::select! {
                c = tokio::time::timeout(Duration::from_secs(60), resp.chunk()) => c,
                _ = wait_abort(abort) => {
                    let _ = file.flush().await;
                    return Err(JErr::Paused);
                }
            };
            match ch {
                Ok(Ok(Some(b))) => {
                    file.write_all(&b).await?;
                    on(Prog::Bytes(b.len() as u64));
                    attempt = 0;
                }
                Ok(Ok(None)) => break,
                _ => {
                    broke = true;
                    break;
                }
            }
        }
        file.flush().await?;
        drop(file);
        let got = tokio::fs::metadata(&part).await.map(|m| m.len()).unwrap_or(0);
        if (size == 0 && !broke) || (size > 0 && got == size) {
            break;
        }
        attempt += 1;
        if attempt > 6 {
            return fail("Koneksi terputus sebelum unduhan selesai.");
        }
        sleep_or_abort(Duration::from_millis((500u64 << attempt).min(8000)), abort).await?;
    }
    if size > 0 {
        let got = tokio::fs::metadata(&part).await.map(|m| m.len()).unwrap_or(0);
        if got != size {
            return fail(format!("Ukuran hasil unduhan {got} ≠ {size}"));
        }
    }
    let _ = tokio::fs::remove_file(dest).await;
    tokio::fs::rename(&part, dest).await?;
    Ok(())
}

// ---------------------------------------------------------------- unduhan multi-segmen (4 koneksi)

fn env_u64(k: &str, d: u64) -> u64 {
    std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(d)
}

#[derive(Clone, Copy, Debug)]
struct Seg {
    start: u64,
    end: u64,
    pos: u64,
}

fn seg_json(segs: &[Seg]) -> Value {
    Value::Array(segs.iter().map(|s| json!({ "start": s.start, "end": s.end, "pos": s.pos })).collect())
}

#[allow(clippy::too_many_arguments)]
async fn segment_worker(
    seg_i: usize,
    segs: std::sync::Arc<Mutex<Vec<Seg>>>,
    client: reqwest::Client,
    url: String,
    final_url: String,
    token: String,
    part: PathBuf,
    mut abort: watch::Receiver<bool>,
    tx: tokio::sync::mpsc::UnboundedSender<u64>,
) -> Result<(), JErr> {
    let mut u = final_url;
    let mut attempt = 0u32;
    loop {
        if *abort.borrow() {
            return Err(JErr::Paused);
        }
        let seg = segs.lock().unwrap()[seg_i];
        if seg.pos > seg.end {
            return Ok(());
        }
        let mut rb = client.get(&u).header("Range", format!("bytes={}-{}", seg.pos, seg.end));
        if !token.is_empty() && host_is_hf(&u) {
            rb = rb.bearer_auth(&token);
        }
        let sent = tokio::select! {
            r = rb.send() => r,
            _ = wait_abort(&mut abort) => return Err(JErr::Paused),
        };
        let retry_wait = Duration::from_millis((500u64 << attempt.min(4)).min(8000));
        let mut resp = match sent {
            Ok(r) => r,
            Err(e) => {
                attempt += 1;
                if attempt > 6 {
                    return fail(format!("Koneksi gagal: {e}"));
                }
                sleep_or_abort(retry_wait, &mut abort).await?;
                continue;
            }
        };
        match resp.status().as_u16() {
            206 => {}
            401 | 403 if u != url => {
                u = url.clone(); // tautan CDN kedaluwarsa
                continue;
            }
            401 | 403 => return fail("Akses ditolak (token Hugging Face / lisensi model?)"),
            404 => return fail("Berkas tidak ditemukan (404)"),
            other => {
                attempt += 1;
                if attempt > 6 {
                    return fail(format!("Server membalas {other}"));
                }
                sleep_or_abort(retry_wait, &mut abort).await?;
                continue;
            }
        }
        let mut f = tokio::fs::OpenOptions::new().write(true).open(&part).await?;
        f.seek(std::io::SeekFrom::Start(seg.pos)).await?;
        loop {
            let ch = tokio::select! {
                c = tokio::time::timeout(Duration::from_secs(60), resp.chunk()) => c,
                _ = wait_abort(&mut abort) => {
                    let _ = f.flush().await;
                    return Err(JErr::Paused);
                }
            };
            match ch {
                Ok(Ok(Some(b))) => {
                    let room = {
                        let g = segs.lock().unwrap();
                        (g[seg_i].end + 1).saturating_sub(g[seg_i].pos)
                    };
                    let take = (b.len() as u64).min(room) as usize;
                    if take == 0 {
                        break;
                    }
                    f.write_all(&b[..take]).await?;
                    segs.lock().unwrap()[seg_i].pos += take as u64;
                    let _ = tx.send(take as u64);
                    attempt = 0;
                }
                Ok(Ok(None)) => break,
                _ => break,
            }
        }
        f.flush().await?;
        if segs.lock().unwrap()[seg_i].pos > seg.end {
            return Ok(());
        }
        attempt += 1;
        if attempt > 6 {
            return fail("Koneksi terputus sebelum unduhan selesai.");
        }
        sleep_or_abort(retry_wait, &mut abort).await?;
    }
}

/// Unduh dengan beberapa koneksi (segmen) bila server mendukung Range dan berkasnya cukup besar.
/// Ok(false) = tidak berlaku, pemanggil memakai unduhan satu koneksi.
async fn download_segmented(url: &str, dest: &Path, size_hint: u64, token: &str, abort: &mut watch::Receiver<bool>, on: &mut (dyn FnMut(Prog) + Send)) -> Result<bool, JErr> {
    let n_max = env_u64("NEVA_DL_SEGMENTS", 4).max(1);
    let min_seg = env_u64("NEVA_DL_MIN_SEGMENT", 32 * 1024 * 1024).max(1);
    let part = PathBuf::from(format!("{}.part", dest.display()));
    let state_file = PathBuf::from(format!("{}.part.json", dest.display()));
    let saved: Option<Value> = std::fs::read_to_string(&state_file).ok().and_then(|t| serde_json::from_str(&t).ok());
    // `.part` tanpa berkas status = sisa unduhan satu koneksi: biarkan jalur lama melanjutkannya.
    if part.exists() && saved.is_none() {
        return Ok(false);
    }
    let client = reqwest::Client::builder().user_agent("NeVaAgents").build()?;
    let mut rb = client.get(url).header("Range", "bytes=0-0");
    if !token.is_empty() && host_is_hf(url) {
        rb = rb.bearer_auth(token);
    }
    let resp = tokio::select! {
        r = rb.send() => r,
        _ = wait_abort(abort) => return Err(JErr::Paused),
    };
    let Ok(resp) = resp else { return Ok(false) };
    if resp.status().as_u16() != 206 {
        return Ok(false);
    }
    let final_url = resp.url().to_string();
    let h = resp.headers();
    let mut size = h.get("content-range").and_then(|v| v.to_str().ok()).and_then(|c| c.rsplit('/').next().and_then(|n| n.parse::<u64>().ok())).unwrap_or(size_hint);
    if let Some(l) = h.get("x-linked-size").and_then(|v| v.to_str().ok()).and_then(|n| n.parse::<u64>().ok()) {
        size = size.max(l);
    }
    drop(resp);
    if size == 0 {
        return Ok(false);
    }
    let n = (size / min_seg).min(n_max);
    if n < 2 {
        let _ = std::fs::remove_file(&state_file);
        return Ok(false);
    }
    let mut segs: Vec<Seg> = Vec::new();
    let resumed = saved.as_ref().filter(|v| v["size"].as_u64() == Some(size) && part.exists()).and_then(|v| {
        let a: Vec<Seg> = v["segs"].as_array()?.iter().filter_map(|x| Some(Seg { start: x["start"].as_u64()?, end: x["end"].as_u64()?, pos: x["pos"].as_u64()? })).collect();
        if a.is_empty() { None } else { Some(a) }
    });
    if let Some(a) = resumed {
        segs = a;
    } else {
        let each = size.div_ceil(n);
        for i in 0..n {
            let start = i * each;
            let end = (size - 1).min(start + each - 1);
            if start <= end {
                segs.push(Seg { start, end, pos: start });
            }
        }
        let _ = std::fs::remove_file(&part);
    }
    if let Some(p) = dest.parent() {
        tokio::fs::create_dir_all(p).await?;
    }
    {
        let f = std::fs::OpenOptions::new().create(true).write(true).truncate(false).open(&part)?;
        f.set_len(size)?;
    }
    let already: u64 = segs.iter().map(|s| s.pos - s.start).sum();
    on(Prog::Init { done: already, size });
    let shared = std::sync::Arc::new(Mutex::new(segs));
    let persist_state = |shared: &std::sync::Arc<Mutex<Vec<Seg>>>| {
        let v = json!({ "url": url, "size": size, "segs": seg_json(&shared.lock().unwrap()) });
        let _ = std::fs::write(&state_file, v.to_string());
    };
    persist_state(&shared);
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<u64>();
    let (stop_tx, stop_rx) = watch::channel(false);
    let mut set = tokio::task::JoinSet::new();
    let count = shared.lock().unwrap().len();
    for i in 0..count {
        // setiap pekerja berhenti bila dijeda dari luar ATAU bila pekerja lain gagal
        let (mut ext, mut int) = (abort.clone(), stop_rx.clone());
        let (merged_tx, merged_rx) = watch::channel(false);
        tokio::spawn(async move {
            tokio::select! { _ = wait_abort(&mut ext) => {}, _ = wait_abort(&mut int) => {} }
            let _ = merged_tx.send(true);
        });
        set.spawn(segment_worker(i, shared.clone(), client.clone(), url.to_string(), final_url.clone(), token.to_string(), part.clone(), merged_rx, tx.clone()));
    }
    drop(tx);
    let mut first_err: Option<JErr> = None;
    let mut ticker = tokio::time::interval(Duration::from_millis(5000)); // posisi unduhan: cukup tiap 5 dtk (hemat tulis SSD; paling buruk 5 dtk diunduh ulang saat lanjut)
    loop {
        tokio::select! {
            got = rx.recv() => {
                if let Some(b) = got { on(Prog::Bytes(b)); }
            }
            _ = ticker.tick() => persist_state(&shared),
            joined = set.join_next() => {
                match joined {
                    None => break,
                    Some(r) => {
                        let r = r.map_err(|e| JErr::Fail(e.to_string())).and_then(|x| x);
                        if let Err(e) = r {
                            let _ = stop_tx.send(true);
                            match (&first_err, &e) {
                                (None, _) | (Some(JErr::Paused), JErr::Fail(_)) => first_err = Some(e),
                                _ => {}
                            }
                        }
                    }
                }
            }
        }
    }
    while let Ok(b) = rx.try_recv() {
        on(Prog::Bytes(b));
    }
    persist_state(&shared);
    if let Some(e) = first_err {
        return Err(e);
    }
    let got = tokio::fs::metadata(&part).await.map(|m| m.len()).unwrap_or(0);
    let done: u64 = shared.lock().unwrap().iter().map(|s| s.pos - s.start).sum();
    if got != size || done != size {
        return fail(format!("Ukuran hasil unduhan {done} ≠ {size}"));
    }
    let _ = tokio::fs::remove_file(dest).await;
    tokio::fs::rename(&part, dest).await?;
    let _ = std::fs::remove_file(&state_file);
    Ok(true)
}

/// Unduh `url` ke `dest`: beberapa koneksi bila server mendukung Range (berkas besar), selain itu satu koneksi.
/// Keduanya bisa dijeda/dilanjutkan lewat `.part`.
pub async fn download(url: &str, dest: &Path, size_hint: u64, token: &str, abort: &mut watch::Receiver<bool>, on: &mut (dyn FnMut(Prog) + Send)) -> Result<(), JErr> {
    if download_segmented(url, dest, size_hint, token, abort, on).await? {
        return Ok(());
    }
    download_single(url, dest, size_hint, token, abort, on).await
}

/// Salin berkas besar dengan progres, bisa dijeda/dilanjutkan.
async fn copy_file(src: &Path, dest: &Path, abort: &mut watch::Receiver<bool>, on: &mut (dyn FnMut(Prog) + Send)) -> Result<(), JErr> {
    if let Some(p) = dest.parent() {
        tokio::fs::create_dir_all(p).await?;
    }
    let part = PathBuf::from(format!("{}.part", dest.display()));
    let size = tokio::fs::metadata(src).await?.len();
    let mut start = tokio::fs::metadata(&part).await.map(|m| m.len().saturating_sub(8 * 1024 * 1024)).unwrap_or(0);
    if start > size {
        start = 0;
    }
    on(Prog::Init { done: start, size });
    let mut rf = tokio::fs::File::open(src).await?;
    rf.seek(std::io::SeekFrom::Start(start)).await?;
    let mut wf = tokio::fs::OpenOptions::new().write(true).create(true).truncate(false).open(&part).await?;
    wf.set_len(start).await?;
    wf.seek(std::io::SeekFrom::Start(start)).await?;
    let mut buf = vec![0u8; 8 * 1024 * 1024];
    loop {
        if *abort.borrow() {
            let _ = wf.flush().await;
            return Err(JErr::Paused);
        }
        let n = rf.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        wf.write_all(&buf[..n]).await?;
        on(Prog::Bytes(n as u64));
    }
    wf.flush().await?;
    drop(wf);
    let got = tokio::fs::metadata(&part).await?.len();
    if got != size {
        return fail(format!("Ukuran salinan {got} ≠ {size}"));
    }
    let _ = tokio::fs::remove_file(dest).await;
    tokio::fs::rename(&part, dest).await?;
    Ok(())
}

async fn is_gguf(p: &Path) -> bool {
    let Ok(mut f) = tokio::fs::File::open(p).await else { return false };
    let mut b = [0u8; 4];
    f.read_exact(&mut b).await.is_ok() && &b == b"GGUF"
}

async fn sha256_file(p: &Path, abort: &mut watch::Receiver<bool>, on: &mut (dyn FnMut(u64) + Send)) -> Result<String, JErr> {
    let mut f = tokio::fs::File::open(p).await?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 8 * 1024 * 1024];
    loop {
        if *abort.borrow() {
            return Err(JErr::Paused);
        }
        let n = f.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
        on(n as u64);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

fn to_stored(models_dir: &Path, abs: &Path) -> String {
    abs.strip_prefix(models_dir).map(s).unwrap_or_else(|_| s(abs))
}

async fn run_model(app: &AppState, id: &str, mut abort: watch::Receiver<bool>) -> Result<(), JErr> {
    let Some(job) = app.jobs.get(id) else { return fail("Job hilang.") };
    let mode = job["local"]["mode"].as_str().map(String::from);
    let root = PathBuf::from(job["root"].as_str().unwrap_or(""));
    let dir: Option<PathBuf> = job["dir"].as_str().map(|d| root.join(d));
    let n_files = job["files"].as_array().map(|a| a.len()).unwrap_or(0);
    let count = n_files + usize::from(job["mmproj"].is_object());
    let token = app.store.load_settings()["hfToken"].as_str().unwrap_or("").to_string();
    let mut speedo = Speedo::new();

    let name_of = |j: &Value, i: usize| -> String {
        let f = if i < n_files { &j["files"][i] } else { &j["mmproj"] };
        f["name"].as_str().unwrap_or("").to_string()
    };
    let field = |j: &Value, i: usize, k: &str| -> Value {
        let f = if i < n_files { &j["files"][i] } else { &j["mmproj"] };
        f[k].clone()
    };
    let loc = |j: &Value, i: usize| -> PathBuf {
        if mode.as_deref() == Some("link") {
            PathBuf::from(field(j, i, "src").as_str().unwrap_or(""))
        } else {
            dir.clone().unwrap_or_default().join(name_of(j, i))
        }
    };

    // 1) unduh / salin / tautkan
    if mode.as_deref() == Some("link") {
        for i in 0..count {
            let p = loc(&job, i);
            if !p.exists() {
                return fail(format!("Berkas tidak ditemukan: {} (hardisk terlepas?)", p.display()));
            }
            upd(app, id, false, |j| {
                if let Some(f) = file_mut(j, i) {
                    let sz = f["size"].clone();
                    f["done"] = sz;
                }
                recompute(j, &mut Speedo::new());
            });
        }
    } else if let Some(m) = mode.as_deref() {
        upd(app, id, true, |j| {
            j["state"] = json!("downloading");
            j["stage"] = json!("salin");
            j["error"] = Value::Null;
            j["note"] = json!(if m == "move" { "Memindahkan…" } else { "Menyalin ke penyimpanan NeVa…" });
        });
        for i in 0..count {
            let cur = app.jobs.get(id).unwrap_or_default();
            let src = PathBuf::from(field(&cur, i, "src").as_str().unwrap_or(""));
            let dest = loc(&cur, i);
            let size = field(&cur, i, "size").as_u64().unwrap_or(0);
            if !src.exists() && dest.exists() {
                upd(app, id, false, |j| apply(j, i, &Prog::Init { done: size, size }, &mut Speedo::new()));
                continue;
            }
            if !src.exists() {
                return fail(format!("Berkas tidak ditemukan: {} (hardisk terlepas?)", src.display()));
            }
            if m == "move" {
                if let Some(p) = dest.parent() {
                    tokio::fs::create_dir_all(p).await?;
                }
                if tokio::fs::rename(&src, &dest).await.is_ok() {
                    upd(app, id, false, |j| apply(j, i, &Prog::Init { done: size, size }, &mut Speedo::new()));
                    continue;
                }
            }
            let mut on = |p: Prog| upd(app, id, false, |j| apply(j, i, &p, &mut speedo));
            copy_file(&src, &dest, &mut abort, &mut on).await?;
            if m == "move" {
                let _ = tokio::fs::remove_file(&src).await;
            }
        }
        upd(app, id, true, |j| {
            j["speed"] = json!(0);
            j["eta"] = Value::Null;
            j["note"] = Value::Null;
        });
    } else {
        upd(app, id, true, |j| {
            j["state"] = json!("downloading");
            j["stage"] = json!("unduh");
            j["error"] = Value::Null;
            j["note"] = Value::Null;
        });
        for i in 0..count {
            let cur = app.jobs.get(id).unwrap_or_default();
            let dest = loc(&cur, i);
            let size = field(&cur, i, "size").as_u64().unwrap_or(0);
            let url = field(&cur, i, "url").as_str().unwrap_or("").to_string();
            if let Ok(md) = tokio::fs::metadata(&dest).await {
                if size == 0 || md.len() == size {
                    let l = md.len();
                    upd(app, id, false, |j| apply(j, i, &Prog::Init { done: l, size: l }, &mut Speedo::new()));
                    continue;
                }
            }
            let mut on = |p: Prog| upd(app, id, false, |j| apply(j, i, &p, &mut speedo));
            download(&url, &dest, size, &token, &mut abort, &mut on).await?;
        }
        upd(app, id, true, |j| {
            j["speed"] = json!(0);
            j["eta"] = Value::Null;
        });
    }

    // 2) verifikasi
    let cur = app.jobs.get(id).unwrap_or_default();
    let verify_total: u64 = (0..count).filter(|i| !field(&cur, *i, "sha256").is_null()).map(|i| field(&cur, i, "done").as_u64().unwrap_or(0)).sum();
    upd(app, id, true, |j| {
        j["state"] = json!("verifying");
        j["stage"] = json!("verifikasi");
        j["verified"] = json!(0);
        j["verifyTotal"] = json!(verify_total);
    });
    for i in 0..count {
        let p = loc(&cur, i);
        let nm = name_of(&cur, i);
        if !is_gguf(&p).await {
            return fail(format!("{nm} bukan berkas GGUF yang valid (mungkin halaman error/HTML terunduh)."));
        }
        if let Some(want) = field(&cur, i, "sha256").as_str() {
            let mut on = |n: u64| {
                upd(app, id, false, |j| {
                    let v = j["verified"].as_u64().unwrap_or(0);
                    j["verified"] = json!(v + n);
                })
            };
            let got = sha256_file(&p, &mut abort, &mut on).await?;
            if got != want.to_lowercase() {
                let _ = tokio::fs::remove_file(&p).await;
                return fail(format!("Checksum {nm} tidak cocok — berkas rusak, dihapus. Coba unduh ulang."));
            }
        }
    }

    // 3) pasang mesin bila perlu
    upd(app, id, true, |j| j["state"] = json!("preparing"));
    let settings = app.store.load_settings();
    let loc_s = app.store.locations();
    let via = job["opts"]["via"].as_str().unwrap_or("llama.cpp").to_string();
    if via == "llama.cpp" && engine::find_binary(&settings, &loc_s.app_root, loc_s.dir("engine").as_deref()).is_none() {
        upd(app, id, true, |j| {
            if let Some(st) = j["stages"].as_array_mut() {
                if !st.iter().any(|x| x == "mesin") {
                    st.insert(1.min(st.len()), json!("mesin"));
                }
            }
            j["stage"] = json!("mesin");
            j["note"] = json!("Mesin llama.cpp belum ada — memasangnya dulu.");
        });
        install_llama(app, id, &mut abort, false).await?;
        upd(app, id, true, |j| j["note"] = Value::Null);
    }

    if via == "ollama" && !crate::ollama::find_ollama(loc_s.dir("engine").as_deref()).map(|f| f.managed).unwrap_or(false) {
        {
            upd(app, id, true, |j| {
                if let Some(st) = j["stages"].as_array_mut() {
                    if !st.iter().any(|x| x == "mesin") {
                        st.insert(1.min(st.len()), json!("mesin"));
                    }
                }
                j["stage"] = json!("mesin");
                j["note"] = json!("Ollama belum ada — memasangnya dulu.");
            });
            install_ollama(app, id, &mut abort).await?;
            upd(app, id, true, |j| j["note"] = Value::Null);
        }
    }

    // 4) daftarkan model
    upd(app, id, true, |j| {
        j["stage"] = json!("siapkan");
        j["note"] = json!("Mendaftarkan model…");
    });
    let mdir = app.store.dir("models").ok_or("Pilih lokasi penyimpanan dulu.")?;
    let cur = app.jobs.get(id).unwrap_or_default();
    let existing = cur["modelId"].as_str().and_then(|mid| registry::get(&mdir, mid));
    let model = match existing {
        Some(m) => m,
        None => {
            let stored: Vec<Value> = (0..n_files).map(|i| if mode.as_deref() == Some("link") { json!(s(&loc(&cur, i))) } else { json!(to_stored(&mdir, &loc(&cur, i))) }).collect();
            let mm = if cur["mmproj"].is_object() { json!(to_stored(&mdir, &loc(&cur, n_files))) } else { Value::Null };
            let size: u64 = (0..count).map(|i| field(&cur, i, "done").as_u64().unwrap_or(0)).sum();
            let mut entry = json!({
                "name": cur["name"], "source": "local", "repo": cur["repo"], "quant": cur["quant"], "files": stored, "mmproj": mm,
                "size": size, "ctx": cur["opts"]["ctx"], "gpuLayers": cur["opts"]["gpuLayers"], "via": via,
            });
            if mode.as_deref() == Some("link") {
                entry["linked"] = json!(true);
            }
            if mode.is_some() {
                entry["localSource"] = json!(true);
            }
            let m = registry::add(&mdir, entry)?;
            let mid = m["id"].clone();
            upd(app, id, true, |j| j["modelId"] = mid);
            m
        }
    };
    let model_id = model["id"].as_str().unwrap_or("").to_string();

    // 5) muat (uji). Langkah di bawah ini NYATA: dilaporkan backend satu per satu lewat `phase`.
    let subs = if via == "ollama" {
        json!([["ollama", "Menjalankan Ollama"], ["periksa", "Memeriksa isi berkas"], ["tautan", "Menautkan / menyalin"], ["daftar", "Mendaftarkan ke Ollama"], ["konteks", "Menyetel konteks"]])
    } else {
        json!([["mulai", "Menjalankan llama-server"], ["baca", "Membaca metadata GGUF"], ["tensor", "Memuat bobot ke RAM/GPU"], ["konteks", "Menyiapkan konteks"], ["panas", "Pemanasan"], ["server", "Menunggu server siap"]])
    };
    upd(app, id, true, |j| {
        j["state"] = json!("loading");
        j["stage"] = json!("muat");
        j["subs"] = subs;
        j["phase"] = Value::Null;
        j["speed"] = json!(0);
        j["eta"] = Value::Null;
        j["stateText"] = if via == "ollama" { json!("Mendaftarkan ke Ollama") } else { Value::Null };
        j["note"] = if via == "ollama" { json!("Ollama baru memuat bobot ke RAM saat chat pertama — di sini berkas dicek, ditautkan, lalu didaftarkan.") } else { json!("Memuat model ke memori — model besar bisa butuh beberapa menit…") };
    });
    let bin = engine::find_binary(&settings, &loc_s.app_root, loc_s.dir("engine").as_deref());
    let stage = |t: &str| upd(app, id, false, |j| j["note"] = json!(t));
    let phase = |p: engine::Phase| {
        upd(app, id, false, |j| {
            let now = now_ms();
            let same = j["phase"]["key"].as_str() == Some(p.key);
            let started = if same { j["phase"]["startedAt"].as_u64().unwrap_or(now) } else { now };
            // Kecepatan (byte/dtk) dihaluskan; hanya untuk tahap yang satuannya byte.
            let (mut speed, mut eta) = (0.0_f64, Value::Null);
            if p.bytes && same {
                let (pt, pd) = (j["phase"]["_t"].as_u64().unwrap_or(now), j["phase"]["_d"].as_u64().unwrap_or(p.done));
                let dt = now.saturating_sub(pt) as f64 / 1000.0;
                let prev = j["phase"]["speed"].as_f64().unwrap_or(0.0);
                speed = if dt >= 0.2 && p.done >= pd { let inst = (p.done - pd) as f64 / dt; if prev > 0.0 { prev * 0.7 + inst * 0.3 } else { inst } } else { prev };
                if dt < 0.2 {
                    // terlalu rapat: pertahankan titik ukur lama
                    j["phase"]["done"] = json!(p.done);
                    j["phase"]["label"] = json!(p.label);
                    j["phase"]["total"] = json!(p.total);
                    return;
                }
                if speed > 1.0 && p.total > p.done {
                    eta = json!(((p.total - p.done) as f64 / speed).round());
                }
            }
            j["phase"] = json!({
                "key": p.key, "label": p.label, "done": p.done, "total": p.total, "bytes": p.bytes,
                "startedAt": started, "speed": speed, "_t": now, "_d": p.done,
            });
            j["speed"] = json!(speed.round());
            j["eta"] = eta;
        })
    };
    // Pembatalan/jeda memotong pekerjaan ini: future dibuang → `ollama create` dimatikan, hash/salin berhenti.
    let aborted = {
        let load = async {
            if via == "ollama" {
                app.ollama.prepare_with(app, &model, &stage, &phase).await.map(|_| ())
            } else {
                app.ollama.release(&settings).await;
                app.llama.ensure_with(&model, &settings, bin, &stage, &phase).await.map(|_| ())
            }
        };
        tokio::pin!(load);
        let mut out = None;
        if !*abort.borrow() {
            loop {
                tokio::select! {
                    r = &mut load => { out = Some(r); break; }
                    c = abort.changed() => { if c.is_err() || *abort.borrow() { break; } }
                }
            }
        }
        out
    };
    let Some(loaded) = aborted else {
        if via != "ollama" {
            app.llama.stop().await; // llama-server yang sedang memuat ikut dimatikan
        }
        return Err(JErr::Paused);
    };
    if let Err(e) = loaded {
        let msg = if e == engine::MISSING { "mesin llama.cpp tidak ditemukan".to_string() } else { e };
        upd(app, id, true, |j| {
            j["state"] = json!("error");
            j["installed"] = json!(true);
            j["error"] = json!(format!("Model terpasang, tapi gagal dimuat: {msg}"));
        });
        return Ok(());
    }

    // Ollama via tautan: GGUF unduhan tidak diperlukan lagi setelah model terdaftar → hapus (hemat ruang).
    if via == "ollama" && mode.is_none() {
        upd(app, id, true, |j| j["note"] = json!("Model sudah di Ollama — menghapus GGUF hasil unduhan agar tidak tersimpan dua kali…"));
        drop_downloaded_gguf(app, &mdir, &model_id).await;
        upd(app, id, true, |j| j["note"] = Value::Null);
    }

    // 6) siap
    if cur["opts"]["makeActive"].as_bool() != Some(false) {
        app.store.save_settings(&json!({ "activeModel": model_id }))?;
    }
    upd(app, id, true, |j| {
        j["stage"] = json!("siap");
        j["state"] = json!("ready");
        j["note"] = Value::Null;
        j["error"] = Value::Null;
        j["phase"] = Value::Null;
        j["stateText"] = Value::Null;
        j["speed"] = json!(0);
        j["eta"] = Value::Null;
    });
    persist(app);
    if let Some(chat_id) = cur["continuation"]["chatId"].as_str() {
        let text = cur["continuation"]["text"].as_str().map(String::from);
        let _ = runs::start_run(app, chat_id, runs::StartArgs { text, model_id: Some(model_id.clone()), ..Default::default() });
    }
    Ok(())
}

// ---------------------------------------------------------------- ekstrak model Ollama → .gguf

async fn run_extract(app: &AppState, id: &str, mut abort: watch::Receiver<bool>) -> Result<(), JErr> {
    let job = app.jobs.get(id).ok_or_else(|| JErr::Fail("Job tidak ditemukan.".into()))?;
    let mdir = app.store.dir("models").ok_or_else(|| JErr::Fail("Pilih lokasi penyimpanan dulu.".into()))?;
    let model_id = job["modelId"].as_str().unwrap_or("").to_string();
    let Some(m) = registry::get(&mdir, &model_id) else { return fail("Model sudah tidak ada di daftar.") };
    let Some((src, _)) = crate::tidy::model_blob(app, &m) else { return fail("Model ini tidak ada (lagi) di Ollama NeVa.") };
    let dest = PathBuf::from(job["dest"].as_str().unwrap_or(""));
    if dest.as_os_str().is_empty() {
        return fail("Tujuan ekstrak tidak valid.");
    }
    upd(app, id, true, |j| {
        j["state"] = json!("downloading");
        j["stage"] = json!("salin");
        j["error"] = Value::Null;
        j["note"] = json!("Menyalin model dari Ollama menjadi berkas .gguf (model di Ollama tidak berubah)…");
    });
    let mut speedo = Speedo::new();
    let mut on = |p: Prog| upd(app, id, false, |j| apply(j, 0, &p, &mut speedo));
    copy_file(&src, &dest, &mut abort, &mut on).await?;
    if !is_gguf(&dest).await {
        let _ = tokio::fs::remove_file(&dest).await;
        return fail("Hasil ekstrak bukan berkas GGUF yang valid.");
    }
    let shown = s(&dest);
    upd(app, id, true, |j| {
        j["stage"] = json!("selesai");
        j["state"] = json!("ready");
        j["speed"] = json!(0);
        j["eta"] = Value::Null;
        j["note"] = json!(format!("Tersimpan di: {shown}"));
    });
    persist(app);
    Ok(())
}

/// Ollama via tautan: setelah model terdaftar, GGUF hasil unduhan dihapus supaya modelnya tidak tersimpan dua kali.
/// Aman: baru dihapus bila `neva-<id>` memang terlihat di Ollama NeVa; hanya berkas di folder GGUF Ollama yang disentuh.
async fn drop_downloaded_gguf(app: &AppState, mdir: &Path, model_id: &str) {
    let settings = app.store.load_settings();
    let want = format!("neva-{model_id}");
    let Ok(tags) = app.ollama.tags(&settings).await else { return };
    let have = tags.iter().any(|t| {
        let n = t["name"].as_str().unwrap_or("");
        n == want || n == format!("{want}:latest")
    });
    if !have {
        return;
    }
    let Some(m) = registry::get(mdir, model_id) else { return };
    let Some(gdir) = app.store.dir("ollamaGguf") else { return };
    let mut files: Vec<String> = m["files"].as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect();
    if let Some(mm) = m["mmproj"].as_str().filter(|x| !x.is_empty()) {
        files.push(mm.to_string());
    }
    for f in &files {
        let abs = resolve(mdir.join(f));
        if storage::inside(&abs, &gdir) && abs.exists() && std::fs::remove_file(&abs).is_ok() {
            if let Some(parent) = abs.parent() {
                if parent != gdir.as_path() {
                    let _ = std::fs::remove_dir(parent); // hanya berhasil bila folder sudah kosong
                }
            }
        }
    }
    if files.iter().all(|f| !resolve(mdir.join(f)).exists()) {
        let _ = registry::update(mdir, model_id, &json!({ "files": [], "mmproj": null, "ollamaOnly": true, "inOllama": true }));
    }
}

// ---------------------------------------------------------------- pemasang llama.cpp

fn has_nvidia() -> bool {
    if !cfg!(windows) {
        return false;
    }
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
    Path::new(&root).join("System32").join("nvidia-smi.exe").exists() || engine::which_on_path("nvidia-smi.exe").is_some()
}

fn cuda_ver(name: &str) -> u32 {
    Regex::new(r"(?i)cuda-(\d+)\.(\d+)")
        .unwrap()
        .captures(name)
        .map(|c| c[1].parse::<u32>().unwrap_or(0) * 100 + c[2].parse::<u32>().unwrap_or(0))
        .unwrap_or(0)
}

/// Pilih berkas rilis llama.cpp yang cocok (Windows x64). Mengembalikan (utama, tambahan, varian).
fn pick_assets(assets: &[Value], nvidia: bool) -> Option<(Value, Vec<Value>, &'static str)> {
    if !cfg!(windows) {
        return None;
    }
    let name = |a: &Value| a["name"].as_str().unwrap_or("").to_string();
    let bad = Regex::new(r"(?i)(hip|rocm|sycl|openvino|kleidiai|musa|cann|aclnn|xcframework|opencl-adreno|android|s390x|riscv|ppc64)").unwrap();
    let main_re = Regex::new(r"(?i)^llama-.*[-_]win[-_].*x64\.zip$").unwrap();
    let main: Vec<&Value> = assets.iter().filter(|a| main_re.is_match(&name(a)) && !bad.is_match(&name(a))).collect();
    let has = |a: &Value, w: &str| Regex::new(&format!(r"(?i)[-_]{w}([-_.]|$)")).unwrap().is_match(&name(a));
    if nvidia {
        let mut cuda: Vec<&&Value> = main.iter().filter(|a| has(a, "cuda")).collect();
        cuda.sort_by_key(|a| {
            let v = cuda_ver(&name(a));
            let pref = u32::from((1200..1300).contains(&v));
            std::cmp::Reverse((pref, v))
        });
        if let Some(c) = cuda.first() {
            let v = cuda_ver(&name(c));
            let rt = assets.iter().find(|a| Regex::new(r"(?i)^cudart").unwrap().is_match(&name(a)) && name(a).to_lowercase().ends_with(".zip") && cuda_ver(&name(a)) == v);
            return Some(((***c).clone(), rt.cloned().into_iter().collect(), "cuda"));
        }
    }
    if let Some(vk) = main.iter().find(|a| has(a, "vulkan")) {
        return Some(((**vk).clone(), vec![], "vulkan"));
    }
    let plain: Vec<&&Value> = main.iter().filter(|a| !has(a, "cuda") && !has(a, "vulkan")).collect();
    let chosen = plain.iter().find(|a| has(a, "cpu")).or_else(|| plain.first())?;
    Some(((***chosen).clone(), vec![], "cpu"))
}

fn extract_zip(zip_path: &Path, dest: &Path) -> Result<(), String> {
    let f = std::fs::File::open(zip_path).map_err(|e| e.to_string())?;
    let mut z = zip::ZipArchive::new(f).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(dest).map_err(|e| e.to_string())?;
    z.extract(dest).map_err(|e| e.to_string())
}

/// Unduh + pasang llama.cpp ke <engine>/<tag>, tulis current.json.
async fn install_llama(app: &AppState, id: &str, abort: &mut watch::Receiver<bool>, as_engine_job: bool) -> Result<(), JErr> {
    let eng_dir = app.store.dir("engine").ok_or("Pilih lokasi penyimpanan dulu.")?;
    let set_note = |t: &str| upd(app, id, false, |j| j["note"] = json!(t));
    set_note("Mencari rilis llama.cpp terbaru…");
    let client = reqwest::Client::builder().user_agent("NeVaAgents").build()?;
    let rels: Value = client
        .get("https://api.github.com/repos/ggml-org/llama.cpp/releases?per_page=40")
        .header("Accept", "application/vnd.github+json")
        .send()
        .await?
        .error_for_status()
        .map_err(|e| format!("GitHub tidak bisa dihubungi: {e}. Atur path llama-server manual di Pengaturan → Mesin."))?
        .json()
        .await?;
    let tag_re = Regex::new(r"^b\d+$").unwrap();
    let nvidia = has_nvidia();
    let mut picked = None;
    for r in rels.as_array().into_iter().flatten() {
        if !tag_re.is_match(r["tag_name"].as_str().unwrap_or("")) {
            continue;
        }
        let assets: Vec<Value> = r["assets"].as_array().cloned().unwrap_or_default();
        if let Some(p) = pick_assets(&assets, nvidia) {
            picked = Some((r["tag_name"].as_str().unwrap_or("").to_string(), p));
            break;
        }
    }
    let Some((tag, (main, extra, variant))) = picked else {
        return fail("Tidak ada build llama.cpp yang cocok untuk sistem ini. Pasang llama-server manual lalu isi path-nya di Pengaturan → Mesin.");
    };
    let dir = eng_dir.join(&tag);
    let dl = eng_dir.join("_unduh");
    let mut all = vec![main];
    all.extend(extra);
    let total: u64 = all.iter().map(|a| a["size"].as_u64().unwrap_or(0)).sum();
    let mut done_before = 0u64;
    let mut speedo = Speedo::new();
    for a in &all {
        let nm = a["name"].as_str().unwrap_or("").to_string();
        let url = a["browser_download_url"].as_str().unwrap_or("").to_string();
        let size = a["size"].as_u64().unwrap_or(0);
        let dest = dl.join(&nm);
        let base = done_before;
        let label = format!("Mengunduh {nm}");
        let mut got = 0u64;
        let mut on = |p: Prog| {
            match p {
                Prog::Init { done, .. } => got = done,
                Prog::Bytes(n) => {
                    got += n;
                    speedo.add(n);
                }
            }
            let speed = speedo.bps();
            let d = base + got;
            upd(app, id, false, |j| {
                j["note"] = json!(label);
                if as_engine_job {
                    j["done"] = json!(d);
                    j["total"] = json!(total);
                } else {
                    j["engineDone"] = json!(d);
                    j["engineTotal"] = json!(total);
                }
                j["speed"] = json!(speed);
                j["eta"] = if speed > 0.0 && total > 0 { json!(total.saturating_sub(d) as f64 / speed) } else { Value::Null };
            });
        };
        download(&url, &dest, size, "", abort, &mut on).await?;
        set_note(&format!("Mengekstrak {nm}…"));
        let (z, d2) = (dest.clone(), dir.clone());
        tokio::task::spawn_blocking(move || extract_zip(&z, &d2)).await??;
        let _ = std::fs::remove_file(&dest);
        done_before += size;
    }
    let bin_name = engine::BIN;
    let dir2 = dir.clone();
    let bin = tokio::task::spawn_blocking(move || engine::walk_find(&dir2, bin_name, 0)).await?;
    let Some(bin) = bin else { return fail(format!("{bin_name} tidak ada di dalam paket yang diunduh.")) };
    let info = json!({ "tag": tag, "variant": variant, "bin": s(&bin), "installedAt": now_ms() });
    atomic_write(&eng_dir.join("current.json"), &serde_json::to_string_pretty(&info).unwrap_or_default())?;
    upd(app, id, true, |j| {
        j["speed"] = json!(0);
        j["eta"] = Value::Null;
        j["engineDone"] = json!(0);
        j["engineTotal"] = json!(0);
    });
    let _ = resolve(&dir);
    Ok(())
}

/// Unduh + pasang Ollama ke <engine>/ollama/<tag>, tulis ollama.json.
async fn install_ollama(app: &AppState, id: &str, abort: &mut watch::Receiver<bool>) -> Result<(), JErr> {
    let eng_dir = app.store.dir("engine").ok_or("Pilih lokasi penyimpanan dulu.")?;
    upd(app, id, false, |j| j["note"] = json!("Mencari rilis Ollama terbaru…"));
    let (tag, asset) = crate::ollama::latest_release().await?;
    let nm = asset["name"].as_str().unwrap_or("").to_string();
    let url = asset["browser_download_url"].as_str().unwrap_or("").to_string();
    let size = asset["size"].as_u64().unwrap_or(0);
    let dir = eng_dir.join("ollama").join(&tag);
    let dest = eng_dir.join("_unduh").join(&nm);
    let mut speedo = Speedo::new();
    let mut got = 0u64;
    let label = format!("Mengunduh {nm}");
    let mut on = |p: Prog| {
        match p {
            Prog::Init { done, .. } => got = done,
            Prog::Bytes(n) => {
                got += n;
                speedo.add(n);
            }
        }
        let speed = speedo.bps();
        let d = got;
        upd(app, id, false, |j| {
            j["note"] = json!(label);
            j["done"] = json!(d);
            j["total"] = json!(size);
            j["speed"] = json!(speed);
            j["eta"] = if speed > 0.0 && size > 0 { json!(size.saturating_sub(d) as f64 / speed) } else { Value::Null };
        });
    };
    download(&url, &dest, size, "", abort, &mut on).await?;
    upd(app, id, true, |j| j["note"] = json!(format!("Mengekstrak {nm}…")));
    let (d2, dest2, eng2, tag2) = (dir.clone(), dest.clone(), eng_dir.clone(), tag.clone());
    tokio::task::spawn_blocking(move || -> Result<(), String> {
        let _ = std::fs::remove_dir_all(&d2);
        crate::ollama::extract(&dest2, &d2)?;
        let _ = std::fs::remove_file(&dest2);
        crate::ollama::finish_install(&eng2, &tag2, &d2).map(|_| ())
    })
    .await??;
    upd(app, id, true, |j| {
        j["speed"] = json!(0);
        j["eta"] = Value::Null;
    });
    Ok(())
}

async fn run_engine(app: &AppState, id: &str, mut abort: watch::Receiver<bool>) -> Result<(), JErr> {
    let Some(job) = app.jobs.get(id) else { return fail("Job hilang.") };
    upd(app, id, true, |j| j["state"] = json!("preparing"));
    if job["engine"].as_str() == Some("ollama") {
        install_ollama(app, id, &mut abort).await?;
    } else {
        install_llama(app, id, &mut abort, true).await?;
    }
    upd(app, id, true, |j| {
        j["stage"] = json!("siap");
        j["state"] = json!("ready");
        j["note"] = Value::Null;
    });
    persist(app);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::State;
    use axum::http::{HeaderMap, StatusCode};
    use axum::response::IntoResponse;
    use std::sync::Arc;

    struct Srv {
        data: Vec<u8>,
        ranges: Mutex<Vec<(u64, u64)>>,
        no_range: bool,
    }

    async fn serve(State(s): State<Arc<Srv>>, h: HeaderMap) -> axum::response::Response {
        let len = s.data.len() as u64;
        if let (false, Some(r)) = (s.no_range, h.get("range").and_then(|v| v.to_str().ok())) {
            let r = r.trim_start_matches("bytes=");
            let (a, b) = r.split_once('-').unwrap();
            let start: u64 = a.parse().unwrap();
            let end: u64 = if b.is_empty() { len - 1 } else { b.parse::<u64>().unwrap().min(len - 1) };
            s.ranges.lock().unwrap().push((start, end));
            let body = s.data[start as usize..=end as usize].to_vec();
            return (StatusCode::PARTIAL_CONTENT, [("content-range", format!("bytes {start}-{end}/{len}")), ("accept-ranges", "bytes".into())], body).into_response();
        }
        (StatusCode::OK, s.data.clone()).into_response()
    }

    fn data(n: usize) -> Vec<u8> {
        let mut x: u32 = 7;
        (0..n).map(|_| { x = x.wrapping_mul(1103515245).wrapping_add(12345); (x >> 16) as u8 }).collect()
    }

    async fn start(s: Arc<Srv>) -> String {
        let app = axum::Router::new().route("/f.bin", axum::routing::get(serve)).with_state(s);
        let l = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(async move { axum::serve(l, app).await.ok() });
        format!("http://127.0.0.1:{port}/f.bin")
    }

    fn tmpd(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("neva-dl-{tag}-{}-{}", std::process::id(), now_ms()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[tokio::test]
    async fn unduhan_multi_segmen_utuh_dan_memakai_beberapa_koneksi() {
        std::env::set_var("NEVA_DL_MIN_SEGMENT", "200000");
        let bytes = data(1_300_001);
        let srv = Arc::new(Srv { data: bytes.clone(), ranges: Mutex::new(vec![]), no_range: false });
        let url = start(srv.clone()).await;
        let dest = tmpd("m").join("f.bin");
        let (_tx, mut rx) = watch::channel(false);
        let mut total = 0u64;
        let mut on = |p: Prog| match p {
            Prog::Init { .. } => {}
            Prog::Bytes(n) => total += n,
        };
        download(&url, &dest, 0, "", &mut rx, &mut on).await.map_err(|e| match e { JErr::Fail(m) => m, JErr::Paused => "dijeda".into() }).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), bytes);
        assert_eq!(total, bytes.len() as u64);
        let starts: std::collections::BTreeSet<u64> = srv.ranges.lock().unwrap().iter().map(|r| r.0).collect();
        assert!(starts.len() >= 4, "harus ada ≥4 segmen berbeda: {starts:?}");
        assert!(!PathBuf::from(format!("{}.part", dest.display())).exists());
        assert!(!PathBuf::from(format!("{}.part.json", dest.display())).exists());
    }

    #[tokio::test]
    async fn tanpa_dukungan_range_jatuh_ke_satu_koneksi() {
        std::env::set_var("NEVA_DL_MIN_SEGMENT", "200000");
        let bytes = data(900_000);
        let srv = Arc::new(Srv { data: bytes.clone(), ranges: Mutex::new(vec![]), no_range: true });
        let url = start(srv).await;
        let dest = tmpd("n").join("f.bin");
        let (_tx, mut rx) = watch::channel(false);
        let mut on = |_: Prog| {};
        download(&url, &dest, 0, "", &mut rx, &mut on).await.map_err(|e| match e { JErr::Fail(m) => m, JErr::Paused => "dijeda".into() }).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), bytes);
    }

    #[tokio::test]
    async fn jeda_lalu_lanjut_menyelesaikan_berkas() {
        std::env::set_var("NEVA_DL_MIN_SEGMENT", "200000");
        let bytes = data(1_200_000);
        let srv = Arc::new(Srv { data: bytes.clone(), ranges: Mutex::new(vec![]), no_range: false });
        let url = start(srv).await;
        let dest = tmpd("j").join("f.bin");
        // jeda sebelum mulai: harus kembali Paused tanpa merusak apa pun
        let (tx, mut rx) = watch::channel(true);
        let mut on = |_: Prog| {};
        assert!(matches!(download(&url, &dest, 0, "", &mut rx, &mut on).await, Err(JErr::Paused)));
        let _ = tx.send(false);
        let (_tx2, mut rx2) = watch::channel(false);
        download(&url, &dest, 0, "", &mut rx2, &mut on).await.map_err(|e| match e { JErr::Fail(m) => m, JErr::Paused => "dijeda".into() }).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), bytes);
    }

    #[test]
    fn nama_gguf_ekstrak_aman() {
        assert_eq!(gguf_file_name("Qwen3.6-35B-A3B.Q4_K_M"), "Qwen3.6-35B-A3B.Q4_K_M.gguf");
        assert_eq!(gguf_file_name("model.GGUF"), "model.GGUF");
        assert_eq!(gguf_file_name("a/b:c*d"), "a-b-c-d.gguf");
        assert_eq!(gguf_file_name("   "), "model.gguf");
    }
}
