//! ComfyUI milik NeVa: dipasang, dijalankan, dan modelnya dikelola di `<engine>/comfyui`.
//!   ComfyUI/  kode ComfyUI (GitHub)      venv/  Python + PyTorch
//!   model/    model gambar/video (terpisah dari model chat; tetap ada saat mesin dihapus)
//! TEMP dan cache pip/HF/torch sudah dikurung `Store::confine_env`, jadi tidak ada yang jatuh ke drive sistem.

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tokio::sync::{watch, Mutex as AMutex};

use crate::config::Store;
use crate::error::ApiError;
use crate::f5::{exec, find_system_python, pip_detail, torch_index_for, try_run};
use crate::home::s;
use crate::server::AppState;

pub const PORT: u16 = 8188;
pub const TYPES: [(&str, &str); 5] = [
    ("checkpoints", "Checkpoint (SD 1.5, SDXL, …)"),
    ("loras", "LoRA"),
    ("vae", "VAE"),
    ("diffusion_models", "Model difusi (Flux, video)"),
    ("text_encoders", "Text encoder"),
];
const STEPS: [(&str, &str); 6] = [
    ("python", "Menyiapkan Python"),
    ("sumber", "Mengunduh ComfyUI"),
    ("venv", "Membuat lingkungan Python"),
    ("torch", "Memasang PyTorch (paling besar)"),
    ("paket", "Memasang kebutuhan ComfyUI"),
    ("cek", "Memeriksa pemasangan"),
];
const REPO: &str = "Comfy-Org/ComfyUI";

#[derive(Default)]
struct Install {
    state: &'static str, // "", running, ready, error
    steps: Vec<(&'static str, &'static str, &'static str, String)>, // key, label, state, detail
    error: Option<String>,
}

#[derive(Default, Clone)]
struct Transfer {
    state: &'static str, // "", running, error, done
    name: String,
    done: u64,
    total: u64,
    error: Option<String>,
}

#[derive(Default)]
pub struct Comfy {
    install: Arc<Mutex<Install>>,
    install_cancel: Mutex<Option<watch::Sender<bool>>>,
    transfer: Arc<Mutex<Transfer>>,
    transfer_cancel: Mutex<Option<watch::Sender<bool>>>,
    proc: AMutex<Option<tokio::process::Child>>,
}

pub fn global() -> &'static Comfy {
    static C: OnceLock<Comfy> = OnceLock::new();
    C.get_or_init(Comfy::default)
}

// ---------------------------------------------------------------- lokasi

fn root(st: &Store) -> Result<PathBuf, String> {
    st.dir("engine").map(|e| e.join("comfyui")).ok_or_else(|| "Pilih lokasi penyimpanan dulu.".to_string())
}
fn venv_python(root: &Path) -> PathBuf {
    let v = root.join("venv");
    if cfg!(windows) { v.join("Scripts").join("python.exe") } else { v.join("bin").join("python") }
}
fn marker(root: &Path) -> PathBuf {
    root.join(".siap")
}
/// Apakah ada salinan/unduhan model yang sedang berjalan.
pub fn transfer_running() -> bool {
    global().transfer.lock().unwrap().state == "running"
}

pub fn installed(st: &Store) -> bool {
    root(st).is_ok_and(|r| marker(&r).exists() && venv_python(&r).exists() && r.join("ComfyUI").join("main.py").exists())
}

/// Konfigurasi `--extra-model-paths-config`: ComfyUI membaca model dari folder `model/` milik NeVa.
pub fn model_paths_yaml(model_dir: &Path) -> String {
    let base = s(model_dir).replace('\\', "/").replace('\'', "''");
    let mut y = format!("neva:\n  base_path: '{base}'\n");
    for (t, _) in TYPES {
        y.push_str(&format!("  {t}: {t}\n"));
    }
    y
}

