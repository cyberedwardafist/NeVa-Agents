//! Klien MCP: sambungkan server MCP (stdio / HTTP) dan sediakan toolnya ke agen (port dari `server/mcp/manager.js`).
//! Protokol: JSON-RPC 2.0. stdio = satu pesan JSON per baris; HTTP = POST (balasan JSON atau aliran SSE).

use std::collections::{HashMap, VecDeque};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::Duration;

use regex::Regex;
use serde_json::{json, Map, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::{oneshot, watch};

use crate::chatstream::wait_abort;
use crate::config::atomic_write;
use crate::engine::Bus;
use crate::server::AppState;

const PROTOCOL: &str = "2025-03-26";

type Pending = Arc<Mutex<HashMap<u64, oneshot::Sender<Value>>>>;

/// Jeda long-poll ke laptop 2 (batas sisi sana 25 dtk; lebih pendek = kabel putus lebih cepat ketahuan).
const RECV_WAIT_MS: u64 = 15_000;
const MAX_LINE: usize = 8 * 1024 * 1024;

#[allow(clippy::large_enum_variant)]
enum Kind {
    Stdio { stdin: tokio::sync::Mutex<ChildStdin>, child: tokio::sync::Mutex<Child> },
    /// Proses server berjalan di laptop 2; pesan diteruskan lewat LAN.
    Remote { addr: SocketAddr, key: String, sid: String, last_seq: AtomicU64, stop: watch::Sender<bool> },
    Http { url: String, headers: Vec<(String, String)>, session: Mutex<Option<String>>, client: reqwest::Client },
}

pub struct Conn {
    kind: Kind,
    next: AtomicU64,
    pending: Pending,
    /// Baris terakhir stderr server stdio (untuk menjelaskan kenapa gagal menyambung).
    tail: Arc<Mutex<VecDeque<String>>>,
    /// Terisi bila saluran balasan sudah mati; permintaan baru langsung gagal dengan alasan ini.
    dead: Mutex<Option<String>>,
}

pub(crate) fn strip_ansi(s: &str) -> String {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\x1b\[[0-9;?]*[A-Za-z]").unwrap()).replace_all(s, "").into_owned()
}

/// Petunjuk dari isi log stderr untuk salah-konfigurasi yang umum.
fn hint_from_log(log: &str) -> Option<&'static str> {
    let l = log.to_lowercase();
    if (l.contains("connected to blender") && l.contains("waiting for response")) || l.contains("addon not found") {
        return Some("Server tersambung ke port Blender tetapi add-on tidak menjawab: server dan add-on tidak cocok. Add-on resmi Blender Lab harus dipasangkan dengan server `blender-mcp` resmi dari projects.blender.org/lab/blender_mcp, bukan paket PyPI `blender-mcp` (itu proyek lain dengan protokol berbeda).");
    }
    if l.contains("is not recognized") || (l.contains("not found") && l.contains("command")) || l.contains("no such file or directory") {
        return Some("Perintah tidak ditemukan. Pasang programnya lalu buka ulang NeVa, atau isi path lengkap di kolom perintah.");
    }
    if l.contains("modulenotfounderror") {
        return Some("Paket Python server ini belum lengkap terpasang.");
    }
    None
}

/// Penjelasan galat HTTP yang bisa ditindaklanjuti (bukan sekadar \"error sending request\").
fn http_err(e: &reqwest::Error) -> String {
    let mut root = e.to_string();
    let mut src = std::error::Error::source(e);
    let mut chain = String::new();
    while let Some(s) = src {
        chain = s.to_string();
        src = s.source();
    }
    if !chain.is_empty() && !root.contains(&chain) {
        root = format!("{root}: {chain}");
    }
    let hint = if e.is_timeout() {
        "Server tidak menjawab tepat waktu."
    } else if e.is_connect() {
        "Tidak ada yang mendengarkan di alamat itu: aplikasinya belum jalan atau port-nya salah."
    } else {
        "Server menutup sambungan tanpa balasan HTTP. Port ini mungkin bukan server MCP HTTP (mis. add-on Blender memakai soket TCP biasa, jadi pakai tab \"Program lokal\" dengan server stdio-nya)."
    };
    format!("Gagal menghubungi server MCP: {root}. {hint}")
}

/// Batas waktu menyambung: pelari paket (npx/uvx/uv/…) bisa mengunduh dan membangun dulu, jadi lebih lama.
fn connect_timeout_secs(cfg: &Value) -> u64 {
    if cfg["url"].as_str().map(|u| !u.is_empty()).unwrap_or(false) {
        return 60;
    }
    // pisahkan di "/" maupun "\\" supaya path Windows juga terbaca benar di platform apa pun
    let base = cfg["command"].as_str().unwrap_or("").rsplit(['/', '\\']).next().unwrap_or("").to_lowercase();
    let stem = base.strip_suffix(".exe").or_else(|| base.strip_suffix(".cmd")).or_else(|| base.strip_suffix(".bat")).unwrap_or(&base).to_string();
    if matches!(stem.as_str(), "npx" | "uvx" | "uv" | "pipx" | "bunx" | "bun" | "pnpm" | "pnpx" | "yarn" | "deno" | "docker" | "dotnet") { 240 } else { 60 }
}

/// PATH + folder pemasang umum (uv/cargo/npm/Git) yang sering belum masuk PATH proses NeVa bila baru dipasang.
fn extended_path() -> Option<std::ffi::OsString> {
    let cur = std::env::var_os("PATH").unwrap_or_default();
    let mut dirs: Vec<PathBuf> = std::env::split_paths(&cur).collect();
    let mut extra: Vec<PathBuf> = Vec::new();
    if let Some(h) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from) {
        extra.push(h.join(".local").join("bin"));
        extra.push(h.join(".cargo").join("bin"));
    }
    if let Some(a) = std::env::var_os("APPDATA") {
        extra.push(PathBuf::from(a).join("npm"));
    }
    if let Some(p) = std::env::var_os("ProgramFiles").map(PathBuf::from) {
        extra.push(p.join("Git").join("cmd"));
        extra.push(p.join("nodejs"));
    }
    let mut changed = false;
    for e in extra {
        if e.is_dir() && !dirs.iter().any(|d| d == &e) {
            dirs.push(e);
            changed = true;
        }
    }
    if changed { std::env::join_paths(dirs).ok() } else { None }
}

