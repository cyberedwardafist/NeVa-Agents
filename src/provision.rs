//! Instalasi tahap 2: setelah memilih lokasi data, NeVa memasang semua kelengkapan supaya siap pakai
//! tanpa "instal ini / instal itu" lagi. Alat dasar (Python, Node.js + npm, uv, Git) WAJIB dan selalu ikut;
//! mesin & model (llama.cpp, Ollama, suara F5-TTS + pendengaran, ComfyUI, ruang kerja WSL) tercentang
//! bawaan tetapi boleh dilepas. Yang tidak dicentang tidak dijalankan, dan tetap dipasang manual seperti biasa.
//! Semua masuk ke folder "Mesin & alat" di dalam lokasi data NeVa. Satu kegagalan tidak menghentikan yang lain.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::State;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{json, Value};
use tokio::sync::watch;

use crate::error::ApiError;
use crate::server::AppState;
use crate::{comfy, engine, f5, jobs, ollama, pyportable, runtimes, storage, wslbox};

type Res = Result<Json<Value>, ApiError>;

struct Def {
    id: &'static str,
    label: &'static str,
    desc: &'static str,
    group: &'static str,
    required: bool,
    size: &'static str,
    bytes: u64,
}

/// Naikkan bila katalog bertambah komponen baru: pengguna lama akan melihat layar ini lagi (bila ada yang belum terpasang).
const REV: u64 = 4; // 2: + mesin gambar & video (stable-diffusion.cpp); 3: mesin gambar & video wajib  (model dipilih bebas); 4: + OpenHand

const GB: u64 = 1_000_000_000;
const MB: u64 = 1_000_000;

/// Urutan = urutan pemasangan: alat dasar dulu (ComfyUI, suara, dan lainnya memakainya).
const DEFS: [Def; 11] = [
    Def { id: "python", label: "Python", desc: "Python portabel untuk suara, graphify, dan skrip. Tidak menyentuh Python sistem.", group: "wajib", required: true, size: "± 60 MB", bytes: 60 * MB },
    Def { id: "node", label: "Node.js + npm", desc: "node, npm, dan npx. Dipakai server MCP, skill, dan perintah agen.", group: "wajib", required: true, size: "± 100 MB", bytes: 100 * MB },
    Def { id: "uv", label: "uv + uvx", desc: "Pelari paket Python cepat. Dipakai server MCP berbasis Python (mis. Blender).", group: "wajib", required: true, size: "± 60 MB", bytes: 60 * MB },
    Def { id: "git", label: "Git", desc: "Git portabel untuk mengambil repo dan alat. Riwayat tetap di laptop ini.", group: "wajib", required: true, size: "± 130 MB", bytes: 130 * MB },
    Def { id: "sdcpp", label: "Mesin gambar & video (stable-diffusion.cpp)", desc: "Mesin bawaan untuk membuat gambar dan video. Dipasang otomatis; modelnya kamu pilih sendiri di Model → Gambar & video.", group: "media", required: true, size: "± 50 MB", bytes: 50 * MB },
    Def { id: "openhand", label: "OpenHand (DeskDive)", desc: "Mata dan tangan NeVa di layar: kendali kursor dan keyboard lewat suara di mode Standby.", group: "mesin", required: false, size: "± 50 MB", bytes: 50 * MB },
    Def { id: "llama", label: "Mesin llama.cpp", desc: "Menjalankan model berkas .gguf langsung.", group: "mesin", required: false, size: "± 0,5 GB", bytes: GB / 2 },
    Def { id: "ollama", label: "Ollama", desc: "Menjalankan model dari tautan Ollama.", group: "mesin", required: false, size: "± 4 GB", bytes: 4 * GB },
    Def { id: "suara", label: "Suara: F5-TTS + pendengaran", desc: "Bicara (F5-TTS) dan mendengar (distil-whisper), lengkap dengan PyTorch dan modelnya.", group: "suara", required: false, size: "± 8 GB", bytes: 8 * GB },
    Def { id: "comfyui", label: "ComfyUI (lanjutan)", desc: "Mesin lanjutan berbasis workflow, hanya bila kamu punya workflow sendiri. Tidak perlu untuk membuat gambar/video biasa.", group: "media", required: false, size: "± 8 GB", bytes: 8 * GB },
    Def { id: "box", label: "Ruang kerja terisolasi (WSL2)", desc: "Distro Linux khusus NeVa untuk repo dan alat berisiko. Butuh WSL2 dan virtualisasi aktif.", group: "ruang", required: false, size: "± 2 GB", bytes: 2 * GB },
];

