//! Tes integrasi bagian 4: pasang Ollama dari GitHub tiruan, jalankan, hentikan, impor model; mesin tidak dikenal ditolak.
//! Port dari `base/tests/ollama-install.test.js`. Ollama tiruan = skrip `sh` yang menjalankan server HTTP python3 (hanya Unix).

use std::fs;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, ChildStdout, Command, Stdio};
#[cfg(unix)]
use std::time::Duration;

#[cfg(unix)]
use axum::routing::get;
#[cfg(unix)]
use axum::Router;
use serde_json::{json, Value};

struct App {
    child: Child,
    _out: BufReader<ChildStdout>,
    base: String,
    token: String,
    client: reqwest::Client,
}

impl Drop for App {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn tmp(tag: &str) -> PathBuf {
    let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("neva-b4o-{tag}-{}-{n}", std::process::id()));
    fs::create_dir_all(&d).unwrap();
    d
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

fn start(env: &[(&str, String)]) -> App {
    let home = tmp("home");
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_neva-agents"));
    cmd.arg("--server").stdout(Stdio::piped()).stderr(Stdio::null()).env("NEVA_HOME", &home).env("NEVA_PORT", free_port().to_string());
    for (k, v) in env {
        cmd.env(k, v);
    }
    let mut child = cmd.spawn().unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap());
    let mut url = String::new();
    for _ in 0..200 {
        let mut l = String::new();
        if out.read_line(&mut l).unwrap_or(0) == 0 {
            break;
        }
        if let Some(i) = l.find("http://") {
            url = l[i..].trim().to_string();
            break;
        }
    }
    let (base, tok) = url.split_once("/?t=").expect("server tidak mulai");
    App { child, _out: out, base: base.into(), token: tok.into(), client: reqwest::Client::new() }
}

impl App {
    async fn api(&self, method: &str, path: &str, body: Option<Value>) -> (u16, Value) {
        let mut rb = self.client.request(method.parse().unwrap(), format!("{}{}", self.base, path)).header("Cookie", format!("neva_token={}", self.token));
        if let Some(b) = body {
            rb = rb.json(&b);
        }
        let r = rb.send().await.unwrap();
        let st = r.status().as_u16();
        let t = r.text().await.unwrap_or_default();
        (st, serde_json::from_str(&t).unwrap_or(Value::String(t)))
    }
}

#[cfg(unix)]
const FAKE: &str = r#"#!/bin/sh
if [ "$1" = "serve" ]; then
  exec python3 - <<'PY'
import os, http.server, json
h, p = os.environ["OLLAMA_HOST"].split(":")
class H(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        b = json.dumps({"models": [{"name": "tiny:1b", "size": 1}]}).encode()
        self.send_response(200); self.send_header("Content-Type", "application/json"); self.send_header("Content-Length", str(len(b))); self.end_headers(); self.wfile.write(b)
    def log_message(self, *a): pass
http.server.HTTPServer((h, int(p)), H).serve_forever()
PY
fi
"#;

#[cfg(unix)]
fn pack_fake(dir: &std::path::Path) -> (String, Vec<u8>) {
    let src = dir.join("pkg").join("bin");
    fs::create_dir_all(&src).unwrap();
    let exe = src.join("ollama");
    fs::write(&exe, FAKE).unwrap();
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).unwrap();
    let name = format!("ollama-linux-{}.tgz", if std::env::consts::ARCH == "aarch64" { "arm64" } else { "amd64" });
    let f = dir.join(&name);
    let gz = flate2::write::GzEncoder::new(fs::File::create(&f).unwrap(), flate2::Compression::fast());
    let mut tb = tar::Builder::new(gz);
    tb.append_dir_all("bin", &src).unwrap();
    tb.into_inner().unwrap().finish().unwrap();
    (name, fs::read(&f).unwrap())
}