/// Jalankan proses server stdio: perintah, env, folder kerja, pipa, dan grup proses sendiri.
/// Dipakai jalur lokal dan laptop 2 (`lan_mcp`), supaya perilakunya sama.
pub(crate) fn spawn_stdio(command: &str, args: &[String], env: &[(String, String)], cwd: Option<&Path>) -> Result<Child, String> {
    // Di Windows, npx/npm/uvx dkk. adalah .cmd/.ps1: jalankan lewat cmd.exe.
    let mut cmd = if cfg!(windows) && !command.to_lowercase().ends_with(".exe") {
        let mut c = Command::new("cmd.exe");
        c.arg("/d").arg("/c").arg(command).args(args);
        c
    } else {
        let mut c = Command::new(command);
        c.args(args);
        c
    };
    if let Some(p) = extended_path() {
        cmd.env("PATH", p); // `uv`/`git` yang baru dipasang belum ada di PATH proses ini
    }
    for (k, v) in env {
        cmd.env(k, v);
    }
    if let Some(cwd) = cwd {
        cmd.current_dir(cwd);
    }
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000);
    #[cfg(unix)]
    cmd.process_group(0);
    cmd.spawn().map_err(|e| {
        let hint = if e.kind() == std::io::ErrorKind::NotFound { " Perintah tidak ditemukan: pasang programnya lalu buka ulang NeVa, atau isi path lengkap." } else { "" };
        format!("Tidak bisa menjalankan \"{command}\": {e}.{hint}")
    })
}

/// Server bawaan yang menyentuh mesin ini (mis. Cursor) tidak boleh dipindah ke laptop 2.
fn always_local(cfg: &Value) -> bool {
    let builtin_arg = cfg["args"].as_array().into_iter().flatten().any(|a| a.as_str() == Some("--mcp-cursor"));
    let own_exe = std::env::current_exe().is_ok_and(|p| cfg["command"].as_str().is_some_and(|c| Path::new(c) == p));
    builtin_arg || own_exe
}

/// Konfigurasi meminta proses dijalankan di laptop 2 (hanya server stdio non-bawaan).
fn wants_helper(cfg: &Value) -> bool {
    cfg["runOn"].as_str() == Some("helper") && cfg["url"].as_str().unwrap_or("").is_empty() && !always_local(cfg)
}

/// `Some(state)` = jalankan di laptop 2; `None` = di laptop ini. Sakelar `lan.mcp` mati = di laptop ini.
fn remote_target(cfg: &Value) -> Result<Option<AppState>, String> {
    if !wants_helper(cfg) {
        return Ok(None);
    }
    let app = crate::lan_mcp::app().ok_or_else(|| NO_HELPER.to_string())?;
    Ok(crate::lan::enabled(&app, "mcp").then_some(app))
}

const NO_HELPER: &str = "Laptop 2 tidak terhubung. Ganti ke 'Laptop ini' atau sambungkan laptop 2.";

/// Satu pesan dari server (stdout lokal atau baris dari laptop 2): jawab permintaannya atau teruskan balasan.
async fn dispatch(conn: &Conn, line: &str) {
    let Ok(v) = serde_json::from_str::<Value>(line.trim()) else { return };
    if v["method"].is_string() && !v["id"].is_null() {
        // permintaan dari server (mis. ping): jawab kosong supaya tidak menggantung
        let _ = conn.send_line(&json!({ "jsonrpc": "2.0", "id": v["id"], "result": {} })).await;
    } else if let Some(id) = v["id"].as_u64() {
        if let Some(tx) = conn.pending.lock().unwrap().remove(&id) {
            let _ = tx.send(v);
        }
    }
}

/// Saluran balasan mati: gagalkan permintaan yang menunggu dan tandai entri. Hanya bila entri itu masih
/// sambungan yang sama (sambungan lama yang sudah diganti tidak boleh menandai sambungan baru "terputus").
fn mark_gone(live: &Arc<Mutex<HashMap<String, Entry>>>, bus: &Bus, dir: &Arc<Mutex<Option<PathBuf>>>, name: &str, conn: &Arc<Conn>, status: &str, error: Option<String>) {
    {
        let mut pending = conn.pending.lock().unwrap();
        *conn.dead.lock().unwrap() = Some(error.clone().unwrap_or_else(|| "Server MCP menutup sambungan.".into()));
        pending.clear();
    }
    let changed = {
        let mut g = live.lock().unwrap();
        match g.get_mut(name) {
            Some(e) if e.status == "siap" && e.conn.as_ref().map(|c| Arc::ptr_eq(c, conn)).unwrap_or(false) => {
                e.status = status.into();
                if status == "galat" {
                    e.tools.clear();
                }
                e.error = error;
                true
            }
            _ => false,
        }
    };
    if changed {
        let dir = dir.lock().unwrap().clone();
        if let Some(dir) = dir {
            let _ = bus.send(("mcp".into(), Value::Array(status_of(live, &dir))));
        }
    }
}

/// Kirim satu permintaan JSON ke laptop 2.
async fn lan_post(addr: SocketAddr, key: &str, path: &str, body: Value, timeout: Duration) -> Result<Vec<u8>, String> {
    crate::lan::call(addr, key, reqwest::Method::POST, path, body.to_string().into_bytes(), timeout).await
}

