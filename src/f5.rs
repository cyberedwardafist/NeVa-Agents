//! F5-TTS (suara balasan, kloning dari rekaman) + distil-whisper (pendengaran) lewat satu sidecar Python.
//! Semua ada di dalam folder “Suara”: venv, model (cache/huggingface), dan profil suara (referensi/<id>/).
//!   pemasangan  : python sistem → venv → torch → f5-tts + faster-whisper → cek → unduh model (progres per langkah)
//!   profil suara: unggah rekaman → dibersihkan/dipotong → ditranskrip → model dimuat → contoh suara dibuat (progres per langkah)
//! Port dari `server/voice/f5.js`. Skrip Python (`neva_voice.py`) tersemat di dalam biner dan ditulis ke folder suara saat dibutuhkan.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::body::Bytes;
use regex::Regex;
use sha2::{Digest, Sha256};
use serde_json::{json, Value};
use tokio::sync::{watch, Mutex as AMutex};

use crate::chatstream::wait_abort;
use crate::config::{atomic_write, Store};
use crate::error::ApiError;
use crate::hf::pct_encode;
use crate::server::AppState;
use crate::store::{now_ms, uid};
use crate::voice::{jsnum, last_lines, local_client, need_dir, or, pump, push_tail, quiet, trunc, vcfg, voice_dir_or_empty, E};

const EMBEDDED_SCRIPT: &str = include_str!("voice_assets/neva_voice.py");

pub const STT_MODELS: [(&str, &str); 4] = [
    ("distil-large-v3", "distil-large-v3 (paling akurat, ±1,5 GB, hanya Inggris)"),
    ("distil-medium.en", "distil-medium.en (lebih ringan, hanya Inggris)"),
    ("distil-small.en", "distil-small.en (paling ringan, hanya Inggris)"),
    ("large-v3-turbo", "large-v3-turbo (bukan distil, tapi multibahasa termasuk Indonesia)"),
];
pub const TTS_PRESETS: [(&str, &str); 4] = [
    ("indof5", "Indonesia V2 — Eempostor (disarankan)"),
    ("indovesper", "Indonesia cadangan — f5_indo"),
    ("f5v1", "F5-TTS v1 — Inggris & Mandarin"),
    ("custom", "Kustom — pilih berkas model sendiri"),
];
pub const SAMPLE_TEXT: &str = "Halo, aku NeVa. Ini contoh suara hasil rekamanmu, semoga terdengar mirip.";

pub fn english_only(model: &str) -> bool {
    model.starts_with("distil-")
}

// ---------------------------------------------------------------- lokasi python

fn script_run_path(st: &Store) -> PathBuf {
    voice_dir_or_empty(st).join("py").join("neva_voice.py")
}
fn ref_dir(st: &Store) -> PathBuf {
    voice_dir_or_empty(st).join("referensi")
}
pub(crate) fn cache_dir(st: &Store) -> PathBuf {
    match std::env::var("HF_HOME") {
        Ok(p) if !p.is_empty() => PathBuf::from(p),
        _ => st.dir("cache").unwrap_or_default().join("huggingface"),
    }
}

pub fn venv_python(st: &Store) -> PathBuf {
    if let Ok(p) = std::env::var("NEVA_VOICE_PYTHON") {
        if !p.is_empty() {
            return PathBuf::from(p);
        }
    }
    let v = voice_dir_or_empty(st).join("venv");
    if cfg!(windows) {
        v.join("Scripts").join("python.exe")
    } else {
        v.join("bin").join("python")
    }
}

pub fn engine_installed(st: &Store) -> bool {
    if std::env::var("NEVA_VOICE_PYTHON").map(|p| !p.is_empty()).unwrap_or(false) {
        return true;
    }
    venv_python(st).exists() && voice_dir_or_empty(st).join(".f5-ok").exists()
}

pub(crate) async fn try_run(cmd: &str, args: &[&str]) -> Option<String> {
    let mut c = tokio::process::Command::new(cmd);
    c.args(args).stdin(std::process::Stdio::null()).kill_on_drop(true);
    quiet(&mut c);
    let out = tokio::time::timeout(Duration::from_secs(6), c.output()).await.ok()?.ok()?;
    if !out.status.success() {
        return None;
    }
    Some(format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)).trim().to_string())
}

pub struct SysPython {
    pub cmd: String,
    pub pre: Vec<String>,
    pub version: String,
}

/// Python sistem 3.10–3.13 (utamakan 3.12/3.11/3.10).
pub async fn find_system_python() -> Option<SysPython> {
    let cands: Vec<(&str, Vec<&str>)> = if cfg!(windows) {
        vec![("py", vec!["-3.12"]), ("py", vec!["-3.11"]), ("py", vec!["-3.10"]), ("python", vec![]), ("python3", vec![]), ("py", vec!["-3"])]
    } else {
        vec![("python3.12", vec![]), ("python3.11", vec![]), ("python3.10", vec![]), ("python3", vec![]), ("python", vec![])]
    };
    let re = Regex::new(r"Python (\d+)\.(\d+)").unwrap();
    for (cmd, pre) in cands {
        let mut args: Vec<&str> = pre.clone();
        args.push("--version");
        let Some(out) = try_run(cmd, &args).await else { continue };
        if let Some(m) = re.captures(&out) {
            let (a, b): (u32, u32) = (m[1].parse().unwrap_or(0), m[2].parse().unwrap_or(0));
            if a == 3 && (10..=13).contains(&b) {
                return Some(SysPython { cmd: cmd.to_string(), pre: pre.iter().map(|s| s.to_string()).collect(), version: format!("{a}.{b}") });
            }
        }
    }
    None
}

/// Pilih indeks PyTorch dari versi CUDA yang dilaporkan nvidia-smi (None = CPU).
pub fn torch_index_for(smi: &str) -> Option<&'static str> {
    let re = Regex::new(r"(?i)CUDA Version:\s*(\d+)\.(\d+)").unwrap();
    let m = re.captures(smi)?;
    let v: u32 = m[1].parse::<u32>().ok()? * 100 + m[2].parse::<u32>().ok()?;
    if v >= 1206 {
        Some("https://download.pytorch.org/whl/cu126")
    } else if v >= 1204 {
        Some("https://download.pytorch.org/whl/cu124")
    } else if v >= 1201 {
        Some("https://download.pytorch.org/whl/cu121")
    } else {
        None
    }
}

/// Ringkas baris keluaran pip jadi keterangan pendek.
pub fn pip_detail(line: &str) -> Option<String> {
    let s = line.trim();
    if s.is_empty() {
        return None;
    }
    let collecting = Regex::new(r"(?i)^Collecting\s+([^\s=<>!~;\[]+)").unwrap();
    if let Some(m) = collecting.captures(s) {
        return Some(format!("Mengambil {}", &m[1]));
    }
    let downloading = Regex::new(r"(?i)^Downloading\s+(\S+?)(?:-\d[^\s/]*)?\.(?:whl|tar\.gz)\s*(\(.*\))?").unwrap();
    if let Some(m) = downloading.captures(s) {
        return Some(format!("Mengunduh {} {}", &m[1], m.get(2).map(|x| x.as_str()).unwrap_or("")).trim().to_string());
    }
    if Regex::new(r"(?i)^Installing collected packages").unwrap().is_match(s) {
        return Some("Memasang paket…".into());
    }
    if Regex::new(r"(?i)^Successfully installed").unwrap().is_match(s) {
        return Some("Paket terpasang".into());
    }
    None
}

// ---------------------------------------------------------------- langkah (pekerjaan & pemasangan)

#[derive(Clone)]
struct Step {
    key: &'static str,
    label: &'static str,
    state: String,
    detail: String,
    pct: Option<u32>,
    ms: Option<u64>,
}

