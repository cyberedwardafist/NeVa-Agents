//! Pengelola llama-server: satu model aktif, ganti model = bongkar yang lama (port dari `server/engine/llama.js`).
//! Mencari `llama-server` di: pengaturan -> mesin terpasang (current.json) -> paket installer (engine/llama.cpp-*) -> PATH.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use regex::Regex;
use serde_json::{json, Value};
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::{Child, Command};
use tokio::sync::broadcast;

/// Penanda galat "mesin belum ada" (diganti pesan lengkap oleh pemanggil).
pub const MISSING: &str = "ENGINE_MISSING";
pub type Bus = broadcast::Sender<(String, Value)>;

pub const BIN: &str = if cfg!(windows) { "llama-server.exe" } else { "llama-server" };

#[derive(Clone)]
pub struct Target {
    pub base_url: String,
    pub api_model: String,
    pub bearer: Option<String>,
}

/// Satu tahap NYATA saat model didaftarkan/dimuat (dilaporkan backend → kartu progres di UI).
/// `total == 0` = tidak diketahui (UI menampilkan bar bergerak, bukan persen palsu).
#[derive(Clone, Debug)]
pub struct Phase {
    pub key: &'static str,
    pub label: String,
    pub done: u64,
    pub total: u64,
    /// true → `done/total` adalah byte; false → satuan bebas (mis. persen 0..100).
    pub bytes: bool,
}

impl Phase {
    pub fn new(key: &'static str, label: impl Into<String>) -> Self {
        Phase { key, label: label.into(), done: 0, total: 0, bytes: false }
    }
    pub fn bytes(mut self, done: u64, total: u64) -> Self {
        self.done = done;
        self.total = total;
        self.bytes = true;
        self
    }
    pub fn pct(mut self, pct: u64) -> Self {
        self.done = pct.min(100);
        self.total = 100;
        self.bytes = false;
        self
    }
}

struct LState {
    child: Option<Child>,
    port: u16,
    model_id: Option<String>,
    state: &'static str,
    log: Vec<String>,
    fit: Option<bool>,
    /// Titik progres yang dicetak llama.cpp saat memuat bobot (1 titik = 1%).
    load_dots: u32,
    /// Tahap muat terakhir yang terbaca dari log llama-server.
    load_phase: &'static str,
    /// Mis. "20/41 layers to GPU" (dari baris `offloaded …`).
    load_layers: Option<String>,
}

pub struct Llama {
    load_lock: tokio::sync::Mutex<()>,
    st: Arc<Mutex<LState>>,
    bus: Bus,
}

pub fn walk_find(dir: &Path, name: &str, depth: u32) -> Option<PathBuf> {
    if depth > 5 {
        return None;
    }
    let rd = fs::read_dir(dir).ok()?;
    let mut subdirs: Vec<PathBuf> = Vec::new();
    for e in rd.flatten() {
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_file() && e.file_name().to_string_lossy() == name {
            return Some(e.path());
        }
        if ft.is_dir() {
            subdirs.push(e.path());
        }
    }
    subdirs.into_iter().find_map(|d| walk_find(&d, name, depth + 1))
}

pub fn which_on_path(name: &str) -> Option<PathBuf> {
    let paths = std::env::var_os("PATH")?;
    std::env::split_paths(&paths).map(|p| p.join(name)).find(|f| f.is_file())
}

pub(crate) fn vulkan_available() -> bool {
    if !cfg!(windows) {
        return false;
    }
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
    Path::new(&root).join("System32").join("vulkan-1.dll").exists()
}

pub fn find_binary(settings: &Value, app_root: &Path, engine_dir: Option<&Path>) -> Option<PathBuf> {
    if let Some(p) = settings["engine"]["llamaServerPath"].as_str() {
        if !p.is_empty() && Path::new(p).exists() {
            return Some(PathBuf::from(p));
        }
    }
    if let Some(ed) = engine_dir {
        if let Ok(t) = fs::read_to_string(ed.join("current.json")) {
            if let Ok(v) = serde_json::from_str::<Value>(&t) {
                if let Some(b) = v["bin"].as_str() {
                    if Path::new(b).exists() {
                        return Some(PathBuf::from(b));
                    }
                }
            }
        }
    }
    if cfg!(windows) {
        // Paket installer: varian Vulkan bila ada pemuat Vulkan di Windows, selain itu CPU.
        let names: &[&str] = if vulkan_available() { &["llama.cpp-vulkan", "llama.cpp-cpu"] } else { &["llama.cpp-cpu"] };
        for n in names {
            if let Some(f) = walk_find(&app_root.join("engine").join(n), BIN, 0) {
                return Some(f);
            }
        }
    }
    which_on_path(BIN)
}

