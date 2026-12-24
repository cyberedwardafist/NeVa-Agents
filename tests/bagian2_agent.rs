//! Bagian 2 — agen memakai tools komputer, tool MCP (server `--mcp-cursor`) dan skill lewat chat sungguhan.
//! LLM ditiru dengan server kompatibel-OpenAI kecil yang menjawab skrip (tool call lalu teks).
//! Program "komputer" (xdg-open, scrot, xdotool, cursor) ditiru dengan skrip shell di PATH, jadi tidak ada yang benar-benar diklik.

#![cfg(unix)]

use std::collections::VecDeque;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::extract::State;
use axum::response::IntoResponse;
use axum::routing::post;
use axum::{Json, Router};
use serde_json::{json, Value};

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

    /// Tunggu sampai server MCP `name` berstatus selain "menyambung" (maks. 20 dtk).
    async fn mcp_settled(&self, name: &str, want: &str) -> Value {
        let t0 = Instant::now();
        loop {
            let (_, list) = self.api("GET", "/api/mcp", None).await;
            if let Some(s) = list.as_array().and_then(|a| a.iter().find(|s| s["name"] == name)) {
                if s["status"] == want {
                    return s.clone();
                }
                if t0.elapsed() > Duration::from_secs(20) {
                    panic!("server MCP {name} tidak mencapai status {want}: {s}");
                }
            } else if t0.elapsed() > Duration::from_secs(20) {
                panic!("server MCP {name} tidak ada di daftar");
            }
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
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


fn exe() -> String {
    env!("CARGO_BIN_EXE_neva-agents").to_string()
}

// ---------------------------------------------------------------- LLM tiruan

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

fn script(path: &Path, body: &str) {
    std::fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// Siapkan folder bin tiruan + folder log; kembalikan (PATH untuk server, folder log).
fn fake_bin(extra: &[(&str, &str)]) -> (PathBuf, PathBuf, String) {
    let root = std::env::temp_dir().join(format!("neva-b2bin-{}-{}", std::process::id(), rand_id()));
    let bin = root.join("bin");
    let log = root.join("log");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::create_dir_all(&log).unwrap();
    for (n, b) in extra {
        script(&bin.join(n), &b.replace("$LOG", &log.to_string_lossy()));
    }
    let path = format!("{}:/usr/bin:/bin", bin.display());
    (root, log, path)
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

fn read_log(dir: &Path, name: &str) -> String {
    std::fs::read_to_string(dir.join(name)).unwrap_or_default()
}

async fn set_mode(app: &App, mode: &str) {
    let (st, r) = app.api("PUT", "/api/settings", Some(json!({ "permissionMode": mode }))).await;
    assert_eq!(st, 200, "{r}");
}

// ---------------------------------------------------------------- tes

#[tokio::test]
async fn tools_komputer_berjalan_lewat_agen_dengan_program_tiruan() {
    let (root, log, path) = fake_bin(&[
        ("xdg-open", "echo \"$@\" >> $LOG/open.txt"),
        ("xdotool", "echo \"$@\" > $LOG/keys.txt"),
        ("gnome-screenshot", "for a; do last=\"$a\"; done; printf PNGFAKE > \"$last\""),
        ("appku", "echo \"$@\" > $LOG/app.txt; sleep 30"),
    ]);
    let (llm, fake) = start_llm(vec![
        Reply::Tool("open_path", json!({ "target": "catatan/a.txt" })),
        Reply::Tool("open_path", json!({ "target": "https://contoh.com/x" })),
        Reply::Tool("launch_app", json!({ "app": "appku", "args": ["satu", "dua tiga"] })),
        Reply::Tool("launch_app", json!({ "app": "neva-app-tidak-ada" })),
        Reply::Tool("send_keys", json!({ "keys": "halo{ENTER}" })),
        Reply::Tool("screenshot", json!({})),
        Reply::Text("selesai"),
    ])
    .await;
    let app = App::start(&[("PATH", &path)]);
    seed_model(&app, &llm);
    set_mode(&app, "penuh").await;

    let (id, ev) = run_chat(&app, "uji komputer", "chat", &|_| "allow").await;
    assert_eq!(ev.last().unwrap()["outcome"], "done", "{:?}", ev.last());
    let calls = tool_calls(&app, &id).await;
    assert_eq!(calls.len(), 6, "{calls:?}");
    let text = |i: usize| calls[i]["result"]["text"].as_str().unwrap_or("").to_string();

    // open_path: relatif terhadap folder kerja chat, URL apa adanya
    let (_, chat) = app.api("GET", &format!("/api/chats/{id}"), None).await;
    let cwd = chat["cwd"].as_str().unwrap().to_string();
    assert!(text(0).starts_with("Dibuka: ") && text(0).ends_with("catatan/a.txt") && text(0).contains(&cwd), "{}", text(0));
    assert_eq!(text(1), "Dibuka: https://contoh.com/x");
    let opened = read_log(&log, "open.txt");
    assert!(opened.contains("catatan/a.txt") && opened.contains("https://contoh.com/x"), "{opened}");

    // launch_app (Linux): tidak langsung gagal; program tidak ada -> galat jelas
    assert_eq!(text(2), "Dijalankan: appku");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(read_log(&log, "app.txt").trim(), "satu dua tiga");
    assert!(text(3).starts_with("Gagal: "), "{}", text(3));
    assert_eq!(calls[3]["status"], "error");

    // send_keys lewat xdotool
    assert_eq!(text(4), "Terkirim.");
    assert_eq!(read_log(&log, "keys.txt").trim(), "type --delay 20 halo{ENTER}");

    // screenshot: berkas di folder tangkapan, dikirim ke UI lewat result.images dan bisa dibuka lewat /api/file
    assert!(text(5).starts_with("Tangkapan layar disimpan: "), "{}", text(5));
    let img = calls[5]["result"]["images"][0].as_str().expect("images terisi");
    assert!(Path::new(img).exists() && img.contains("tangkapan") && img.contains("layar-") && img.ends_with(".png"), "{img}");
    let r = app.client.get(format!("{}/api/file", app.base)).query(&[("path", img)]).header("Cookie", format!("neva_token={}", app.token)).send().await.unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(r.bytes().await.unwrap().as_ref(), b"PNGFAKE");

    // permintaan ke model memuat 4 tool komputer dan prompt tidak lagi bilang "belum tersedia"
    let first = fake.seen.lock().unwrap()[0].clone();
    let names: Vec<&str> = first["tools"].as_array().unwrap().iter().map(|t| t["function"]["name"].as_str().unwrap()).collect();
    for n in ["open_path", "launch_app", "screenshot", "send_keys"] {
        assert!(names.contains(&n), "{n} tidak ada di {names:?}");
    }
    let sys = first["messages"][0]["content"].as_str().unwrap();
    assert!(!sys.contains("Belum tersedia di versi ini"), "{sys}");
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test]
async fn tools_komputer_minta_persetujuan_dan_penolakan_tidak_menjalankan_apa_pun() {
    let (root, log, path) = fake_bin(&[("xdg-open", "echo \"$@\" >> $LOG/open.txt")]);
    let (llm, _f) = start_llm(vec![Reply::Tool("open_path", json!({ "target": "https://contoh.com" })), Reply::Text("oke")]).await;
    let app = App::start(&[("PATH", &path)]);
    seed_model(&app, &llm);
    let seen = Arc::new(Mutex::new(Vec::<Value>::new()));
    let s2 = seen.clone();
    let (id, ev) = run_chat(&app, "buka", "chat", &move |a| {
        s2.lock().unwrap().push(a.clone());
        "deny"
    })
    .await;
    assert_eq!(ev.last().unwrap()["outcome"], "done");
    let ap = seen.lock().unwrap()[0].clone();
    assert_eq!(ap["risk"], "ui");
    assert_eq!(ap["name"], "open_path");
    assert_eq!(ap["reason"], "Mengendalikan komputer / membuka aplikasi");
    assert_eq!(ap["desc"], "Buka https://contoh.com");
    assert!(read_log(&log, "open.txt").is_empty(), "ditolak = tidak dijalankan");
    let calls = tool_calls(&app, &id).await;
    assert_eq!(calls[0]["status"], "denied", "{calls:?}");
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test]
async fn screenshot_dan_send_keys_tanpa_alat_dilaporkan_jelas() {
    let empty = std::env::temp_dir().join(format!("neva-b2empty-{}-{}", std::process::id(), rand_id()));
    std::fs::create_dir_all(&empty).unwrap();
    let (llm, _f) = start_llm(vec![Reply::Tool("screenshot", json!({})), Reply::Tool("send_keys", json!({ "keys": "a" })), Reply::Text("ok")]).await;
    let app = App::start(&[("PATH", &empty.to_string_lossy())]);
    seed_model(&app, &llm);
    set_mode(&app, "penuh").await;
    let (id, ev) = run_chat(&app, "uji", "chat", &|_| "allow").await;
    assert_eq!(ev.last().unwrap()["outcome"], "done");
    let calls = tool_calls(&app, &id).await;
    assert_eq!(calls[0]["status"], "error");
    assert!(calls[0]["result"]["text"].as_str().unwrap().contains("Tidak ada alat tangkapan layar"), "{calls:?}");
    assert_eq!(calls[0]["result"]["images"], json!([]));
    assert_eq!(calls[1]["result"]["text"], "Butuh xdotool di Linux.");
    assert_eq!(calls[1]["status"], "error");
    let _ = std::fs::remove_dir_all(empty);
}

#[tokio::test]
async fn open_dir_memakai_pembuka_sistem_yang_sama() {
    let (root, log, path) = fake_bin(&[("xdg-open", "echo \"$@\" >> $LOG/open.txt")]);
    let app = App::start(&[("PATH", &path)]);
    let (st, r) = app.api("POST", "/api/open-models-dir", None).await;
    assert_eq!(st, 200, "{r}");
    assert!(read_log(&log, "open.txt").contains("models"), "{}", read_log(&log, "open.txt"));
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test]
async fn tool_mcp_cursor_dan_skill_lewat_agen() {
    let (root, log, path) = fake_bin(&[
        ("cursor-palsu", "echo \"$@\" > $LOG/cursor-open.txt"),
        ("agent-palsu", "echo \"AGEN dari $PWD mark=$NEVA_TEST_MARK path=${PATH:+ada} :: $@\""),
    ]);
    let (llm, fake) = start_llm(vec![
        Reply::Tool("mcp__cursor__cursor_open", json!({ "path": "proyek/main.rs", "line": 7 })),
        Reply::Tool("mcp__cursor__cursor_agent", json!({ "prompt": "tambah tes", "allow_changes": true, "model": "m1" })),
        Reply::Tool("use_skill", json!({ "name": "miniskill" })),
        Reply::Tool("use_skill", json!({ "name": "tidak-ada" })),
        Reply::Text("beres"),
    ])
    .await;
    let app = App::start(&[("PATH", &path)]);
    seed_model(&app, &llm);
    set_mode(&app, "penuh").await;
    // skill lokal (folder skills/<sumber>/<nama>/SKILL.md)
    let sk = app.home.join("skills").join("lokal").join("miniskill");
    std::fs::create_dir_all(&sk).unwrap();
    std::fs::write(sk.join("SKILL.md"), "---\nname: miniskill\ndescription: Skill kecil untuk uji\n---\nIsi langkah-langkah.\n").unwrap();
    std::fs::write(sk.join("contoh.txt"), "x").unwrap();

    let cfg = json!({ "mcpServers": { "cursor": { "command": exe(), "args": ["--mcp-cursor"], "env": {
        "CURSOR_COMMAND": log.parent().unwrap().join("bin").join("cursor-palsu").to_string_lossy(),
        "CURSOR_AGENT_COMMAND": log.parent().unwrap().join("bin").join("agent-palsu").to_string_lossy(),
        "NEVA_TEST_MARK": "dari-config" } } } });
    assert_eq!(app.api("POST", "/api/mcp", Some(json!({ "config": cfg }))).await.0, 200);
    app.mcp_settled("cursor", "siap").await;

    let (id, ev) = run_chat(&app, "pakai cursor", "chat", &|_| "allow").await;
    assert_eq!(ev.last().unwrap()["outcome"], "done", "{:?}", ev.last());
    let calls = tool_calls(&app, &id).await;
    assert_eq!(calls.len(), 4, "{calls:?}");
    let text = |i: usize| calls[i]["result"]["text"].as_str().unwrap_or("").to_string();

    assert!(text(0).starts_with("Dibuka di Cursor: ") && text(0).ends_with("proyek/main.rs:7"), "{}", text(0));
    assert_eq!(calls[0]["status"], "done");
    let opened = read_log(&log, "cursor-open.txt");
    assert!(opened.starts_with("--reuse-window --goto ") && opened.trim().ends_with("proyek/main.rs:7"), "{opened}");

    let a = text(1);
    assert!(a.contains("mark=dari-config"), "env konfigurasi harus sampai ke proses: {a}");
    assert!(a.contains("path=ada"), "env proses induk harus ikut digabung: {a}");
    assert!(a.contains(":: -p tambah tes --output-format text --model m1 --force"), "{a}");
    assert!(a.ends_with("[kode keluar 0]"), "{a}");

    assert!(text(2).starts_with("# Skill: miniskill\n(folder: "), "{}", text(2));
    assert!(text(2).contains("Isi langkah-langkah.") && text(2).contains("Berkas pendukung (baca dengan read_file bila perlu):") && text(2).contains("contoh.txt"), "{}", text(2));
    assert_eq!(calls[3]["status"], "error");
    assert_eq!(text(3), "Galat: Skill \"tidak-ada\" tidak ditemukan.");

    // yang dilihat model: nama tool MCP berawalan mcp__<server>__ dan daftar skill di prompt sistem
    let first = fake.seen.lock().unwrap()[0].clone();
    let names: Vec<&str> = first["tools"].as_array().unwrap().iter().map(|t| t["function"]["name"].as_str().unwrap()).collect();
    for n in ["mcp__cursor__cursor_open", "mcp__cursor__cursor_agent", "use_skill"] {
        assert!(names.contains(&n), "{n} tidak ada di {names:?}");
    }
    let sys = first["messages"][0]["content"].as_str().unwrap();
    assert!(sys.contains("miniskill") && sys.contains("Skill kecil untuk uji"), "{sys}");
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test]
async fn tool_mcp_minta_persetujuan_dengan_alasan_mcp() {
    let (llm, _f) = start_llm(vec![Reply::Tool("mcp__cursor__cursor_open", json!({ "path": "x" })), Reply::Text("ok")]).await;
    let app = App::start(&[]);
    seed_model(&app, &llm);
    let cfg = json!({ "mcpServers": { "cursor": { "command": exe(), "args": ["--mcp-cursor"] } } });
    assert_eq!(app.api("POST", "/api/mcp", Some(json!({ "config": cfg }))).await.0, 200);
    app.mcp_settled("cursor", "siap").await;
    let seen = Arc::new(Mutex::new(Vec::<Value>::new()));
    let s2 = seen.clone();
    let (id, _) = run_chat(&app, "x", "chat", &move |a| {
        s2.lock().unwrap().push(a.clone());
        "deny"
    })
    .await;
    let ap = seen.lock().unwrap()[0].clone();
    assert_eq!(ap["name"], "mcp__cursor__cursor_open");
    assert_eq!(ap["risk"], "mcp");
    assert_eq!(ap["reason"], "Alat dari server MCP");
    assert_eq!(tool_calls(&app, &id).await[0]["status"], "denied");
}

// ---------------------------------------------------------------- skill: menu "/" dan kartu pilih skill

/// Skill lokal `skills/lokal/<nama>/SKILL.md`.
fn seed_skill(app: &App, name: &str, desc: &str, body: &str) {
    let sk = app.home.join("skills").join("lokal").join(name);
    std::fs::create_dir_all(&sk).unwrap();
    std::fs::write(sk.join("SKILL.md"), format!("---\nname: {name}\ndescription: {desc}\n---\n{body}\n")).unwrap();
}

/// Seperti `run_chat`, tapi bisa menyematkan skill (`skills`) dan menjawab kartu pilih skill lewat `pick`.
async fn run_chat_sk(app: &App, text: &str, skills: &[&str], pick: &dyn Fn(&Value) -> String) -> (String, Vec<Value>) {
    let (_, chat) = app.api("POST", "/api/chats", Some(json!({ "modelId": "fake" }))).await;
    let id = chat["id"].as_str().unwrap().to_string();
    let (st, r) = app.api("POST", &format!("/api/chats/{id}/run"), Some(json!({ "text": text, "modelId": "fake", "mode": "chat", "skills": skills }))).await;
    assert_eq!(st, 202, "{r}");
    let mut resp = app.client.get(format!("{}/api/chats/{id}/events", app.base)).header("Cookie", format!("neva_token={}", app.token)).send().await.unwrap();
    let mut events: Vec<Value> = vec![];
    let mut buf = String::new();
    'outer: loop {
        let chunk = tokio::time::timeout(Duration::from_secs(40), resp.chunk()).await.expect("aliran macet").unwrap();
        let Some(chunk) = chunk else { break };
        buf.push_str(&String::from_utf8_lossy(&chunk));
        while let Some(i) = buf.find("\n\n") {
            let block: String = buf.drain(..i + 2).collect();
            for line in block.lines() {
                if let Some(d) = line.strip_prefix("data:") {
                    if let Ok(ev) = serde_json::from_str::<Value>(d.trim()) {
                        if ev["type"] == "skill_pick" || ev["type"] == "media_pick" || ev["type"] == "approval" {
                            let dec = if ev["type"] == "approval" { "allow".to_string() } else { pick(&ev) };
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

fn tool_names(req: &Value) -> Vec<String> {
    req["tools"].as_array().unwrap().iter().map(|t| t["function"]["name"].as_str().unwrap().to_string()).collect()
}

#[tokio::test]
async fn skill_disematkan_lewat_slash_dikirim_ke_model_dan_tampil_sebagai_chip() {
    let (llm, fake) = start_llm(vec![Reply::Text("siap")]).await;
    let app = App::start(&[]);
    seed_model(&app, &llm);
    seed_skill(&app, "alfa", "Skill pertama", "LANGKAH-ALFA-RAHASIA");
    seed_skill(&app, "beta", "Skill kedua", "LANGKAH-BETA-RAHASIA");

    // nama atau id boleh; yang tidak ada dibuang; duplikat digabung
    let (id, ev) = run_chat_sk(&app, "kerjakan", &["alfa", "lokal/beta", "tidak-ada", "lokal/alfa"], &|_| "[]".into()).await;
    assert_eq!(ev.last().unwrap()["outcome"], "done", "{:?}", ev.last());
    let (_, chat) = app.api("GET", &format!("/api/chats/{id}"), None).await;
    let user = chat["messages"].as_array().unwrap().iter().find(|m| m["role"] == "user").unwrap().clone();
    assert_eq!(user["skills"], json!([{ "id": "lokal/alfa", "name": "alfa" }, { "id": "lokal/beta", "name": "beta" }]), "{user}");
    assert_eq!(user["content"], "kerjakan", "teks pesan tidak diubah");

    // model menerima isi kedua skill pada pesan pengguna itu; tool suggest_skills tidak ada (mode Otomatis)
    let req = fake.seen.lock().unwrap()[0].clone();
    let last = req["messages"].as_array().unwrap().iter().rev().find(|m| m["role"] == "user").unwrap()["content"].as_str().unwrap().to_string();
    assert!(last.starts_with("kerjakan") && last.contains("LANGKAH-ALFA-RAHASIA") && last.contains("LANGKAH-BETA-RAHASIA"), "{last}");
    assert!(!tool_names(&req).contains(&"suggest_skills".to_string()));
    let sys = req["messages"][0]["content"].as_str().unwrap();
    assert!(sys.contains("use_skill") && !sys.contains("suggest_skills"), "mode Otomatis tetap seperti semula: {sys}");

    // skill yang dimatikan tidak bisa disematkan
    let (st, _) = app.api("POST", "/api/skills/toggle", Some(json!({ "id": "lokal/beta", "enabled": false }))).await;
    assert_eq!(st, 200);
    let (llm2, _f2) = start_llm(vec![Reply::Text("ok")]).await;
    seed_model(&app, &llm2);
    let (id2, _) = run_chat_sk(&app, "lagi", &["beta"], &|_| "[]".into()).await;
    let (_, c2) = app.api("GET", &format!("/api/chats/{id2}"), None).await;
    let u2 = c2["messages"].as_array().unwrap().iter().find(|m| m["role"] == "user").unwrap().clone();
    assert!(u2["skills"].is_null(), "{u2}");
}

#[tokio::test]
async fn mode_tanya_dulu_model_menyarankan_pengguna_memilih_dan_menambah_skill() {
    let (llm, fake) = start_llm(vec![Reply::Tool("suggest_skills", json!({ "names": ["Alfa", "tidak-ada"], "reason": "cocok untuk tugas ini" })), Reply::Text("selesai")]).await;
    let app = App::start(&[]);
    seed_model(&app, &llm);
    seed_skill(&app, "alfa", "Skill pertama", "LANGKAH-ALFA-RAHASIA");
    seed_skill(&app, "beta", "Skill kedua", "LANGKAH-BETA-RAHASIA");
    let (st, r) = app.api("PUT", "/api/settings", Some(json!({ "skillMode": "tanya" }))).await;
    assert_eq!(st, 200, "{r}");

    let cards = Arc::new(Mutex::new(Vec::<Value>::new()));
    let c2 = cards.clone();
    // pengguna menerima saran (alfa) dan menambah beta yang tidak disarankan model
    let (id, ev) = run_chat_sk(&app, "buat laporan", &[], &move |c| {
        c2.lock().unwrap().push(c.clone());
        json!(["lokal/alfa", "lokal/beta"]).to_string()
    })
    .await;
    assert_eq!(ev.last().unwrap()["outcome"], "done", "{:?}", ev.last());

    let card = cards.lock().unwrap()[0].clone();
    assert_eq!(card["suggested"], json!(["lokal/alfa"]), "nama dicocokkan tanpa peduli huruf besar; yang tidak ada dibuang: {card}");
    assert_eq!(card["reason"], "cocok untuk tugas ini");
    let names: Vec<&str> = card["skills"].as_array().unwrap().iter().map(|s| s["name"].as_str().unwrap()).collect();
    assert_eq!(names, vec!["alfa", "beta"], "semua skill aktif ikut ditawarkan");
    assert!(card["callId"].is_string());

    let calls = tool_calls(&app, &id).await;
    assert_eq!(calls[0]["name"], "suggest_skills");
    assert_eq!(calls[0]["status"], "done", "{calls:?}");
    let text = calls[0]["result"]["text"].as_str().unwrap();
    assert!(text.starts_with("Pengguna memilih 2 skill") && text.contains("LANGKAH-ALFA-RAHASIA") && text.contains("LANGKAH-BETA-RAHASIA"), "{text}");

    // model melihat tool + petunjuk di prompt, dan menerima isi skill sebagai hasil tool pada langkah berikutnya
    let seen = fake.seen.lock().unwrap().clone();
    assert!(tool_names(&seen[0]).contains(&"suggest_skills".to_string()));
    assert!(seen[0]["messages"][0]["content"].as_str().unwrap().contains("suggest_skills"));
    let tool_msg = seen[1]["messages"].as_array().unwrap().iter().find(|m| m["role"] == "tool").unwrap()["content"].as_str().unwrap().to_string();
    assert!(tool_msg.contains("LANGKAH-BETA-RAHASIA"), "{tool_msg}");
}

#[tokio::test]
async fn mode_tanya_dulu_lanjut_tanpa_skill_dan_jawaban_rusak_dianggap_tanpa_skill() {
    for answer in ["[]", "bukan json"] {
        let (llm, _f) = start_llm(vec![Reply::Tool("suggest_skills", json!({ "names": ["alfa"] })), Reply::Text("oke")]).await;
        let app = App::start(&[]);
        seed_model(&app, &llm);
        seed_skill(&app, "alfa", "Skill pertama", "LANGKAH-ALFA-RAHASIA");
        app.api("PUT", "/api/settings", Some(json!({ "skillMode": "tanya" }))).await;
        let (id, ev) = run_chat_sk(&app, "tugas", &[], &|_| answer.to_string()).await;
        assert_eq!(ev.last().unwrap()["outcome"], "done", "{:?}", ev.last());
        let calls = tool_calls(&app, &id).await;
        let text = calls[0]["result"]["text"].as_str().unwrap();
        assert!(text.contains("tidak memakai skill") && !text.contains("LANGKAH-ALFA-RAHASIA"), "{text}");
        assert_eq!(calls[0]["status"], "done");
    }
}

#[tokio::test]
async fn mode_skill_tidak_valid_ditolak_dan_default_otomatis() {
    let app = App::start(&[]);
    let (_, st) = app.api("GET", "/api/state", None).await;
    assert_eq!(st["settings"]["skillMode"], "otomatis", "{st}");
    let (st, _) = app.api("PUT", "/api/settings", Some(json!({ "skillMode": "acak" }))).await;
    assert_eq!(st, 400);
    let (st, s) = app.api("PUT", "/api/settings", Some(json!({ "skillMode": "tanya" }))).await;
    assert_eq!(st, 200);
    assert_eq!(s["skillMode"], "tanya");
}

#[tokio::test]
async fn daftar_tugas_selesai_dibersihkan_di_pesan_berikutnya() {
    let done = json!({ "tasks": [{ "text": "a", "status": "completed" }] });
    let open = json!({ "tasks": [{ "text": "b", "status": "pending" }] });
    let (base, _) = start_llm(vec![Reply::Tool("update_tasks", done), Reply::Text("ok"), Reply::Tool("update_tasks", open), Reply::Text("ok"), Reply::Text("ok")]).await;
    let app = App::start(&[]);
    seed_model(&app, &base);
    let (id, _) = run_chat(&app, "satu", "chat", &|_| "allow").await;
    let tasks = || async { app.api("GET", &format!("/api/chats/{id}"), None).await.1["tasks"].clone() };
    let send = |text: &'static str| {
        let (app, id) = (&app, &id);
        async move {
            let (st, r) = app.api("POST", &format!("/api/chats/{id}/run"), Some(json!({ "text": text, "modelId": "fake" }))).await;
            assert_eq!(st, 202, "{r}");
            let t0 = Instant::now();
            while app.api("GET", &format!("/api/chats/{id}"), None).await.1["run"] != Value::Null {
                assert!(t0.elapsed() < Duration::from_secs(20));
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
    };
    assert_eq!(tasks().await.as_array().unwrap().len(), 1);
    let parked = || async { app.api("GET", &format!("/api/chats/{id}"), None).await.1["tasksParked"].clone() };
    send("dua").await; // daftar selesai dibuang; daftar baru yang belum selesai diparkir di akhir giliran
    assert_eq!(tasks().await, json!([]));
    assert_eq!(parked().await[0]["text"], "b");
    send("tiga").await; // pesan tak berhubungan: tetap terparkir
    assert_eq!(parked().await[0]["text"], "b");
    send("lanjutkan").await; // dipulihkan, lalu diparkir lagi karena masih belum selesai
    assert_eq!(parked().await[0]["text"], "b");
}

#[tokio::test]
async fn gambar_diminta_di_chat_menampilkan_kartu_model_tanpa_pilihan_chat_bila_model_chat_tidak_bisa_menggambar() {
    let (llm, fake) = start_llm(vec![Reply::Tool("sdcpp_generate", json!({ "prompt": "kucing astronot" })), Reply::Text("selesai")]).await;
    let app = App::start(&[]);
    seed_model(&app, &llm);
    let models = json!([
        { "id": "sd_1", "name": "Juggernaut XL", "kind": "image", "via": "sdcpp", "preset": "sdxl", "files": {} },
        { "id": "sd_2", "name": "Flux dev", "kind": "image", "via": "api", "modelName": "flux-dev", "baseUrl": llm.clone() }]);
    let (st, r) = app.api("PUT", "/api/settings", Some(json!({ "media": { "models": models, "active": { "image": "sd_2" } } }))).await;
    assert_eq!(st, 200, "{r}");
    let cards = Arc::new(Mutex::new(Vec::<Value>::new()));
    let c2 = cards.clone();
    let (id, ev) = run_chat_sk(&app, "buatkan gambar kucing astronot", &[], &move |c| {
        c2.lock().unwrap().push(c.clone());
        json!({ "choice": "sd_2", "remember": false }).to_string()
    })
    .await;
    assert_eq!(ev.last().unwrap()["outcome"], "done", "{:?}", ev.last());
    let card = cards.lock().unwrap()[0].clone();
    assert_eq!(card["kind"], "image");
    // model chat lokal hanya menghasilkan teks: tidak ada pilihan "model chat sendiri" (bukan template palsu)
    assert_eq!(card["allowChat"], false, "{card}");
    assert_eq!(card["models"][0]["id"], "sd_2", "model terpilih paling atas: {card}");
    assert_eq!(card["models"].as_array().unwrap().len(), 2);
    let _ = id;
    // model chat melihat tool beserta daftar model terdaftar
    let seen = fake.seen.lock().unwrap().clone();
    let desc = seen[0]["tools"].as_array().unwrap().iter().find(|t| t["function"]["name"] == "sdcpp_generate").unwrap()["function"]["description"].as_str().unwrap().to_string();
    assert!(desc.contains("Flux dev (terpilih)") && desc.contains("Juggernaut XL") && desc.contains("Video: belum ada model"), "{desc}");
}