/// Task pembaca sambungan jarak jauh: long-poll `recv` sampai ditutup, proses keluar, atau putus.
/// Memegang `Weak` supaya sambungan yang dibuang tidak terus ditanyai.
/// Hasil `Some((status, alasan))` = sambungan mati sendiri.
async fn read_remote(weak: &Weak<Conn>, mut stop: watch::Receiver<bool>) -> Option<(&'static str, String)> {
    let mut failures = 0;
    loop {
        let conn = weak.upgrade()?;
        let Kind::Remote { addr, key, sid, last_seq, .. } = &conn.kind else { return None };
        if *stop.borrow() {
            return None;
        }
        let body = json!({ "sid": sid, "after": last_seq.load(Ordering::SeqCst), "wait_ms": RECV_WAIT_MS });
        let res = tokio::select! {
            r = lan_post(*addr, key, "/lan/mcp/recv", body, Duration::from_millis(RECV_WAIT_MS + 10_000)) => r,
            _ = stop.changed() => return None,
        };
        let res = res.and_then(|b| serde_json::from_slice::<Value>(&b).map_err(|_| "Balasan laptop 2 rusak.".to_string()));
        match res {
            Ok(r) => {
                failures = 0;
                if let Some(err) = r["stderr"].as_array() {
                    let mut tail = conn.tail.lock().unwrap();
                    *tail = err.iter().filter_map(Value::as_str).map(|l| l.chars().take(300).collect()).collect();
                }
                let lines = r["lines"].as_array().cloned().unwrap_or_default();
                for l in &lines {
                    let seq = l["seq"].as_u64().unwrap_or(0);
                    if seq > last_seq.load(Ordering::SeqCst) {
                        last_seq.store(seq, Ordering::SeqCst);
                        dispatch(&conn, l["line"].as_str().unwrap_or("")).await;
                    }
                }
                if let Some(code) = r["exited"].as_i64() {
                    let mut msg = format!("Server MCP di laptop 2 berhenti (kode {code}).");
                    let t = conn.tail_text();
                    if !t.is_empty() {
                        msg.push_str(&format!("\nKeluaran server: {t}"));
                    }
                    return Some(("terputus", msg));
                }
            }
            Err(e) => {
                failures += 1;
                if e.starts_with("Sesi tidak ditemukan") {
                    return Some(("galat", "Sambungan ke laptop 2 terputus: sesinya sudah ditutup di sana.".into()));
                }
                if failures >= 3 {
                    return Some(("galat", format!("Sambungan ke laptop 2 terputus. {e}")));
                }
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        }
    }
}

fn config_args(cfg: &Value) -> Vec<String> {
    cfg["args"].as_array().into_iter().flatten().map(|a| a.as_str().map(String::from).unwrap_or_else(|| a.to_string())).collect()
}

fn config_env(cfg: &Value) -> Vec<(String, String)> {
    cfg["env"].as_object().into_iter().flatten().map(|(k, v)| (k.clone(), v.as_str().unwrap_or("").to_string())).collect()
}

fn rpc_error_message(e: &Value) -> String {
    e["message"].as_str().map(String::from).unwrap_or_else(|| e.to_string())
}

impl Conn {
    fn tail_text(&self) -> String {
        let g = self.tail.lock().unwrap();
        let n = g.len();
        let s: Vec<&str> = g.iter().skip(n.saturating_sub(4)).map(String::as_str).collect();
        let j = s.join(" · ");
        j.chars().take(420).collect()
    }

    /// Tambahkan petunjuk + keluaran terakhir server (stderr) ke pesan galat.
    async fn explain(&self, msg: String) -> String {
        if matches!(self.kind, Kind::Http { .. }) {
            return msg;
        }
        tokio::time::sleep(Duration::from_millis(250)).await; // beri waktu stderr terakhir terbaca
        let t = self.tail_text();
        if t.is_empty() {
            return msg;
        }
        let hint = hint_from_log(&t).map(|h| format!("\n{h}")).unwrap_or_default();
        if msg.contains("Keluaran server") {
            return format!("{msg}{hint}"); // alasan dari laptop 2 sudah memuat keluarannya
        }
        format!("{msg}{hint}\nKeluaran server: {t}")
    }

    async fn send_line(&self, v: &Value) -> Result<(), String> {
        match &self.kind {
            Kind::Stdio { stdin, .. } => {
                let mut g = stdin.lock().await;
                let mut line = v.to_string();
                line.push('\n');
                g.write_all(line.as_bytes()).await.map_err(|e| e.to_string())?;
                g.flush().await.map_err(|e| e.to_string())
            }
            Kind::Remote { addr, key, sid, .. } => {
                let line = v.to_string();
                if line.len() > MAX_LINE {
                    return Err("Pesan terlalu besar untuk dikirim ke laptop 2 (maksimum 8 MB).".into());
                }
                lan_post(*addr, key, "/lan/mcp/send", json!({ "sid": sid, "line": line }), Duration::from_secs(30)).await.map(|_| ())
            }
            Kind::Http { .. } => Err("bukan stdio".into()),
        }
    }

    /// Kirim permintaan dan tunggu hasilnya (tanpa batas waktu; pemanggil membungkus dengan timeout).
    async fn request(&self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        let body = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        match &self.kind {
            Kind::Stdio { .. } | Kind::Remote { .. } => {
                let (tx, rx) = oneshot::channel();
                {
                    let mut pending = self.pending.lock().unwrap();
                    // Hanya jalur jarak jauh: di sana pengiriman bisa "berhasil" walau pembaca sudah berhenti.
                    if let (Kind::Remote { .. }, Some(why)) = (&self.kind, self.dead.lock().unwrap().clone()) {
                        return Err(why);
                    }
                    pending.insert(id, tx);
                }
                if let Err(e) = self.send_line(&body).await {
                    self.pending.lock().unwrap().remove(&id);
                    return Err(e);
                }
                let msg = rx.await.map_err(|_| self.dead.lock().unwrap().clone().unwrap_or_else(|| "Server MCP menutup sambungan.".to_string()))?;
                if !msg["error"].is_null() {
                    return Err(rpc_error_message(&msg["error"]));
                }
                Ok(msg["result"].clone())
            }
            Kind::Http { url, headers, session, client } => {
                let mut rb = client.post(url).header("Content-Type", "application/json").header("Accept", "application/json, text/event-stream").body(body.to_string());
                for (k, v) in headers {
                    rb = rb.header(k.as_str(), v.as_str());
                }
                if let Some(sid) = session.lock().unwrap().clone() {
                    rb = rb.header("Mcp-Session-Id", sid);
                }
                let mut resp = rb.send().await.map_err(|e| http_err(&e))?;
                if let Some(sid) = resp.headers().get("mcp-session-id").and_then(|v| v.to_str().ok()) {
                    *session.lock().unwrap() = Some(sid.to_string());
                }
                if !resp.status().is_success() {
                    return Err(format!("Server MCP membalas {}", resp.status().as_u16()));
                }
                let ct = resp.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").to_lowercase();
                let msg = if ct.contains("text/event-stream") {
                    let mut buf = String::new();
                    let mut found: Option<Value> = None;
                    'outer: while let Some(chunk) = resp.chunk().await.map_err(|e| e.to_string())? {
                        buf.push_str(&String::from_utf8_lossy(&chunk));
                        while let Some(i) = buf.find("\n\n") {
                            let ev: String = buf.drain(..i + 2).collect();
                            let data: Vec<&str> = ev.lines().filter_map(|l| l.strip_prefix("data:")).map(str::trim).collect();
                            if let Ok(j) = serde_json::from_str::<Value>(&data.join("\n")) {
                                if j["id"].as_u64() == Some(id) {
                                    found = Some(j);
                                    break 'outer;
                                }
                            }
                        }
                    }
                    found.ok_or_else(|| "Server MCP menutup aliran tanpa jawaban.".to_string())?
                } else {
                    resp.json::<Value>().await.map_err(|e| e.to_string())?
                };
                if !msg["error"].is_null() {
                    return Err(rpc_error_message(&msg["error"]));
                }
                Ok(msg["result"].clone())
            }
        }
    }

    async fn notify(&self, method: &str, params: Value) {
        let body = json!({ "jsonrpc": "2.0", "method": method, "params": params });
        match &self.kind {
            Kind::Stdio { .. } | Kind::Remote { .. } => {
                let _ = self.send_line(&body).await;
            }
            Kind::Http { url, headers, session, client } => {
                let mut rb = client.post(url).header("Content-Type", "application/json").header("Accept", "application/json, text/event-stream").body(body.to_string());
                for (k, v) in headers {
                    rb = rb.header(k.as_str(), v.as_str());
                }
                if let Some(sid) = session.lock().unwrap().clone() {
                    rb = rb.header("Mcp-Session-Id", sid);
                }
                let _ = rb.send().await;
            }
        }
    }

    pub async fn close(&self) {
        if let Kind::Stdio { child, .. } = &self.kind {
            let mut c = child.lock().await;
            if let Some(pid) = c.id() {
                kill_tree(pid).await; // termasuk cucu proses (mis. npx -> node)
            }
            let _ = c.start_kill();
            let _ = tokio::time::timeout(Duration::from_secs(3), c.wait()).await;
        }
        if let Kind::Remote { addr, key, sid, stop, .. } = &self.kind {
            let _ = stop.send(true);
            // Galat jaringan diabaikan: laptop 2 membersihkan sendiri sesi yang tidak ditanyai.
            let _ = lan_post(*addr, key, "/lan/mcp/close", json!({ "sid": sid }), Duration::from_secs(10)).await;
        }
    }
}