fn prepare_dirs(root: &Path) -> Result<(), String> {
    for (t, _) in TYPES {
        fs::create_dir_all(root.join("model").join(t)).map_err(|e| e.to_string())?;
    }
    fs::write(root.join("extra_model_paths.yaml"), model_paths_yaml(&root.join("model"))).map_err(|e| e.to_string())
}

// ---------------------------------------------------------------- pemasangan

fn step(i: &Mutex<Install>, key: &str, state: &'static str, detail: impl Into<String>) {
    if let Some(x) = i.lock().unwrap().steps.iter_mut().find(|x| x.0 == key) {
        x.2 = state;
        x.3 = detail.into();
    }
}

fn line_to_step(i: Arc<Mutex<Install>>, key: &'static str) -> Arc<dyn Fn(String) + Send + Sync> {
    Arc::new(move |l: String| {
        if let Some(d) = pip_detail(&l) {
            step(&i, key, "run", d);
        }
    })
}

pub fn start_install(app: &AppState) -> Result<(), ApiError> {
    let c = global();
    let dir = root(&app.store).map_err(ApiError::bad)?;
    {
        let mut g = c.install.lock().unwrap();
        if g.state == "running" {
            return Err(ApiError::bad("Pemasangan sedang berjalan."));
        }
        *g = Install { state: "running", steps: STEPS.iter().map(|(k, l)| (*k, *l, "wait", String::new())).collect(), error: None };
    }
    let (tx, rx) = watch::channel(false);
    *c.install_cancel.lock().unwrap() = Some(tx);
    let app = app.clone();
    tokio::spawn(async move {
        c.stop().await;
        let r = run_install(&app, &dir, rx.clone()).await;
        let mut g = c.install.lock().unwrap();
        match r {
            Ok(()) => g.state = "ready",
            Err(e) => {
                let cancelled = *rx.borrow();
                g.state = if cancelled { "" } else { "error" };
                g.error = (!cancelled).then(|| e.clone());
                for x in g.steps.iter_mut().filter(|x| x.2 == "run") {
                    x.2 = "err";
                    x.3 = e.clone();
                }
            }
        }
    });
    Ok(())
}