fn free_port() -> std::io::Result<u16> {
    let l = std::net::TcpListener::bind(("127.0.0.1", 0))?;
    Ok(l.local_addr()?.port())
}

pub fn explain_failure(log: &[String]) -> Option<String> {
    let t = log.join("\n");
    let has = |p: &str| Regex::new(&format!("(?i){p}")).map(|r| r.is_match(&t)).unwrap_or(false);
    if has("unknown model architecture|unsupported model architecture|unknown architecture") {
        return Some("Mesin llama.cpp terlalu lama untuk arsitektur model ini. Perbarui mesin (Pengaturan → Mesin → Perbarui).".into());
    }
    if has("out of memory|failed to allocate|cudaMalloc failed|ErrorOutOfDeviceMemory|insufficient memory") {
        return Some("Memori tidak cukup. Kecilkan ukuran konteks, kurangi layer GPU, atau pilih kuantisasi lebih kecil (mis. Q3/Q4).".into());
    }
    if has("failed to load model|error loading model") {
        return Some("Berkas model gagal dimuat — mungkin rusak atau bukan GGUF yang didukung.".into());
    }
    if has("address already in use") {
        return Some("Port bentrok, coba lagi.".into());
    }
    None
}

/// Pecah argumen ala shell sederhana, menghormati tanda kutip ganda.
pub(crate) fn split_args(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut has = false;
    for ch in s.chars() {
        match ch {
            '"' => {
                quoted = !quoted;
                has = true;
            }
            c if c.is_whitespace() && !quoted => {
                if has {
                    out.push(std::mem::take(&mut cur));
                    has = false;
                }
            }
            c => {
                cur.push(c);
                has = true;
            }
        }
    }
    if has {
        out.push(cur);
    }
    out
}

/// Baca keluaran llama-server per potongan (bukan per baris): llama.cpp mencetak progres muat sebagai deretan
/// titik "......" TANPA baris baru, jadi pembaca per baris tidak akan melihatnya sampai selesai.
fn pump<R: AsyncRead + Unpin + Send + 'static>(r: R, st: Arc<Mutex<LState>>) {
    tokio::spawn(async move {
        let mut r = r;
        let mut buf = [0u8; 4096];
        let mut cur = String::new();
        let mut all_dots = true;
        loop {
            let n = match r.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => n,
            };
            let chunk = String::from_utf8_lossy(&buf[..n]).into_owned();
            let mut g = st.lock().unwrap();
            for ch in chunk.chars() {
                if ch == '\n' || ch == '\r' {
                    let l = cur.trim().to_string();
                    cur.clear();
                    all_dots = true;
                    if l.is_empty() {
                        continue;
                    }
                    note_line(&mut g, &l);
                    g.log.push(l);
                    if g.log.len() > 200 {
                        g.log.remove(0);
                    }
                } else {
                    if ch == '.' && all_dots {
                        g.load_dots = (g.load_dots + 1).min(100);
                    } else {
                        all_dots = false;
                    }
                    cur.push(ch);
                }
            }
        }
    });
}

fn phase_rank(p: &str) -> u8 {
    match p {
        "baca" => 1,
        "tensor" => 2,
        "konteks" => 3,
        "panas" => 4,
        "server" => 5,
        _ => 0,
    }
}