impl Step {
    fn json(&self) -> Value {
        let mut v = json!({ "key": self.key, "label": self.label, "state": self.state, "detail": self.detail, "pct": self.pct });
        if let Some(ms) = self.ms {
            v["ms"] = json!(ms);
        }
        v
    }
}

fn mk_steps(list: &[(&'static str, &'static str)]) -> Vec<Step> {
    list.iter().map(|(k, l)| Step { key: k, label: l, state: "wait".into(), detail: String::new(), pct: None, ms: None }).collect()
}

const JOB_STEPS: [(&str, &str); 5] = [("simpan", "Menyimpan rekaman"), ("baca", "Membersihkan & memotong suara"), ("transkrip", "Mentranskrip ucapan"), ("model", "Memuat model F5-TTS"), ("contoh", "Membuat contoh suara")];
const INSTALL_STEPS: [(&str, &str); 7] = [
    ("python", "Mencari Python (3.10–3.13)"),
    ("venv", "Membuat lingkungan Python"),
    ("torch", "Memasang PyTorch"),
    ("paket", "Memasang F5-TTS & faster-whisper"),
    ("cek", "Memeriksa pemasangan"),
    ("model-stt", "Mengunduh model pendengaran"),
    ("model-tts", "Mengunduh model suara F5-TTS"),
];

struct Job {
    id: String,
    voice_id: String,
    state: String,
    steps: Vec<Step>,
    error: Option<String>,
    started: u64,
    ended: Option<u64>,
    name: String,
    /// Catatan nyata proses ini (waktu mutlak ms, teks): langkah Rust, log sidecar Python, dan log laptop 2 (LAN).
    log: Vec<(u64, String)>,
}

#[derive(Default)]
struct JobStore {
    map: HashMap<String, Job>,
    order: VecDeque<String>,
}

struct Inst {
    state: String,
    steps: Vec<Step>,
    error: Option<String>,
    log: Vec<String>,
    started: u64,
    ended: u64,
}

struct Sidecar {
    child: tokio::process::Child,
    port: u16,
}

pub struct F5 {
    sidecar: AMutex<Option<Sidecar>>,
    /// Progres terakhir yang dicetak sidecar (baris JSON berisi `phase`) beserta waktunya.
    prog: Arc<Mutex<Option<(Value, Instant)>>>,
    jobs: Mutex<JobStore>,
    inst: Arc<Mutex<Inst>>,
    inst_cancel: Mutex<Option<watch::Sender<bool>>>,
    /// Baris log terakhir dari sidecar Python (waktu mutlak ms, teks), dibaca layar proses dan laptop utama (LAN).
    logs: LogRing,
}

type LogRing = Arc<Mutex<VecDeque<(u64, String)>>>;

/// Ubah satu baris keluaran sidecar jadi kalimat log untuk manusia. `None` = tidak perlu dicatat (progres unduhan, tqdm, dll).
fn sidecar_log_line(line: &str) -> Option<String> {
    let t = line.trim();
    if t.is_empty() {
        return None;
    }
    if let Ok(j) = serde_json::from_str::<Value>(t) {
        return match j["phase"].as_str() {
            Some("log") => j["msg"].as_str().map(String::from),
            Some("perbaiki") => j["name"].as_str().map(String::from),
            Some("gagal") => Some(format!("GAGAL: {}", j["error"].as_str().unwrap_or(""))),
            _ => None,
        };
    }
    if t.contains("%|") || t.contains("it/s") || t.contains("B/s]") {
        return None; // baris progres tqdm
    }
    Some(trunc(t, 240))
}

fn push_ring(ring: &Mutex<VecDeque<(u64, String)>>, msg: String) {
    let mut g = ring.lock().unwrap();
    if g.back().is_some_and(|(_, m)| *m == msg) {
        return;
    }
    g.push_back((now_ms(), msg));
    while g.len() > 300 {
        g.pop_front();
    }
}

impl Default for F5 {
    fn default() -> Self {
        F5 {
            sidecar: AMutex::new(None),
            prog: Arc::new(Mutex::new(None)),
            jobs: Mutex::new(JobStore::default()),
            inst: Arc::new(Mutex::new(Inst { state: "idle".into(), steps: mk_steps(&INSTALL_STEPS), error: None, log: vec![], started: 0, ended: 0 })),
            inst_cancel: Mutex::new(None),
            logs: Arc::new(Mutex::new(VecDeque::new())),
        }
    }
}

// ---------------------------------------------------------------- sidecar

fn sync_script(st: &Store) -> Result<PathBuf, String> {
    let dest = script_run_path(st);
    if let Some(p) = dest.parent() {
        std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
    }
    let src = match std::env::var("NEVA_VOICE_SCRIPT") {
        Ok(p) if !p.is_empty() => std::fs::read_to_string(&p).map_err(|e| format!("Skrip suara {p} tidak terbaca: {e}"))?,
        _ => EMBEDDED_SCRIPT.to_string(),
    };
    std::fs::write(&dest, src).map_err(|e| e.to_string())?;
    Ok(dest)
}

fn no_f5() -> E {
    E::coded("NO_F5", "F5-TTS / distil-whisper belum dipasang. Buka Pengaturan → Suara → Pasang mesin suara.")
}

impl F5 {
    fn prog_of(&self) -> Option<Value> {
        let g = self.prog.lock().unwrap();
        g.as_ref().filter(|(_, at)| at.elapsed() < Duration::from_secs(120)).map(|(v, _)| v.clone())
    }

    async fn sidecar_running(&self) -> bool {
        match self.sidecar.try_lock() {
            Ok(mut g) => g.as_mut().map(|s| s.child.try_wait().ok().flatten().is_none()).unwrap_or(false),
            Err(_) => true,
        }
    }