async fn run_install(app: &AppState, root: &Path, mut cancel: watch::Receiver<bool>) -> Result<(), String> {
    let inst = global().install.clone();
    let st = &app.store;
    fs::create_dir_all(root).map_err(|e| e.to_string())?;
    let _ = fs::remove_file(marker(root));
    prepare_dirs(root)?;
    let smi = try_run("nvidia-smi", &[]).await.unwrap_or_default();
    let index = torch_index_for(&smi);
    // Perkiraan kebutuhan: PyTorch CUDA + dependensi ±8 GB, versi CPU ±3 GB (belum termasuk model).
    let need: u64 = if index.is_some() { 9 } else { 4 } * (1 << 30);
    let free = crate::storage::disk_free(root).unwrap_or(u64::MAX);
    if !venv_python(root).exists() && free < need {
        return Err(format!("Ruang kosong di {} tinggal {:.1} GB, butuh sekitar {} GB.", s(root), free as f64 / (1u64 << 30) as f64, need >> 30));
    }
    let env: Vec<(&str, String)> = vec![("PYTHONNOUSERSITE", "1".into())];

    step(&inst, "python", "run", "");
    let engine = st.dir("engine").ok_or("Pilih lokasi penyimpanan dulu.")?;
    // Python milik NeVa didahulukan supaya tidak bergantung pada pemasangan di drive sistem.
    let i2 = inst.clone();
    let (py, pre, ver) = match crate::pyportable::ensure(&engine, &move |l| step(&i2, "python", "run", l)).await {
        Ok((p, v)) => (p, Vec::new(), v),
        Err(e) => {
            let sys = find_system_python().await.ok_or(format!("Python tidak tersedia: {e}"))?;
            (sys.cmd, sys.pre, sys.version)
        }
    };
    step(&inst, "python", "ok", format!("Python {ver}"));

    let src = root.join("ComfyUI");
    if src.join("main.py").exists() {
        step(&inst, "sumber", "ok", "Sudah ada");
    } else {
        step(&inst, "sumber", "run", "Mencari rilis terbaru…");
        let tag = tokio::select! {
            t = fetch_source(root, &src) => t?,
            _ = crate::chatstream::wait_abort(&mut cancel) => return Err("Dibatalkan.".into()),
        };
        step(&inst, "sumber", "ok", tag);
    }

    step(&inst, "venv", "run", "");
    let vpy = s(&venv_python(root));
    // venv menyimpan path absolut: kalau folder NeVa dipindah, buat ulang.
    if try_run(&vpy, &["--version"]).await.is_none() {
        let _ = fs::remove_dir_all(root.join("venv"));
        let mut a = pre.clone();
        a.extend(["-m".into(), "venv".into(), s(&root.join("venv"))]);
        exec(&py, &a, &env, line_to_step(inst.clone(), "venv"), &mut cancel).await?;
    }
    step(&inst, "venv", "ok", "");

    let pip = |extra: Vec<String>| -> Vec<String> {
        let mut a: Vec<String> = ["-m", "pip", "install", "--no-cache-dir", "--progress-bar", "off"].iter().map(|x| x.to_string()).collect();
        a.extend(extra);
        a
    };
    step(&inst, "torch", "run", if index.is_some() { "GPU NVIDIA terdeteksi" } else { "Versi CPU" });
    let mut t: Vec<String> = ["torch", "torchvision", "torchaudio"].iter().map(|x| x.to_string()).collect();
    if let Some(i) = index {
        t.extend(["--index-url".into(), i.into()]);
    }
    exec(&vpy, &pip(t), &env, line_to_step(inst.clone(), "torch"), &mut cancel).await?;
    step(&inst, "torch", "ok", index.map(|i| format!("GPU {}", i.rsplit('/').next().unwrap_or(""))).unwrap_or_else(|| "CPU".into()));

    step(&inst, "paket", "run", "");
    exec(&vpy, &pip(vec!["-r".into(), s(&src.join("requirements.txt"))]), &env, line_to_step(inst.clone(), "paket"), &mut cancel).await?;
    step(&inst, "paket", "ok", "");

    step(&inst, "cek", "run", "");
    let out = Arc::new(Mutex::new(String::new()));
    let o2 = out.clone();
    let code = "import torch; print('cuda' if torch.cuda.is_available() else 'cpu')";
    exec(&vpy, &["-c".into(), code.into()], &env, Arc::new(move |l| o2.lock().unwrap().push_str(&l)), &mut cancel).await?;
    let cuda = out.lock().unwrap().contains("cuda");
    fs::write(marker(root), if cuda { "cuda" } else { "cpu" }).map_err(|e| e.to_string())?;
    step(&inst, "cek", "ok", if cuda { "Siap · GPU aktif" } else { "Siap · berjalan di CPU (lambat)" });

    // Konektor langsung dinyalakan; setelan lain (workflow, checkpoint) dipertahankan.
    let url = format!("http://127.0.0.1:{PORT}");
    st.save_settings(&json!({ "connectors": { "comfyui": { "enabled": true, "url": url } } })).map_err(|e| e.to_string())?;
    Ok(())
}