/// Tahap muat hanya boleh maju. Dikenali dari baris log llama-server.
fn note_line(g: &mut LState, l: &str) {
    let low = l.to_lowercase();
    if let Some(i) = low.find("offloaded ") {
        g.load_layers = Some(l[i + "offloaded ".len()..].trim().to_string());
    }
    let next: &'static str = if low.contains("server is listening") || low.contains("main loop") || low.contains("all slots are idle") {
        "server"
    } else if low.contains("warming up") || low.contains("warmup") {
        "panas"
    } else if low.contains("llama_context") || low.contains("kv_size") || low.contains("llama_kv_cache") || low.contains("n_ctx_seq") || low.contains("sched_reserve") {
        "konteks"
    } else if low.contains("load_tensors") || low.contains("loading model tensors") || low.contains("llm_load_tensors") {
        "tensor"
    } else if low.contains("llama_model_loader") || low.contains("print_info") || low.contains("llm_load_print_meta") || low.contains("loaded meta data") {
        "baca"
    } else {
        ""
    };
    if !next.is_empty() && phase_rank(next) > phase_rank(g.load_phase) {
        g.load_phase = next;
    }
}

impl Llama {
    pub fn new(bus: Bus) -> Self {
        Llama {
            load_lock: tokio::sync::Mutex::new(()),
            st: Arc::new(Mutex::new(LState { child: None, port: 0, model_id: None, state: "idle", log: vec![], fit: None, load_dots: 0, load_phase: "", load_layers: None })),
            bus,
        }
    }

    /// Status untuk UI: { state, modelId, port, pid }.
    pub fn status(&self) -> Value {
        let mut g = self.st.lock().unwrap();
        let exited = match g.child.as_mut() {
            Some(c) => !matches!(c.try_wait(), Ok(None)),
            None => false,
        };
        if exited {
            g.child = None;
            g.state = "idle";
        }
        json!({ "state": g.state, "modelId": g.model_id, "port": g.port, "pid": g.child.as_ref().and_then(|c| c.id()) })
    }

    pub fn model_id(&self) -> Option<String> {
        self.st.lock().unwrap().model_id.clone()
    }

    pub fn is_ready(&self, id: &str) -> bool {
        let g = self.st.lock().unwrap();
        g.model_id.as_deref() == Some(id) && g.state == "ready"
    }

    fn set_state(&self, state: &'static str) {
        let (mid, port) = {
            let mut g = self.st.lock().unwrap();
            g.state = state;
            (g.model_id.clone(), g.port)
        };
        let _ = self.bus.send(("engine".into(), json!({ "state": state, "modelId": mid, "port": port })));
    }

    fn alive_for(&self, id: &str) -> bool {
        let mut g = self.st.lock().unwrap();
        let ok_id = g.model_id.as_deref() == Some(id) && g.state == "ready";
        ok_id && g.child.as_mut().map(|c| matches!(c.try_wait(), Ok(None))).unwrap_or(false)
    }

    fn target(&self, id: &str) -> Target {
        let port = self.st.lock().unwrap().port;
        Target { base_url: format!("http://127.0.0.1:{port}/v1"), api_model: id.to_string(), bearer: None }
    }

    async fn supports_fit(&self, bin: &Path) -> bool {
        if let Some(v) = self.st.lock().unwrap().fit {
            return v;
        }
        let mut cmd = Command::new(bin);
        cmd.arg("--help").stdin(Stdio::null());
        #[cfg(windows)]
        cmd.creation_flags(0x0800_0000);
        let v = match tokio::time::timeout(Duration::from_secs(8), cmd.output()).await {
            Ok(Ok(o)) => {
                let t = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
                Regex::new(r"--fit\b").map(|r| r.is_match(&t)).unwrap_or(false)
            }
            _ => false,
        };
        self.st.lock().unwrap().fit = Some(v);
        v
    }