    /// Pastikan sidecar hidup; kembalikan port-nya. Gagal start / tidak siap dalam 1 menit → prosesnya dihentikan.
    pub async fn ensure_sidecar(&self, st: &Store) -> Result<u16, E> {
        if !engine_installed(st) {
            return Err(no_f5());
        }
        let mut g = self.sidecar.lock().await;
        if let Some(s) = g.as_mut() {
            if s.child.try_wait().ok().flatten().is_none() {
                return Ok(s.port);
            }
        }
        g.take();
        let script = sync_script(st)?;
        let port = crate::voice::free_port().await.map_err(|e| E::msg(e.to_string()))?;
        let mut cmd = tokio::process::Command::new(venv_python(st));
        cmd.arg(&script).args(["serve", "--port", &port.to_string()]);
        cmd.env("PYTHONUNBUFFERED", "1").env("PYTHONIOENCODING", "utf-8").env("HF_HOME", cache_dir(st)).env("HF_HUB_DISABLE_SYMLINKS_WARNING", "1").env("TOKENIZERS_PARALLELISM", "false");
        if let Some(t) = st.load_settings()["hfToken"].as_str().filter(|t| !t.is_empty()) {
            cmd.env("HF_TOKEN", t);
        }
        // Pengaturan → Sumber daya: GPU yang boleh dipakai suara dan batas VRAM-nya (kosong bila fitur mati).
        for (k, v) in crate::resources::voice_env(&st.load_settings()).await {
            cmd.env(k, v);
        }
        cmd.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).kill_on_drop(true);
        quiet(&mut cmd);
        let mut child = cmd.spawn().map_err(|e| E::msg(format!("Sidecar suara tidak bisa dijalankan: {e}")))?;
        *self.prog.lock().unwrap() = None;
        let log = Arc::new(Mutex::new(String::new()));
        let readers: [Option<Box<dyn tokio::io::AsyncRead + Unpin + Send>>; 2] = [child.stdout.take().map(|s| Box::new(s) as _), child.stderr.take().map(|s| Box::new(s) as _)];
        for r in readers.into_iter().flatten() {
            let (l, p, lg) = (log.clone(), self.prog.clone(), self.logs.clone());
            tokio::spawn(pump(
                r,
                Arc::new(move |line: String| {
                    push_tail(&l, &line, 4000);
                    if let Some(m) = sidecar_log_line(&line) {
                        push_ring(&lg, m);
                    }
                    if let Ok(j) = serde_json::from_str::<Value>(&line) {
                        if j.get("phase").is_some() {
                            *p.lock().unwrap() = Some((j, Instant::now()));
                        }
                    }
                }),
            ));
        }
        let client = local_client();
        let t0 = Instant::now();
        loop {
            if let Ok(Some(_)) = child.try_wait() {
                tokio::time::sleep(Duration::from_millis(100)).await;
                let tail = last_lines(&log, 2);
                return Err(E::msg(format!("Sidecar suara berhenti: {}", if tail.is_empty() { "tanpa keterangan".to_string() } else { tail })));
            }
            if t0.elapsed() > Duration::from_secs(60) {
                crate::voice::kill_tree(child.id());
                let _ = child.kill().await;
                return Err(E::msg("Sidecar suara tidak siap dalam 1 menit."));
            }
            if let Ok(r) = client.get(format!("http://127.0.0.1:{port}/health")).timeout(Duration::from_millis(1500)).send().await {
                if r.status().is_success() {
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        *g = Some(Sidecar { child, port });
        Ok(port)
    }

    pub async fn stop_sidecar(&self) {
        let taken = match tokio::time::timeout(Duration::from_secs(2), self.sidecar.lock()).await {
            Ok(mut g) => g.take(),
            Err(_) => None,
        };
        *self.prog.lock().unwrap() = None;
        if let Some(mut s) = taken {
            crate::voice::kill_tree(s.child.id());
            let _ = s.child.kill().await;
        }
    }

    async fn call(&self, st: &Store, path: &str, body: Option<Vec<u8>>, ctype: &str, timeout: Duration) -> Result<reqwest::Response, E> {
        let port = self.ensure_sidecar(st).await?;
        let url = format!("http://127.0.0.1:{port}{path}");
        let c = local_client();
        let rb = if let Some(b) = body { c.post(url).header("Content-Type", ctype).body(b) } else { c.get(url) };
        let r = rb.timeout(timeout).send().await.map_err(|e| {
            if e.is_timeout() {
                E::msg(format!("Sidecar suara tidak menjawab dalam {} dtk (kemungkinan sedang mengunduh/memuat model). Tunggu sampai unduhan selesai lalu coba lagi.", timeout.as_secs()))
            } else {
                E::msg(format!("Sidecar suara galat: {e}"))
            }
        })?;
        if !r.status().is_success() {
            let code = r.status().as_u16();
            let m = r.json::<Value>().await.ok().and_then(|j| j["error"].as_str().map(String::from));
            return Err(E::msg(m.filter(|m| !m.is_empty()).unwrap_or_else(|| format!("Sidecar suara galat {code}"))));
        }
        Ok(r)
    }
}

fn qs(pairs: &[(&str, String)]) -> String {
    pairs.iter().map(|(k, v)| format!("{k}={}", pct_encode(v))).collect::<Vec<_>>().join("&")
}

fn stt_query(c: &Value, extra: &[(&str, String)]) -> String {
    let s = &c["stt"];
    let d = &s["distil"];
    let mut p: Vec<(&str, String)> = vec![
        ("model", or(&d["model"], "large-v3-turbo")),
        ("lang", s["lang"].as_str().unwrap_or("").to_string()),
        ("device", or(&d["device"], "auto")),
        ("compute", or(&d["compute"], "auto")),
    ];
    p.extend(extra.iter().cloned());
    qs(&p)
}

// ---------------------------------------------------------------- STT & TTS

pub async fn transcribe(app: &AppState, buf: &[u8], wake: bool) -> Result<Value, E> {
    let c = vcfg(&app.store);
    let s = &c["stt"];
    let t0 = Instant::now();
    let wake_word = c["wakeWord"].as_str().unwrap_or("");
    let hint: String = [s["hint"].as_str().unwrap_or("").to_string(), if wake { format!("Hai {wake_word}. Hei {wake_word}.") } else { String::new() }]
        .into_iter()
        .filter(|x| !x.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .trim()
        .to_string();
    let hint = trunc(&hint, 200);
    let extra: Vec<(&str, String)> = if hint.is_empty() { vec![] } else { vec![("prompt", hint)] };
    let r = app.voice.f5.call(&app.store, &format!("/stt?{}", stt_query(&c, &extra)), Some(buf.to_vec()), "application/octet-stream", Duration::from_secs(120)).await?;
    let j: Value = r.json().await.map_err(|e| E::msg(e.to_string()))?;
    let text = j["text"].as_str().unwrap_or("").split_whitespace().collect::<Vec<_>>().join(" ");
    Ok(json!({ "text": text, "ms": t0.elapsed().as_millis() as u64, "engine": "distil-whisper" }))
}

pub fn active_voice(st: &Store, id: Option<&str>) -> Option<Value> {
    let c = vcfg(st);
    let vid = id.filter(|i| !i.is_empty()).map(String::from).or_else(|| c["tts"]["f5"]["voiceId"].as_str().filter(|v| !v.is_empty()).map(String::from))?;
    get_voice(st, &vid)
}

fn tts_params(c: &Value) -> Value {
    let f = &c["tts"]["f5"];
    json!({ "preset": or(&f["preset"], "indof5"), "ckpt": f["ckpt"].as_str().unwrap_or(""), "vocab": f["vocab"].as_str().unwrap_or(""), "device": or(&f["device"], "auto"), "nfe": f["nfe"].as_u64().filter(|n| *n > 0).unwrap_or(32), "nfe_cpu": f["nfeCpu"].as_u64().filter(|n| *n > 0).unwrap_or(16), "precision": or(&f["precision"], "auto") })
}

pub fn f5_ready(st: &Store) -> bool {
    engine_installed(st) && active_voice(st, None).map(|v| !v["refText"].as_str().unwrap_or("").is_empty()).unwrap_or(false)
}

pub async fn synthesize(app: &AppState, text: &str, voice_id: Option<&str>, speed: Option<f64>) -> Result<crate::voice::Tts, E> {
    let st = &app.store;
    if !engine_installed(st) {
        return Err(E::coded("NO_F5", "F5-TTS belum dipasang. Buka Pengaturan → Suara → Pasang mesin suara."));
    }
    let Some(v) = active_voice(st, voice_id) else { return Err(E::msg("Belum ada suara F5-TTS. Unggah rekaman suara di Pengaturan → Suara.")) };
    let ref_text = v["refText"].as_str().unwrap_or("").to_string();
    if ref_text.is_empty() {
        return Err(E::msg("Teks rekaman referensi masih kosong. Isi teks yang diucapkan di rekaman itu (Pengaturan → Suara)."));
    }
    let id = v["id"].as_str().unwrap_or("");
    run_tts(app, text, &crate::home::s(&vdir(st, id).join("ref.wav")), &ref_text, speed).await
}

/// Laptop utama: rekaman referensi (ref.wav) dan teksnya, untuk dikirim ke laptop 2 bersama permintaan suara. Dengan begitu suara
/// cukup diunggah di laptop utama. `None` bila belum ada suara/teksnya kosong/berkas terlalu besar (laptop 2 memakai suaranya sendiri).
pub fn ref_for_lan(st: &Store, voice_id: Option<&str>) -> Option<(Vec<u8>, String)> {
    let v = active_voice(st, voice_id)?;
    let ref_text = v["refText"].as_str()?.trim().to_string();
    if ref_text.is_empty() {
        return None;
    }
    let wav = std::fs::read(vdir(st, v["id"].as_str()?).join("ref.wav")).ok()?;
    (!wav.is_empty() && wav.len() <= 12 * 1024 * 1024).then_some((wav, ref_text))
}

/// Laptop 2: sintesis memakai rekaman referensi kiriman laptop utama. Berkasnya disimpan di cache (`lan-ref/<sha>.wav`, paling
/// banyak 12 terbaru) tanpa menjadi profil suara, jadi tidak muncul di daftar suara laptop ini.
pub async fn synthesize_ref(app: &AppState, text: &str, wav: &[u8], ref_text: &str, speed: Option<f64>) -> Result<crate::voice::Tts, E> {
    let st = &app.store;
    if !engine_installed(st) {
        return Err(E::coded("NO_F5", "F5-TTS belum dipasang di laptop ini. Buka Pengaturan → Suara → Pasang mesin suara."));
    }
    let dir = voice_dir_or_empty(st).join("lan-ref");
    let name: String = Sha256::digest(wav).iter().take(8).map(|b| format!("{b:02x}")).collect();
    let p = dir.join(format!("{name}.wav"));
    if !p.exists() {
        std::fs::create_dir_all(&dir).map_err(|e| E::msg(e.to_string()))?;
        let tmp = p.with_extension("tmp");
        std::fs::write(&tmp, wav).and_then(|_| std::fs::rename(&tmp, &p)).map_err(|e| E::msg(e.to_string()))?;
        prune_lan_refs(&dir, 12);
    }
    run_tts(app, text, &crate::home::s(&p), ref_text, speed).await
}

fn prune_lan_refs(dir: &Path, keep: usize) {
    let mut v: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(dir)
        .map(|rd| rd.flatten().filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path()))).collect())
        .unwrap_or_default();
    v.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, p) in v.into_iter().skip(keep) {
        let _ = std::fs::remove_file(p);
    }
}

