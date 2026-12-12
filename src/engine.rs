//! Pengelola llama-server: satu model aktif, ganti model = bongkar yang lama (port dari `server/engine/llama.js`).
//! Mencari `llama-server` di: pengaturan -> mesin terpasang (current.json) -> paket installer (engine/llama.cpp-*) -> PATH.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use regex::Regex;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::broadcast;

/// Penanda galat "mesin belum ada" (diganti pesan lengkap oleh pemanggil).
pub const MISSING: &str = "ENGINE_MISSING";
pub type Bus = broadcast::Sender<(String, Value)>;

pub const BIN: &str = if cfg!(windows) { "llama-server.exe" } else { "llama-server" };

pub struct Target {
    pub base_url: String,
    pub api_model: String,
    pub bearer: Option<String>,
}

struct LState {
    child: Option<Child>,
    port: u16,
    model_id: Option<String>,
    state: &'static str,
    log: Vec<String>,
    fit: Option<bool>,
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

fn vulkan_available() -> bool {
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
fn split_args(s: &str) -> Vec<String> {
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

fn pump<R: AsyncRead + Unpin + Send + 'static>(r: R, st: Arc<Mutex<LState>>) {
    tokio::spawn(async move {
        let mut lines = BufReader::new(r).lines();
        while let Ok(Some(l)) = lines.next_line().await {
            let l = l.trim().to_string();
            if l.is_empty() {
                continue;
            }
            let mut g = st.lock().unwrap();
            g.log.push(l);
            if g.log.len() > 200 {
                g.log.remove(0);
            }
        }
    });
}

impl Llama {
    pub fn new(bus: Bus) -> Self {
        Llama {
            load_lock: tokio::sync::Mutex::new(()),
            st: Arc::new(Mutex::new(LState { child: None, port: 0, model_id: None, state: "idle", log: vec![], fit: None })),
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

    fn build_args(&self, model: &Value, settings: &Value, fit: bool, port: u16) -> Vec<String> {
        let paths: Vec<&str> = model["paths"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        let mut a: Vec<String> = vec![
            "-m".into(), paths.first().unwrap_or(&"").to_string(),
            "--host".into(), "127.0.0.1".into(), "--port".into(), port.to_string(),
            "-c".into(), model["ctx"].as_u64().unwrap_or(8192).to_string(),
            "--jinja".into(), "--alias".into(), model["id"].as_str().unwrap_or("model").to_string(),
        ];
        // mmproj yang berkasnya hilang dilewati (model tetap jalan sebagai teks saja); UI menandainya "mmproj hilang".
        if let Some(mm) = model["mmprojPath"].as_str().filter(|p| !p.is_empty() && std::path::Path::new(p).exists()) {
            a.push("--mmproj".into());
            a.push(mm.to_string());
        }
        match model["gpuLayers"].as_i64() {
            Some(n) if n >= 0 => {
                a.push("-ngl".into());
                a.push(n.to_string());
            }
            _ => {
                if !fit {
                    a.push("-ngl".into());
                    a.push("99".into());
                }
            }
        }
        let extra = format!("{} {}", settings["engine"]["extraArgs"].as_str().unwrap_or(""), model["extraArgs"].as_str().unwrap_or(""));
        a.extend(split_args(extra.trim()));
        a
    }

    /// Pastikan model termuat dan siap. `bin` dicari pemanggil (lihat `find_binary`).
    pub async fn ensure(&self, model: &Value, settings: &Value, bin: Option<PathBuf>, on_stage: &(dyn Fn(&str) + Sync)) -> Result<Target, String> {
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
                return Err(format!("Berkas model hilang: {p}"));
            }
        }
        self.stop().await;

        let port = free_port().map_err(|e| format!("Tidak ada port kosong: {e}"))?;
        let fit = self.supports_fit(&bin).await;
        let args = self.build_args(model, settings, fit, port);
        {
            let mut g = self.st.lock().unwrap();
            g.model_id = Some(id.clone());
            g.log.clear();
            g.port = port;
        }
        self.set_state("loading");
        on_stage("Memuat model ke memori…");

        let mut cmd = Command::new(&bin);
        cmd.args(&args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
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