    fn build_args(&self, model: &Value, settings: &Value, fit: bool, port: u16, plan: Option<&crate::resources::Applied>) -> Vec<String> {
        let paths: Vec<&str> = model["paths"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        let mut a: Vec<String> = vec![
            "-m".into(), paths.first().unwrap_or(&"").to_string(),
            "--host".into(), "127.0.0.1".into(), "--port".into(), port.to_string(),
            "-c".into(), model["ctx"].as_u64().unwrap_or(8192).to_string(),
            "--jinja".into(), "--alias".into(), model["id"].as_str().unwrap_or("model").to_string(),
        ];
        if let Some(mm) = model["mmprojPath"].as_str() {
            a.push("--mmproj".into());
            a.push(mm.to_string());
        }
        let extra = format!("{} {}", settings["engine"]["extraArgs"].as_str().unwrap_or(""), model["extraArgs"].as_str().unwrap_or(""));
        let has = |names: &[&str]| extra.split_whitespace().any(|t| names.iter().any(|n| t == *n || t.starts_with(&format!("{n}="))));
        // Rencana Sumber Daya (Pengaturan → Sumber daya): hanya mengisi yang belum diatur manual per model / lewat argumen tambahan.
        let user_ngl = matches!(model["gpuLayers"].as_i64(), Some(n) if n >= 0) || has(&["-ngl", "--n-gpu-layers", "--gpu-layers"]);
        let planned = plan.filter(|p| p.ngl.is_some() && !user_ngl);
        if let Some(p) = plan {
            if p.ctx > 0 && !has(&["-c", "--ctx-size"]) {
                if let Some(i) = a.iter().position(|x| x == "-c") {
                    a[i + 1] = p.ctx.to_string();
                }
            }
        }
        match model["gpuLayers"].as_i64() {
            Some(n) if n >= 0 => {
                a.push("-ngl".into());
                a.push(n.to_string());
            }
            _ => {
                if let Some(n) = planned.and_then(|p| p.ngl) {
                    a.push("-ngl".into());
                    a.push(n.to_string());
                } else if !fit {
                    a.push("-ngl".into());
                    a.push("99".into());
                }
            }
        }
        if let Some(p) = planned {
            if let Some(n) = p.n_cpu_moe {
                if !has(&["--n-cpu-moe", "-ncmoe", "--cpu-moe", "-cmoe"]) {
                    a.push("--n-cpu-moe".into());
                    a.push(n.to_string());
                }
            }
            if p.no_mmap && !has(&["--no-mmap"]) {
                a.push("--no-mmap".into());
            }
            if p.tensor_split.len() > 1 && !has(&["--tensor-split", "-ts"]) {
                a.push("--tensor-split".into());
                a.push(p.tensor_split.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(","));
            }
        }
        a.extend(split_args(extra.trim()));
        a
    }

    /// Progres muat saat ini dari keluaran llama-server: (persen bila sudah ada titik progres, tahap, layer GPU).
    pub fn load_info(&self) -> (Option<u32>, &'static str, Option<String>) {
        let g = self.st.lock().unwrap();
        ((g.load_dots > 0).then_some(g.load_dots), g.load_phase, g.load_layers.clone())
    }

    /// Pastikan model termuat dan siap. `bin` dicari pemanggil (lihat `find_binary`).
    pub async fn ensure(&self, model: &Value, settings: &Value, bin: Option<PathBuf>, on_stage: &(dyn Fn(&str) + Sync)) -> Result<Target, String> {
        self.ensure_with(model, settings, bin, on_stage, &|_| {}).await
    }

    /// Sama seperti `ensure`, tapi melaporkan tahap + persen NYATA lewat `on_phase`.
    pub async fn ensure_with(&self, model: &Value, settings: &Value, bin: Option<PathBuf>, on_stage: &(dyn Fn(&str) + Sync), on_phase: &(dyn Fn(Phase) + Sync)) -> Result<Target, String> {
        let _guard = self.load_lock.lock().await;
        let id = model["id"].as_str().unwrap_or("").to_string();
        if self.alive_for(&id) {
            return Ok(self.target(&id));
        }
        let bin = bin.ok_or_else(|| MISSING.to_string())?;
        let paths: Vec<String> = model["paths"].as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect();
        if paths.is_empty() {
            return Err("Model ini tidak punya berkas.".into());
        }
        for p in &paths {
            if !Path::new(p).exists() {
                return Err(crate::resources::missing_message(p));
            }
        }
        self.stop().await;

        let port = free_port().map_err(|e| format!("Tidak ada port kosong: {e}"))?;
        let fit = self.supports_fit(&bin).await;
        let applied = crate::resources::for_engine(model, settings, None).await;
        if let Some(p) = &applied {
            on_phase(Phase::new("rencana", p.summary.clone()));
            for (level, message) in &p.notices {
                let _ = self.bus.send(("resources".into(), json!({ "level": level, "message": message })));
            }
        }
        let args = self.build_args(model, settings, fit, port, applied.as_ref());
        {
            let mut g = self.st.lock().unwrap();
            g.model_id = Some(id.clone());
            g.log.clear();
            g.port = port;
            g.load_dots = 0;
            g.load_phase = "";
            g.load_layers = None;
        }
        self.set_state("loading");
        on_stage("Memuat model ke memori…");
        on_phase(Phase::new("mulai", "Menjalankan llama-server"));

        let mut cmd = Command::new(&bin);
        cmd.args(&args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
        if let Some(p) = &applied {
            for (k, v) in &p.env {
                cmd.env(k, v);
            }
        }
        if let Some(dir) = bin.parent() {
            cmd.current_dir(dir);
        }
        #[cfg(windows)]
        cmd.creation_flags(0x0800_0000);
        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                self.set_state("error");
                return Err(format!("Tidak bisa menjalankan llama-server: {e}"));
            }
        };
        if let Some(o) = child.stdout.take() {
            pump(o, self.st.clone());
        }
        if let Some(e) = child.stderr.take() {
            pump(e, self.st.clone());
        }
        self.st.lock().unwrap().child = Some(child);

        let client = reqwest::Client::new();
        let t0 = Instant::now();
        loop {
            if t0.elapsed() > Duration::from_secs(15 * 60) {
                self.stop().await;
                return Err("Memuat model terlalu lama (lebih dari 15 menit).".into());
            }
            let exited: Option<i32> = {
                let mut g = self.st.lock().unwrap();
                match g.child.as_mut() {
                    Some(c) => match c.try_wait() {
                        Ok(Some(s)) => Some(s.code().unwrap_or(-1)),
                        _ => None,
                    },
                    None => Some(-1),
                }
            };
            if let Some(code) = exited {
                let log = self.st.lock().unwrap().log.clone();
                self.set_state("error");
                let tail = log.iter().rev().take(4).rev().cloned().collect::<Vec<_>>().join(" | ");
                return Err(explain_failure(&log).unwrap_or_else(|| format!("llama-server berhenti (kode {code}). {tail}")));
            }
            {
                let (dots, ph, layers) = self.load_info();
                // Titik progres muncul = pasti sedang memuat bobot, walau barisnya belum dikenali.
                let ph = if dots.is_some() && phase_rank(ph) < 2 { "tensor" } else { ph };
                let (key, label): (&'static str, &str) = match ph {
                    "baca" => ("baca", "Membaca metadata GGUF"),
                    "tensor" => ("tensor", "Memuat bobot model ke RAM/GPU"),
                    "konteks" => ("konteks", "Menyiapkan konteks & KV cache"),
                    "panas" => ("panas", "Pemanasan model"),
                    "server" => ("server", "Menunggu server siap"),
                    _ => ("mulai", "Menjalankan llama-server"),
                };
                // Titik progres llama.cpp = pemuatan bobot; persen hanya valid selama tahap itu.
                let mut p = Phase::new(key, label);
                if let (Some(d), "tensor") = (dots, key) {
                    p = p.pct(d as u64);
                }
                if let Some(l) = layers {
                    p.label = format!("{label} · {l}");
                }
                on_phase(p);
            }
            let health = client.get(format!("http://127.0.0.1:{port}/health")).timeout(Duration::from_millis(1500)).send().await;
            if let Ok(r) = health {
                if r.status().is_success() {
                    self.set_state("ready");
                    return Ok(self.target(&id));
                }
            }
            tokio::time::sleep(Duration::from_millis(600)).await;
        }
    }

