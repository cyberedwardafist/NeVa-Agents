//! Klien MCP: sambungkan server MCP (stdio / HTTP) dan sediakan toolnya ke agen (port dari `server/mcp/manager.js`).
//! Protokol: JSON-RPC 2.0. stdio = satu pesan JSON per baris; HTTP = POST (balasan JSON atau aliran SSE).

use std::collections::HashMap;
use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use regex::Regex;
use serde_json::{json, Map, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::{oneshot, watch};

use crate::chatstream::wait_abort;
use crate::config::atomic_write;
use crate::engine::Bus;

const PROTOCOL: &str = "2025-03-26";

type Pending = Arc<Mutex<HashMap<u64, oneshot::Sender<Value>>>>;

#[allow(clippy::large_enum_variant)]
enum Kind {
    Stdio { stdin: tokio::sync::Mutex<ChildStdin>, child: tokio::sync::Mutex<Child> },
    Http { url: String, headers: Vec<(String, String)>, session: Mutex<Option<String>>, client: reqwest::Client },
}

pub struct Conn {
    kind: Kind,
    next: AtomicU64,
    pending: Pending,
}

fn rpc_error_message(e: &Value) -> String {
    e["message"].as_str().map(String::from).unwrap_or_else(|| e.to_string())
}

impl Conn {
    async fn send_line(&self, v: &Value) -> Result<(), String> {
        match &self.kind {
            Kind::Stdio { stdin, .. } => {
                let mut g = stdin.lock().await;
                let mut line = v.to_string();
                line.push('\n');
                g.write_all(line.as_bytes()).await.map_err(|e| e.to_string())?;
                g.flush().await.map_err(|e| e.to_string())
            }
            Kind::Http { .. } => Err("bukan stdio".into()),
        }
    }

    /// Kirim permintaan dan tunggu hasilnya (tanpa batas waktu; pemanggil membungkus dengan timeout).
    async fn request(&self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        let body = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        match &self.kind {
            Kind::Stdio { .. } => {
                let (tx, rx) = oneshot::channel();
                self.pending.lock().unwrap().insert(id, tx);
                if let Err(e) = self.send_line(&body).await {
                    self.pending.lock().unwrap().remove(&id);
                    return Err(e);
                }
                let msg = rx.await.map_err(|_| "Server MCP menutup sambungan.".to_string())?;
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
                let mut resp = rb.send().await.map_err(|e| format!("Gagal menghubungi server MCP: {e}"))?;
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
            Kind::Stdio { .. } => {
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
    }
}

/// Hentikan proses beserta turunannya. Windows: taskkill /T; Unix: seluruh grup proses (anak dijalankan dengan grup sendiri).
async fn kill_tree(pid: u32) {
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
        .unwrap_or_default()
}

fn write_config(dir: &Path, servers: &Map<String, Value>) -> std::io::Result<()> {
    atomic_write(&cfg_file(dir), &serde_json::to_string_pretty(&json!({ "servers": servers })).unwrap_or_default())
}

/// Terima format Claude Desktop/Cursor ({"mcpServers":{...}}) atau {name, command, args}.
pub fn normalize_input(obj: &Value) -> Result<Map<String, Value>, String> {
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
        out.insert(safe_name(&name), Value::Object(o));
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
            json!({
                "name": name, "config": cfg,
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
        let cfg = match read_config(dir).get(name) {
            Some(c) => c.clone(),
            None => return,
        };
        if cfg["disabled"].as_bool() == Some(true) {
            return;
        }
        self.disconnect(name).await;
        self.live.lock().unwrap().insert(name.to_string(), Entry { status: "menyambung".into(), error: None, tools: vec![], conn: None });
        self.changed(dir);
        // `slot` menyimpan sambungan yang sedang dibuka supaya prosesnya bisa dihentikan bila waktu habis (tidak menjadi yatim).
        let slot: Arc<Mutex<Option<Arc<Conn>>>> = Arc::new(Mutex::new(None));
        let res = tokio::time::timeout(Duration::from_secs(60), self.open(name, &cfg, slot.clone())).await;
        let out = match res {
            Ok(r) => r,
            Err(_) => {
                let stuck = slot.lock().unwrap().take();
                if let Some(c) = stuck {
                    c.close().await;
                }
                Err("Waktu habis saat menyambung (60 dtk). Untuk `npx`, unduhan pertama bisa lama.".to_string())
            }
        };
        {
            let mut live = self.live.lock().unwrap();
            match out {
                Ok((conn, tools)) => {
                    live.insert(name.to_string(), Entry { status: "siap".into(), error: None, tools, conn: Some(conn) });
                }
                Err(e) => {
                    live.insert(name.to_string(), Entry { status: "galat".into(), error: Some(e), tools: vec![], conn: None });
                }
            }
        }
        self.changed(dir);
    }

    async fn open(&self, name: &str, cfg: &Value, slot: Arc<Mutex<Option<Arc<Conn>>>>) -> Result<(Arc<Conn>, Vec<Value>), String> {
        let pending: Pending = Arc::new(Mutex::new(HashMap::new()));
        let conn = if let Some(url) = cfg["url"].as_str().filter(|u| !u.is_empty()) {
            let headers: Vec<(String, String)> = cfg["headers"].as_object().into_iter().flatten().map(|(k, v)| (k.clone(), v.as_str().unwrap_or("").to_string())).collect();
            Arc::new(Conn {
                kind: Kind::Http { url: url.to_string(), headers, session: Mutex::new(None), client: reqwest::Client::builder().user_agent("NeVaAgents").build().map_err(|e| e.to_string())? },
                next: AtomicU64::new(1),
                pending,
            })
        } else {
            let command = cfg["command"].as_str().unwrap_or("").to_string();
            let args: Vec<String> = cfg["args"].as_array().into_iter().flatten().map(|a| a.as_str().map(String::from).unwrap_or_else(|| a.to_string())).collect();
            // Di Windows, npx/npm/uvx dkk. adalah .cmd/.ps1: jalankan lewat cmd.exe.
            let mut cmd = if cfg!(windows) && !command.to_lowercase().ends_with(".exe") {
                let mut c = Command::new("cmd.exe");
                c.arg("/d").arg("/c").arg(&command).args(&args);
                c
            } else {
                let mut c = Command::new(&command);
                c.args(&args);
                c
            };
            for (k, v) in cfg["env"].as_object().into_iter().flatten() {
                cmd.env(k, v.as_str().unwrap_or(""));
            }
            if let Some(cwd) = cfg["cwd"].as_str().filter(|c| !c.is_empty()) {
                cmd.current_dir(cwd);
            }
            cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true);
            #[cfg(windows)]
            cmd.creation_flags(0x0800_0000);
            #[cfg(unix)]
            cmd.process_group(0);
            let mut child = cmd.spawn().map_err(|e| format!("Tidak bisa menjalankan \"{command}\": {e}"))?;
            let stdin = child.stdin.take().ok_or("stdin tidak tersedia")?;
            let stdout = child.stdout.take().ok_or("stdout tidak tersedia")?;
            let conn = Arc::new(Conn { kind: Kind::Stdio { stdin: tokio::sync::Mutex::new(stdin), child: tokio::sync::Mutex::new(child) }, next: AtomicU64::new(1), pending: pending.clone() });
            let live = self.live.clone();
            let bus = self.bus.clone();
            let nm = name.to_string();
            let c2 = conn.clone();
            let dir_cell = self.dir_cell();
            tokio::spawn(async move {
                let mut lines = BufReader::new(stdout).lines();
                while let Ok(Some(l)) = lines.next_line().await {
                    let Ok(v) = serde_json::from_str::<Value>(l.trim()) else { continue };
                    if v["method"].is_string() && !v["id"].is_null() {
                        // permintaan dari server (mis. ping): jawab kosong supaya tidak menggantung
                        let _ = c2.send_line(&json!({ "jsonrpc": "2.0", "id": v["id"], "result": {} })).await;
                    } else if let Some(id) = v["id"].as_u64() {
                        if let Some(tx) = pending.lock().unwrap().remove(&id) {
                            let _ = tx.send(v);
                        }
                    }
                }
                // stdout tertutup: server berhenti. Hanya tandai bila entri ini masih sambungan yang sama
                // (sambungan lama yang sudah diganti tidak boleh menandai sambungan baru "terputus").
                pending.lock().unwrap().clear();
                let changed = {
                    let mut g = live.lock().unwrap();
                    match g.get_mut(&nm) {
                        Some(e) if e.status == "siap" && e.conn.as_ref().map(|c| Arc::ptr_eq(c, &c2)).unwrap_or(false) => {
                            e.status = "terputus".into();
                            true
                        }
                        _ => false,
                    }
                };
                if changed {
                    let dir = dir_cell.lock().unwrap().clone();
                    if let Some(dir) = dir {
                        let _ = bus.send(("mcp".into(), Value::Array(status_of(&live, &dir))));
                    }
                }
            });
            conn
        };
        *slot.lock().unwrap() = Some(conn.clone());
        let init = conn
            .request("initialize", json!({ "protocolVersion": PROTOCOL, "capabilities": {}, "clientInfo": { "name": "neva-agents", "version": env!("CARGO_PKG_VERSION") } }))
            .await;
        if let Err(e) = init {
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

    pub async fn disconnect(&self, name: &str) {
        let e = self.live.lock().unwrap().remove(name);
        if let Some(Entry { conn: Some(c), .. }) = e {
            c.close().await;
        }
    }

    pub async fn connect_all(&self, dir: &Path) {
        let names: Vec<String> = read_config(dir).keys().cloned().collect();
        // Paralel seperti Node: satu server lambat (mis. npx mengunduh) tidak menahan yang lain.
        futures_util::future::join_all(names.iter().map(|n| self.connect(dir, n))).await;
    }

    pub async fn save_servers(&self, dir: &Path, incoming: Map<String, Value>) -> Result<Vec<String>, String> {
        let mut cur = read_config(dir);
        for (k, v) in &incoming {
            cur.insert(k.clone(), v.clone());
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
    pub async fn call(&self, server: &str, tool: &str, args: &Value, abort: &mut watch::Receiver<bool>) -> Result<(String, bool), String> {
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
        for c in res["content"].as_array().into_iter().flatten() {
            match c["type"].as_str() {
                Some("text") => parts.push(c["text"].as_str().unwrap_or("").to_string()),
                Some("image") => parts.push(format!("[gambar {}]", c["mimeType"].as_str().unwrap_or(""))),
                Some("resource") => parts.push(c["resource"]["text"].as_str().map(String::from).unwrap_or_else(|| format!("[resource {}]", c["resource"]["uri"].as_str().unwrap_or("")))),
                Some(other) => parts.push(format!("[{other}]")),
                None => {}
            }
        }
        if parts.is_empty() && !res["structuredContent"].is_null() {
            parts.push(res["structuredContent"].to_string());
        }
        let text = if parts.is_empty() { "(kosong)".to_string() } else { parts.join("\n") };
        Ok((text, res["isError"].as_bool() == Some(true)))
    }
}