async fn run_tts(app: &AppState, text: &str, ref_audio: &str, ref_text: &str, speed: Option<f64>) -> Result<crate::voice::Tts, E> {
    let st = &app.store;
    let c = vcfg(st);
    let f = &c["tts"]["f5"];
    let mut body = tts_params(&c);
    body["text"] = json!(text);
    body["ref_audio"] = json!(ref_audio);
    body["ref_text"] = json!(ref_text);
    body["speed"] = json!(speed.or_else(|| f["speed"].as_f64().filter(|s| *s != 0.0)).unwrap_or(1.0));
    let r = app.voice.f5.call(st, "/tts", Some(serde_json::to_vec(&body).unwrap_or_default()), "application/json", Duration::from_secs(600)).await?;
    let hv = |n: &str| r.headers().get(n).and_then(|v| v.to_str().ok()).and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.0);
    let (ms, audio_sec) = (hv("x-neva-ms") as u64, hv("x-neva-audio-sec"));
    let audio = r.bytes().await.map_err(|e| E::msg(e.to_string()))?.to_vec();
    Ok(crate::voice::Tts { audio, mime: "audio/wav".into(), ms, audio_sec })
}

/// Muat model F5-TTS ke memori sidecar (dipakai pekerjaan suara di laptop ini dan permintaan `/lan/f5/warm` dari laptop utama). Mengembalikan ms.
pub async fn warm_tts(app: &AppState) -> Result<f64, E> {
    let st = &app.store;
    let c = vcfg(st);
    let p = tts_params(&c);
    let body = json!({ "what": "tts", "preset": p["preset"], "ckpt": p["ckpt"], "vocab": p["vocab"], "device": p["device"], "precision": p["precision"] });
    let r = app.voice.f5.call(st, "/warm", Some(serde_json::to_vec(&body).unwrap_or_default()), "application/json", Duration::from_secs(3600)).await?;
    let j: Value = r.json().await.map_err(|e| E::msg(e.to_string()))?;
    Ok(j["ms"].as_f64().unwrap_or(0.0))
}

/// Baris log sidecar dengan waktu > `since` (ms mutlak), untuk dibaca laptop utama lewat LAN. `now` dikembalikan sebagai penanda berikutnya.
pub fn log_since(app: &AppState, since: u64) -> Value {
    let g = app.voice.f5.logs.lock().unwrap();
    let lines: Vec<Value> = g.iter().filter(|(t, _)| *t > since).map(|(t, m)| json!({ "t": t, "m": m })).collect();
    json!({ "now": now_ms(), "lines": lines })
}

pub async fn warm_stt(app: &AppState) -> Result<(), E> {
    let c = vcfg(&app.store);
    let d = &c["stt"]["distil"];
    let body = json!({ "what": "stt", "model": or(&d["model"], "large-v3-turbo"), "device": or(&d["device"], "auto"), "compute": or(&d["compute"], "auto") });
    app.voice.f5.call(&app.store, "/warm", Some(serde_json::to_vec(&body).unwrap_or_default()), "application/json", Duration::from_secs(3600)).await?;
    Ok(())
}

// ---------------------------------------------------------------- profil suara

fn vdir(st: &Store, id: &str) -> PathBuf {
    let clean: String = id.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-').collect();
    ref_dir(st).join(clean)
}
fn meta_path(st: &Store, id: &str) -> PathBuf {
    vdir(st, id).join("meta.json")
}
fn read_json(p: &Path) -> Option<Value> {
    let t = std::fs::read_to_string(p).ok()?;
    serde_json::from_str(t.trim_start_matches('\u{feff}')).ok()
}

pub fn get_voice(st: &Store, id: &str) -> Option<Value> {
    let mut m = read_json(&meta_path(st, id))?;
    m["hasSample"] = json!(vdir(st, id).join("contoh.wav").exists());
    Some(m)
}

pub fn list_voices(st: &Store) -> Vec<Value> {
    let mut out: Vec<Value> = std::fs::read_dir(ref_dir(st)).map(|rd| rd.flatten().filter_map(|e| get_voice(st, &e.file_name().to_string_lossy())).collect()).unwrap_or_default();
    out.sort_by(|a, b| b["createdAt"].as_f64().unwrap_or(0.0).partial_cmp(&a["createdAt"].as_f64().unwrap_or(0.0)).unwrap_or(std::cmp::Ordering::Equal));
    out
}

pub fn update_voice(st: &Store, id: &str, patch: &Value) -> Result<Value, String> {
    let Some(mut next) = get_voice(st, id) else { return Err("Suara tidak ditemukan.".into()) };
    next.as_object_mut().map(|o| o.remove("hasSample"));
    if let Some(n) = patch["name"].as_str().map(str::trim).filter(|n| !n.is_empty()) {
        next["name"] = json!(trunc(n, 60));
    }
    if let Some(t) = patch["refText"].as_str() {
        next["refText"] = json!(t.trim());
        next["needsReview"] = json!(false);
    }
    atomic_write(&meta_path(st, id), &serde_json::to_string_pretty(&next).unwrap_or_default()).map_err(|e| e.to_string())?;
    if patch.get("refText").is_some() {
        let _ = std::fs::remove_file(vdir(st, id).join("contoh.wav")); // contoh lama tak cocok lagi
    }
    get_voice(st, id).ok_or_else(|| "Suara tidak ditemukan.".to_string())
}

pub fn delete_voice(st: &Store, id: &str) {
    let _ = std::fs::remove_dir_all(vdir(st, id));
    if vcfg(st)["tts"]["f5"]["voiceId"].as_str() == Some(id) {
        let _ = st.save_settings(&json!({ "voice": { "tts": { "f5": { "voiceId": "" } } } }));
    }
}

pub fn voice_file(st: &Store, id: &str, which: &str) -> Option<PathBuf> {
    let p = vdir(st, id).join(if which == "ref" { "ref.wav" } else { "contoh.wav" });
    p.exists().then_some(p)
}

