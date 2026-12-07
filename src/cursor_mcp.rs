//! Server MCP bawaan NeVa untuk Cursor (stdio), port dari `server/mcp/servers/cursor.mjs`.
//! Dijalankan sebagai `neva-agents --mcp-cursor` oleh klien MCP NeVa (konfigurasi dari katalog aplikasi "cursor").
//!   cursor_open  : buka folder/berkas di editor Cursor (bisa ke baris tertentu)
//!   cursor_agent : serahkan tugas ke agen Cursor (CLI `cursor-agent`, non-interaktif)
//! Lokasi perintah bisa diisi lewat env CURSOR_COMMAND / CURSOR_AGENT_COMMAND; kosong = cari otomatis.
//!
//! PENTING: stdout adalah protokol (JSON-RPC, satu pesan per baris). Mode ini tidak boleh mencetak apa pun
//! selain pesan protokol ke stdout, dan tidak membuka jendela. Log hanya ke stderr.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;

const SUPPORTED: [&str; 4] = ["2025-06-18", "2025-03-26", "2024-11-05", "2024-10-07"];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Editor,
    Agent,
}

// ---------------------------------------------------------------- pencarian perintah Cursor

/// Cari `name` di PATH (di Windows memakai PATHEXT, bawaan `.EXE;.CMD`, dan nama diberi akhiran huruf kecil seperti Node).
fn which_on_path(name: &str, env: &dyn Fn(&str) -> Option<String>, win: bool) -> Option<PathBuf> {
    let exts: Vec<String> = if win { env("PATHEXT").unwrap_or_else(|| ".EXE;.CMD".into()).split(';').map(|e| e.to_lowercase()).collect() } else { vec![String::new()] };
    let path = env("PATH").unwrap_or_default();
    let sep = if win { ';' } else { ':' };
    for dir in path.split(sep) {
        if dir.is_empty() {
            continue;
        }
        for e in &exts {
            let f = Path::new(dir).join(format!("{name}{e}"));
            if f.is_file() {
                return Some(f);
            }
        }
    }
    None
}

/// Cari perintah Cursor. `env` dibaca lewat fungsi supaya bisa diuji. Urutan sama dengan Node:
/// env kustom → PATH → lokasi pemasangan umum per OS.
pub fn find_cursor(kind: Kind, env: &dyn Fn(&str) -> Option<String>, win: bool, mac: bool) -> Option<PathBuf> {
    let custom = env(if kind == Kind::Editor { "CURSOR_COMMAND" } else { "CURSOR_AGENT_COMMAND" });
    if let Some(c) = custom.filter(|c| !c.is_empty()) {
        if Path::new(&c).exists() {
            return Some(PathBuf::from(c));
        }
    }
    let names: &[&str] = if kind == Kind::Editor { &["cursor"] } else { &["cursor-agent", "agent"] };
    for n in names {
        if let Some(f) = which_on_path(n, env, win) {
            return Some(f);
        }
    }
    let home = PathBuf::from(env("HOME").or_else(|| env("USERPROFILE")).unwrap_or_default());
    let mut c: Vec<PathBuf> = Vec::new();
    if win {
        let la = PathBuf::from(env("LOCALAPPDATA").unwrap_or_default());
        if kind == Kind::Editor {
            c.push(la.join("Programs").join("cursor").join("resources").join("app").join("bin").join("cursor.cmd"));
            c.push(la.join("Programs").join("Cursor").join("resources").join("app").join("bin").join("cursor.cmd"));
        } else {
            c.push(la.join("cursor-agent").join("cursor-agent.cmd"));
            c.push(home.join(".local").join("bin").join("cursor-agent.exe"));
        }
    } else if mac {
        c.push(if kind == Kind::Editor { PathBuf::from("/Applications/Cursor.app/Contents/Resources/app/bin/cursor") } else { home.join(".local").join("bin").join("cursor-agent") });
    } else {
        c.push(home.join(".local").join("bin").join(if kind == Kind::Editor { "cursor" } else { "cursor-agent" }));
        c.push(PathBuf::from("/usr/bin/cursor"));
    }
    c.into_iter().find(|f| f.exists())
}

