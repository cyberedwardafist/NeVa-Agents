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

fn check_free(root: &Path, need: u64) -> Result<(), ApiError> {
    if let Some(free) = storage::disk_free(root) {
        if need > 0 && (free as f64) < need as f64 * 1.02 + 256.0 * 1024.0 * 1024.0 {
            return Err(ApiError::bad(format!(
                "Ruang disk kurang: butuh ± {:.1} GB, tersisa {:.1} GB di {}.",
                need as f64 / 1e9,
                free as f64 / 1e9,
                root.display()
            )));
        }
    }
    Ok(())
}

pub struct ModelOpts {
    pub name: Option<String>,
    pub repo: Option<String>,
    pub ctx: Option<u64>,
    pub gpu_layers: Option<i64>,
    pub make_active: bool,
    pub mmproj: Option<FileRef>,
    pub continuation: Option<(String, String)>,
}

fn opts_json(o: &ModelOpts) -> Value {
    json!({ "ctx": o.ctx.unwrap_or(8192), "gpuLayers": o.gpu_layers, "makeActive": o.make_active, "via": "llama.cpp" })
}

fn cont_json(c: &Option<(String, String)>) -> Value {
    match c {
        Some((chat, text)) => json!({ "chatId": chat, "text": text }),
        None => Value::Null,
    }
}

pub fn create_model_job(app: &AppState, v: &Variant, o: ModelOpts) -> Result<Value, ApiError> {
    let name = o.name.clone().filter(|n| !n.trim().is_empty()).unwrap_or_else(|| v.name.clone()).trim().to_string();
    let root = models_root(app)?;
    check_free(&root, v.size + o.mmproj.as_ref().map(|m| m.size).unwrap_or(0))?;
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
    let total: u64 = parts.iter().map(|p| p.1).sum();
    if o.mode == "copy" {
        check_free(&root, total).map_err(|e| ApiError::bad(format!("{} Pilih \"Pakai di tempat\".", e.error)))?;
    }
    let files: Vec<Value> = parts
        .iter()
        .map(|(p, sz)| json!({ "name": Path::new(p).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), "src": p, "size": sz, "sha256": null, "done": 0 }))
        .collect();
    let link = o.mode == "link";
    let opts = ModelOpts { name: None, repo: None, ctx: o.ctx, gpu_layers: o.gpu_layers, make_active: o.make_active, mmproj: None, continuation: o.continuation.clone() };
    let job = json!({
        "id": uid("j_"), "kind": "model", "name": name, "repo": null, "quant": info["quant"],
        "files": files, "mmproj": null, "local": { "mode": o.mode },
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
    let job = {
        let mut m = app.jobs.map.lock().unwrap();
        let e = m.get_mut(id)?;
        e.job["state"] = json!("canceled");
        if let Some(c) = &e.ctl {
            let _ = c.send(true);
        }
        e.job.clone()
    };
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
        tokio::time::sleep(Duration::from_millis(1500)).await;
        app2.jobs.map.lock().unwrap().remove(&id2);
        persist(&app2);
    });
    persist(app);
    Some(job)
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
    let res = if kind == "engine" { run_engine(&app, &id, rx).await } else { run_model(&app, &id, rx).await };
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
    if let Some(e) = app.jobs.map.lock().unwrap().get_mut(&id) {
        e.ctl = None;
    }
    persist(&app);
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
pub async fn download(url: &str, dest: &Path, size_hint: u64, token: &str, abort: &mut watch::Receiver<bool>, on: &mut (dyn FnMut(Prog) + Send)) -> Result<(), JErr> {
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
    let mut wf = tokio::fs::OpenOptions::new().write(true).create(true).open(&part).await?;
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

pub fn to_stored(models_dir: &Path, abs: &Path) -> String {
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
    if engine::find_binary(&settings, &loc_s.app_root, loc_s.dir("engine").as_deref()).is_none() {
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
                "size": size, "ctx": cur["opts"]["ctx"], "gpuLayers": cur["opts"]["gpuLayers"],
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

    // 5) muat (uji)
    upd(app, id, true, |j| {
        j["state"] = json!("loading");
        j["stage"] = json!("muat");
        j["note"] = json!("Memuat model ke memori — model besar bisa butuh beberapa menit…");
    });
    let bin = engine::find_binary(&settings, &loc_s.app_root, loc_s.dir("engine").as_deref());
    let stage = |t: &str| upd(app, id, false, |j| j["note"] = json!(t));
    if let Err(e) = app.llama.ensure(&model, &settings, bin, &stage).await {
        let msg = if e == engine::MISSING { "mesin llama.cpp tidak ditemukan".to_string() } else { e };
        upd(app, id, true, |j| {
            j["state"] = json!("error");
            j["installed"] = json!(true);
            j["error"] = json!(format!("Model terpasang, tapi gagal dimuat: {msg}"));
        });
        return Ok(());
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
    });
    persist(app);
    if let Some(chat_id) = cur["continuation"]["chatId"].as_str() {
        let text = cur["continuation"]["text"].as_str().map(String::from);
        let _ = runs::start_run(app, chat_id, runs::StartArgs { text, model_id: Some(model_id.clone()), ..Default::default() });
    }
    Ok(())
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

async fn run_engine(app: &AppState, id: &str, mut abort: watch::Receiver<bool>) -> Result<(), JErr> {
    let Some(job) = app.jobs.get(id) else { return fail("Job hilang.") };
    upd(app, id, true, |j| j["state"] = json!("preparing"));
    if job["engine"].as_str() == Some("ollama") {
        return fail("Pemasangan Ollama dari dalam aplikasi belum didukung di versi Rust. Pasang dari ollama.com lalu mulai ulang NeVa.");
    }
    install_llama(app, id, &mut abort, true).await?;
    upd(app, id, true, |j| {
        j["stage"] = json!("siap");
        j["state"] = json!("ready");
        j["note"] = Value::Null;
    });
    persist(app);
    Ok(())
}
