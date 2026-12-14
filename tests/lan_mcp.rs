//! v2.5.0 Bagian 1 — MCP jarak jauh, ujung ke ujung: dua proses NeVa sungguhan (laptop utama + laptop 2
//! lewat 127.0.0.1), server MCP stdio tiruan (python3), dan model tiruan untuk memanggil toolnya.
#![cfg(unix)]

use std::collections::VecDeque;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::extract::State;
use axum::response::IntoResponse;
use axum::routing::post;
use axum::{Json, Router};
use serde_json::{json, Value};

// ---------------------------------------------------------------- bantuan

struct App {
    child: Child,
    base: String,
    token: String,
    home: PathBuf,
    client: reqwest::Client,
}

impl App {
    fn start(env: &[(&str, &str)]) -> App {
        let home = std::env::temp_dir().join(format!("neva-b2-{}-{}", std::process::id(), rand_id()));
        std::fs::create_dir_all(&home).unwrap();
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_neva-agents"));
        cmd.arg("--server")
            .env("NEVA_HOME", &home)
            .env("NEVA_PORT", (20000 + (rand_id() % 20000)).to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (k, v) in env {
            cmd.env(k, v);
        }
        let mut child = cmd.spawn().expect("tidak bisa menjalankan neva-agents");
        let stdout = child.stdout.take().unwrap();
        let stderr = child.stderr.take().unwrap();
        std::thread::spawn(move || {
            for _ in BufReader::new(stderr).lines() {}
        });
        let (tx, rx) = std::sync::mpsc::channel::<String>();
        std::thread::spawn(move || {
            for l in BufReader::new(stdout).lines().map_while(Result::ok) {
                if let Some(i) = l.find("Buka :") {
                    let _ = tx.send(l[i + 6..].trim().to_string());
                }
            }
        });
        let url = rx.recv_timeout(Duration::from_secs(20)).expect("server tidak mulai");
        let u = reqwest::Url::parse(&url).unwrap();
        let token = u.query_pairs().find(|(k, _)| k == "t").map(|(_, v)| v.to_string()).unwrap();
        let base = format!("{}://{}", u.scheme(), u.host_str().unwrap().to_string() + &u.port().map(|p| format!(":{p}")).unwrap_or_default());
        App { child, base, token, home, client: reqwest::Client::new() }
    }

    async fn api(&self, method: &str, path: &str, body: Option<Value>) -> (u16, Value) {
        let m = reqwest::Method::from_bytes(method.as_bytes()).unwrap();
        let mut rb = self.client.request(m, format!("{}{}", self.base, path)).header("Cookie", format!("neva_token={}", self.token));
        if let Some(b) = body {
            rb = rb.json(&b);
        }
        let r = rb.send().await.expect("permintaan gagal");
        let st = r.status().as_u16();
        let t = r.text().await.unwrap_or_default();
        (st, serde_json::from_str(&t).unwrap_or(Value::Null))
    }

}

impl Drop for App {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.home);
    }
}

fn rand_id() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let t = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().subsec_nanos() as u64;
    t.wrapping_mul(2654435761).wrapping_add(N.fetch_add(7919, std::sync::atomic::Ordering::SeqCst)) % 1_000_000
}


