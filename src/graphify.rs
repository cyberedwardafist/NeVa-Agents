//! graphify (https://pypi.org/project/graphifyy/): mengubah folder catatan menjadi graf pengetahuan (graph.json) lewat
//! ekstraksi semantik dengan LLM. Port dari `server/vault/graphify.js`.
//!
//! NeVa memasangnya ke venv di folder "Mesin & alat" (bukan ke Python sistem), lalu menjalankannya pada vault Obsidian
//! memakai model NeVa sendiri lewat endpoint kompatibel OpenAI.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};
use tokio::process::{Child, Command};

use crate::config::atomic_write;
use crate::engine;
use crate::error::ApiError;
use crate::home::s;
use crate::registry;
use crate::server::AppState;
use crate::store::now_ms;

type Res = Result<Json<Value>, ApiError>;

const IS_WIN: bool = cfg!(windows);

fn parse(b: &Bytes) -> Value {
    serde_json::from_slice(b).unwrap_or_else(|_| json!({}))
}

/// (perintah, versi) Python yang ditemukan.
type PyInfo = Option<(String, String)>;

#[derive(Default)]
struct GState {
    phase: &'static str, // idle | installing | building | error
    started: u64,
    finished: u64,
    error: Option<String>,
    log: Vec<String>,
    mode: Option<String>,
    what: Option<String>,
}

pub struct Graphify {
    st: Mutex<GState>,
    proc: Mutex<Option<Child>>,
    cancelled: AtomicBool,
    py_cache: Mutex<Option<(Instant, PyInfo)>>,
}

impl Default for Graphify {
    fn default() -> Self {
        Graphify { st: Mutex::new(GState { phase: "idle", ..Default::default() }), proc: Mutex::new(None), cancelled: AtomicBool::new(false), py_cache: Mutex::new(None) }
    }
}

/// Hasil `detect`: graphify yang ditemukan.
pub struct Detect {
    pub installed: bool,
    pub cmd: Option<PathBuf>,
    pub source: Option<&'static str>,
    pub python: Option<String>,
    pub can_install: bool,
}

fn venv_dir(engine_dir: &Path) -> PathBuf {
    engine_dir.join("graphify-venv")
}

fn venv_bin(engine_dir: &Path, name: &str) -> PathBuf {
    venv_dir(engine_dir).join(if IS_WIN { "Scripts" } else { "bin" }).join(if IS_WIN { format!("{name}.exe") } else { name.to_string() })
}

fn graph_dir(app: &AppState) -> Option<PathBuf> {
    app.store.dir("graph")
}

pub fn graph_json_path(graph: &Path) -> PathBuf {
    graph.join("graphify-out").join("graph.json")
}

fn built_file(graph: &Path) -> PathBuf {
    graph.join("neva-graphify.json")
}

fn read_json(p: &Path) -> Option<Value> {
    serde_json::from_str(fs::read_to_string(p).ok()?.trim_start_matches('\u{feff}')).ok()
}

fn cmd_base(program: &Path) -> Command {
    let mut c = Command::new(program);
    c.env("PYTHONIOENCODING", "utf-8").env("PYTHONUTF8", "1").kill_on_drop(true);
    #[cfg(windows)]
    c.creation_flags(0x0800_0000);
    c
}

impl Graphify {
    // ------------------------------------------------------------ status

    fn say(&self, app: &AppState, text: &str) {
        {
            let mut g = self.st.lock().unwrap();
            for line in text.lines() {
                if line.trim().is_empty() {
                    continue;
                }
                g.log.push(line.chars().take(400).collect());
            }
            let n = g.log.len();
            if n > 300 {
                g.log.drain(0..n - 300);
            }
        }
        self.emit(app);
    }

    fn public_state(&self) -> Value {
        let g = self.st.lock().unwrap();
        let tail: Vec<&String> = g.log.iter().rev().take(8).collect::<Vec<_>>().into_iter().rev().collect();
        json!({ "phase": g.phase, "started": g.started, "finished": g.finished, "error": g.error, "mode": g.mode, "what": g.what, "tail": tail })
    }

    fn emit(&self, app: &AppState) {
        let _ = app.bus.send(("graphify".into(), self.public_state()));
    }