/// Unduh kode ComfyUI: rilis terbaru, atau cabang master bila API GitHub tidak bisa dipakai (mis. kena batas).
async fn fetch_source(root: &Path, dest: &Path) -> Result<String, String> {
    let c = reqwest::Client::builder().user_agent("NeVaAgents").build().map_err(|e| e.to_string())?;
    let latest = c.get(format!("{}/repos/{REPO}/releases/latest", crate::ollama::gh_api())).timeout(Duration::from_secs(20)).send().await;
    let tag = match latest {
        Ok(r) if r.status().is_success() => r.json::<Value>().await.ok().and_then(|j| j["tag_name"].as_str().map(String::from)),
        _ => None,
    };
    let (label, rf) = match &tag {
        Some(t) => (t.clone(), format!("tags/{t}")),
        None => ("master".into(), "heads/master".into()),
    };
    let work = root.join(".unduhan");
    let _ = fs::remove_dir_all(&work);
    fs::create_dir_all(&work).map_err(|e| e.to_string())?;
    let arc = work.join("comfyui.tar.gz");
    let mut r = c.get(format!("https://github.com/{REPO}/archive/refs/{rf}.tar.gz")).send().await.map_err(|e| format!("Unduhan ComfyUI gagal: {e}"))?;
    if !r.status().is_success() {
        return Err(format!("Unduhan ComfyUI dibalas {}.", r.status().as_u16()));
    }
    let mut f = fs::File::create(&arc).map_err(|e| e.to_string())?;
    while let Some(chunk) = r.chunk().await.map_err(|e| format!("Unduhan terputus: {e}"))? {
        f.write_all(&chunk).map_err(|e| e.to_string())?;
    }
    drop(f);
    let out = work.join("out");
    crate::ollama::extract(&arc, &out)?;
    let top = fs::read_dir(&out).map_err(|e| e.to_string())?.flatten().map(|e| e.path()).find(|p| p.join("main.py").exists()).ok_or("Arsip ComfyUI tidak berisi main.py.")?;
    let _ = fs::remove_dir_all(dest);
    fs::rename(&top, dest).map_err(|e| format!("Tidak bisa memindahkan ComfyUI: {e}"))?;
    let _ = fs::remove_dir_all(&work);
    Ok(label)
}

// ---------------------------------------------------------------- proses

fn local_port(url: &str) -> Option<u16> {
    let u = reqwest::Url::parse(url).ok()?;
    matches!(u.host_str(), Some("127.0.0.1" | "localhost")).then(|| u.port_or_known_default()).flatten()
}

async fn alive(url: &str) -> bool {
    let c = crate::voice::local_client();
    c.get(format!("{}/system_stats", url.trim_end_matches('/'))).timeout(Duration::from_secs(2)).send().await.is_ok_and(|r| r.status().is_success())
}

pub(crate) fn url_of(st: &Store) -> String {
    let u = st.load_settings()["connectors"]["comfyui"]["url"].as_str().unwrap_or("").to_string();
    if u.is_empty() { format!("http://127.0.0.1:{PORT}") } else { u }
}

impl Comfy {
    pub async fn stop(&self) {
        if let Some(mut ch) = self.proc.lock().await.take() {
            crate::voice::kill_tree(ch.id());
            let _ = ch.kill().await;
        }
    }

    async fn running(&self) -> bool {
        match self.proc.try_lock() {
            Ok(mut g) => g.as_mut().is_some_and(|c| matches!(c.try_wait(), Ok(None))),
            Err(_) => true, // sedang dinyalakan
        }
    }