fn find_here(kind: Kind) -> Option<PathBuf> {
    find_cursor(kind, &|k| std::env::var(k).ok(), cfg!(windows), cfg!(target_os = "macos"))
}

// ---------------------------------------------------------------- menjalankan perintah

pub struct RunOut {
    pub code: Option<i32>,
    pub out: String,
    pub timed_out: bool,
}

fn is_cmd_script(bin: &Path) -> bool {
    let l = bin.to_string_lossy().to_lowercase();
    l.ends_with(".cmd") || l.ends_with(".bat")
}

/// Kutip satu argumen untuk `cmd.exe /c` (skrip .cmd/.bat). Di dalam tanda kutip, `& | < > ^` tidak aktif, jadi
/// satu-satunya cara lolos adalah `"` dan `%`: keduanya dinetralkan (`"`→`'`, `%`→`％`) dan baris baru jadi spasi.
/// Node meneruskan argumen mentah ke cmd (rawan injeksi perintah lewat teks prompt); ini sengaja lebih ketat.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn cmd_quote_arg(a: &str) -> String {
    let clean: String = a.chars().map(|c| match c {
        '"' => '\'',
        '%' => '％',
        '\r' | '\n' => ' ',
        c => c,
    }).collect();
    format!("\"{clean}\"")
}

fn trim_tail(s: &mut String) {
    if s.len() > 200_000 {
        let mut cut = s.len() - 100_000;
        while !s.is_char_boundary(cut) {
            cut += 1;
        }
        *s = s[cut..].to_string();
    }
}

async fn pump(mut r: impl AsyncRead + Unpin, out: Arc<Mutex<String>>) {
    let mut buf = vec![0u8; 8192];
    loop {
        let n = match r.read(&mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        let mut g = out.lock().unwrap();
        g.push_str(&String::from_utf8_lossy(&buf[..n]));
        trim_tail(&mut g);
    }
}

async fn kill_tree(pid: Option<u32>) {
    let Some(pid) = pid else { return };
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

/// Jalankan `bin args` di `cwd`. `tree_on_timeout`: matikan seluruh pohon proses saat waktu habis
/// (cursor_agent: ya; cursor_open: tidak, supaya editor yang terlanjur terbuka tidak ikut tertutup).
pub async fn run(bin: &Path, args: &[String], cwd: &Path, timeout: Duration, tree_on_timeout: bool) -> RunOut {
    let mut cmd;
    if cfg!(windows) && is_cmd_script(bin) {
        cmd = Command::new("cmd.exe");
        #[cfg(windows)]
        {
            let mut line = format!("/d /s /c \"\"{}\"", bin.display());
            for a in args {
                line.push(' ');
                line.push_str(&cmd_quote_arg(a));
            }
            line.push('"');
            cmd.raw_arg(line);
        }
    } else {
        cmd = Command::new(bin);
        cmd.args(args);
    }
    cmd.current_dir(cwd).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000);
    #[cfg(unix)]
    cmd.process_group(0);
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return RunOut { code: Some(-1), out: format!("\n{e}"), timed_out: false },
    };
    let pid = child.id();
    let out = Arc::new(Mutex::new(String::new()));
    let mut pumps = Vec::new();
    if let Some(o) = child.stdout.take() {
        pumps.push(tokio::spawn(pump(o, out.clone())));
    }
    if let Some(e) = child.stderr.take() {
        pumps.push(tokio::spawn(pump(e, out.clone())));
    }
    let (code, timed_out) = match tokio::time::timeout(timeout, child.wait()).await {
        Ok(Ok(st)) => (st.code(), false),
        Ok(Err(_)) => (None, false),
        Err(_) => {
            if tree_on_timeout {
                kill_tree(pid).await;
            }
            let _ = child.start_kill();
            let _ = tokio::time::timeout(Duration::from_secs(3), child.wait()).await;
            (None, true)
        }
    };
    for p in pumps {
        let _ = tokio::time::timeout(Duration::from_secs(2), p).await;
    }
    let text = out.lock().unwrap().clone();
    RunOut { code, out: text, timed_out }
}