// ---------------------------------------------------------------- pekerjaan: proses rekaman jadi suara

fn job_view(j: &Job, prog: Option<Value>, ring: &Mutex<VecDeque<(u64, String)>>) -> Value {
    let mut lines: Vec<(u64, String)> = j.log.clone();
    lines.extend(ring.lock().unwrap().iter().filter(|(t, _)| *t >= j.started).cloned());
    lines.sort_by_key(|(t, _)| *t);
    let skip = lines.len().saturating_sub(150);
    let log: Vec<Value> = lines.into_iter().skip(skip).map(|(t, m)| json!({ "t": t.saturating_sub(j.started), "m": m })).collect();
    let model_running = j.steps.iter().any(|s| s.key == "model" && s.state == "run");
    json!({
        "id": j.id, "voiceId": j.voice_id, "state": j.state, "error": j.error,
        "steps": j.steps.iter().map(Step::json).collect::<Vec<_>>(),
        "elapsed": j.ended.unwrap_or_else(now_ms).saturating_sub(j.started),
        "prog": if model_running { prog.unwrap_or(Value::Null) } else { Value::Null },
        "log": log,
    })
}

impl F5 {
    pub async fn job_view(&self, _app: &AppState, id: &str) -> Option<Value> {
        let prog = self.prog_of();
        let g = self.jobs.lock().unwrap();
        g.map.get(id).map(|j| job_view(j, prog, &self.logs))
    }

    fn with_job<R>(&self, id: &str, f: impl FnOnce(&mut Job) -> R) -> Option<R> {
        self.jobs.lock().unwrap().map.get_mut(id).map(f)
    }

    fn jlog(&self, id: &str, msg: &str) {
        self.with_job(id, |j| j.log.push((now_ms(), msg.to_string())));
    }

    fn jstep(&self, id: &str, key: &str, f: impl FnOnce(&mut Step)) {
        self.with_job(id, |j| {
            if let Some(s) = j.steps.iter_mut().find(|s| s.key == key) {
                f(s)
            }
        });
    }
}

pub fn start_voice_job(app: &AppState, buf: Bytes, name: &str, text: &str, filename: &str) -> Result<Value, E> {
    if !engine_installed(&app.store) {
        return Err(E::coded("NO_F5", "Pasang mesin suara dulu (tombol “Pasang mesin suara”)."));
    }
    let f5 = &app.voice.f5;
    let id = uid("v");
    {
        let mut g = f5.jobs.lock().unwrap();
        if g.map.values().any(|j| j.state == "running") {
            return Err(E::msg("Masih ada rekaman yang diproses. Tunggu sampai selesai."));
        }
        let stem = Path::new(filename).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        let nm = trunc(&if !name.is_empty() { name.to_string() } else if !stem.is_empty() { stem } else { "Suaraku".to_string() }, 60);
        g.map.insert(id.clone(), Job { id: id.clone(), voice_id: id.clone(), state: "running".into(), steps: mk_steps(&JOB_STEPS), error: None, started: now_ms(), ended: None, name: nm, log: vec![(now_ms(), "Rekaman diterima, mulai diproses.".into())] });
        g.order.push_back(id.clone());
        while g.order.len() > 12 {
            if let Some(old) = g.order.pop_front() {
                g.map.remove(&old);
            }
        }
    }
    let view = f5.jobs.lock().unwrap().map.get(&id).map(|j| job_view(j, None, &f5.logs)).unwrap_or(Value::Null);
    let (app2, id2, text2, fname) = (app.clone(), id.clone(), text.to_string(), filename.to_string());
    tokio::spawn(async move {
        let res = run_job(&app2, &id2, buf, &text2, &fname).await;
        let f5 = &app2.voice.f5;
        if let Err(e) = res {
            f5.with_job(&id2, |j| {
                let idx = j.steps.iter().position(|s| s.state == "run").or_else(|| j.steps.iter().position(|s| s.state == "wait"));
                if let Some(i) = idx {
                    j.steps[i].state = "err".into();
                    j.steps[i].detail = e.clone();
                }
                j.log.push((now_ms(), format!("GAGAL: {e}")));
                j.state = "error".into();
                j.error = Some(e);
                j.ended = Some(now_ms());
            });
        }
    });
    Ok(view)
}

fn step_label(key: &str) -> &'static str {
    JOB_STEPS.iter().find(|(k, _)| *k == key).map(|(_, l)| *l).unwrap_or("")
}
fn begin(f5: &F5, id: &str, key: &str) -> Instant {
    f5.jstep(id, key, |s| s.state = "run".into());
    f5.jlog(id, &format!("▶ {}…", step_label(key)));
    Instant::now()
}
fn finish(f5: &F5, id: &str, key: &str, t0: Instant, detail: Option<String>) {
    f5.jlog(id, &format!("✔ {}{} ({:.1} dtk)", step_label(key), detail.as_ref().map(|d| format!(" — {d}")).unwrap_or_default(), t0.elapsed().as_secs_f64()));
    f5.jstep(id, key, |s| {
        if s.state != "skip" {
            s.state = "ok".into();
        }
        s.ms = Some(t0.elapsed().as_millis() as u64);
        if let Some(d) = detail {
            s.detail = d;
        }
    });
}
fn skip(f5: &F5, id: &str, key: &str, t0: Instant, detail: &str) {
    f5.jlog(id, &format!("⏭ {}: {detail}", step_label(key)));
    f5.jstep(id, key, |s| {
        s.state = "skip".into();
        s.detail = detail.to_string();
    });
    finish(f5, id, key, t0, None);
}

async fn run_job(app: &AppState, id: &str, buf: Bytes, given_text: &str, filename: &str) -> Result<(), String> {
    let st = &app.store;
    let dir = vdir(st, id);
    let r = run_job_inner(app, id, buf, given_text, filename, &dir).await;
    if r.is_err() && !meta_path(st, id).exists() {
        let _ = std::fs::remove_dir_all(&dir); // gagal sebelum jadi profil: jangan tinggalkan sisa
    }
    r
}