#[cfg(unix)]
#[tokio::test]
async fn pasang_ollama_dari_github_tiruan_jalankan_hentikan_impor() {
    if Command::new("python3").arg("--version").output().is_err() {
        eprintln!("python3 tidak ada: tes dilewati");
        return;
    }
    let dir = tmp("pkg");
    let (name, bytes) = pack_fake(&dir);
    // GitHub tiruan
    let gh_port = free_port();
    let (n2, b2) = (name.clone(), bytes.clone());
    let size = bytes.len();
    let app_gh = Router::new()
        .route("/repos/ollama/ollama/releases/latest", get(move || {
            let n = name.clone();
            async move { axum::Json(json!({ "tag_name": "v9.9.9", "assets": [{ "name": n, "size": size, "browser_download_url": format!("http://127.0.0.1:{gh_port}/dl/{n}") }] })) }
        }))
        .route(&format!("/dl/{n2}"), get(move || { let b = b2.clone(); async move { ([("content-type", "application/octet-stream")], b) } }));
    let l = tokio::net::TcpListener::bind(("127.0.0.1", gh_port)).await.unwrap();
    tokio::spawn(async move { axum::serve(l, app_gh).await.ok() });

    let ol_port = free_port();
    // PATH tanpa ollama sungguhan; python3 tetap bisa ditemukan oleh skrip tiruan
    let path = format!("/usr/bin:/bin:{}", std::env::var("PATH").unwrap_or_default().split(':').filter(|p| !p.is_empty() && !PathBuf::from(p).join("ollama").exists()).collect::<Vec<_>>().join(":"));
    let app = start(&[("NEVA_GH_API", format!("http://127.0.0.1:{gh_port}")), ("PATH", path)]);
    assert_eq!(app.api("PUT", "/api/settings", Some(json!({ "engine": { "ollamaUrl": format!("http://127.0.0.1:{ol_port}") } }))).await.0, 200);

    let (_, det) = app.api("GET", "/api/engines/detect", None).await;
    assert_eq!(det["ollama"]["cli"], json!(false));
    assert_eq!(det["ollama"]["running"], json!(false));

    let (_, job) = app.api("POST", "/api/engine/install", Some(json!({ "engine": "ollama" }))).await;
    assert_eq!((job["kind"].as_str(), job["engine"].as_str(), job["name"].as_str()), (Some("engine"), Some("ollama"), Some("Ollama")));
    let mut state = Value::Null;
    for _ in 0..80 {
        let (_, jobs) = app.api("GET", "/api/jobs", None).await;
        if let Some(j) = jobs.as_array().unwrap().iter().find(|x| x["id"] == job["id"]) {
            state = j.clone();
            if matches!(j["state"].as_str(), Some("ready" | "error")) {
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    assert_eq!(state["state"], "ready", "{state}");

    let (_, det) = app.api("GET", "/api/engines/detect", None).await;
    assert_eq!(det["ollama"]["cli"], json!(true));
    assert_eq!(det["ollama"]["managed"], json!(true));
    assert_eq!(det["ollama"]["tag"], "v9.9.9");
    assert_eq!(det["ollama"]["running"], json!(false));

    let (code, st) = app.api("POST", "/api/ollama/start", None).await;
    assert_eq!(code, 200, "{st}");
    assert_eq!(st["started"], json!(true));
    let (_, det) = app.api("GET", "/api/engines/detect", None).await;
    assert_eq!(det["ollama"]["running"], json!(true));
    assert_eq!(det["ollama"]["started"], json!(true));
    assert_eq!(det["ollama"]["models"], json!(1));

    // daftar & impor model Ollama
    let (_, list) = app.api("GET", "/api/ollama/models", None).await;
    assert_eq!(list, json!([{ "name": "tiny:1b", "size": 1 }]));
    let (_, imp) = app.api("POST", "/api/ollama/import", Some(json!({ "names": ["tiny:1b"] }))).await;
    assert_eq!(imp.as_array().unwrap().len(), 1);
    assert_eq!(imp[0]["via"], "ollama");
    let (_, again) = app.api("POST", "/api/ollama/import", Some(json!({ "names": ["tiny:1b"] }))).await;
    assert_eq!(again, json!([]), "duplikat dilewati");
    let (_, s) = app.api("GET", "/api/state", None).await;
    assert_eq!(s["settings"]["activeModel"], imp[0]["id"], "jadi model aktif bila belum ada");
    assert_eq!(s["models"][0]["ctx"], json!(8192));

    assert_eq!(app.api("POST", "/api/ollama/stop", None).await.1["stopped"], json!(true));
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(app.api("GET", "/api/engines/detect", None).await.1["ollama"]["running"], json!(false));
    assert_eq!(app.api("POST", "/api/ollama/stop", None).await.1["stopped"], json!(false));
}

#[tokio::test]
async fn mesin_tidak_dikenal_ditolak() {
    let app = start(&[]);
    let (code, _) = app.api("POST", "/api/engine/install", Some(json!({ "engine": "nope" }))).await;
    assert_ne!(code, 200);
}

#[tokio::test]
async fn ollama_start_tanpa_pemasangan_galat_jelas() {
    let app = start(&[("PATH", "/nonexistent".into())]);
    let (code, r) = app.api("POST", "/api/ollama/start", None).await;
    assert_eq!(code, 400);
    assert!(r["error"].as_str().unwrap().contains("belum terpasang") || r["error"].as_str().unwrap().contains("tidak berjalan"), "{r}");
}