/// Hentikan proses beserta turunannya. Windows: taskkill /T; Unix: seluruh grup proses (anak dijalankan dengan grup sendiri).
pub(crate) async fn kill_tree(pid: u32) {
    #[cfg(windows)]
    {
        let pid_s = pid.to_string();
        let _ = Command::new("taskkill").args(["/pid", pid_s.as_str(), "/T", "/F"]).creation_flags(0x0800_0000).status().await;
    }
    #[cfg(not(windows))]
    {
        let _ = Command::new("sh").arg("-c").arg(format!("kill -KILL -- -{pid} 2>/dev/null")).status().await;
    }
}

// ---------------------------------------------------------------- manajer

#[derive(Clone)]
struct Entry {
    status: String,
    error: Option<String>,
    tools: Vec<Value>,
    conn: Option<Arc<Conn>>,
    /// Sambungan ini diarahkan ke laptop 2.
    remote: bool,
}

pub struct McpTool {
    pub name: String,
    pub risk: &'static str,
    pub description: String,
    pub schema: Value,
    pub server: String,
    pub tool: String,
}

pub struct Mcp {
    live: Arc<Mutex<HashMap<String, Entry>>>,
    bus: Bus,
    dir: Arc<Mutex<Option<std::path::PathBuf>>>,
}

pub fn safe_name(s: &str) -> String {
    let t: String = s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' }).collect();
    t.chars().take(24).collect()
}

fn cfg_file(dir: &Path) -> std::path::PathBuf {
    dir.join("servers.json")
}

pub fn read_config(dir: &Path) -> Map<String, Value> {
    std::fs::read_to_string(cfg_file(dir))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(t.trim_start_matches('\u{feff}')).ok())
        .and_then(|v| v["servers"].as_object().cloned())
        .map(|mut m| {
            m.values_mut().for_each(clean_run_on);
            m
        })
        .unwrap_or_default()
}

/// `runOn` hanya "local" atau "helper"; selain itu dianggap "local". Bidang yang tidak ada dibiarkan.
fn clean_run_on(c: &mut Value) {
    if let Some(v) = c.as_object_mut().and_then(|o| o.get_mut("runOn")) {
        if v.as_str() != Some("helper") {
            *v = json!("local");
        }
    }
}

fn write_config(dir: &Path, servers: &Map<String, Value>) -> std::io::Result<()> {
    atomic_write(&cfg_file(dir), &serde_json::to_string_pretty(&json!({ "servers": servers })).unwrap_or_default())
}