    /// Sedang memasang atau membangun?
    pub fn working(&self) -> bool {
        matches!(self.st.lock().unwrap().phase, "installing" | "building")
    }

    pub fn log_lines(&self) -> Vec<String> {
        self.st.lock().unwrap().log.clone()
    }

    fn find_python(&self) -> PyInfo {
        {
            let c = self.py_cache.lock().unwrap();
            if let Some((t, v)) = c.as_ref() {
                if t.elapsed() < Duration::from_secs(60) {
                    return v.clone();
                }
            }
        }
        let v = scan_python();
        *self.py_cache.lock().unwrap() = Some((Instant::now(), v.clone()));
        v
    }

    pub fn detect(&self, app: &AppState) -> Detect {
        let settings = app.store.load_settings();
        let eng = app.store.dir("engine").unwrap_or_default();
        let custom = settings["vault"]["graphifyPath"].as_str().unwrap_or("").to_string();
        let mut cmd: Option<PathBuf> = None;
        let mut source: Option<&'static str> = None;
        if !custom.is_empty() && Path::new(&custom).exists() {
            cmd = Some(PathBuf::from(custom));
            source = Some("custom");
        } else if venv_bin(&eng, "graphify").exists() {
            cmd = Some(venv_bin(&eng, "graphify"));
            source = Some("neva");
        } else if let Some(w) = engine::which_on_path(if IS_WIN { "graphify.exe" } else { "graphify" }).or_else(|| engine::which_on_path("graphify")) {
            cmd = Some(w);
            source = Some("path");
        }
        let py = if cmd.is_some() { None } else { self.find_python() };
        Detect { installed: cmd.is_some(), cmd, source, python: py.as_ref().map(|p| p.1.clone()), can_install: py.is_some() || cfg!(any(windows, target_os = "linux", target_os = "macos")) }
    }

    pub fn built_info(&self, app: &AppState) -> Value {
        graph_dir(app).and_then(|g| read_json(&built_file(&g))).unwrap_or(Value::Null)
    }

    /// Status lengkap untuk `/api/graphify/status` dan `/api/vault/status` (setara `status()` di Node).
    pub fn status(&self, app: &AppState) -> Value {
        let mut out = self.public_state();
        let d = self.detect(app);
        out["installed"] = json!(d.installed);
        out["cmd"] = d.cmd.as_ref().map(|c| json!(s(c))).unwrap_or(Value::Null);
        out["source"] = d.source.map(|x| json!(x)).unwrap_or(Value::Null);
        out["python"] = d.python.map(|x| json!(x)).unwrap_or(Value::Null);
        out["canInstall"] = json!(d.can_install);
        out["built"] = self.built_info(app);
        out
    }

    // ------------------------------------------------------------ menjalankan proses

    /// Hentikan proses graphify yang sedang berjalan. true bila ada yang dihentikan.
    pub fn cancel(&self) -> bool {
        let mut g = self.proc.lock().unwrap();
        match g.as_mut() {
            Some(c) => {
                self.cancelled.store(true, Ordering::SeqCst);
                #[cfg(windows)]
                {
                    if let Some(pid) = c.id() {
                        let _ = std::process::Command::new("taskkill").args(["/pid", &pid.to_string(), "/T", "/F"]).stdout(Stdio::null()).stderr(Stdio::null()).status();
                    }
                }
                let _ = c.start_kill();
                true
            }
            None => false,
        }
    }