async fn run_job_inner(app: &AppState, id: &str, buf: Bytes, given_text: &str, filename: &str, dir: &Path) -> Result<(), String> {
    let st = &app.store;
    let f5 = &app.voice.f5;
    need_dir(st)?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let ext = Regex::new(r"^\.[a-z0-9]{1,5}$").unwrap();
    let ext = Path::new(filename).extension().map(|e| format!(".{}", e.to_string_lossy().to_lowercase())).filter(|e| ext.is_match(e)).unwrap_or_else(|| ".bin".into());

    let t0 = begin(f5, id, "simpan");
    std::fs::write(dir.join(format!("asli{ext}")), &buf).map_err(|e| e.to_string())?;
    finish(f5, id, "simpan", t0, Some(format!("{:.1} MB", buf.len() as f64 / 1048576.0)));

    let t0 = begin(f5, id, "baca");
    let out = crate::home::s(&dir.join("ref.wav"));
    let r = f5.call(st, &format!("/prep?out={}", pct_encode(&out)), Some(buf.to_vec()), "application/octet-stream", Duration::from_secs(120)).await.map_err(|e| e.msg)?;
    let prep: Value = r.json().await.map_err(|e| e.to_string())?;
    finish(f5, id, "baca", t0, Some(format!("{} dtk dipakai dari {} dtk", jsnum(&prep["seconds"]), jsnum(&prep["original_seconds"]))));

    let mut ref_text = given_text.trim().to_string();
    let mut needs_review = false;
    let t0 = begin(f5, id, "transkrip");
    if !ref_text.is_empty() {
        skip(f5, id, "transkrip", t0, "Memakai teks yang kamu isi");
    } else {
        let wav = std::fs::read(dir.join("ref.wav")).map_err(|e| e.to_string())?;
        let c = vcfg(st);
        // Model pendengaran (±1,5 GB) bisa diunduh dulu: panggilan /stt hanya 180 dtk, tidak cukup di internet lambat.
        warm_stt(app).await.map_err(|e| e.msg)?;
        let r = f5.call(st, &format!("/stt?{}", stt_query(&c, &[])), Some(wav), "application/octet-stream", Duration::from_secs(180)).await.map_err(|e| e.msg)?;
        let j: Value = r.json().await.map_err(|e| e.to_string())?;
        ref_text = j["text"].as_str().unwrap_or("").trim().to_string();
        let model = or(&c["stt"]["distil"]["model"], "large-v3-turbo");
        needs_review = english_only(&model) && or(&c["tts"]["f5"]["preset"], "indof5") != "f5v1";
        let detail = if ref_text.is_empty() { "Tidak ada ucapan terdeteksi".to_string() } else { format!("“{}{}”", trunc(&ref_text, 70), if ref_text.chars().count() > 70 { "…" } else { "" }) };
        finish(f5, id, "transkrip", t0, Some(detail));
    }

    let name = f5.with_job(id, |j| j.name.clone()).unwrap_or_default();
    let meta = json!({ "id": id, "name": name, "refText": ref_text, "needsReview": needs_review || ref_text.is_empty(), "seconds": prep["seconds"], "createdAt": now_ms(), "source": format!("asli{ext}") });
    atomic_write(&meta_path(st, id), &serde_json::to_string_pretty(&meta).unwrap_or_default()).map_err(|e| e.to_string())?;

    let t0 = begin(f5, id, "model");
    // Laptop 2 (LAN) menyala dan siap: model dimuat di sana (log-nya ikut tampil di sini). Gagal = dikerjakan di laptop ini.
    let mut on_lan = false;
    let sink: Arc<dyn Fn(String) + Send + Sync> = {
        let (a, i) = (app.clone(), id.to_string());
        Arc::new(move |m: String| a.voice.f5.jlog(&i, &m))
    };
    match crate::lan::remote_f5_warm(app, sink).await {
        Some(Ok(ms)) => {
            on_lan = true;
            finish(f5, id, "model", t0, Some(format!("{:.1} dtk di laptop 2 (LAN)", ms / 1000.0)));
        }
        other => {
            if let Some(Err(e)) = other {
                f5.jlog(id, &format!("Laptop 2 tidak bisa memuat model ({e}). Dikerjakan di laptop ini."));
            }
            let ms = warm_tts(app).await.map_err(|e| e.msg)?;
            finish(f5, id, "model", t0, Some(format!("{:.1} dtk", ms / 1000.0)));
        }
    }

    let t0 = begin(f5, id, "contoh");
    if ref_text.is_empty() {
        skip(f5, id, "contoh", t0, "Lewati: isi dulu teks rekaman, lalu coba suara");
    } else {
        let remote = if on_lan { crate::lan::remote_tts(app, SAMPLE_TEXT, None, Some("f5tts"), Some(id)).await } else { None };
        let r = match remote {
            Some(r) => {
                f5.jlog(id, "Contoh suara dibuat di laptop 2 (LAN).");
                r
            }
            None => synthesize(app, SAMPLE_TEXT, Some(id), None).await.map_err(|e| e.msg)?,
        };
        std::fs::write(dir.join("contoh.wav"), &r.audio).map_err(|e| e.to_string())?;
        finish(f5, id, "contoh", t0, Some(format!("{:.1} dtk untuk {:.1} dtk suara", r.ms as f64 / 1000.0, r.audio_sec)));
    }
    if vcfg(st)["tts"]["f5"]["voiceId"].as_str().unwrap_or("").is_empty() {
        let _ = st.save_settings(&json!({ "voice": { "tts": { "f5": { "voiceId": id } } } }));
    }
    f5.with_job(id, |j| {
        j.state = "done".into();
        j.ended = Some(now_ms());
    });
    Ok(())
}

// ---------------------------------------------------------------- pemasangan mesin

fn ist<R>(inst: &Mutex<Inst>, key: &str, f: impl FnOnce(&mut Step) -> R) -> Option<R> {
    inst.lock().unwrap().steps.iter_mut().find(|s| s.key == key).map(f)
}
fn log_line(inst: &Mutex<Inst>, l: &str) {
    let mut g = inst.lock().unwrap();
    g.log.push(trunc(l, 200));
    if g.log.len() > 80 {
        g.log.remove(0);
    }
}

impl F5 {
    pub fn install_view(&self) -> Value {
        let g = self.inst.lock().unwrap();
        let tail: Vec<&String> = g.log.iter().rev().take(14).collect::<Vec<_>>().into_iter().rev().collect();
        let elapsed = if g.started > 0 { (if g.ended > 0 { g.ended } else { now_ms() }).saturating_sub(g.started) } else { 0 };
        json!({ "state": g.state, "steps": g.steps.iter().map(Step::json).collect::<Vec<_>>(), "error": g.error, "log": tail, "elapsed": elapsed })
    }

    pub fn cancel_install(&self) {
        if let Some(tx) = self.inst_cancel.lock().unwrap().as_ref() {
            let _ = tx.send(true);
        }
    }

    pub async fn status(&self, app: &AppState) -> Value {
        let st = &app.store;
        let c = vcfg(st);
        let f = &c["tts"]["f5"];
        let model = or(&c["stt"]["distil"]["model"], "large-v3-turbo");
        let voices = list_voices(st);
        let act = voices.iter().find(|v| v["id"] == f["voiceId"]).and_then(|v| v["id"].as_str()).unwrap_or("").to_string();
        let job_active = self.jobs.lock().unwrap().map.values().any(|j| j.state == "running");
        let running = self.sidecar_running().await;
        json!({
            "installed": engine_installed(st), "running": running, "install": self.install_view(), "voices": voices, "activeVoice": act,
            "sttModels": STT_MODELS.iter().map(|(a, b)| json!([a, b])).collect::<Vec<_>>(),
            "ttsPresets": TTS_PRESETS.iter().map(|(a, b)| json!([a, b])).collect::<Vec<_>>(),
            "sttModel": model, "preset": or(&f["preset"], "indof5"),
            "englishOnlyWarning": english_only(&model) && or(&c["stt"]["lang"], "id") != "en",
            "jobActive": job_active, "prog": if running { self.prog_of().unwrap_or(Value::Null) } else { Value::Null }, "sampleText": SAMPLE_TEXT,
        })
    }
}

pub fn start_install(app: &AppState) -> Result<Value, ApiError> {
    let f5 = &app.voice.f5;
    {
        let mut g = f5.inst.lock().unwrap();
        if g.state == "running" {
            return Err(ApiError::bad("Pemasangan sedang berjalan."));
        }
        need_dir(&app.store).map_err(ApiError::bad)?;
        *g = Inst { state: "running".into(), steps: mk_steps(&INSTALL_STEPS), error: None, log: vec![], started: now_ms(), ended: 0 };
    }
    let (tx, rx) = watch::channel(false);
    *f5.inst_cancel.lock().unwrap() = Some(tx);
    let app2 = app.clone();
    tokio::spawn(async move {
        let inst = app2.voice.f5.inst.clone();
        let mut cur: &'static str = "python";
        let r = run_install(&app2, &inst, rx.clone(), &mut cur).await;
        let cancelled = *rx.borrow();
        let mut g = inst.lock().unwrap();
        match r {
            Ok(()) => g.state = "ready".into(),
            Err(e) => {
                if cancelled {
                    g.state = "idle".into();
                    g.error = None;
                } else {
                    g.state = "error".into();
                    g.error = Some(e.clone());
                }
                if let Some(s) = g.steps.iter_mut().find(|s| s.key == cur && s.state == "run") {
                    s.state = "err".into();
                    s.detail = e;
                }
            }
        }
        g.ended = now_ms();
    });
    Ok(app.voice.f5.install_view())
}