    pub async fn stop(&self) {
        let child = self.st.lock().unwrap().child.take();
        if let Some(mut c) = child {
            #[cfg(windows)]
            {
                if let Some(pid) = c.id() {
                    let pid_s = pid.to_string();
                    let _ = Command::new("taskkill").args(["/pid", pid_s.as_str(), "/T", "/F"]).creation_flags(0x0800_0000).status().await;
                }
            }
            let _ = c.start_kill();
            let _ = tokio::time::timeout(Duration::from_secs(5), c.wait()).await;
        }
        self.st.lock().unwrap().model_id = None;
        self.set_state("idle");
    }
}

#[cfg(test)]
mod phase_tests {
    use super::*;
    use tokio::io::AsyncWriteExt;

    fn lst() -> Arc<Mutex<LState>> {
        Arc::new(Mutex::new(LState { child: None, port: 0, model_id: None, state: "idle", log: vec![], fit: None, load_dots: 0, load_phase: "", load_layers: None }))
    }

    fn applied(ngl: Option<i64>, moe: Option<u64>) -> crate::resources::Applied {
        crate::resources::Applied { ctx: 4096, ngl, n_cpu_moe: moe, no_mmap: true, tensor_split: vec![0.7, 0.3], env: vec![], summary: String::new(), notices: vec![] }
    }