#[derive(Clone)]
struct Row {
    id: &'static str,
    state: &'static str, // wait | run | ok | err | skip
    detail: String,
    pct: Option<u8>,
}

#[derive(Default)]
struct Prov {
    running: bool,
    finished: bool,
    cancelled: bool,
    rows: Vec<Row>,
    started: u64,
    ended: u64,
    cancel: Option<watch::Sender<bool>>,
}

static P: OnceLock<Mutex<Prov>> = OnceLock::new();

fn prov() -> &'static Mutex<Prov> {
    P.get_or_init(|| Mutex::new(Prov::default()))
}

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/provision", get(status))
        .route("/api/provision/start", post(start_h))
        .route("/api/provision/cancel", post(cancel_h))
        .route("/api/provision/skip", post(skip_h))
}

fn cut(s: &str, n: usize) -> String {
    let t: String = s.chars().take(n).collect();
    if s.chars().count() > n {
        format!("{t}…")
    } else {
        t
    }
}

fn set(id: &str, state: &'static str, detail: impl Into<String>, pct: Option<u8>) {
    let mut g = prov().lock().unwrap();
    if let Some(r) = g.rows.iter_mut().find(|r| r.id == id) {
        r.state = state;
        r.detail = detail.into();
        r.pct = pct;
    }
}

/// Ubah keterangan item tanpa mengubah statusnya.
fn note(id: &str, detail: String) {
    let mut g = prov().lock().unwrap();
    if let Some(r) = g.rows.iter_mut().find(|r| r.id == id) {
        r.detail = cut(&detail, 140);
    }
}

fn progress(id: &str, detail: String, pct: Option<u8>) {
    let mut g = prov().lock().unwrap();
    if let Some(r) = g.rows.iter_mut().find(|r| r.id == id) {
        r.detail = cut(&detail, 140);
        r.pct = pct;
    }
}

pub(crate) fn run_json() -> Value {
    let g = prov().lock().unwrap();
    let elapsed = if g.started == 0 { 0 } else { (if g.ended > 0 { g.ended } else { crate::store::now_ms() }).saturating_sub(g.started) };
    json!({
        "running": g.running, "finished": g.finished, "cancelled": g.cancelled, "elapsed": elapsed,
        "rows": g.rows.iter().map(|r| json!({ "id": r.id, "state": r.state, "detail": r.detail, "pct": r.pct })).collect::<Vec<_>>(),
    })
}

/// `Some(keterangan)` bila komponen ini sudah terpasang.
pub(crate) fn have(app: &AppState, id: &str) -> Option<String> {
    let loc = app.store.locations();
    let eng = loc.dir("engine");
    let e = eng.as_deref();
    match id {
        "python" => pyportable::installed(e).map(|(_, v)| format!("Python {v}")),
        "node" => e.and_then(runtimes::node_installed).map(|v| format!("Node.js {v}")),
        "uv" => e.and_then(runtimes::uv_installed).map(|v| format!("uv {v}")),
        "git" => e.and_then(runtimes::git_installed).map(|v| format!("Git {v}")),
        "llama" => engine::find_binary(&app.store.load_settings(), &loc.app_root, e).map(|_| "Mesin llama.cpp".to_string()),
        "ollama" => ollama::find_ollama(e).filter(|f| f.managed).map(|_| "Ollama".to_string()),
        "suara" => f5::engine_installed(&app.store).then(|| "Suara".to_string()),
        "sdcpp" => e.and_then(runtimes::sdcpp_installed).map(|v| format!("stable-diffusion.cpp {v}")),
        "comfyui" => comfy::installed(&app.store).then(|| "ComfyUI".to_string()),
        "openhand" => crate::server::deskdive_installed(app).then(|| "OpenHand".to_string()),
        "box" => wslbox::ready(loc.root.as_deref()).then(|| "Ruang kerja".to_string()),
        _ => None,
    }
}