/// Jalankan perintah dengan keluaran per baris; bisa dibatalkan (proses dihentikan).
pub(crate) async fn exec(cmd: &str, args: &[String], env: &[(&str, String)], on_line: Arc<dyn Fn(String) + Send + Sync>, cancel: &mut watch::Receiver<bool>) -> Result<(), String> {
    let mut c = tokio::process::Command::new(cmd);
    c.args(args).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).kill_on_drop(true);
    c.env("PYTHONUNBUFFERED", "1").env("PIP_DISABLE_PIP_VERSION_CHECK", "1").env("PYTHONIOENCODING", "utf-8");
    for (k, v) in env {
        c.env(k, v);
    }
    quiet(&mut c);
    let mut child = c.spawn().map_err(|e| format!("Perintah gagal dijalankan ({cmd}): {e}"))?;
    let tail = Arc::new(Mutex::new(String::new()));
    let mut tasks = Vec::new();
    let readers: [Option<Box<dyn tokio::io::AsyncRead + Unpin + Send>>; 2] = [child.stdout.take().map(|s| Box::new(s) as _), child.stderr.take().map(|s| Box::new(s) as _)];
    for r in readers.into_iter().flatten() {
        let (t, cb) = (tail.clone(), on_line.clone());
        tasks.push(tokio::spawn(pump(
            r,
            Arc::new(move |l: String| {
                push_tail(&t, &l, 1500);
                cb(l);
            }),
        )));
    }
    let status = tokio::select! {
        s = child.wait() => s.map_err(|e| e.to_string())?,
        _ = wait_abort(cancel) => {
            crate::voice::kill_tree(child.id());
            let _ = child.kill().await;
            return Err("Dibatalkan.".into());
        }
    };
    for t in tasks {
        let _ = t.await;
    }
    if status.success() {
        return Ok(());
    }
    let tl = tail.lock().unwrap().clone();
    let last3: Vec<&str> = tl.trim().lines().collect();
    // skrip sidecar melaporkan sebabnya sebagai JSON: tampilkan pesannya saja
    let why = last3.iter().rev().filter_map(|l| serde_json::from_str::<Value>(l).ok()).find(|j| j["phase"] == "gagal");
    if let Some(msg) = why.as_ref().and_then(|j| j["error"].as_str()) {
        return Err(msg.to_string());
    }
    Err(format!("Perintah gagal (kode {}): {}", status.code().map(|c| c.to_string()).unwrap_or_else(|| "?".into()), last3[last3.len().saturating_sub(3)..].join(" | ")))
}

fn begin_i(inst: &Mutex<Inst>, cur: &mut &'static str, key: &'static str) {
    *cur = key;
    ist(inst, key, |s| {
        s.state = "run".into();
        s.detail.clear();
        s.pct = None;
    });
}
fn done_i(inst: &Mutex<Inst>, key: &str) {
    ist(inst, key, |s| {
        if s.state == "run" {
            s.state = "ok".into();
        }
    });
}

/// Python untuk membuat venv: Python milik NeVa di folder "Mesin & alat" (bawaan, diunduh bila belum ada),
/// atau Python sistem bila pengaturan `pythonOwn` dimatikan / unduhan gagal.
async fn pick_python(app: &AppState, inst: &Arc<Mutex<Inst>>) -> Result<SysPython, String> {
    let st = &app.store;
    let own = st.load_settings()["pythonOwn"].as_bool().unwrap_or(true);
    let eng = st.dir("engine");
    let from_own = |p: (String, String)| SysPython { cmd: p.0, pre: Vec::new(), version: p.1 };
    if own {
        if let Some(p) = crate::pyportable::installed(eng.as_deref()) {
            return Ok(from_own(p));
        }
    } else if let Some(sys) = find_system_python().await {
        return Ok(sys);
    }
    let mut why = String::new();
    if own {
        if let Some(e) = eng.as_deref() {
            let i2 = inst.clone();
            let log = move |l: String| log_line(&i2, &l);
            match crate::pyportable::ensure(e, &log).await {
                Ok(p) => return Ok(from_own(p)),
                Err(e) => why = format!(" (Python NeVa gagal dipasang: {e})"),
            }
        }
        if let Some(sys) = find_system_python().await {
            return Ok(sys);
        }
    }
    Err(format!("Python 3.10–3.13 tidak tersedia{why}. Periksa koneksi lalu coba lagi, atau pasang dari python.org."))
}

