//! Tes integrasi: model vision (GGUF utama + mmproj) didaftarkan BERSAMA ke Ollama tiruan.
//! Ollama tiruan = skrip `sh` + server HTTP python3 (hanya Unix), seperti di bagian 4.
#![cfg(unix)]

use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::time::Duration;

use axum::routing::get;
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
    let d = std::env::temp_dir().join(format!("neva-b6-{tag}-{}-{n}", std::process::id()));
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

    async fn wait_job(&self, id: &Value) -> Value {
        let mut last = Value::Null;
        for _ in 0..120 {
            let (_, jobs) = self.api("GET", "/api/jobs", None).await;
            if let Some(j) = jobs.as_array().unwrap().iter().find(|x| x["id"] == *id) {
                last = j.clone();
                if matches!(j["state"].as_str(), Some("ready" | "error")) {
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        last
    }
}

/// `create` mencatat Modelfile-nya ke `log`; bila `reject_mm`, menolak Modelfile dengan dua baris FROM (Ollama lama).
fn fake_script(log: &Path, reject_mm: bool) -> String {
    let dir = log.parent().unwrap().display();
    format!(
        r#"#!/bin/sh
LOG="{log}"
if [ "$1" = "create" ]; then
  echo "NAME $2" >> "$LOG"; cat "$4" >> "$LOG"; echo "----" >> "$LOG"
  if [ "{rej}" = "1" ] && [ "$(grep -c '^FROM' "$4")" -gt 1 ]; then echo "Error: unsupported projector" >&2; exit 1; fi
  echo "$2" >> "{dir}/created.txt"
  echo "success"; exit 0
fi
if [ "$1" = "serve" ]; then
  exec python3 - <<'PY'
import os, http.server, json
h, p = os.environ["OLLAMA_HOST"].split(":")
created = "{dir}/created.txt"
class H(http.server.BaseHTTPRequestHandler):
    def reply(self, obj):
        b = json.dumps(obj).encode()
        self.send_response(200); self.send_header("Content-Type", "application/json"); self.send_header("Content-Length", str(len(b))); self.end_headers(); self.wfile.write(b)
    def do_GET(self):
        names = open(created).read().split() if os.path.exists(created) else []
        self.reply({{"models": [{{"name": n + ":latest", "size": 1}} for n in names]}})
    def do_POST(self):
        n = int(self.headers.get("Content-Length", 0)); self.rfile.read(n)
        if self.path == "/api/show":
            self.reply({{"projector_info": {{"clip.has_vision_encoder": True}}, "capabilities": ["completion", "vision"]}})
        else:
            self.reply({{"status": "success"}})
    def do_DELETE(self):
        self.reply({{}})
    def log_message(self, *a): pass
http.server.HTTPServer((h, int(p)), H).serve_forever()
PY
fi
"#,
        log = log.display(),
        dir = dir,
        rej = if reject_mm { "1" } else { "0" },
    )
}

fn pack_fake(dir: &Path, script: &str) -> (String, Vec<u8>) {
    let src = dir.join("pkg").join("bin");
    fs::create_dir_all(&src).unwrap();
    let exe = src.join("ollama");
    fs::write(&exe, script).unwrap();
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

fn fake_gguf(p: &Path, extra: usize) {
    let mut b = b"GGUF".to_vec();
    b.extend(std::iter::repeat(7u8).take(extra));
    fs::write(p, b).unwrap();
}

/// Siapkan Ollama tiruan yang sudah terpasang, kembalikan (app, folder GGUF, berkas log Modelfile).
async fn siap(reject_mm: bool) -> Option<(App, PathBuf, PathBuf)> {
    if Command::new("python3").arg("--version").output().is_err() {
        eprintln!("python3 tidak ada: tes dilewati");
        return None;
    }
    let work = tmp("work");
    let log = work.join("create.log");
    let (name, bytes) = pack_fake(&work, &fake_script(&log, reject_mm));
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
    let path = format!("/usr/bin:/bin:{}", std::env::var("PATH").unwrap_or_default().split(':').filter(|p| !p.is_empty() && !PathBuf::from(p).join("ollama").exists()).collect::<Vec<_>>().join(":"));
    let app = start(&[("NEVA_GH_API", format!("http://127.0.0.1:{gh_port}")), ("PATH", path)]);
    assert_eq!(app.api("PUT", "/api/settings", Some(json!({ "engine": { "ollamaUrl": format!("http://127.0.0.1:{ol_port}"), "kind": "ollama" } }))).await.0, 200);
    let (_, job) = app.api("POST", "/api/engine/install", Some(json!({ "engine": "ollama" }))).await;
    assert_eq!(app.wait_job(&job["id"]).await["state"], "ready");
    let models = tmp("gguf");
    fake_gguf(&models.join("Inkling-2-Mini-Q4_K_M.gguf"), 3 << 20);
    fake_gguf(&models.join("mmproj-Inkling-2-Mini-F16.gguf"), 1 << 20);
    Some((app, models, log))
}

#[tokio::test]
async fn model_vision_didaftarkan_bersama_mmproj_ke_ollama() {
    let Some((app, dir, log)) = siap(false).await else { return };
    let main = dir.join("Inkling-2-Mini-Q4_K_M.gguf").display().to_string();
    let (code, info) = app.api("POST", "/api/models/inspect-local", Some(json!({ "path": main }))).await;
    assert_eq!(code, 200, "{info}");
    assert_eq!(info["mmprojCandidates"].as_array().unwrap().len(), 1);
    let mm = info["mmproj"].as_str().unwrap().to_string();
    assert!(mm.ends_with("mmproj-Inkling-2-Mini-F16.gguf"));

    let (code, job) = app.api("POST", "/api/models/import-local", Some(json!({ "path": main, "via": "ollama", "mode": "link", "mmproj": mm, "ctx": 8192 }))).await;
    assert_eq!(code, 200, "{job}");
    assert!(job["mmproj"].is_object(), "mmproj harus ikut di job: {job}");
    assert_eq!(job["total"].as_u64().unwrap(), (3 << 20) + 4 + (1 << 20) + 4, "ukuran total memuat mmproj");
    let done = app.wait_job(&job["id"]).await;
    assert_eq!(done["state"], "ready", "{done}");

    let log = fs::read_to_string(&log).unwrap();
    assert_eq!(log.matches("FROM ").count(), 2, "dua baris FROM (model + mmproj): {log}");
    assert!(log.contains("mmproj-Inkling-2-Mini-F16.gguf"), "{log}");
    assert_eq!(log.matches("NAME neva-").count(), 1, "cukup satu kali create: {log}");
    // berkas asli pengguna tidak disentuh
    assert!(dir.join("mmproj-Inkling-2-Mini-F16.gguf").exists() && dir.join("Inkling-2-Mini-Q4_K_M.gguf").exists());
}

#[tokio::test]
async fn ollama_menolak_mmproj_model_tetap_terdaftar_tanpa_gambar() {
    let Some((app, dir, log)) = siap(true).await else { return };
    let main = dir.join("Inkling-2-Mini-Q4_K_M.gguf").display().to_string();
    let mm = dir.join("mmproj-Inkling-2-Mini-F16.gguf").display().to_string();
    let (code, job) = app.api("POST", "/api/models/import-local", Some(json!({ "path": main, "via": "ollama", "mode": "link", "mmproj": mm }))).await;
    assert_eq!(code, 200, "{job}");
    let done = app.wait_job(&job["id"]).await;
    assert_eq!(done["state"], "ready", "model harus tetap terpasang: {done}");
    let log = fs::read_to_string(&log).unwrap();
    assert_eq!(log.matches("NAME neva-").count(), 2, "percobaan pertama ditolak, kedua tanpa mmproj: {log}");
    let last = log.rsplit("NAME ").next().unwrap();
    assert_eq!(last.matches("FROM ").count(), 1, "percobaan kedua hanya model: {last}");
}

#[tokio::test]
async fn mmproj_tidak_valid_ditolak_jelas() {
    let Some((app, dir, _)) = siap(false).await else { return };
    let main = dir.join("Inkling-2-Mini-Q4_K_M.gguf").display().to_string();
    fs::write(dir.join("bukan-gguf.gguf"), b"halo").unwrap();
    let (code, r) = app.api("POST", "/api/models/import-local", Some(json!({ "path": main, "via": "ollama", "mmproj": dir.join("bukan-gguf.gguf").display().to_string() }))).await;
    assert_eq!(code, 400);
    assert!(r["error"].as_str().unwrap().contains("mmproj"), "{r}");
    let (code, r) = app.api("POST", "/api/models/import-local", Some(json!({ "path": main, "via": "ollama", "mmproj": dir.join("tidak-ada.gguf").display().to_string() }))).await;
    assert_eq!(code, 400);
    assert!(r["error"].as_str().unwrap().contains("tidak ditemukan"), "{r}");
}