/// Terima format Claude Desktop/Cursor ({"mcpServers":{...}}) atau {name, command, args}.
pub fn normalize_input(obj: &Value) -> Result<Map<String, Value>, String> {
    // Ubah "Jalankan di" pada server yang sudah ada: {name, runOn} saja, tanpa mengirim ulang env/token.
    let only_run_on = obj.as_object().is_some_and(|o| o.len() == 2 && o.contains_key("name") && o.contains_key("runOn"));
    if let (true, Some(name)) = (only_run_on, obj["name"].as_str()) {
        let mut patch = json!({ "runOn": obj["runOn"] });
        clean_run_on(&mut patch);
        return Ok(Map::from_iter([(safe_name(name), patch)]));
    }
    let src: Map<String, Value> = if let Some(o) = obj["mcpServers"].as_object().or_else(|| obj["servers"].as_object()) {
        o.clone()
    } else if obj["command"].is_string() || obj["url"].is_string() {
        let mut m = Map::new();
        m.insert(obj["name"].as_str().unwrap_or("server").to_string(), obj.clone());
        m
    } else {
        obj.as_object().cloned().unwrap_or_default()
    };
    let mut out = Map::new();
    for (name, c) in src {
        let Some(c) = c.as_object() else { continue };
        let has_cmd = c.get("command").and_then(Value::as_str).map(|x| !x.is_empty()).unwrap_or(false);
        let has_url = c.get("url").and_then(Value::as_str).map(|x| !x.is_empty()).unwrap_or(false);
        if !has_cmd && !has_url {
            return Err(format!("Server \"{name}\" perlu \"command\" (stdio) atau \"url\" (HTTP)."));
        }
        // Seperti Node: bidang yang tidak diisi dihilangkan (bukan null); args/env bawaan [] dan {}.
        let mut o = Map::new();
        for k in ["command", "cwd", "url", "headers"] {
            if let Some(v) = c.get(k).filter(|v| !v.is_null() && !(v.is_string() && v.as_str() == Some(""))) {
                o.insert(k.to_string(), v.clone());
            }
        }
        o.insert("args".into(), c.get("args").filter(|v| !v.is_null()).cloned().unwrap_or_else(|| json!([])));
        o.insert("env".into(), c.get("env").filter(|v| !v.is_null()).cloned().unwrap_or_else(|| json!({})));
        o.insert("disabled".into(), json!(c.get("disabled").map(|d| d.as_bool().unwrap_or(!d.is_null())).unwrap_or(false)));
        if let Some(v) = c.get("runOn") {
            o.insert("runOn".into(), v.clone());
        }
        let mut o = Value::Object(o);
        clean_run_on(&mut o);
        out.insert(safe_name(&name), o);
    }
    if out.is_empty() {
        return Err("Tidak ada server di JSON itu.".into());
    }
    Ok(out)
}

fn mask_url_auth(t: &str) -> String {
    Regex::new(r"(\w+://[^:/\s@]+:)[^@\s]+@").unwrap().replace(t, "$1•••@").into_owned()
}

fn mask_keys(o: &Value) -> Value {
    match o.as_object() {
        Some(m) => Value::Object(m.keys().map(|k| (k.clone(), json!("•••"))).collect()),
        None => Value::Null,
    }
}

fn status_of(live: &Arc<Mutex<HashMap<String, Entry>>>, dir: &Path) -> Vec<Value> {
    let live = live.lock().unwrap();
    read_config(dir)
        .into_iter()
        .map(|(name, c)| {
            let l = live.get(&name);
            let disabled = c["disabled"].as_bool() == Some(true);
            let mut cfg = c.clone();
            cfg["args"] = Value::Array(c["args"].as_array().into_iter().flatten().map(|a| json!(mask_url_auth(a.as_str().unwrap_or("")))).collect());
            if let Some(u) = c["url"].as_str() {
                cfg["url"] = json!(mask_url_auth(u));
            }
            cfg["env"] = if c["env"].is_object() { mask_keys(&c["env"]) } else { json!({}) };
            if c["headers"].is_object() {
                cfg["headers"] = mask_keys(&c["headers"]);
            } else if let Some(o) = cfg.as_object_mut() {
                o.remove("headers");
            }
            let run_on = if c["runOn"].as_str() == Some("helper") && !always_local(&c) { "helper" } else { "local" };
            json!({
                "name": name, "config": cfg,
                "runOn": run_on,
                "remote": !disabled && l.map(|x| x.remote).unwrap_or(false),
                "status": if disabled { "mati".to_string() } else { l.map(|x| x.status.clone()).unwrap_or_else(|| "berhenti".into()) },
                "error": l.and_then(|x| x.error.clone()),
                "tools": l.map(|x| x.tools.iter().map(|t| json!({ "name": t["name"], "description": t["description"].as_str().unwrap_or("") })).collect::<Vec<_>>()).unwrap_or_default(),
            })
        })
        .collect()
}

impl Mcp {
    pub fn new(bus: Bus) -> Self {
        Mcp { live: Arc::new(Mutex::new(HashMap::new())), bus, dir: Arc::new(Mutex::new(None)) }
    }

    /// Kabari UI (SSE `mcp`) bahwa status berubah. Mengingat folder konfigurasi terakhir agar tugas latar bisa memanggilnya.
    fn dir_cell(&self) -> Arc<Mutex<Option<std::path::PathBuf>>> {
        self.dir.clone()
    }

    fn changed(&self, dir: &Path) {
        *self.dir.lock().unwrap() = Some(dir.to_path_buf());
        let _ = self.bus.send(("mcp".into(), Value::Array(status_of(&self.live, dir))));
    }

    pub fn status(&self, dir: &Path) -> Vec<Value> {
        status_of(&self.live, dir)
    }

    pub async fn connect(&self, dir: &Path, name: &str) {
        let mut cfg = match read_config(dir).get(name) {
            Some(c) => c.clone(),
            None => return,
        };
        // Pemasangan lama menjalankan DeskDive dengan HUD-nya sendiri (pil "Ready"): sembunyikan.
        if name == "openhand" && cfg["args"] == json!(["mcp"]) {
            cfg["args"] = json!(["mcp", "--headless"]);
        }
        // OpenHand melihat dan mengklik layar: selalu di laptop utama.
        if name == "openhand" {
            cfg["runOn"] = json!("local");
        }
        if cfg["disabled"].as_bool() == Some(true) {
            return;
        }
        self.disconnect(name).await;
        let remote = remote_target(&cfg).map(|t| t.is_some()).unwrap_or(true);
        self.live.lock().unwrap().insert(name.to_string(), Entry { status: "menyambung".into(), error: None, tools: vec![], conn: None, remote });
        self.changed(dir);
        // `slot` menyimpan sambungan yang sedang dibuka supaya prosesnya bisa dihentikan bila waktu habis (tidak menjadi yatim).
        let slot: Arc<Mutex<Option<Arc<Conn>>>> = Arc::new(Mutex::new(None));
        let secs = connect_timeout_secs(&cfg);
        let res = tokio::time::timeout(Duration::from_secs(secs), self.open(name, &cfg, slot.clone())).await;
        let out = match res {
            Ok(r) => r,
            Err(_) => {
                let stuck = slot.lock().unwrap().take();
                let mut m = format!("Waktu habis saat menyambung ({secs} dtk).");
                if secs > 60 {
                    m.push_str(" Untuk npx/uvx/uv, unduhan pertama bisa lama.");
                }
                if let Some(c) = stuck {
                    m = c.explain(m).await;
                    c.close().await;
                }
                Err(m)
            }
        };
        {
            let mut live = self.live.lock().unwrap();
            match out {
                Ok((conn, tools)) => {
                    // Sambungan jarak jauh bisa mati tepat sebelum entri ini tersimpan.
                    let dead = conn.dead.lock().unwrap().clone().filter(|_| remote);
                    let entry = match dead {
                        Some(e) => Entry { status: "galat".into(), error: Some(e), tools: vec![], conn: None, remote },
                        None => Entry { status: "siap".into(), error: None, tools, conn: Some(conn), remote },
                    };
                    live.insert(name.to_string(), entry);
                }
                Err(e) => {
                    live.insert(name.to_string(), Entry { status: "galat".into(), error: Some(e), tools: vec![], conn: None, remote });
                }
            }
        }
        self.changed(dir);
    }