fn available(d: &Def) -> bool {
    (d.id != "box" || wslbox::supported()) && (d.id != "openhand" || cfg!(windows))
}

/// Perlu menampilkan layar instalasi tahap 2? Berlaku untuk pemasangan baru DAN pembaruan dari versi lama:
/// layar muncul sekali selama masih ada komponen yang belum terpasang. Bila semuanya sudah ada, otomatis dianggap selesai.
pub fn needs(app: &AppState) -> bool {
    let s = app.store.load_settings();
    let pv = &s["provision"];
    if pv["done"].as_bool() == Some(true) && pv["rev"].as_u64().unwrap_or(0) >= REV {
        return false;
    }
    if DEFS.iter().any(|d| available(d) && have(app, d.id).is_none()) {
        return true;
    }
    let _ = app.store.save_settings(&json!({ "provision": { "pending": false, "done": true, "rev": REV } }));
    false
}

/// Langkah yang sedang berjalan dari daftar `steps` ({label,state,detail}) → (teks, persen kasar).
fn steps_progress(steps: &Value) -> (String, Option<u8>) {
    let Some(a) = steps.as_array() else { return (String::new(), None) };
    let n = a.len().max(1);
    let Some(i) = a.iter().position(|s| s["state"].as_str() == Some("run")) else { return (String::new(), None) };
    let s = &a[i];
    let mut t = s["label"].as_str().unwrap_or("").to_string();
    if let Some(d) = s["detail"].as_str().filter(|d| !d.is_empty()) {
        t.push_str(" — ");
        t.push_str(d);
    }
    (t, Some((i * 100 / n) as u8))
}

const TICK: Duration = Duration::from_millis(800);

async fn engine_job(app: &AppState, which: &str, id: &'static str, rx: &mut watch::Receiver<bool>) -> Result<String, String> {
    let j = jobs::create_engine_job(app, which).map_err(|e| e.error)?;
    let jid = j["id"].as_str().unwrap_or("").to_string();
    loop {
        if *rx.borrow() {
            jobs::cancel(app, &jid, false);
            return Err("Dibatalkan.".into());
        }
        tokio::time::sleep(TICK).await;
        let Some(job) = app.jobs.get(&jid) else { return Err("Job pemasangan hilang.".into()) };
        match job["state"].as_str().unwrap_or("") {
            "ready" => return Ok((if which == "ollama" { "Ollama terpasang" } else { "Mesin llama.cpp terpasang" }).to_string()),
            "error" => return Err(job["error"].as_str().unwrap_or("Pemasangan gagal.").to_string()),
            "canceled" => return Err("Dibatalkan.".into()),
            _ => {
                let (done, total) = (job["done"].as_u64().unwrap_or(0), job["total"].as_u64().unwrap_or(0));
                let pct = (total > 0).then(|| ((done as f64 / total as f64) * 100.0).min(100.0) as u8);
                let txt = job["note"].as_str().filter(|s| !s.is_empty()).unwrap_or("Mengunduh dan memasang mesin…").to_string();
                progress(id, txt, pct);
            }
        }
    }
}

async fn suara_job(app: &AppState, id: &'static str, rx: &mut watch::Receiver<bool>) -> Result<String, String> {
    f5::start_install(app).map_err(|e| e.error)?;
    loop {
        if *rx.borrow() {
            app.voice.f5.cancel_install();
            return Err("Dibatalkan.".into());
        }
        tokio::time::sleep(TICK).await;
        let v = app.voice.f5.install_view();
        match v["state"].as_str().unwrap_or("") {
            "ready" => return Ok("Suara (F5-TTS + pendengaran) terpasang".into()),
            "error" => return Err(v["error"].as_str().unwrap_or("Pemasangan suara gagal.").to_string()),
            "idle" => return Err("Pemasangan suara dihentikan.".into()),
            _ => {
                let (t, pct) = steps_progress(&v["steps"]);
                progress(id, if t.is_empty() { "Memasang suara…".into() } else { t }, pct);
            }
        }
    }
}