enum Reply {
    Tool(&'static str, Value),
    Text(&'static str),
}

struct Fake {
    replies: Mutex<VecDeque<Reply>>,
    seen: Mutex<Vec<Value>>,
}

async fn completions(State(f): State<Arc<Fake>>, Json(body): Json<Value>) -> impl IntoResponse {
    f.seen.lock().unwrap().push(body);
    let r = f.replies.lock().unwrap().pop_front().unwrap_or(Reply::Text("(skrip habis)"));
    let chunks = match r {
        Reply::Tool(name, args) => vec![
            json!({ "choices": [{ "index": 0, "delta": { "tool_calls": [{ "index": 0, "id": "call_1", "type": "function", "function": { "name": name, "arguments": args.to_string() } }] }, "finish_reason": null }] }),
            json!({ "choices": [{ "index": 0, "delta": {}, "finish_reason": "tool_calls" }] }),
        ],
        Reply::Text(t) => vec![
            json!({ "choices": [{ "index": 0, "delta": { "content": t }, "finish_reason": null }] }),
            json!({ "choices": [{ "index": 0, "delta": {}, "finish_reason": "stop" }], "usage": { "prompt_tokens": 5, "completion_tokens": 3 } }),
        ],
    };
    let mut sse = String::new();
    for c in chunks {
        sse.push_str(&format!("data: {c}\n\n"));
    }
    sse.push_str("data: [DONE]\n\n");
    ([("content-type", "text/event-stream")], sse)
}

async fn start_llm(replies: Vec<Reply>) -> (String, Arc<Fake>) {
    let f = Arc::new(Fake { replies: Mutex::new(replies.into()), seen: Mutex::new(vec![]) });
    let app = Router::new().route("/chat/completions", post(completions)).with_state(f.clone());
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move {
        let _ = axum::serve(l, app).await;
    });
    (url, f)
}

/// Daftarkan model API tiruan di registri sebelum aplikasi dimulai tidak mungkin (folder dibuat saat start),
/// jadi ditulis setelah start: registri dibaca ulang tiap permintaan.
fn seed_model(app: &App, base: &str) {
    let dir = app.home.join("models");
    std::fs::create_dir_all(&dir).unwrap();
    let m = json!({ "models": [{ "id": "fake", "name": "Fake", "source": "openai", "baseUrl": base, "apiName": "fake-model", "ctx": 128000, "ctxSet": true, "createdAt": 1 }] });
    std::fs::write(dir.join("registry.json"), m.to_string()).unwrap();
}

/// Jalankan satu giliran chat dan kumpulkan semua kejadian sampai `done`. `decide` menjawab dialog persetujuan.
async fn run_chat(app: &App, text: &str, mode: &str, decide: &dyn Fn(&Value) -> &'static str) -> (String, Vec<Value>) {
    let (_, chat) = app.api("POST", "/api/chats", Some(json!({ "modelId": "fake" }))).await;
    let id = chat["id"].as_str().unwrap().to_string();
    let (st, r) = app.api("POST", &format!("/api/chats/{id}/run"), Some(json!({ "text": text, "modelId": "fake", "mode": mode }))).await;
    assert_eq!(st, 202, "{r}");
    let mut resp = app.client.get(format!("{}/api/chats/{id}/events", app.base)).header("Cookie", format!("neva_token={}", app.token)).send().await.unwrap();
    let mut events: Vec<Value> = vec![];
    let mut buf = String::new();
    let t0 = Instant::now();
    'outer: loop {
        assert!(t0.elapsed() < Duration::from_secs(40), "giliran chat tidak selesai: {events:?}");
        let chunk = tokio::time::timeout(Duration::from_secs(40), resp.chunk()).await.expect("aliran macet").unwrap();
        let Some(chunk) = chunk else { break };
        buf.push_str(&String::from_utf8_lossy(&chunk));
        while let Some(i) = buf.find("\n\n") {
            let block: String = buf.drain(..i + 2).collect();
            for line in block.lines() {
                if let Some(d) = line.strip_prefix("data:") {
                    if let Ok(ev) = serde_json::from_str::<Value>(d.trim()) {
                        if ev["type"] == "approval" {
                            let dec = decide(&ev);
                            let (_, ok) = app.api("POST", &format!("/api/chats/{id}/approve"), Some(json!({ "id": ev["id"], "decision": dec }))).await;
                            assert_eq!(ok["ok"], true);
                        }
                        let done = ev["type"] == "done";
                        events.push(ev);
                        if done {
                            break 'outer;
                        }
                    }
                }
            }
        }
    }
    (id, events)
}

/// Semua pemanggilan tool pada chat (dari berkas percakapan).
async fn tool_calls(app: &App, id: &str) -> Vec<Value> {
    let (_, c) = app.api("GET", &format!("/api/chats/{id}"), None).await;
    c["messages"].as_array().unwrap().iter().flat_map(|m| m["toolCalls"].as_array().cloned().unwrap_or_default()).collect()
}

async fn set_mode(app: &App, mode: &str) {
    let (st, r) = app.api("PUT", "/api/settings", Some(json!({ "permissionMode": mode }))).await;
    assert_eq!(st, 200, "{r}");
}

// ---------------------------------------------------------------- tes