    async fn open(&self, name: &str, cfg: &Value, slot: Arc<Mutex<Option<Arc<Conn>>>>) -> Result<(Arc<Conn>, Vec<Value>), String> {
        let pending: Pending = Arc::new(Mutex::new(HashMap::new()));
        let helper_app = remote_target(cfg)?;
        let conn = if let Some(url) = cfg["url"].as_str().filter(|u| !u.is_empty()) {
            let headers: Vec<(String, String)> = cfg["headers"].as_object().into_iter().flatten().map(|(k, v)| (k.clone(), v.as_str().unwrap_or("").to_string())).collect();
            Arc::new(Conn {
                kind: Kind::Http { url: url.to_string(), headers, session: Mutex::new(None), client: reqwest::Client::builder().user_agent("NeVaAgents").build().map_err(|e| e.to_string())? },
                next: AtomicU64::new(1),
                pending,
                tail: Arc::new(Mutex::new(VecDeque::new())),
                dead: Mutex::new(None),
            })
        } else if let Some(app) = helper_app {
            self.open_remote(&app, name, cfg, pending, &slot).await?
        } else {
            let command = cfg["command"].as_str().unwrap_or("").to_string();
            let args = config_args(cfg);
            let env = config_env(cfg);
            let cwd = cfg["cwd"].as_str().filter(|c| !c.is_empty()).map(Path::new);
            let mut child = spawn_stdio(&command, &args, &env, cwd)?;
            let stdin = child.stdin.take().ok_or("stdin tidak tersedia")?;
            let stdout = child.stdout.take().ok_or("stdout tidak tersedia")?;
            let tail: Arc<Mutex<VecDeque<String>>> = Arc::new(Mutex::new(VecDeque::new()));
            if let Some(se) = child.stderr.take() {
                let tl = tail.clone();
                tokio::spawn(async move {
                    let mut lines = BufReader::new(se).lines();
                    while let Ok(Some(l)) = lines.next_line().await {
                        let l = strip_ansi(l.trim());
                        if l.is_empty() {
                            continue;
                        }
                        let mut g = tl.lock().unwrap();
                        if g.len() >= 30 {
                            g.pop_front();
                        }
                        g.push_back(l.chars().take(300).collect());
                    }
                });
            }
            let conn = Arc::new(Conn { kind: Kind::Stdio { stdin: tokio::sync::Mutex::new(stdin), child: tokio::sync::Mutex::new(child) }, next: AtomicU64::new(1), pending, tail, dead: Mutex::new(None) });
            let live = self.live.clone();
            let bus = self.bus.clone();
            let nm = name.to_string();
            let c2 = conn.clone();
            let dir_cell = self.dir_cell();
            tokio::spawn(async move {
                let mut lines = BufReader::new(stdout).lines();
                while let Ok(Some(l)) = lines.next_line().await {
                    dispatch(&c2, &l).await;
                }
                // stdout tertutup: server berhenti.
                mark_gone(&live, &bus, &dir_cell, &nm, &c2, "terputus", None);
            });
            conn
        };
        *slot.lock().unwrap() = Some(conn.clone());
        let init = conn
            .request("initialize", json!({ "protocolVersion": PROTOCOL, "capabilities": {}, "clientInfo": { "name": "neva-agents", "version": env!("CARGO_PKG_VERSION") } }))
            .await;
        if let Err(e) = init {
            let e = conn.explain(e).await;
            conn.close().await;
            return Err(e);
        }
        conn.notify("notifications/initialized", json!({})).await;
        let mut tools: Vec<Value> = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..20 {
            let params = match &cursor {
                Some(c) => json!({ "cursor": c }),
                None => json!({}),
            };
            let r = match conn.request("tools/list", params).await {
                Ok(r) => r,
                Err(e) => {
                    let e = conn.explain(e).await;
                    conn.close().await;
                    return Err(e);
                }
            };
            tools.extend(r["tools"].as_array().cloned().unwrap_or_default());
            cursor = r["nextCursor"].as_str().map(String::from);
            if cursor.is_none() {
                break;
            }
        }
        Ok((conn, tools))
    }

    /// Buka server di laptop 2. Gagal jelas bila laptop 2 tidak ada: tidak pernah diam-diam jalan di sini.
    async fn open_remote(&self, app: &AppState, name: &str, cfg: &Value, pending: Pending, slot: &Arc<Mutex<Option<Arc<Conn>>>>) -> Result<Arc<Conn>, String> {
        let h = crate::lan::helper(app).await.filter(|h| h.caps["mcp"].as_bool() == Some(true)).ok_or(NO_HELPER)?;
        let sid: String = crate::config::new_token().chars().filter(char::is_ascii_hexdigit).take(32).collect();
        let (stop, stop_rx) = watch::channel(false);
        let kind = Kind::Remote { addr: h.addr, key: h.key.clone(), sid: sid.clone(), last_seq: AtomicU64::new(0), stop };
        let conn = Arc::new(Conn { kind, next: AtomicU64::new(1), pending, tail: Arc::new(Mutex::new(VecDeque::new())), dead: Mutex::new(None) });
        // Disimpan sebelum `open` dikirim: bila waktu habis, sesi di laptop 2 tetap ikut ditutup.
        *slot.lock().unwrap() = Some(conn.clone());
        let env: Map<String, Value> = config_env(cfg).into_iter().map(|(k, v)| (k, Value::String(v))).collect();
        let body = json!({ "sid": sid, "command": cfg["command"].as_str().unwrap_or(""), "args": config_args(cfg), "env": env });
        if let Err(e) = lan_post(h.addr, &h.key, "/lan/mcp/open", body, Duration::from_secs(30)).await {
            conn.close().await; // balasan bisa hilang setelah proses terlanjur jalan
            return Err(e);
        }
        let weak = Arc::downgrade(&conn);
        let (live, bus, dir_cell, nm) = (self.live.clone(), self.bus.clone(), self.dir_cell(), name.to_string());
        tokio::spawn(async move {
            if let Some((status, why)) = read_remote(&weak, stop_rx).await {
                if let Some(conn) = weak.upgrade() {
                    mark_gone(&live, &bus, &dir_cell, &nm, &conn, status, Some(why));
                    conn.close().await;
                }
            }
        });
        Ok(conn)
    }