// ---------------------------------------------------------------- alat

pub struct ToolResult {
    pub text: String,
    pub is_error: bool,
}

pub fn tool_list() -> Value {
    json!([
        {
            "name": "cursor_open",
            "description": "Buka folder proyek atau berkas di aplikasi Cursor milik pengguna. Bisa menuju baris tertentu.",
            "inputSchema": { "type": "object", "properties": { "path": { "type": "string", "description": "folder atau berkas" }, "line": { "type": "integer" }, "new_window": { "type": "boolean" } }, "required": ["path"] }
        },
        {
            "name": "cursor_agent",
            "description": "Serahkan tugas pengkodean ke agen Cursor (CLI `cursor-agent`, mode non-interaktif) pada sebuah proyek. Mengembalikan hasil teksnya. allow_changes=true mengizinkan agen mengubah berkas dan menjalankan perintah.",
            "inputSchema": { "type": "object", "properties": { "prompt": { "type": "string" }, "cwd": { "type": "string" }, "model": { "type": "string" }, "allow_changes": { "type": "boolean" }, "timeout_s": { "type": "integer" } }, "required": ["prompt"] }
        }
    ])
}

/// Argumen `cursor` untuk `cursor_open`. `p` = jalur absolut.
pub fn open_args(p: &str, line: Option<i64>, new_window: bool) -> Vec<String> {
    let mut args: Vec<String> = match line.filter(|l| *l != 0) {
        Some(l) => vec!["--goto".into(), format!("{p}:{l}")],
        None => vec![p.into()],
    };
    if !new_window {
        args.insert(0, "--reuse-window".into());
    }
    args
}

/// Argumen `cursor-agent` untuk `cursor_agent`.
pub fn agent_args(prompt: &str, model: Option<&str>, allow_changes: bool) -> Vec<String> {
    let mut args: Vec<String> = vec!["-p".into(), prompt.into(), "--output-format".into(), "text".into()];
    if let Some(m) = model.filter(|m| !m.is_empty()) {
        args.push("--model".into());
        args.push(m.into());
    }
    if allow_changes {
        args.push("--force".into());
    }
    args
}

fn resolve_from_cwd(base: &Path, p: &str) -> PathBuf {
    crate::home::resolve(base.join(p))
}

pub async fn call_tool(name: &str, a: &Value) -> ToolResult {
    let cwd = std::env::current_dir().unwrap_or_default();
    match name {
        "cursor_open" => {
            let Some(bin) = find_here(Kind::Editor) else {
                return ToolResult { text: "Cursor tidak ditemukan. Isi lokasi perintah `cursor` di Ekstensi → Konektor → Cursor, atau pasang lewat Cursor: Ctrl+Shift+P → \"Shell Command: Install cursor command\".".into(), is_error: true };
            };
            let p = crate::home::s(&resolve_from_cwd(&cwd, a["path"].as_str().unwrap_or("")));
            let line = a["line"].as_i64();
            let args = open_args(&p, line, a["new_window"].as_bool() == Some(true));
            let r = run(&bin, &args, &cwd, Duration::from_secs(15), false).await;
            let ok = r.code == Some(0) || r.timed_out;
            let at = line.filter(|l| *l != 0).map(|l| format!(":{l}")).unwrap_or_default();
            ToolResult { text: if ok { format!("Dibuka di Cursor: {p}{at}") } else { format!("Cursor gagal: {}", r.out) }, is_error: !ok }
        }
        "cursor_agent" => {
            let Some(bin) = find_here(Kind::Agent) else {
                return ToolResult { text: "cursor-agent tidak ditemukan. Pasang Cursor CLI (cursor.com/cli), login dengan `cursor-agent login`, atau isi path-nya di Ekstensi → Konektor → Cursor.".into(), is_error: true };
            };
            let wd = resolve_from_cwd(&cwd, a["cwd"].as_str().filter(|c| !c.is_empty()).unwrap_or("."));
            let args = agent_args(a["prompt"].as_str().unwrap_or(""), a["model"].as_str(), a["allow_changes"].as_bool() == Some(true));
            let secs = a["timeout_s"].as_u64().filter(|s| *s > 0).unwrap_or(900).min(3600);
            let r = run(&bin, &args, &wd, Duration::from_secs(secs), true).await;
            ToolResult { text: format_agent_output(&r), is_error: r.code != Some(0) }
        }
        other => ToolResult { text: format!("Alat tidak dikenal: {other}"), is_error: true },
    }
}