    fn llama() -> Llama {
        Llama::new(broadcast::channel(4).0)
    }

    #[tokio::test]
    async fn rencana_sumber_daya_mengisi_argumen() {
        let m = json!({ "id": "x", "paths": ["/m/a.gguf"], "ctx": 16384 });
        let a = llama().build_args(&m, &json!({}), true, 9000, Some(&applied(Some(99), Some(12)))).join(" ");
        assert!(a.contains("-c 4096"), "{a}");
        assert!(a.contains("-ngl 99") && a.contains("--n-cpu-moe 12") && a.contains("--no-mmap") && a.contains("--tensor-split 0.7,0.3"), "{a}");
    }

    #[tokio::test]
    async fn pilihan_manual_menang_atas_rencana() {
        // gpuLayers per model dan argumen tambahan pengguna tidak ditimpa
        let m = json!({ "id": "x", "paths": ["/m/a.gguf"], "ctx": 16384, "gpuLayers": 7, "extraArgs": "--n-cpu-moe 3 --no-mmap -c 2048" });
        let a = llama().build_args(&m, &json!({}), true, 9000, Some(&applied(Some(99), Some(12)))).join(" ");
        assert!(a.contains("-c 16384"), "ctx model dipertahankan: {a}"); // -c di extraArgs menang (muncul belakangan)
        assert!(a.contains("-ngl 7") && !a.contains("-ngl 99"), "{a}");
        assert_eq!(a.matches("--n-cpu-moe").count(), 1, "{a}");
        assert_eq!(a.matches("--no-mmap").count(), 1, "{a}");
    }

    #[tokio::test]
    async fn tanpa_rencana_perilaku_lama() {
        let m = json!({ "id": "x", "paths": ["/m/a.gguf"], "ctx": 8192 });
        let fit = llama().build_args(&m, &json!({}), true, 9000, None).join(" ");
        assert!(!fit.contains("-ngl"), "{fit}");
        let nofit = llama().build_args(&m, &json!({}), false, 9000, None).join(" ");
        assert!(nofit.contains("-ngl 99") && nofit.contains("-c 8192"), "{nofit}");
    }

    #[tokio::test]
    async fn titik_progres_llamacpp_jadi_persen_dan_tahap_hanya_maju() {
        let st = lst();
        let (mut w, r) = tokio::io::duplex(1024);
        pump(r, st.clone());
        w.write_all(b"llama_model_loader: loaded meta data with 30 key-value pairs\n").await.unwrap();
        w.write_all(b"load_tensors: offloaded 20/41 layers to GPU\n").await.unwrap();
        w.write_all(&[b'.'; 37]).await.unwrap(); // 37 titik, belum ada baris baru
        drop(w);
        for _ in 0..50 {
            if st.lock().unwrap().load_dots == 37 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let g = st.lock().unwrap();
        assert_eq!(g.load_dots, 37);
        assert_eq!(g.load_layers.as_deref(), Some("20/41 layers to GPU"));
        assert_eq!(g.load_phase, "tensor");
    }

    #[test]
    fn tahap_tidak_mundur() {
        let mut g = LState { child: None, port: 0, model_id: None, state: "idle", log: vec![], fit: None, load_dots: 0, load_phase: "", load_layers: None };
        note_line(&mut g, "main: server is listening on http://127.0.0.1:1");
        assert_eq!(g.load_phase, "server");
        note_line(&mut g, "llama_model_loader: loaded meta data");
        assert_eq!(g.load_phase, "server");
    }
}