async fn run_install(app: &AppState, inst: &Arc<Mutex<Inst>>, mut cancel: watch::Receiver<bool>, cur: &mut &'static str) -> Result<(), String> {
    let st = &app.store;
    let root = need_dir(st)?;
    std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    let vpy = venv_python(st);
    let script = crate::home::s(&sync_script(st)?);
    let env: Vec<(&str, String)> = vec![("HF_HOME", crate::home::s(&cache_dir(st)))];
    let vpy_s = crate::home::s(&vpy);
    let noop: Arc<dyn Fn(String) + Send + Sync> = Arc::new(|_| {});

    // venv yang putus (folder dipindah / Python hilang) dibuang dulu supaya tidak dipakai setengah-setengah
    if crate::upgrade::venv_broken(&root.join("venv")) {
        let _ = std::fs::remove_dir_all(root.join("venv"));
    }
    let mut ready = false;
    if vpy.exists() {
        ready = exec(&vpy_s, &[script.clone(), "check".into()], &env, noop.clone(), &mut cancel).await.is_ok();
    }
    if !ready {
        begin_i(inst, cur, "python");
        let sys = pick_python(app, inst).await?;
        ist(inst, "python", |s| s.detail = format!("Python {}", sys.version));
        done_i(inst, "python");

        begin_i(inst, cur, "venv");
        if vpy.exists() {
            ist(inst, "venv", |s| {
                s.state = "skip".into();
                s.detail = "Sudah ada".into();
            });
        } else {
            let mut a: Vec<String> = sys.pre.clone();
            a.extend(["-m".into(), "venv".into(), crate::home::s(&root.join("venv"))]);
            let i2 = inst.clone();
            exec(&sys.cmd, &a, &env, Arc::new(move |l| log_line(&i2, &l)), &mut cancel).await?;
            ist(inst, "venv", |s| s.detail = "Dibuat".into());
        }
        done_i(inst, "venv");

        let pip = |step: &'static str, args: Vec<String>, inst: Arc<Mutex<Inst>>| {
            let mut a: Vec<String> = vec!["-m".into(), "pip".into(), "install".into(), "--progress-bar".into(), "off".into()];
            a.extend(args);
            let cb: Arc<dyn Fn(String) + Send + Sync> = Arc::new(move |l: String| {
                log_line(&inst, &l);
                if let Some(d) = pip_detail(&l) {
                    ist(&inst, step, |s| s.detail = d);
                }
            });
            (a, cb)
        };

        begin_i(inst, cur, "torch");
        let smi = try_run("nvidia-smi", &[]).await.unwrap_or_default();
        let idx = torch_index_for(&smi);
        ist(inst, "torch", |s| s.detail = idx.map(|i| format!("Memakai GPU NVIDIA ({})", i.rsplit('/').next().unwrap_or(""))).unwrap_or_else(|| "Versi CPU (tidak ada GPU NVIDIA)".into()));
        let mut targs: Vec<String> = vec!["torch".into(), "torchaudio".into()];
        if let Some(i) = idx {
            targs.extend(["--index-url".into(), i.to_string()]);
        }
        let (a, cb) = pip("torch", targs, inst.clone());
        exec(&vpy_s, &a, &env, cb, &mut cancel).await?;
        ist(inst, "torch", |s| s.detail = idx.map(|i| format!("GPU {}", i.rsplit('/').next().unwrap_or(""))).unwrap_or_else(|| "CPU".into()));
        done_i(inst, "torch");

        begin_i(inst, cur, "paket");
        let (a, cb) = pip("paket", ["f5-tts", "faster-whisper", "huggingface_hub", "soundfile"].iter().map(|s| s.to_string()).collect(), inst.clone());
        exec(&vpy_s, &a, &env, cb, &mut cancel).await?;
        done_i(inst, "paket");

        begin_i(inst, cur, "cek");
        let lines = Arc::new(Mutex::new(Vec::<String>::new()));
        let l2 = lines.clone();
        exec(&vpy_s, &[script.clone(), "check".into()], &env, Arc::new(move |l| l2.lock().unwrap().push(l)), &mut cancel).await?;
        let cuda = lines.lock().unwrap().iter().any(|l| l.contains("\"cuda\": true"));
        ist(inst, "cek", |s| s.detail = if cuda { "Siap · GPU CUDA aktif".into() } else { "Siap · berjalan di CPU (lebih lambat)".into() });
        done_i(inst, "cek");
        let _ = std::fs::write(root.join(".f5-ok"), chrono::Utc::now().to_rfc3339());
    } else {
        for k in ["python", "venv", "torch", "paket", "cek"] {
            ist(inst, k, |s| {
                s.state = "skip".into();
                s.detail = "Sudah terpasang".into();
            });
        }
    }

    let dl = |step: &'static str, inst: Arc<Mutex<Inst>>| -> Arc<dyn Fn(String) + Send + Sync> {
        Arc::new(move |l: String| {
            if let Some(m) = sidecar_log_line(&l) {
                log_line(&inst, &m);
            }
            let Ok(j) = serde_json::from_str::<Value>(&l) else { return };
            match j["phase"].as_str() {
                Some("unduh") => {
                    let (done, total) = (j["done"].as_f64().unwrap_or(0.0), j["total"].as_f64().unwrap_or(0.0));
                    ist(&inst, step, |s| {
                        s.pct = if total > 0.0 { Some(((done / total) * 100.0).round().min(100.0) as u32) } else { None };
                        s.detail = format!("{} · {:.0}{} MB", j["name"].as_str().unwrap_or(""), done / 1048576.0, if total > 0.0 { format!(" / {:.0}", total / 1048576.0) } else { String::new() });
                    });
                }
                Some("perbaiki") => {
                    ist(&inst, step, |s| s.detail = j["name"].as_str().unwrap_or("Memperbaiki otomatis…").to_string());
                }
                Some("gagal") => {
                    ist(&inst, step, |s| s.detail = j["error"].as_str().unwrap_or("").to_string());
                }
                _ => {}
            }
        })
    };
    let c = vcfg(st);
    let stt_model = or(&c["stt"]["distil"]["model"], "large-v3-turbo");
    begin_i(inst, cur, "model-stt");
    exec(&vpy_s, &[script.clone(), "prefetch".into(), "stt".into(), "--model".into(), stt_model.clone()], &env, dl("model-stt", inst.clone()), &mut cancel).await?;
    ist(inst, "model-stt", |s| {
        s.pct = Some(100);
        s.detail = format!("{stt_model} siap");
    });
    done_i(inst, "model-stt");

    begin_i(inst, cur, "model-tts");
    let preset = or(&c["tts"]["f5"]["preset"], "indof5");
    if preset == "custom" {
        ist(inst, "model-tts", |s| {
            s.state = "skip".into();
            s.detail = "Model kustom: memakai berkas milikmu".into();
        });
    } else {
        exec(&vpy_s, &[script.clone(), "prefetch".into(), "tts".into(), "--preset".into(), preset], &env, dl("model-tts", inst.clone()), &mut cancel).await?;
        ist(inst, "model-tts", |s| {
            s.pct = Some(100);
            s.detail = "Model siap".into();
        });
    }
    done_i(inst, "model-tts");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pilih_indeks_pytorch() {
        assert_eq!(torch_index_for("| NVIDIA-SMI 551.23   Driver Version: 551.23   CUDA Version: 12.4 |"), Some("https://download.pytorch.org/whl/cu124"));
        assert_eq!(torch_index_for("CUDA Version: 12.8"), Some("https://download.pytorch.org/whl/cu126"));
        assert_eq!(torch_index_for("CUDA Version: 12.1"), Some("https://download.pytorch.org/whl/cu121"));
        assert_eq!(torch_index_for("CUDA Version: 11.8"), None);
        assert_eq!(torch_index_for(""), None);
    }

    #[test]
    fn ringkas_keluaran_pip() {
        assert_eq!(pip_detail("Collecting f5-tts>=1.1").as_deref(), Some("Mengambil f5-tts"));
        let d = pip_detail("Downloading torch-2.5.1-cp312-cp312-win_amd64.whl (2.4 GB)").unwrap();
        assert!(d.starts_with("Mengunduh torch") && d.contains("2.4 GB"), "{d}");
        assert_eq!(pip_detail("Installing collected packages: a, b").as_deref(), Some("Memasang paket…"));
        assert_eq!(pip_detail("Successfully installed a-1 b-2").as_deref(), Some("Paket terpasang"));
        assert_eq!(pip_detail("   "), None);
        assert_eq!(pip_detail("sesuatu lain"), None);
    }

    #[test]
    fn model_distil_hanya_inggris() {
        assert!(english_only("distil-large-v3"));
        assert!(!english_only("large-v3-turbo"));
    }

    #[test]
    fn log_sidecar_jadi_kalimat_dan_progres_diabaikan() {
        assert_eq!(sidecar_log_line(r#"{"phase":"log","msg":"Mengunduh f5.pt: 10 / 100 MB"}"#).as_deref(), Some("Mengunduh f5.pt: 10 / 100 MB"));
        assert_eq!(sidecar_log_line(r#"{"phase":"gagal","error":"disk penuh"}"#).as_deref(), Some("GAGAL: disk penuh"));
        assert_eq!(sidecar_log_line(r#"{"phase":"unduh","name":"x","done":1,"total":2}"#), None, "progres per 0,25 dtk tidak boleh membanjiri log");
        assert_eq!(sidecar_log_line("  12%|#2        | 3/25 [00:01<00:02, 9.1it/s]"), None);
        assert!(sidecar_log_line("UserWarning: sesuatu dari pustaka").is_some());
        assert_eq!(sidecar_log_line("   "), None);
    }

    #[test]
    fn ring_log_tidak_menggandakan_baris_beruntun_dan_dibatasi() {
        let r = Mutex::new(VecDeque::new());
        push_ring(&r, "a".into());
        push_ring(&r, "a".into());
        assert_eq!(r.lock().unwrap().len(), 1);
        for i in 0..400 {
            push_ring(&r, format!("b{i}"));
        }
        assert_eq!(r.lock().unwrap().len(), 300);
    }

    #[test]
    fn query_stt_memakai_bawaan() {
        let c = json!({ "stt": { "lang": "id", "distil": { "model": "distil-large-v3" } } });
        assert_eq!(stt_query(&c, &[]), "model=distil-large-v3&lang=id&device=auto&compute=auto");
        assert!(stt_query(&c, &[("prompt", "Hai Neva.".into())]).ends_with("&prompt=Hai%20Neva."));
    }

    #[tokio::test]
    async fn python_sistem_versi_didukung_atau_tidak_ada() {
        if let Some(p) = find_system_python().await {
            assert!(["3.10", "3.11", "3.12", "3.13"].contains(&p.version.as_str()));
        }
    }
}