    /// Pastikan ComfyUI menjawab. ComfyUI yang sudah jalan (punya sendiri) dipakai apa adanya.
    pub async fn ensure_running(&self, st: &Store, abort: &mut watch::Receiver<bool>) -> Result<(), String> {
        let url = url_of(st);
        if !installed(st) || alive(&url).await {
            return Ok(());
        }
        let Some(port) = local_port(&url) else { return Ok(()) };
        let root = root(st)?;
        let mut g = self.proc.lock().await;
        if !g.as_mut().is_some_and(|c| matches!(c.try_wait(), Ok(None))) {
            prepare_dirs(&root)?;
            let logs = st.dir("logs").unwrap_or_else(|| root.clone());
            let _ = fs::create_dir_all(&logs);
            let log = fs::File::create(logs.join("comfyui.log")).map_err(|e| e.to_string())?;
            let mut cmd = tokio::process::Command::new(venv_python(&root));
            cmd.current_dir(root.join("ComfyUI"))
                .args(["main.py", "--listen", "127.0.0.1", "--port", &port.to_string(), "--disable-auto-launch"])
                .arg("--extra-model-paths-config")
                .arg(root.join("extra_model_paths.yaml"))
                .env("PYTHONNOUSERSITE", "1")
                .env("PYTHONIOENCODING", "utf-8")
                .stdin(std::process::Stdio::null())
                .stdout(log.try_clone().map_err(|e| e.to_string())?)
                .stderr(log)
                .kill_on_drop(true);
            if fs::read_to_string(marker(&root)).is_ok_and(|m| m.trim() == "cpu") {
                cmd.arg("--cpu");
            } else if let Some(a) = crate::resources::comfy_args(&st.load_settings()).await {
                // Pengaturan → Sumber daya aktif dan ComfyUI ikut: mode VRAM, cadangan, dan pilihan GPU dari sana.
                cmd.args(a);
            } else {
                let mem = try_run("nvidia-smi", &["--query-gpu=memory.total", "--format=csv,noheader,nounits"]).await;
                if mem.and_then(|m| m.lines().next()?.trim().parse::<u32>().ok()).is_some_and(|mb| mb <= 6200) {
                    cmd.arg("--lowvram");
                }
            }
            crate::voice::quiet(&mut cmd);
            *g = Some(cmd.spawn().map_err(|e| format!("ComfyUI gagal dijalankan: {e}"))?);
        }
        let t0 = Instant::now();
        loop {
            if alive(&url).await {
                return Ok(());
            }
            if *abort.borrow() {
                return Err("Dibatalkan".into());
            }
            let exited = g.as_mut().is_some_and(|c| !matches!(c.try_wait(), Ok(None)));
            if exited || t0.elapsed() > Duration::from_secs(300) {
                if let Some(mut c) = g.take() {
                    let _ = c.kill().await;
                }
                let log = st.dir("logs").and_then(|d| fs::read(d.join("comfyui.log")).ok()).unwrap_or_default();
                return Err(format!("ComfyUI tidak mau menyala. {}", crate::voice::last_lines(&Mutex::new(String::from_utf8_lossy(&log).into_owned()), 4)));
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }
}

// ---------------------------------------------------------------- model gambar

fn model_path(st: &Store, kind: &str, name: &str) -> Result<PathBuf, String> {
    if !TYPES.iter().any(|(t, _)| *t == kind) {
        return Err("Jenis model tidak dikenal.".into());
    }
    if name.is_empty() || name.starts_with('.') || name.contains(['/', '\\', ':']) {
        return Err("Nama berkas tidak valid.".into());
    }
    Ok(root(st)?.join("model").join(kind).join(name))
}

fn has_ext(name: &str, exts: &[&str]) -> bool {
    Path::new(name).extension().and_then(|e| e.to_str()).is_some_and(|e| exts.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

fn list_models(root: &Path) -> Vec<Value> {
    let mut out = Vec::new();
    for (t, _) in TYPES {
        let Ok(rd) = fs::read_dir(root.join("model").join(t)) else { continue };
        let mut v: Vec<(String, u64)> = rd.flatten().filter_map(|e| Some((e.file_name().into_string().ok()?, e.metadata().ok().filter(|m| m.is_file())?.len()))).filter(|(n, _)| has_ext(n, &["safetensors", "ckpt", "pt", "pth"])).collect();
        v.sort();
        out.extend(v.into_iter().map(|(name, size)| json!({ "type": t, "name": name, "size": size })));
    }
    out
}

fn begin_transfer(name: &str) -> Result<watch::Receiver<bool>, String> {
    let c = global();
    let mut g = c.transfer.lock().unwrap();
    if g.state == "running" {
        return Err("Masih ada model yang sedang diunduh atau disalin.".into());
    }
    *g = Transfer { state: "running", name: name.into(), ..Default::default() };
    let (tx, rx) = watch::channel(false);
    *c.transfer_cancel.lock().unwrap() = Some(tx);
    Ok(rx)
}

fn end_transfer(r: Result<(), String>, cancel: &watch::Receiver<bool>) {
    let mut g = global().transfer.lock().unwrap();
    match r {
        Ok(()) => g.state = "done",
        Err(_) if *cancel.borrow() => *g = Transfer::default(),
        Err(e) => {
            g.state = "error";
            g.error = Some(e);
        }
    }
}

fn copy_file(src: &Path, part: &Path, cancel: &watch::Receiver<bool>) -> Result<(), String> {
    let mut a = fs::File::open(src).map_err(|e| e.to_string())?;
    let mut b = fs::File::create(part).map_err(|e| e.to_string())?;
    let mut buf = vec![0u8; 4 << 20];
    loop {
        if *cancel.borrow() {
            return Err("Dibatalkan.".into());
        }
        let n = a.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            return Ok(());
        }
        b.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        global().transfer.lock().unwrap().done += n as u64;
    }
}

/// Tambah model dari berkas di komputer: dipindah (hemat disk) atau disalin.
pub fn add_local(st: &Store, path: &str, kind: &str, mv: bool) -> Result<(), String> {
    let src = PathBuf::from(path);
    let name = src.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string();
    if !src.is_file() || !has_ext(&name, &["safetensors", "ckpt", "pt", "pth"]) {
        return Err("Pilih berkas model .safetensors, .ckpt, .pt, atau .pth.".into());
    }
    let dest = model_path(st, kind, &name)?;
    if dest.exists() {
        return Err("Model dengan nama itu sudah ada.".into());
    }
    fs::create_dir_all(dest.parent().unwrap()).map_err(|e| e.to_string())?;
    // Satu drive: cukup diganti namanya, seketika.
    if mv && fs::rename(&src, &dest).is_ok() {
        return Ok(());
    }
    let size = src.metadata().map_err(|e| e.to_string())?.len();
    if crate::storage::disk_free(dest.parent().unwrap()).is_some_and(|f| f < size) {
        return Err("Ruang disk tidak cukup untuk menyalin model ini.".into());
    }
    let cancel = begin_transfer(&name)?;
    global().transfer.lock().unwrap().total = size;
    tokio::task::spawn_blocking(move || {
        let part = dest.with_extension("part");
        let r = copy_file(&src, &part, &cancel).and_then(|_| fs::rename(&part, &dest).map_err(|e| e.to_string()));
        if r.is_err() {
            let _ = fs::remove_file(&part);
        } else if mv {
            let _ = fs::remove_file(&src);
        }
        end_transfer(r, &cancel);
    });
    Ok(())
}

/// Nama berkas dari header Content-Disposition, atau bagian akhir alamat.
pub fn download_name(disposition: &str, url_path: &str) -> String {
    let from_header = disposition.split(';').filter_map(|p| p.trim().strip_prefix("filename=")).next().map(|n| n.trim_matches('"'));
    let raw = from_header.unwrap_or_else(|| url_path.rsplit('/').next().unwrap_or(""));
    raw.rsplit(['/', '\\']).next().unwrap_or("").replace(':', "_")
}

pub fn add_url(st: &Store, url: &str, kind: &str) -> Result<(), String> {
    // Tautan halaman Hugging Face (/blob/) diubah ke tautan unduhan (/resolve/).
    let url = if url.contains("huggingface.co/") { url.replacen("/blob/", "/resolve/", 1) } else { url.to_string() };
    let u = reqwest::Url::parse(url.trim()).map_err(|_| "Tautan tidak valid.")?;
    if u.scheme() != "https" && !matches!(u.host_str(), Some("127.0.0.1" | "localhost")) {
        return Err("Hanya tautan https.".into());
    }
    let dir = model_path(st, kind, "x")?.parent().unwrap().to_path_buf();
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut cancel = begin_transfer(u.path().rsplit('/').next().unwrap_or("model"))?;
    tokio::spawn(async move {
        let mut part: Option<PathBuf> = None;
        let r = tokio::select! {
            r = download(u, &dir, &mut part) => r,
            _ = crate::chatstream::wait_abort(&mut cancel) => Err("Dibatalkan.".into()),
        };
        if let (Err(_), Some(p)) = (&r, &part) {
            let _ = fs::remove_file(p);
        }
        end_transfer(r, &cancel);
    });
    Ok(())
}

async fn download(u: reqwest::Url, dir: &Path, part_out: &mut Option<PathBuf>) -> Result<(), String> {
    let c = reqwest::Client::builder().user_agent("NeVaAgents").build().map_err(|e| e.to_string())?;
    let mut r = c.get(u).send().await.map_err(|e| format!("Unduhan gagal: {e}"))?;
    if !r.status().is_success() {
        return Err(format!("Server membalas {}. Model yang butuh login harus diunduh lewat peramban lalu ditambahkan dari berkas.", r.status().as_u16()));
    }
    let cd = r.headers().get("content-disposition").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    let name = download_name(&cd, r.url().path());
    // Hanya safetensors: format lain (ckpt/pt) bisa menjalankan kode saat dibuka.
    if !has_ext(&name, &["safetensors"]) {
        return Err("Tautan ini tidak mengarah ke berkas .safetensors (pastikan memakai tautan unduhan langsung).".into());
    }
    let dest = dir.join(&name);
    if dest.exists() {
        return Err("Model dengan nama itu sudah ada.".into());
    }
    let total = r.content_length().unwrap_or(0);
    if total > 0 && crate::storage::disk_free(dir).is_some_and(|f| f < total) {
        return Err(format!("Ruang disk tidak cukup: model ini {:.1} GB.", total as f64 / (1u64 << 30) as f64));
    }
    {
        let mut g = global().transfer.lock().unwrap();
        g.name = name.clone();
        g.total = total;
    }
    let part = dest.with_extension("part");
    *part_out = Some(part.clone());
    let mut f = fs::File::create(&part).map_err(|e| e.to_string())?;
    while let Some(chunk) = r.chunk().await.map_err(|e| format!("Unduhan terputus: {e}"))? {
        f.write_all(&chunk).map_err(|e| e.to_string())?;
        global().transfer.lock().unwrap().done += chunk.len() as u64;
    }
    drop(f);
    fs::rename(&part, &dest).map_err(|e| e.to_string())
}

pub fn remove_model(st: &Store, kind: &str, name: &str) -> Result<(), String> {
    fs::remove_file(model_path(st, kind, name)?).map_err(|e| format!("Gagal menghapus: {e}"))?;
    if st.load_settings()["connectors"]["comfyui"]["checkpoint"].as_str() == Some(name) {
        st.save_settings(&json!({ "connectors": { "comfyui": { "checkpoint": "" } } })).map_err(|e| e.to_string())?;
    }
    Ok(())
}

// ---------------------------------------------------------------- status & aksi

pub async fn status(st: &Store) -> Result<Value, ApiError> {
    let c = global();
    let dir = root(st).map_err(ApiError::bad)?;
    let url = url_of(st);
    let running = alive(&url).await;
    let cfg = st.load_settings()["connectors"]["comfyui"].clone();
    let install = {
        let g = c.install.lock().unwrap();
        json!({ "state": g.state, "error": g.error, "steps": g.steps.iter().map(|(k, l, s, d)| json!({ "key": k, "label": l, "state": s, "detail": d })).collect::<Vec<_>>() })
    };
    let t = c.transfer.lock().unwrap().clone();
    Ok(json!({
        "installed": installed(st), "running": running, "starting": !running && c.running().await,
        "dir": s(&dir), "outsideApp": !crate::storage::inside(&dir, &crate::home::app_root()),
        "free": crate::storage::disk_info(&dir)["free"], "install": install,
        "types": TYPES.iter().map(|(a, b)| json!([a, b])).collect::<Vec<_>>(), "models": list_models(&dir),
        "checkpoint": cfg["checkpoint"].as_str().unwrap_or(""), "size": cfg["size"].as_u64().unwrap_or(0),
        "transfer": { "state": t.state, "name": t.name, "done": t.done, "total": t.total, "error": t.error },
    }))
}

/// Satu pintu untuk tombol-tombol di halaman "Gambar & video".
pub async fn action(app: &AppState, name: &str, b: &Value) -> Result<Value, ApiError> {
    let c = global();
    let st = &app.store;
    let arg = |k: &str| b[k].as_str().unwrap_or("").to_string();
    match name {
        "install" => start_install(app)?,
        "cancel" => {
            if let Some(tx) = c.install_cancel.lock().unwrap().as_ref() {
                let _ = tx.send(true);
            }
        }
        "start" => {
            if !installed(st) {
                return Err(ApiError::bad("ComfyUI belum dipasang."));
            }
            let (_tx, mut rx) = watch::channel(false);
            c.ensure_running(st, &mut rx).await.map_err(ApiError::bad)?;
        }
        "stop" => c.stop().await,
        "uninstall" => {
            // Model di `model/` sengaja tidak ikut dihapus.
            c.stop().await;
            let r = root(st).map_err(ApiError::bad)?;
            let _ = fs::remove_file(marker(&r));
            for d in ["ComfyUI", "venv", ".unduhan"] {
                if r.join(d).exists() {
                    fs::remove_dir_all(r.join(d))?;
                }
            }
            *c.install.lock().unwrap() = Install::default();
        }
        "add-file" => add_local(st, &arg("path"), &arg("type"), b["move"].as_bool().unwrap_or(false)).map_err(ApiError::bad)?,
        "add-url" => add_url(st, &arg("url"), &arg("type")).map_err(ApiError::bad)?,
        "cancel-transfer" => {
            if let Some(tx) = c.transfer_cancel.lock().unwrap().as_ref() {
                let _ = tx.send(true);
            }
        }
        "remove" => remove_model(st, &arg("type"), &arg("name")).map_err(ApiError::bad)?,
        "config" => {
            let mut p = serde_json::Map::new();
            if let Some(x) = b["checkpoint"].as_str() {
                p.insert("checkpoint".into(), json!(x));
            }
            if let Some(x) = b["size"].as_u64() {
                p.insert("size".into(), json!(x));
            }
            st.save_settings(&json!({ "connectors": { "comfyui": p } }))?;
        }
        _ => return Err(ApiError::bad("Aksi tidak dikenal.")),
    }
    status(st).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn yaml_menunjuk_folder_model_neva() {
        let y = model_paths_yaml(Path::new(r"D:\NeVa\data\engine\comfyui\model"));
        assert!(y.contains("base_path: 'D:/NeVa/data/engine/comfyui/model'"), "{y}");
        assert!(y.contains("  checkpoints: checkpoints\n"));
    }

    #[test]
    fn nama_unduhan_aman() {
        assert_eq!(download_name("attachment; filename=\"a.safetensors\"", "/x"), "a.safetensors");
        assert_eq!(download_name("", "/repo/resolve/main/v1-5.safetensors"), "v1-5.safetensors");
        assert_eq!(download_name("attachment; filename=\"../../evil.safetensors\"", "/x"), "evil.safetensors");
    }

    #[test]
    fn port_hanya_untuk_alamat_lokal() {
        assert_eq!(local_port("http://127.0.0.1:8188"), Some(8188));
        assert_eq!(local_port("http://192.168.1.5:8188"), None);
    }
}