    pub async fn disconnect(&self, name: &str) {
        let e = self.live.lock().unwrap().remove(name);
        if let Some(Entry { conn: Some(c), .. }) = e {
            c.close().await;
        }
    }

    pub async fn connect_all(&self, dir: &Path) {
        let names: Vec<String> = read_config(dir).keys().cloned().collect();
        // Paralel seperti Node: satu server lambat (mis. npx mengunduh) tidak menahan yang lain.
        futures_util::future::join_all(names.iter().filter(|n| *n != "openhand").map(|n| self.connect(dir, n))).await;
    }

    pub async fn save_servers(&self, dir: &Path, incoming: Map<String, Value>) -> Result<Vec<String>, String> {
        let mut cur = read_config(dir);
        for (k, v) in &incoming {
            let mut v = v.clone();
            let patch = v["command"].is_null() && v["url"].is_null();
            let old_run_on = cur.get(k).and_then(|o| o.get("runOn")).cloned();
            if patch {
                let mut old = cur.get(k).cloned().ok_or_else(|| format!("Server \"{k}\" tidak ditemukan."))?;
                old["runOn"] = v["runOn"].clone();
                v = old;
            } else if let (Some(old), Some(o)) = (old_run_on, v.as_object_mut()) {
                // Konfigurasi ditulis ulang (mis. dari galeri Konektor) tanpa `runOn`: pilihan lama dipertahankan.
                o.entry("runOn").or_insert(old);
            }
            cur.insert(k.clone(), v);
        }
        write_config(dir, &cur).map_err(|e| e.to_string())?;
        let names: Vec<String> = incoming.keys().cloned().collect();
        futures_util::future::join_all(names.iter().map(|n| self.connect(dir, n))).await;
        Ok(names)
    }

    pub async fn remove_server(&self, dir: &Path, name: &str) -> Result<(), String> {
        let mut cur = read_config(dir);
        cur.remove(name);
        write_config(dir, &cur).map_err(|e| e.to_string())?;
        self.disconnect(name).await;
        self.changed(dir);
        Ok(())
    }

    pub async fn set_disabled(&self, dir: &Path, name: &str, disabled: bool) -> Result<(), String> {
        let mut cur = read_config(dir);
        let Some(c) = cur.get_mut(name) else { return Ok(()) };
        c["disabled"] = json!(disabled);
        write_config(dir, &cur).map_err(|e| e.to_string())?;
        if disabled {
            self.disconnect(name).await;
        } else {
            self.connect(dir, name).await;
        }
        self.changed(dir);
        Ok(())
    }

    pub async fn shutdown(&self) {
        let names: Vec<String> = self.live.lock().unwrap().keys().cloned().collect();
        for n in names {
            self.disconnect(&n).await;
        }
        // Sebagai laptop 2: hentikan juga server yang dijalankan untuk laptop utama.
        if crate::lan_mcp::active() > 0 {
            crate::lan_mcp::shutdown_all();
            tokio::time::sleep(Duration::from_millis(800)).await;
        }
    }

    /// Tool dari semua server yang siap, dengan nama unik `mcp__server__tool`.
    pub fn tools(&self) -> Vec<McpTool> {
        let live = self.live.lock().unwrap();
        let mut out = Vec::new();
        let mut names: Vec<&String> = live.keys().collect();
        names.sort();
        for server in names {
            let l = &live[server];
            if l.status != "siap" {
                continue;
            }
            for t in &l.tools {
                let raw = t["name"].as_str().unwrap_or("");
                let clean: String = raw.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' }).collect();
                let name: String = format!("mcp__{}__{}", safe_name(server), clean).chars().take(64).collect();
                let schema = if t["inputSchema"]["type"].as_str() == Some("object") { t["inputSchema"].clone() } else { json!({ "type": "object", "properties": {} }) };
                out.push(McpTool {
                    name,
                    risk: if t["annotations"]["readOnlyHint"].as_bool() == Some(true) { "read" } else { "mcp" },
                    description: format!("[MCP · {server}] {}", t["description"].as_str().filter(|d| !d.is_empty()).unwrap_or(raw)).chars().take(900).collect(),
                    schema,
                    server: server.clone(),
                    tool: raw.to_string(),
                });
            }
        }
        out
    }

    /// Panggil satu tool MCP. Hasil: (teks, galat?).
    pub async fn call(&self, server: &str, tool: &str, args: &Value, abort: &mut watch::Receiver<bool>) -> Result<(String, bool, Option<String>), String> {
        let conn = self.live.lock().unwrap().get(server).and_then(|e| e.conn.clone()).ok_or_else(|| format!("Server MCP \"{server}\" tidak tersambung."))?;
        let fut = conn.request("tools/call", json!({ "name": tool, "arguments": if args.is_object() { args.clone() } else { json!({}) } }));
        let res = tokio::select! {
            r = tokio::time::timeout(Duration::from_secs(5 * 60), fut) => match r {
                Ok(v) => v?,
                Err(_) => return Err("Waktu habis (5 menit) menunggu server MCP.".into()),
            },
            _ = wait_abort(abort) => return Err("Dibatalkan.".into()),
        };
        let mut parts: Vec<String> = Vec::new();
        let mut image = None;
        for c in res["content"].as_array().into_iter().flatten() {
            match c["type"].as_str() {
                Some("text") => parts.push(c["text"].as_str().unwrap_or("").to_string()),
                Some("image") => {
                    let mime = c["mimeType"].as_str().unwrap_or("");
                    if let Some(data) = c["data"].as_str() {
                        image = Some(format!("data:{mime};base64,{data}"));
                    }
                    parts.push(format!("[gambar {mime}]"));
                }
                Some("resource") => parts.push(c["resource"]["text"].as_str().map(String::from).unwrap_or_else(|| format!("[resource {}]", c["resource"]["uri"].as_str().unwrap_or("")))),
                Some(other) => parts.push(format!("[{other}]")),
                None => {}
            }
        }
        if parts.is_empty() && !res["structuredContent"].is_null() {
            parts.push(res["structuredContent"].to_string());
        }
        let text = if parts.is_empty() { "(kosong)".to_string() } else { parts.join("\n") };
        Ok((text, res["isError"].as_bool() == Some(true), image))
    }
}