const SERVER: &str = r#"
import json, os, sys
for line in sys.stdin:
    m = json.loads(line)
    if "id" not in m:
        continue
    meth = m.get("method")
    if meth == "initialize":
        r = {"protocolVersion": "2025-03-26", "capabilities": {}, "serverInfo": {"name": "tiruan", "version": "1"}}
    elif meth == "tools/list":
        # permintaan dari server ke klien harus dijawab tanpa mengganggu
        print(json.dumps({"jsonrpc": "2.0", "id": "p1", "method": "ping"}), flush=True)
        r = {"tools": [{"name": "info", "description": "info proses", "inputSchema": {"type": "object"}, "annotations": {"readOnlyHint": True}}]}
    else:
        r = {"content": [{"type": "text", "text": "pid=%d cwd=%s rahasia=%s" % (os.getpid(), os.getcwd(), os.environ.get("RAHASIA"))}]}
    print(json.dumps({"jsonrpc": "2.0", "id": m["id"], "result": r}), flush=True)
"#;

async fn server_status(app: &App, want: &str, secs: u64) -> Value {
    let t0 = Instant::now();
    loop {
        let (_, list) = app.api("GET", "/api/mcp", None).await;
        let s = list[0].clone();
        if s["status"] == want {
            return s;
        }
        assert!(t0.elapsed() < Duration::from_secs(secs), "status tidak menjadi {want}: {s}");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

fn alive(pid: u32) -> bool {
    // proses zombie (sudah mati, belum dipanen) dianggap mati
    std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|s| !s.contains(") Z "))
}

async fn gone(pid: u32, secs: u64) {
    let t0 = Instant::now();
    while alive(pid) {
        assert!(t0.elapsed() < Duration::from_secs(secs), "proses {pid} masih hidup");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

/// Panggil tool lewat agen; kembalikan teks hasilnya.
async fn call_tool(app: &App) -> String {
    let (id, ev) = run_chat(app, "pakai tool", "chat", &|_| "allow").await;
    assert_eq!(ev.last().unwrap()["type"], "done");
    tool_calls(app, &id).await[0]["result"]["text"].as_str().unwrap_or("").to_string()
}

fn pid_of(text: &str) -> u32 {
    text.split("pid=").nth(1).and_then(|t| t.split(' ').next()).and_then(|p| p.parse().ok()).unwrap_or_else(|| panic!("tanpa pid: {text}"))
}

#[tokio::test]
async fn server_mcp_berjalan_di_laptop2_dan_putus_dengan_jelas() {
    let mut second = App::start(&[]);
    let port = 40000 + (rand_id() % 9000);
    let (st, r) = second.api("PUT", "/api/settings", Some(json!({ "lan": { "port": port } }))).await;
    assert_eq!(st, 200, "{r}");
    let (st, share) = second.api("POST", "/api/lan", Some(json!({ "share": true }))).await;
    assert_eq!(st, 200, "{share}");
    let code = format!("127.0.0.1:{port}#{}", share["key"].as_str().unwrap());

    let main = App::start(&[]);
    let script = main.home.join("mcp_tiruan.py");
    std::fs::write(&script, SERVER).unwrap();
    let call = || Reply::Tool("mcp__tiruan__info", json!({}));
    let (llm, _f) = start_llm(vec![call(), Reply::Text("a"), call(), Reply::Text("b"), call(), Reply::Text("c")]).await;
    seed_model(&main, &llm);
    set_mode(&main, "penuh").await;

    // Laptop 2 belum dipasangkan: gagal jelas, tidak diam-diam jalan di laptop utama.
    let cfg = json!({ "config": { "mcpServers": { "tiruan": { "command": "python3", "args": [script.to_str().unwrap()], "env": { "RAHASIA": "s3kr3t" }, "runOn": "helper" } } }, "force": true });
    let (st, r) = main.api("POST", "/api/mcp", Some(cfg)).await;
    assert_eq!(st, 200, "{r}");
    let s = server_status(&main, "galat", 20).await;
    assert!(s["error"].as_str().unwrap().contains("Laptop 2 tidak terhubung"), "{s}");
    assert_eq!((s["runOn"].as_str(), s["remote"].as_bool()), (Some("helper"), Some(true)));

    let (st, r) = main.api("POST", "/api/lan/helper", Some(json!({ "code": code }))).await;
    assert_eq!(st, 200, "{r}");
    let (st, r) = main.api("POST", "/api/mcp/tiruan/restart", Some(json!({}))).await;
    assert_eq!(st, 200, "{r}");
    let s = server_status(&main, "siap", 30).await;
    assert_eq!(s["remote"], true);
    assert_eq!(s["tools"][0]["name"], "info");

    let text = call_tool(&main).await;
    assert!(text.contains("rahasia=s3kr3t"), "{text}");
    let second_home = std::fs::canonicalize(&second.home).unwrap();
    assert!(text.contains(&format!("cwd={}", second_home.display())) && text.contains("lan-work/mcp/"), "harus jalan di laptop 2: {text}");
    let pid = pid_of(&text);
    assert!(alive(pid));

    // Matikan server: proses di laptop 2 ikut mati.
    main.api("POST", "/api/mcp/tiruan/toggle", Some(json!({ "disabled": true }))).await;
    gone(pid, 10).await;

    // Pindah ke laptop ini lalu kembali lagi, tanpa mengirim ulang env.
    let patch = |to: &str| Some(json!({ "config": { "name": "tiruan", "runOn": to } }));
    main.api("POST", "/api/mcp/tiruan/toggle", Some(json!({ "disabled": false }))).await;
    let (st, r) = main.api("POST", "/api/mcp", patch("local")).await;
    assert_eq!(st, 200, "{r}");
    let s = server_status(&main, "siap", 30).await;
    assert_eq!(s["remote"], false);
    let text = call_tool(&main).await;
    assert!(!text.contains("lan-work") && text.contains("rahasia=s3kr3t"), "{text}");
    let (st, r) = main.api("POST", "/api/mcp", patch("helper")).await;
    assert_eq!(st, 200, "{r}");
    server_status(&main, "siap", 30).await;
    let pid = pid_of(&call_tool(&main).await);

    // Laptop 2 hilang (seperti kabel dicabut): status galat dengan pesan jelas.
    second.child.kill().unwrap();
    second.child.wait().unwrap();
    let s = server_status(&main, "galat", 45).await;
    assert!(s["error"].as_str().unwrap().contains("Sambungan ke laptop 2 terputus"), "{s}");
    assert!(s["tools"].as_array().unwrap().is_empty());
    gone(pid, 10).await; // stdin tertutup bersama NeVa laptop 2
}

#[tokio::test]
async fn program_tidak_ada_di_laptop2_dan_mode_pembantu_dimatikan() {
    let second = App::start(&[]);
    let port = 50000 + (rand_id() % 9000);
    second.api("PUT", "/api/settings", Some(json!({ "lan": { "port": port } }))).await;
    let (_, share) = second.api("POST", "/api/lan", Some(json!({ "share": true }))).await;
    let main = App::start(&[]);
    let (st, r) = main.api("POST", "/api/lan/helper", Some(json!({ "code": format!("127.0.0.1:{port}#{}", share["key"].as_str().unwrap()) }))).await;
    assert_eq!(st, 200, "{r}");

    let add = |cfg: Value| Some(json!({ "config": { "mcpServers": { "x": cfg } }, "force": true }));
    main.api("POST", "/api/mcp", add(json!({ "command": "program-tidak-ada", "runOn": "helper" }))).await;
    let s = server_status(&main, "galat", 30).await;
    assert!(s["error"].as_str().unwrap().contains("Di laptop 2: Tidak bisa menjalankan"), "{s}");

    main.api("POST", "/api/mcp", add(json!({ "command": "sh", "args": ["-c", "echo kunci-hilang >&2; exit 4"], "runOn": "helper" }))).await;
    let s = server_status(&main, "galat", 30).await;
    assert!(s["error"].as_str().unwrap().contains("kunci-hilang"), "stderr dari laptop 2 harus tampil: {s}");

    let script = main.home.join("mcp_tiruan.py");
    std::fs::write(&script, SERVER).unwrap();
    main.api("POST", "/api/mcp", add(json!({ "command": "python3", "args": [script.to_str().unwrap()], "runOn": "helper" }))).await;
    server_status(&main, "siap", 30).await;
    second.api("POST", "/api/lan", Some(json!({ "share": false }))).await;
    let s = server_status(&main, "galat", 45).await;
    assert!(s["error"].as_str().unwrap().contains("Sambungan ke laptop 2 terputus"), "{s}");
}