async fn comfy_job(app: &AppState, id: &'static str, rx: &mut watch::Receiver<bool>) -> Result<String, String> {
    comfy::start_install(app).map_err(|e| e.error)?;
    loop {
        if *rx.borrow() {
            let _ = comfy::action(app, "cancel", &json!({})).await;
            return Err("Dibatalkan.".into());
        }
        tokio::time::sleep(TICK).await;
        let v = comfy::status(&app.store).await.map_err(|e| e.error)?;
        let ins = &v["install"];
        match ins["state"].as_str().unwrap_or("") {
            "ready" => return Ok("ComfyUI terpasang".into()),
            "error" => return Err(ins["error"].as_str().unwrap_or("Pemasangan ComfyUI gagal.").to_string()),
            "running" => {
                let (t, pct) = steps_progress(&ins["steps"]);
                progress(id, if t.is_empty() { "Memasang ComfyUI…".into() } else { t }, pct);
            }
            _ => return Err("Pemasangan ComfyUI dihentikan.".into()),
        }
    }
}

async fn box_job(app: &AppState, id: &'static str, rx: &mut watch::Receiver<bool>) -> Result<String, String> {
    if !wslbox::supported() {
        return Err("Ruang kerja terisolasi butuh Windows dengan WSL2.".into());
    }
    let r = app.store.root().ok_or("Pilih lokasi penyimpanan dulu.")?;
    let cfg = app.store.load_settings()["box"].clone();
    let opts = wslbox::InstallOpts {
        dir: wslbox::box_dir(&r),
        base: cfg["base"].as_str().filter(|x| !x.trim().is_empty()).unwrap_or("Ubuntu-24.04").trim().to_string(),
        rootfs: cfg["rootfs"].as_str().unwrap_or("").to_string(),
        limit_ram: cfg["limitRam"].as_bool() != Some(false),
        ram_gb: cfg["ramGb"].as_u64().unwrap_or(8) as u32,
    };
    wslbox::start_install(opts)?;
    loop {
        // Pemasangan WSL tidak bisa dihentikan di tengah jalan; bila dibatalkan, ia selesai sendiri di latar belakang.
        if *rx.borrow() {
            return Err("Dihentikan. Ruang kerja yang sudah berjalan dilanjutkan di latar belakang.".into());
        }
        tokio::time::sleep(TICK).await;
        let v = wslbox::install_state();
        if let Some(e) = v["error"].as_str() {
            return Err(e.to_string());
        }
        if v["done"].as_bool() == Some(true) {
            return Ok("Ruang kerja terisolasi siap".into());
        }
        if v["running"].as_bool() != Some(true) {
            return Err("Pemasangan ruang kerja berhenti.".into());
        }
        let step = v["step"].as_str().filter(|s| !s.is_empty()).unwrap_or("Memasang ruang kerja…").to_string();
        progress(id, step, None);
    }
}