/// Keluaran `cursor_agent`: ekor 20.000 karakter terakhir + status (sama dengan Node).
pub fn format_agent_output(r: &RunOut) -> String {
    let out = r.out.trim();
    let n = out.chars().count();
    let body = if n > 20000 {
        out.chars().skip(n - 20000).collect::<String>()
    } else if out.is_empty() {
        "(tanpa keluaran)".to_string()
    } else {
        out.to_string()
    };
    let status = if r.timed_out { "TIMEOUT".to_string() } else { format!("kode keluar {}", r.code.map(|c| c.to_string()).unwrap_or_else(|| "null".into())) };
    format!("{body}\n[{status}]")
}

// ---------------------------------------------------------------- protokol JSON-RPC (stdio)

fn ok_reply(id: &Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn err_reply(id: &Value, code: i64, msg: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": msg } })
}

/// Tangani satu pesan masuk. `None` = tidak perlu dibalas (notifikasi atau balasan dari klien).
pub async fn handle(msg: &Value) -> Option<Value> {
    let method = msg["method"].as_str()?;
    let id = &msg["id"];
    let is_request = !id.is_null();
    match method {
        "initialize" => {
            let want = msg["params"]["protocolVersion"].as_str().unwrap_or("");
            let ver = if SUPPORTED.contains(&want) { want } else { SUPPORTED[0] };
            Some(ok_reply(id, json!({ "protocolVersion": ver, "capabilities": { "tools": {} }, "serverInfo": { "name": "cursor", "version": "1.0.0" } })))
        }
        "ping" if is_request => Some(ok_reply(id, json!({}))),
        "tools/list" if is_request => Some(ok_reply(id, json!({ "tools": tool_list() }))),
        "tools/call" if is_request => {
            let name = msg["params"]["name"].as_str().unwrap_or("");
            let args = if msg["params"]["arguments"].is_object() { msg["params"]["arguments"].clone() } else { json!({}) };
            let r = call_tool(name, &args).await;
            Some(ok_reply(id, json!({ "content": [{ "type": "text", "text": r.text }], "isError": r.is_error })))
        }
        _ if is_request => Some(err_reply(id, -32601, &format!("Method not found: {method}"))),
        _ => None, // notifikasi (mis. notifications/initialized)
    }
}

/// Titik masuk `neva-agents --mcp-cursor`: baca JSON per baris dari stdin, balas ke stdout. Kembali saat stdin ditutup.
pub fn run_stdio() {
    let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(r) => r,
        Err(e) => {
            eprintln!("neva --mcp-cursor: tidak bisa memulai runtime: {e}");
            std::process::exit(1);
        }
    };
    rt.block_on(async {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Value>();
        // satu penulis: pesan balasan tidak boleh bercampur di tengah baris
        let writer = tokio::spawn(async move {
            let mut so = tokio::io::stdout();
            while let Some(v) = rx.recv().await {
                let mut line = v.to_string();
                line.push('\n');
                if so.write_all(line.as_bytes()).await.is_err() || so.flush().await.is_err() {
                    break;
                }
            }
        });
        let mut lines = BufReader::new(tokio::io::stdin()).lines();
        let mut tasks = tokio::task::JoinSet::new();
        while let Ok(Some(l)) = lines.next_line().await {
            let l = l.trim();
            if l.is_empty() {
                continue;
            }
            let Ok(msg) = serde_json::from_str::<Value>(l) else { continue };
            let tx = tx.clone();
            // setiap permintaan jalan sendiri: cursor_agent bisa berjam-jam dan tidak boleh menahan ping/permintaan lain
            tasks.spawn(async move {
                if let Some(reply) = handle(&msg).await {
                    let _ = tx.send(reply);
                }
            });
        }
        // stdin ditutup = klien berhenti: hentikan pekerjaan yang masih jalan (kill_on_drop mematikan proses anaknya)
        tasks.abort_all();
        while tasks.join_next().await.is_some() {}
        drop(tx);
        let _ = writer.await;
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn envmap(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let m: HashMap<String, String> = pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        move |k: &str| m.get(k).cloned()
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("neva-cursor-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn env_kustom_didahulukan_lalu_path() {
        let d = tmp("find");
        // di Windows pencarian PATH memakai PATHEXT (.exe), jadi berkas uji diberi ekstensi itu
        let win = cfg!(windows);
        let ext = if win { ".exe" } else { "" };
        let custom = d.join(format!("kustom-cursor{ext}"));
        let onpath = d.join(format!("cursor{ext}"));
        std::fs::write(&custom, "x").unwrap();
        std::fs::write(&onpath, "x").unwrap();
        let path = d.to_string_lossy().to_string();
        let sep_env = envmap(&[("CURSOR_COMMAND", &custom.to_string_lossy()), ("PATH", &path)]);
        assert_eq!(find_cursor(Kind::Editor, &sep_env, win, false), Some(custom.clone()));
        let only_path = envmap(&[("PATH", &path)]);
        assert_eq!(find_cursor(Kind::Editor, &only_path, win, false), Some(onpath.clone()));
        // env kustom yang tidak ada diabaikan
        let bad = envmap(&[("CURSOR_COMMAND", "/tidak/ada/cursor"), ("PATH", &path)]);
        assert_eq!(find_cursor(Kind::Editor, &bad, win, false), Some(onpath));
        // agent: nama `cursor-agent` lalu `agent`
        std::fs::write(d.join(format!("agent{ext}")), "x").unwrap();
        assert_eq!(find_cursor(Kind::Agent, &only_path, win, false), Some(d.join(format!("agent{ext}"))));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn lokasi_umum_per_os() {
        let d = tmp("home");
        let bin = d.join(".local").join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("cursor-agent"), "x").unwrap();
        let env = envmap(&[("HOME", &d.to_string_lossy()), ("PATH", "")]);
        assert_eq!(find_cursor(Kind::Agent, &env, false, false), Some(bin.join("cursor-agent")));
        assert_eq!(find_cursor(Kind::Editor, &env, false, false), None);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn windows_memakai_pathext_huruf_kecil() {
        let d = tmp("win");
        std::fs::write(d.join("cursor.cmd"), "x").unwrap();
        let env = envmap(&[("PATH", &d.to_string_lossy()), ("PATHEXT", ".EXE;.CMD")]);
        // di Linux nama berkas peka huruf besar-kecil; Node memakai akhiran huruf kecil, kita sama
        assert_eq!(find_cursor(Kind::Editor, &env, true, false), Some(d.join("cursor.cmd")));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn argumen_open_dan_agent() {
        assert_eq!(open_args("/p/a.rs", Some(12), false), vec!["--reuse-window", "--goto", "/p/a.rs:12"]);
        assert_eq!(open_args("/p", None, true), vec!["/p"]);
        assert_eq!(open_args("/p", Some(0), false), vec!["--reuse-window", "/p"]);
        assert_eq!(agent_args("kerjakan", None, false), vec!["-p", "kerjakan", "--output-format", "text"]);
        assert_eq!(agent_args("x", Some("gpt-5"), true), vec!["-p", "x", "--output-format", "text", "--model", "gpt-5", "--force"]);
    }

    #[test]
    fn kutip_cmd_menetralkan_penyisipan_perintah() {
        assert_eq!(cmd_quote_arg("halo dunia"), "\"halo dunia\"");
        let q = cmd_quote_arg("a\" & calc & \"b");
        assert_eq!(q.matches('"').count(), 2, "hanya kutip pembungkus yang tersisa: {q}");
        assert!(!cmd_quote_arg("%PATH%").contains('%'));
        assert!(!cmd_quote_arg("baris1\nbaris2").contains('\n'));
    }

    #[test]
    fn keluaran_agent_dipotong_dan_diberi_status() {
        let r = RunOut { code: Some(0), out: "  hasil  \n".into(), timed_out: false };
        assert_eq!(format_agent_output(&r), "hasil\n[kode keluar 0]");
        let e = RunOut { code: Some(0), out: "   ".into(), timed_out: false };
        assert_eq!(format_agent_output(&e), "(tanpa keluaran)\n[kode keluar 0]");
        let t = RunOut { code: None, out: "x".repeat(25000), timed_out: true };
        let f = format_agent_output(&t);
        assert!(f.ends_with("\n[TIMEOUT]") && f.chars().count() == 20000 + "\n[TIMEOUT]".chars().count());
    }

    #[tokio::test]
    async fn protokol_initialize_list_ping_dan_galat() {
        let r = handle(&json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": { "name": "t", "version": "1" } } })).await.unwrap();
        assert_eq!(r["id"], 1);
        assert_eq!(r["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(r["result"]["serverInfo"]["name"], "cursor");
        assert!(r["result"]["capabilities"]["tools"].is_object());
        let old = handle(&json!({ "id": 2, "method": "initialize", "params": { "protocolVersion": "1999-01-01" } })).await.unwrap();
        assert_eq!(old["result"]["protocolVersion"], SUPPORTED[0]);
        assert!(handle(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })).await.is_none());
        let l = handle(&json!({ "id": 3, "method": "tools/list" })).await.unwrap();
        let names: Vec<&str> = l["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert_eq!(names, vec!["cursor_open", "cursor_agent"]);
        assert_eq!(l["result"]["tools"][0]["inputSchema"]["required"][0], "path");
        assert_eq!(handle(&json!({ "id": 4, "method": "ping" })).await.unwrap()["result"], json!({}));
        let nf = handle(&json!({ "id": 5, "method": "resources/list" })).await.unwrap();
        assert_eq!(nf["error"]["code"], -32601);
        let unk = handle(&json!({ "id": 6, "method": "tools/call", "params": { "name": "nggak_ada", "arguments": {} } })).await.unwrap();
        assert_eq!(unk["result"]["isError"], true);
        assert_eq!(unk["result"]["content"][0]["text"], "Alat tidak dikenal: nggak_ada");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn run_menangkap_keluaran_kode_dan_waktu_habis() {
        let sh = PathBuf::from("/bin/sh");
        let ok = run(&sh, &["-c".into(), "echo hai; exit 3".into()], Path::new("/"), Duration::from_secs(5), true).await;
        assert_eq!(ok.code, Some(3));
        assert!(ok.out.contains("hai"));
        let t0 = std::time::Instant::now();
        let slow = run(&sh, &["-c".into(), "sleep 30".into()], Path::new("/"), Duration::from_millis(300), true).await;
        assert!(slow.timed_out && slow.code.is_none());
        assert!(t0.elapsed() < Duration::from_secs(10));
    }
}