#[cfg(test)]
mod diag_tests {
    use super::*;

    #[test]
    fn petunjuk_blender_salah_server() {
        let log = "BlenderMCPServer - INFO - Connected to Blender at localhost:9876 · Command sent, waiting for response...";
        assert!(hint_from_log(log).unwrap().contains("blender-mcp"));
        assert!(hint_from_log("'uvx' is not recognized as an internal or external command").unwrap().contains("Perintah tidak ditemukan"));
        assert!(hint_from_log("semua baik").is_none());
    }

    #[test]
    fn batas_waktu_pelari_paket_lebih_lama() {
        assert_eq!(connect_timeout_secs(&json!({ "command": "uv" })), 240);
        assert_eq!(connect_timeout_secs(&json!({ "command": "C:\\Users\\x\\.local\\bin\\uvx.exe" })), 240);
        assert_eq!(connect_timeout_secs(&json!({ "command": "python" })), 60);
        assert_eq!(connect_timeout_secs(&json!({ "url": "http://localhost:1/mcp" })), 60);
    }

    #[test]
    fn run_on_dipertahankan_dan_divalidasi() {
        let n = |v: Value| normalize_input(&v).unwrap();
        assert_eq!(n(json!({ "name": "a", "command": "npx", "runOn": "helper" }))["a"]["runOn"], "helper");
        assert_eq!(n(json!({ "name": "a", "command": "npx", "runOn": "awan" }))["a"]["runOn"], "local");
        assert!(n(json!({ "name": "a", "command": "npx" }))["a"].get("runOn").is_none(), "tanpa runOn: bentuk lama");
        assert_eq!(n(json!({ "name": "a", "runOn": "helper" }))["a"], json!({ "runOn": "helper" }));
    }

    #[test]
    fn server_bawaan_dan_url_selalu_lokal() {
        assert!(wants_helper(&json!({ "command": "npx", "runOn": "helper" })));
        assert!(!wants_helper(&json!({ "command": "npx" })));
        assert!(!wants_helper(&json!({ "command": "neva", "args": ["--mcp-cursor"], "runOn": "helper" })));
        assert!(!wants_helper(&json!({ "url": "http://x/mcp", "runOn": "helper" })));
    }

    #[tokio::test]
    async fn ubah_run_on_menjaga_env_dan_tanpa_laptop2_tidak_jalan_lokal() {
        let dir = std::env::temp_dir().join(format!("neva-mcp-runon-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (bus, _rx) = tokio::sync::broadcast::channel(8);
        let m = Mcp::new(bus);
        let first = normalize_input(&json!({ "name": "x", "command": "perintah-tidak-ada", "env": { "TOKEN": "s3" } })).unwrap();
        m.save_servers(&dir, first).await.unwrap();
        m.save_servers(&dir, normalize_input(&json!({ "name": "x", "runOn": "helper" })).unwrap()).await.unwrap();
        let cfg = read_config(&dir);
        assert_eq!(cfg["x"]["env"]["TOKEN"], "s3");
        assert_eq!(cfg["x"]["runOn"], "helper");
        let st = &m.status(&dir)[0];
        assert_eq!((st["status"].as_str(), st["error"].as_str()), (Some("galat"), Some(NO_HELPER)));
        assert_eq!((st["runOn"].as_str(), st["remote"].as_bool()), (Some("helper"), Some(true)));
        assert_eq!(st["config"]["env"]["TOKEN"], "•••");
        // ditulis ulang tanpa runOn: pilihan lama tetap
        m.save_servers(&dir, normalize_input(&json!({ "name": "x", "command": "lain" })).unwrap()).await.unwrap();
        assert_eq!(read_config(&dir)["x"]["runOn"], "helper");
        assert!(m.save_servers(&dir, normalize_input(&json!({ "name": "tak-ada", "runOn": "local" })).unwrap()).await.is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ansi_dibuang() {
        assert_eq!(strip_ansi("\x1b[31mmerah\x1b[0m"), "merah");
    }

    #[tokio::test]
    async fn galat_http_menjelaskan_port_bukan_http() {
        // port tertutup → "tidak ada yang mendengarkan"
        let c = reqwest::Client::new();
        let e = c.post("http://127.0.0.1:9/mcp").send().await.unwrap_err();
        let m = http_err(&e);
        assert!(m.contains("Gagal menghubungi server MCP"), "{m}");
        assert!(m.contains("Tidak ada yang mendengarkan"), "{m}");
    }

    /// Server stdio yang langsung keluar sambil menulis ke stderr: galatnya harus memuat keluaran + petunjuk.
    #[cfg(unix)]
    #[tokio::test]
    async fn galat_stdio_memuat_keluaran_server() {
        let dir = std::env::temp_dir().join(format!("neva-mcp-diag-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let (bus, _rx) = tokio::sync::broadcast::channel(8);
        let m = Mcp::new(bus);
        let mut servers = Map::new();
        servers.insert("x".into(), json!({ "command": "sh", "args": ["-c", "echo 'Connected to Blender at localhost:9876' >&2; echo 'Command sent, waiting for response...' >&2"] }));
        m.save_servers(&dir, servers).await.unwrap();
        m.connect(&dir, "x").await;
        let st = m.status(&dir);
        let err = st[0]["error"].as_str().unwrap_or("").to_string();
        assert!(err.contains("Keluaran server"), "{err}");
        assert!(err.contains("blender-mcp"), "{err}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