async fn run_item(app: &AppState, id: &'static str, eng: &Path, rx: &mut watch::Receiver<bool>) -> Result<String, String> {
    if let Some(n) = have(app, id) {
        return Ok(format!("{n} sudah terpasang"));
    }
    let log = move |m: String| note(id, m);
    match id {
        "python" => pyportable::ensure(eng, &log).await.map(|(_, v)| format!("Python {v} terpasang")),
        "node" => {
            let v = runtimes::ensure_node(eng, &log).await?;
            runtimes::add_to_path(eng);
            Ok(format!("Node.js {v} terpasang"))
        }
        "uv" => {
            let v = runtimes::ensure_uv(eng, &log).await?;
            runtimes::add_to_path(eng);
            Ok(format!("uv {v} terpasang"))
        }
        "git" => {
            let v = runtimes::ensure_git(eng, &log).await?;
            runtimes::add_to_path(eng);
            Ok(format!("Git {v} terpasang"))
        }
        "llama" => engine_job(app, "llama", id, rx).await,
        "ollama" => engine_job(app, "ollama", id, rx).await,
        "suara" => suara_job(app, id, rx).await,
        "sdcpp" => {
            let v = runtimes::ensure_sdcpp(eng, &log).await?;
            Ok(format!("stable-diffusion.cpp {v} terpasang"))
        }
        "comfyui" => comfy_job(app, id, rx).await,
        "openhand" => {
            let dir = app.store.dir("mcp").ok_or("Pilih lokasi penyimpanan dulu.")?;
            crate::server::ensure_deskdive(&dir).await.map(|_| "OpenHand terpasang".to_string())
        }
        "box" => box_job(app, id, rx).await,
        _ => Err("Komponen tidak dikenal.".into()),
    }
}

async fn run_all(app: AppState, eng: PathBuf, ids: Vec<&'static str>, mut rx: watch::Receiver<bool>) {
    let mut failed = 0u32;
    for id in ids.iter().copied() {
        if *rx.borrow() {
            set(id, "skip", "Dibatalkan", None);
            continue;
        }
        set(id, "run", "Memeriksa…", None);
        match run_item(&app, id, &eng, &mut rx).await {
            Ok(n) => set(id, "ok", n, Some(100)),
            Err(e) => {
                failed += 1;
                set(id, "err", cut(&e, 400), None);
            }
        }
    }
    let cancelled = *rx.borrow();
    {
        let mut g = prov().lock().unwrap();
        g.running = false;
        g.finished = true;
        g.cancelled = cancelled;
        g.ended = crate::store::now_ms();
        g.cancel = None;
    }
    if !cancelled {
        let _ = app.store.save_settings(&json!({ "provision": { "pending": false, "done": true, "rev": REV, "failed": failed, "at": crate::store::now_ms() } }));
    }
}

pub fn start(app: &AppState, chosen: &[String]) -> Result<Value, ApiError> {
    let eng = app.store.dir("engine").ok_or_else(|| ApiError::bad("Pilih lokasi penyimpanan dulu."))?;
    std::fs::create_dir_all(&eng)?;
    let ids: Vec<&'static str> = DEFS
        .iter()
        .filter(|d| d.required || chosen.iter().any(|c| c == d.id))
        .filter(|d| available(d))
        .map(|d| d.id)
        .collect();
    let (tx, rx) = watch::channel(false);
    {
        let mut g = prov().lock().unwrap();
        if g.running {
            return Err(ApiError::bad("Instalasi sedang berjalan."));
        }
        *g = Prov {
            running: true,
            started: crate::store::now_ms(),
            rows: ids.iter().map(|id| Row { id: *id, state: "wait", detail: String::new(), pct: None }).collect(),
            cancel: Some(tx),
            ..Default::default()
        };
    }
    let app2 = app.clone();
    tokio::spawn(async move { run_all(app2, eng, ids, rx).await });
    Ok(run_json())
}

// ---------------------------------------------------------------- rute

/// Daftar komponen untuk layar pilihan. `helper` = untuk laptop 2: yang tercentang hanya yang dipakai laptop 2
/// (model AI tidak lewat LAN, jadi llama.cpp dan Ollama tidak dicentang).
fn items_json(st: &AppState, helper: bool) -> Vec<Value> {
    let wanted = wanted_for_helper();
    DEFS.iter()
        .map(|d| {
            let available = available(d);
            json!({
                "id": d.id, "label": d.label, "desc": d.desc, "group": d.group, "required": d.required,
                "size": d.size, "bytes": d.bytes, "available": available,
                "checked": available && (!helper || wanted.contains(&d.id)),
                "installed": have(st, d.id),
            })
        })
        .collect()
}