    async fn run(&self, app: &AppState, program: &Path, args: &[String], env: &[(String, String)], cwd: Option<&Path>) -> Result<(), String> {
        let shown: Vec<&str> = args.iter().map(String::as_str).collect();
        self.say(app, &format!("$ {} {}", program.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), shown.join(" ")));
        let mut cmd = cmd_base(program);
        cmd.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        for (k, v) in env {
            cmd.env(k, v);
        }
        if let Some(d) = cwd {
            cmd.current_dir(d);
        }
        self.cancelled.store(false, Ordering::SeqCst);
        let mut child = cmd.spawn().map_err(|e| e.to_string())?;
        let out = child.stdout.take();
        let err = child.stderr.take();
        *self.proc.lock().unwrap() = Some(child);
        let pump = |r: Option<Box<dyn AsyncRead + Unpin + Send>>| {
            let app = app.clone();
            tokio::spawn(async move {
                if let Some(r) = r {
                    let mut lines = BufReader::new(r).lines();
                    while let Ok(Some(l)) = lines.next_line().await {
                        app.graphify.say(&app, &l);
                    }
                }
            })
        };
        let h1 = pump(out.map(|o| Box::new(o) as Box<dyn AsyncRead + Unpin + Send>));
        let h2 = pump(err.map(|o| Box::new(o) as Box<dyn AsyncRead + Unpin + Send>));
        let status = loop {
            let done = {
                let mut g = self.proc.lock().unwrap();
                match g.as_mut() {
                    Some(c) => match c.try_wait() {
                        Ok(Some(st)) => {
                            *g = None;
                            Some(Ok(st))
                        }
                        Ok(None) => None,
                        Err(e) => {
                            *g = None;
                            Some(Err(e))
                        }
                    },
                    None => return Err("dihentikan".into()),
                }
            };
            match done {
                Some(r) => break r.map_err(|e| e.to_string())?,
                None => tokio::time::sleep(Duration::from_millis(120)).await,
            }
        };
        let _ = h1.await;
        let _ = h2.await;
        if status.success() {
            Ok(())
        } else if self.cancelled.load(Ordering::SeqCst) || status.code().is_none() {
            Err("dihentikan".into())
        } else {
            Err(format!("keluar dengan kode {}", status.code().unwrap_or(-1)))
        }
    }

    fn set_phase(&self, phase: &'static str, what: Option<&str>, mode: Option<String>) {
        let mut g = self.st.lock().unwrap();
        g.phase = phase;
        g.started = now_ms();
        g.finished = 0;
        g.error = None;
        g.log.clear();
        g.what = what.map(String::from);
        g.mode = mode;
    }

    fn finish_ok(&self, app: &AppState) {
        {
            let mut g = self.st.lock().unwrap();
            g.phase = "idle";
            g.finished = now_ms();
        }
        self.emit(app);
    }

    fn finish_err(&self, app: &AppState, msg: String) {
        {
            let mut g = self.st.lock().unwrap();
            g.phase = "error";
            g.error = Some(msg.clone());
            g.finished = now_ms();
        }
        self.say(app, &format!("Gagal: {msg}"));
    }

    // ------------------------------------------------------------ pasang

    pub fn install(&self, app: &AppState) -> Result<Value, String> {
        if self.working() {
            return Err("graphify sedang bekerja.".into());
        }
        let d = self.detect(app);
        if d.installed && d.source != Some("path") {
            return Err("graphify sudah terpasang.".into());
        }
        let eng = app.store.dir("engine").ok_or("Pilih lokasi penyimpanan dulu.")?;
        let own = app.store.load_settings()["pythonOwn"].as_bool().unwrap_or(true);
        // Python NeVa (di folder Mesin & alat) lebih dulu; bila belum ada diunduh di dalam tugas di bawah.
        let mut pre: PyInfo = if own { crate::pyportable::installed(Some(&eng)) } else { self.find_python() };
        if pre.is_none() && !own {
            return Err("Python 3.10+ tidak ditemukan. Aktifkan “Python milik NeVa” di Pengaturan, atau pasang Python dari python.org.".into());
        }
        let sys_fallback = if own && pre.is_none() { self.find_python() } else { None };
        self.set_phase("installing", Some("Memasang graphify"), None);
        self.emit(app);
        let app2 = app.clone();
        tokio::spawn(async move {
            let g = &app2.graphify;
            let r: Result<(), String> = async {
                fs::create_dir_all(&eng).map_err(|e| e.to_string())?;
                if pre.is_none() {
                    g.say(&app2, "Python milik NeVa belum ada; mengunduh ke folder Mesin & alat…");
                    let lines: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
                    let r = crate::pyportable::ensure(&eng, &|l: String| lines.lock().unwrap().push(l)).await;
                    for l in lines.lock().unwrap().iter() {
                        g.say(&app2, l);
                    }
                    match r {
                        Ok(p) => pre = Some(p),
                        Err(e) => match sys_fallback {
                            Some(p) => {
                                g.say(&app2, &format!("Python NeVa gagal ({e}); memakai Python sistem."));
                                pre = Some(p);
                            }
                            None => return Err(format!("Python tidak tersedia: {e}")),
                        },
                    }
                }
                let (py_cmd, py_ver) = pre.clone().ok_or("Python tidak tersedia.")?;
                g.say(&app2, &format!("Python {py_ver} ditemukan. Membuat lingkungan terisolasi di {}", venv_dir(&eng).display()));
                if crate::upgrade::venv_broken(&venv_dir(&eng)) {
                    let _ = std::fs::remove_dir_all(venv_dir(&eng));
                }
                if !venv_bin(&eng, "python").exists() {
                    g.run(&app2, Path::new(&py_cmd), &["-m".into(), "venv".into(), s(&venv_dir(&eng))], &[], None).await?;
                }
                let py = venv_bin(&eng, "python");
                g.run(&app2, &py, &["-m".into(), "pip".into(), "install".into(), "--upgrade".into(), "graphifyy[openai]".into()], &[], None).await?;
                if !venv_bin(&eng, "graphify").exists() {
                    return Err("Pemasangan selesai tetapi perintah graphify tidak ditemukan.".into());
                }
                Ok(())
            }
            .await;
            match r {
                Ok(()) => {
                    g.say(&app2, "graphify siap dipakai.");
                    g.finish_ok(&app2);
                }
                Err(e) => g.finish_err(&app2, e),
            }
        });
        Ok(self.public_state())
    }

    // ------------------------------------------------------------ bangun graf

    /// Backend `openai` milik graphify butuh paket Python `openai` + `tiktoken` (extra `graphifyy[openai]`).
    /// Pemasangan lama (< 2.2.4) tidak menyertakannya, sehingga semua potongan gagal. Periksa dan pasang bila kurang.
    async fn ensure_openai_pkg(&self, app: &AppState) -> Result<(), String> {
        let Some(eng) = app.store.dir("engine") else { return Ok(()) };
        let py = venv_bin(&eng, "python");
        if !py.exists() {
            return Ok(()); // graphify buatan sendiri / dari PATH: tak bisa diperbaiki otomatis
        }
        let mut c = cmd_base(&py);
        c.args(["-c", "import openai, tiktoken"]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        if matches!(c.status().await, Ok(st) if st.success()) {
            return Ok(());
        }
        self.say(app, "Paket Python “openai” belum ada di lingkungan graphify. Memasang openai + tiktoken…");
        self.run(app, &py, &["-m".into(), "pip".into(), "install".into(), "--upgrade".into(), "openai".into(), "tiktoken".into()], &[], None)
            .await
            .map_err(|e| format!("gagal memasang paket openai/tiktoken ({e}). Coba manual: \"{}\" -m pip install openai tiktoken", s(&py)))
    }

    /// Bangun graf dari vault. mode "llm" = ekstraksi semantik memakai model NeVa; "kode" = hanya berkas kode (tanpa LLM).
    pub fn build(&self, app: &AppState, mode: Option<String>, model_id: Option<String>) -> Result<Value, String> {
        if self.working() {
            return Err("graphify sedang bekerja.".into());
        }
        let d = self.detect(app);
        let Some(cmd) = d.cmd.clone().filter(|_| d.installed) else {
            return Err("graphify belum terpasang. Tekan “Pasang graphify” dulu.".into());
        };
        let settings = app.store.load_settings();
        let mode = mode.filter(|m| !m.is_empty()).or_else(|| settings["vault"]["graphifyMode"].as_str().map(String::from)).unwrap_or_else(|| "llm".into());
        let vault = app.store.dir("vault").ok_or("Pilih lokasi penyimpanan dulu.")?;
        let graph = graph_dir(app).ok_or("Pilih lokasi penyimpanan dulu.")?;
        let mut args: Vec<String> = vec!["extract".into(), s(&vault), "--out".into(), s(&graph)];
        let mut model: Option<Value> = None;
        if mode == "llm" {
            let mdir = app.store.dir("models").ok_or("Pilih lokasi penyimpanan dulu.")?;
            let list = registry::list(&mdir);
            model = model_id
                .as_deref()
                .and_then(|id| list.iter().find(|m| m["id"].as_str() == Some(id)).cloned())
                .or_else(|| settings["activeModel"].as_str().and_then(|id| list.iter().find(|m| m["id"].as_str() == Some(id)).cloned()))
                .or_else(|| list.first().cloned());
            if model.is_none() {
                return Err("Butuh model lokal untuk ekstraksi semantik. Pasang/aktifkan model di halaman Model, atau pilih mode “hanya kode”.".into());
            }
        } else {
            args.push("--code-only".into());
        }
        self.set_phase("building", Some("Membangun graf pengetahuan"), Some(mode.clone()));
        self.emit(app);
        let app2 = app.clone();
        let t0 = Instant::now();
        tokio::spawn(async move {
            let g = &app2.graphify;
            let r: Result<Value, String> = async {
                fs::create_dir_all(&graph).map_err(|e| e.to_string())?;
                let mut env: Vec<(String, String)> = Vec::new();
                if let Some(m) = &model {
                    g.say(&app2, &format!("Menyiapkan model {}…", m["name"].as_str().unwrap_or("")));
                    let stage = |t: &str| g.say(&app2, t);
                    let t = crate::runs::prepare_model(&app2, m, &stage).await?;
                    g.ensure_openai_pkg(&app2).await?;
                    env.push(("OPENAI_BASE_URL".into(), t.base_url.clone()));
                    env.push(("OPENAI_MODEL".into(), t.api_model.clone()));
                    env.push(("OPENAI_API_KEY".into(), t.bearer.clone().unwrap_or_else(|| "neva-lokal".into())));
                    let ctx = m["ctx"].as_u64().unwrap_or(8192) as f64;
                    let budget = ((ctx * 0.4).floor() as u64).clamp(1500, 60000);
                    args.extend(["--backend", "openai", "--max-concurrency", "1", "--api-timeout", "1800", "--token-budget"].map(String::from));
                    args.push(budget.to_string());
                    g.say(&app2, &format!("Model lokal dipakai lewat {} (anggaran {budget} token per potongan).", t.base_url));
                }
                g.run(&app2, &cmd, &args, &env, Some(&graph)).await?;
                // laporan teks (GRAPH_REPORT.md) ikut masuk ke vault supaya terbaca di Obsidian
                let cl: Vec<String> = vec!["cluster-only".into(), s(&graph), "--no-viz".into(), "--no-label".into()];
                match g.run(&app2, &cmd, &cl, &env, Some(&graph)).await {
                    Ok(()) => {
                        let rep = graph.join("graphify-out").join("GRAPH_REPORT.md");
                        if let Ok(txt) = fs::read_to_string(&rep) {
                            let dir = vault.join("Pengetahuan");
                            let _ = fs::create_dir_all(&dir);
                            let _ = atomic_write(&dir.join("GRAPH_REPORT.md"), &format!("---\ntags: [\"neva\", \"pengetahuan\", \"graphify\"]\n---\n{txt}"));
                        }
                    }
                    Err(e) => g.say(&app2, &format!("(laporan dilewati: {e})")),
                }
                let gj = read_json(&graph_json_path(&graph)).ok_or("graphify selesai tetapi graph.json tidak ditemukan.")?;
                let nodes = gj["nodes"].as_array().map(|a| a.len()).unwrap_or(0);
                let links = gj["links"].as_array().or_else(|| gj["edges"].as_array()).map(|a| a.len()).unwrap_or(0);
                let built = json!({
                    "at": now_ms(), "mode": mode, "nodes": nodes, "links": links,
                    "ms": t0.elapsed().as_millis() as u64, "model": model.as_ref().map(|m| m["name"].clone()).unwrap_or(Value::Null),
                });
                atomic_write(&built_file(&graph), &built.to_string()).map_err(|e| e.to_string())?;
                Ok(json!({ "nodes": nodes, "links": links }))
            }
            .await;
            match r {
                Ok(c) => {
                    g.say(&app2, &format!("Selesai: {} simpul, {} hubungan.", c["nodes"], c["links"]));
                    g.finish_ok(&app2);
                }
                Err(e) => g.finish_err(&app2, e),
            }
        });
        Ok(self.public_state())
    }

    // ------------------------------------------------------------ baca graf & query

    /// Graf graphify untuk digabung ke tampilan neuron (None bila belum pernah dibangun).
    pub fn load_graph(&self, app: &AppState) -> Option<Value> {
        let f = graph_json_path(&graph_dir(app)?);
        let md = fs::metadata(&f).ok()?;
        let g = read_json(&f)?;
        let links = g.get("links").or_else(|| g.get("edges")).cloned().unwrap_or_else(|| json!([]));
        let mtime = md.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis() as u64).unwrap_or(0);
        Some(json!({
            "graph": { "nodes": g.get("nodes").cloned().unwrap_or_else(|| json!([])), "links": links },
            "builtAt": mtime, "sig": format!("{mtime}:{}", md.len()),
        }))
    }

    /// `graphify query` pada graf yang sudah dibangun (untuk alat graph_query). None bila belum ada graf / tidak terpasang.
    pub async fn query(&self, app: &AppState, question: &str, budget: u32, timeout: Duration) -> Option<String> {
        let d = self.detect(app);
        let cmd = d.cmd.filter(|_| d.installed)?;
        let f = graph_json_path(&graph_dir(app)?);
        if !f.exists() {
            return None;
        }
        let mut c = cmd_base(&cmd);
        c.args(["query", question, "--graph"]).arg(&f).args(["--budget", &budget.to_string()]).stdin(Stdio::null());
        let out = tokio::time::timeout(timeout, c.output()).await.ok()?.ok()?;
        let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        let t = text.trim();
        if t.is_empty() {
            None
        } else {
            Some(t.to_string())
        }
    }
}