/// Komponen yang dibutuhkan laptop ini bila dipakai sebagai laptop 2: alat dasar (wajib) + suara, ComfyUI,
/// dan ruang kerja WSL (bila sistemnya mendukung). llama.cpp dan Ollama tidak termasuk.
pub(crate) fn wanted_for_helper() -> Vec<&'static str> {
    DEFS.iter().filter(|d| available(d) && (d.required || ["suara", "sdcpp", "comfyui", "box"].contains(&d.id))).map(|d| d.id).collect()
}

/// Bentuk yang sama dengan `/api/provision`, ditambah `needs` (nama di rute `/lan/prov/status`).
pub(crate) fn snapshot(st: &AppState, helper: bool) -> Value {
    let pending = needs(st);
    let eng = st.store.dir("engine");
    json!({
        "pending": pending,
        "needs": pending,
        "dir": eng.as_ref().map(|p| p.to_string_lossy().into_owned()),
        "free": eng.as_deref().and_then(storage::disk_free),
        "items": items_json(st, helper),
        "run": run_json(),
    })
}

/// Hentikan pemasangan yang sedang berjalan (bila ada) dan kembalikan keadaan terakhir.
pub(crate) fn cancel() -> Value {
    if let Some(tx) = prov().lock().unwrap().cancel.as_ref() {
        let _ = tx.send(true);
    }
    run_json()
}

async fn status(State(st): State<AppState>) -> Res {
    Ok(Json(snapshot(&st, false)))
}

async fn start_h(State(st): State<AppState>, body: Bytes) -> Res {
    let b: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let chosen: Vec<String> = b["items"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
    Ok(Json(start(&st, &chosen)?))
}

async fn cancel_h() -> Res {
    Ok(Json(cancel()))
}

/// "Lewati": tidak memasang apa pun sekarang. Semuanya tetap bisa dipasang manual dari Pengaturan.
async fn skip_h(State(st): State<AppState>) -> Res {
    let _ = st.store.save_settings(&json!({ "provision": { "pending": false, "done": true, "rev": REV, "skipped": true, "at": crate::store::now_ms() } }));
    Ok(Json(json!({ "ok": true })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn katalog_rapi() {
        let mut ids: Vec<&str> = DEFS.iter().map(|d| d.id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), DEFS.len(), "id harus unik");
        // alat dasar wajib selalu di depan: mesin/ComfyUI/suara memakainya
        let first_optional = DEFS.iter().position(|d| !d.required).unwrap();
        assert!(DEFS[first_optional..].iter().all(|d| !d.required));
        for need in ["python", "node", "uv", "git"] {
            assert!(DEFS.iter().any(|d| d.id == need && d.required), "{need} harus wajib");
        }
    }

    #[test]
    fn kemajuan_dari_langkah() {
        let s = json!([
            { "label": "A", "state": "ok", "detail": "" },
            { "label": "Memasang PyTorch", "state": "run", "detail": "torch 2.5" },
            { "label": "C", "state": "wait", "detail": "" },
            { "label": "D", "state": "wait", "detail": "" },
        ]);
        assert_eq!(steps_progress(&s), ("Memasang PyTorch — torch 2.5".to_string(), Some(25)));
        assert_eq!(steps_progress(&json!([])), (String::new(), None));
        assert_eq!(steps_progress(&Value::Null), (String::new(), None));
    }

    #[test]
    fn daftar_untuk_laptop_2_tanpa_mesin_model() {
        let w = wanted_for_helper();
        for need in ["python", "node", "uv", "git"] {
            assert!(w.contains(&need), "{need} wajib ikut");
        }
        assert!(!w.contains(&"llama") && !w.contains(&"ollama"), "model AI tidak lewat LAN");
        assert!(w.contains(&"suara") && w.contains(&"comfyui") && w.contains(&"sdcpp"));
        // setiap id harus ada di katalog
        assert!(w.iter().all(|id| DEFS.iter().any(|d| d.id == *id)));
    }

    #[test]
    fn potong_teks_panjang() {
        assert_eq!(cut("abc", 5), "abc");
        assert_eq!(cut("abcdef", 3), "abc…");
    }
}