fn scan_python() -> PyInfo {
    let cands: &[&str] = if IS_WIN { &["python", "py", "python3"] } else { &["python3", "python"] };
    for c in cands {
        let mut cmd = std::process::Command::new(c);
        cmd.args(["-c", "import sys;print(\"%d.%d\"%sys.version_info[:2])"]).stdin(Stdio::null()).stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        if let Ok(o) = cmd.output() {
            let v = String::from_utf8_lossy(&o.stdout).trim().to_string();
            if o.status.success() {
                if let Some((a, b)) = v.split_once('.') {
                    if let (Ok(a), Ok(b)) = (a.parse::<u32>(), b.parse::<u32>()) {
                        if a > 3 || (a == 3 && b >= 10) {
                            return Some((c.to_string(), v));
                        }
                    }
                }
            }
        }
    }
    None
}

// ---------------------------------------------------------------- rute

async fn status_h(State(st): State<AppState>) -> Res {
    let app = st.clone();
    Ok(Json(tokio::task::spawn_blocking(move || app.graphify.status(&app)).await?))
}

async fn log_h(State(st): State<AppState>) -> Res {
    Ok(Json(json!({ "lines": st.graphify.log_lines() })))
}

async fn install_h(State(st): State<AppState>) -> Result<(StatusCode, Json<Value>), ApiError> {
    let app = st.clone();
    let v = tokio::task::spawn_blocking(move || app.graphify.install(&app)).await??;
    Ok((StatusCode::ACCEPTED, Json(v)))
}

async fn build_h(State(st): State<AppState>, body: Bytes) -> Result<(StatusCode, Json<Value>), ApiError> {
    let b = parse(&body);
    let app = st.clone();
    let mode = b["mode"].as_str().map(String::from);
    let model = b["modelId"].as_str().map(String::from);
    let v = tokio::task::spawn_blocking(move || app.graphify.build(&app, mode, model)).await??;
    Ok((StatusCode::ACCEPTED, Json(v)))
}

async fn cancel_h(State(st): State<AppState>) -> Res {
    Ok(Json(json!({ "ok": st.graphify.cancel() })))
}

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/graphify/status", get(status_h))
        .route("/api/graphify/log", get(log_h))
        .route("/api/graphify/install", post(install_h))
        .route("/api/graphify/build", post(build_h))
        .route("/api/graphify/cancel", post(cancel_h))
}
