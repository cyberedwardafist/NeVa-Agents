//! Tes integrasi Bagian 3 (suara). Menjalankan biner asli dengan `--server` dan memanggil API lewat HTTP.
//! Server tiruan (OpenAI, Hugging Face) ditulis dengan axum di berkas ini; sidecar/whisper/piper tiruan memakai Python
//! (port dari `base/tests/helpers/fake-*.mjs`). Tes yang butuh Python dilewati dengan pesan bila Python tidak ada;
//! tes yang butuh program tiruan berupa skrip shell (whisper-server, piper) hanya berjalan di Linux/macOS.
//! Tidak memakai helper bersama antar-bagian (berkas ini berdiri sendiri).

use std::io::{BufRead, BufReader};
#[cfg(unix)]
use std::path::Path;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::extract::State;
use axum::http::{HeaderMap, HeaderValue};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::Router;
use serde_json::{json, Value};

// ---------------------------------------------------------------- program tiruan (Python)

const FAKE_SIDECAR: &str = r#"
import sys, json, os, time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import urlparse, parse_qs
a = sys.argv[1:]
port = int(a[a.index('--port') + 1])
slow = float(os.environ.get('FAKE_VOICE_SLOW', '0')) / 1000.0
pidf = os.environ.get('FAKE_SIDECAR_PID_FILE')
if pidf: open(pidf, 'w').write(str(os.getpid()))
tts_loaded = [False]
class H(BaseHTTPRequestHandler):
    def log_message(self, *x): pass
    def body(self):
        n = int(self.headers.get('Content-Length') or 0)
        return self.rfile.read(n) if n else b''
    def js(self, o, code=200):
        d = json.dumps(o).encode()
        self.send_response(code); self.send_header('content-type', 'application/json'); self.send_header('content-length', str(len(d))); self.end_headers(); self.wfile.write(d)
    def do_GET(self):
        u = urlparse(self.path)
        if u.path == '/health': return self.js({'ok': True, 'stt': {'loaded': False}, 'tts': {'loaded': tts_loaded[0]}})
        self.js({'error': 'tidak ada'}, 404)
    def do_POST(self):
        u = urlparse(self.path); q = parse_qs(u.query); b = self.body()
        if u.path == '/prep':
            time.sleep(slow)
            open(q['out'][0], 'wb').write(b'RIFF....WAVEfmt ' + bytes(3000))
            return self.js({'seconds': 9.5, 'original_seconds': 31.2, 'trimmed': True, 'peak_before': 0.4})
        if u.path == '/stt':
            time.sleep(slow)
            return self.js({'text': 'halo ini rekaman (%s|%s) %s' % (q.get('model', [''])[0], q.get('lang', [''])[0], 'ok' if len(b) > 800 else 'kecil'), 'ms': 12})
        if u.path == '/warm':
            time.sleep(slow); tts_loaded[0] = True
            return self.js({'ok': True, 'ms': 1500})
        if u.path == '/tts':
            r = json.loads(b)
            if not os.path.exists(r['ref_audio']): return self.js({'error': 'Berkas suara referensi hilang.'}, 500)
            time.sleep(slow)
            d = ('RIFFxxxxWAVE|%s|%s|%s' % (r['preset'], r['ref_text'], r['text'])).encode()
            self.send_response(200); self.send_header('content-type', 'audio/wav'); self.send_header('x-neva-ms', '1234'); self.send_header('x-neva-audio-sec', '2.50'); self.send_header('content-length', str(len(d))); self.end_headers(); self.wfile.write(d); return
        self.js({'error': 'tidak ada'}, 404)
ThreadingHTTPServer(('127.0.0.1', port), H).serve_forever()
"#;

#[cfg(unix)]
const FAKE_WHISPER: &str = r#"
import sys, os
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
a = sys.argv[1:]
port = int(a[a.index('--port') + 1])
open(os.environ['FAKE_PID_FILE'], 'w').write(str(os.getpid()))
open(os.environ['FAKE_ARGS_FILE'], 'w').write(' '.join(a))
class H(BaseHTTPRequestHandler):
    def log_message(self, *x): pass
    def do_GET(self):
        d = b'<html>whisper</html>'
        self.send_response(200); self.send_header('content-length', str(len(d))); self.end_headers(); self.wfile.write(d)
    def do_POST(self):
        n = int(self.headers.get('Content-Length') or 0); b = self.rfile.read(n)
        ctype = self.headers.get('Content-Type', '')
        txt = ' Hai Neva, tolong buka folder proyek. [BLANK_AUDIO] (%s|%s)' % ('ok' if len(b) > 800 else 'kecil', 'multipart' if ctype.startswith('multipart/form-data') and b'name="file"' in b and b'name="language"' in b else 'bukan-multipart')
        d = ('{"text": "%s"}' % txt).encode()
        self.send_response(200); self.send_header('content-type', 'application/json'); self.send_header('content-length', str(len(d))); self.end_headers(); self.wfile.write(d)
ThreadingHTTPServer(('127.0.0.1', port), H).serve_forever()
"#;

#[cfg(unix)]
const FAKE_PIPER: &str = r#"
import sys, os, struct
a = sys.argv[1:]
out = a[a.index('--output_file') + 1]
t = sys.stdin.read()
open(os.environ['FAKE_PIPER_TEXT'], 'w').write(t)
pcm = bytes(3200)
h = b'RIFF' + struct.pack('<I', 36 + len(pcm)) + b'WAVEfmt ' + struct.pack('<IHHIIHH', 16, 1, 1, 16000, 32000, 2, 16) + b'data' + struct.pack('<I', len(pcm))
open(out, 'wb').write(h + pcm)
"#;

fn python() -> Option<String> {
    let cands: &[&str] = if cfg!(windows) { &["python", "py"] } else { &["python3", "python"] };
    cands.iter().find(|c| Command::new(c).arg("--version").stdout(Stdio::null()).stderr(Stdio::null()).status().map(|s| s.success()).unwrap_or(false)).map(|s| s.to_string())
}

macro_rules! need_python {
    () => {
        match python() {
            Some(p) => p,
            None => {
                eprintln!("DILEWATI: Python tidak ditemukan");
                return;
            }
        }
    };
}

fn tmp(prefix: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("{prefix}{}-{}", std::process::id(), rand_id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn rand_id() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos() as u64 ^ (N.fetch_add(1, Ordering::SeqCst) << 40)
}

#[cfg(unix)]
fn write_exec(dir: &Path, name: &str, python: &str, script: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let p = dir.join(name);
    std::fs::write(&p, format!("#!/bin/sh\nexec {python} \"{}\" \"$@\"\n", script.display())).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p
}

// ---------------------------------------------------------------- menjalankan aplikasi

struct App {
    child: Option<Child>,
    base: String,
    token: String,
    home: PathBuf,
    client: reqwest::Client,
}

impl App {
    async fn start(env: &[(&str, String)]) -> App {
        let home = tmp("neva-home-");
        let fake_user = tmp("neva-uh-");
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_neva-agents"));
        cmd.arg("--server")
            .env("NEVA_HOME", &home)
            .env("NEVA_PORT", (20000 + (rand_id() % 20000)).to_string())
            .env("HOME", &fake_user)
            .env("USERPROFILE", &fake_user)
            .env_remove("NEVA_VOICE_PYTHON")
            .env_remove("NEVA_VOICE_SCRIPT")
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit());
        for (k, v) in env {
            cmd.env(k, v);
        }
        let mut child = cmd.spawn().expect("biner tidak bisa dijalankan");
        let out = child.stdout.take().unwrap();
        let (tx, rx) = std::sync::mpsc::channel::<String>();
        std::thread::spawn(move || {
            let mut sent = false;
            for l in BufReader::new(out).lines().map_while(Result::ok) {
                if !sent {
                    if let Some(i) = l.find("http://") {
                        let _ = tx.send(l[i..].trim().to_string());
                        sent = true;
                    }
                }
            }
        });
        let url = rx.recv_timeout(Duration::from_secs(30)).expect("server tidak mulai");
        let (base, token) = url.split_once("/?t=").map(|(b, t)| (b.to_string(), t.to_string())).expect("URL tidak dikenal");
        App { child: Some(child), base, token, home, client: reqwest::Client::builder().no_proxy().build().unwrap() }
    }

    fn voice_dir(&self) -> PathBuf {
        self.home.join("suara")
    }

    async fn api(&self, method: &str, path: &str, body: Option<Value>) -> (u16, Value, String) {
        let m = reqwest::Method::from_bytes(method.as_bytes()).unwrap();
        let mut rb = self.client.request(m, format!("{}{}", self.base, path)).header("Cookie", format!("neva_token={}", self.token));
        if let Some(b) = body {
            rb = rb.json(&b);
        }
        let r = rb.send().await.unwrap();
        let st = r.status().as_u16();
        let text = r.text().await.unwrap();
        (st, serde_json::from_str(&text).unwrap_or(Value::Null), text)
    }

    async fn raw(&self, method: &str, path: &str, body: Vec<u8>, ct: &str) -> reqwest::Response {
        let m = reqwest::Method::from_bytes(method.as_bytes()).unwrap();
        self.client.request(m, format!("{}{}", self.base, path)).header("Cookie", format!("neva_token={}", self.token)).header("Content-Type", ct).body(body).send().await.unwrap()
    }

    async fn get_raw(&self, path: &str, range: Option<&str>) -> reqwest::Response {
        let mut rb = self.client.get(format!("{}{}", self.base, path)).header("Cookie", format!("neva_token={}", self.token));
        if let Some(r) = range {
            rb = rb.header("Range", r);
        }
        rb.send().await.unwrap()
    }

    /// Tutup dengan SIGINT (jalur shutdown yang menghentikan proses anak); paksa bila perlu.
    fn stop(&mut self) {
        let Some(mut c) = self.child.take() else { return };
        #[cfg(unix)]
        {
            let _ = Command::new("kill").args(["-INT", &c.id().to_string()]).status();
            for _ in 0..80 {
                if c.try_wait().ok().flatten().is_some() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
        let _ = c.kill();
        let _ = c.wait();
    }
}

impl Drop for App {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(unix)]
fn pid_alive(pid: u32) -> bool {
    Command::new("kill").args(["-0", &pid.to_string()]).stdout(Stdio::null()).stderr(Stdio::null()).status().map(|s| s.success()).unwrap_or(false)
}

#[cfg(unix)]
async fn wait_for<F: FnMut() -> bool>(mut f: F, ms: u64) -> bool {
    for _ in 0..(ms / 50) {
        if f() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    f()
}

async fn serve(router: Router) -> u16 {
    let l = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        let _ = axum::serve(l, router).await;
    });
    port
}

fn wav(n: usize) -> Vec<u8> {
    let mut v = b"RIFF....WAVEfmt ".to_vec();
    v.extend(std::iter::repeat(0u8).take(n));
    v
}

// ---------------------------------------------------------------- tes

#[tokio::test]
async fn status_suara_bentuknya_sama_dengan_node() {
    let app = App::start(&[]).await;
    let (st, j, _) = app.api("GET", "/api/voice/status", None).await;
    assert_eq!(st, 200);
    assert_eq!(j["stt"]["kind"], "browser");
    assert_eq!(j["stt"]["ready"], false);
    assert_eq!(j["stt"]["running"], false);
    assert_eq!(j["stt"]["lang"], "id");
    assert!(j["stt"]["binary"].is_null() && j["stt"]["model"].is_null());
    assert_eq!(j["tts"]["kind"], "browser");
    assert_eq!(j["tts"]["ready"], true);
    assert_eq!(j["wakeWord"], "neva");
    assert_eq!(j["sizes"]["small"], 488);
    assert_eq!(j["sizes"]["large-v3-turbo-q5_0"], 574);
    assert_eq!(j["install"]["state"], "idle");
    assert_eq!(j["f5"]["installed"], false);
    assert!(j["dir"].as_str().unwrap().ends_with("suara"));
    let (st, f5, _) = app.api("GET", "/api/voice/f5", None).await;
    assert_eq!(st, 200);
    assert_eq!(f5["install"]["state"], "idle");
    assert_eq!(f5["install"]["steps"].as_array().unwrap().len(), 7);
    assert_eq!(f5["sttModels"][0][0], "distil-large-v3");
    assert_eq!(f5["ttsPresets"][0][0], "indof5");
    assert_eq!(f5["sampleText"], "Halo, aku NeVa. Ini contoh suara hasil rekamanmu, semoga terdengar mirip.");
}

#[tokio::test]
async fn tanpa_mesin_terpasang_501_jelas_dan_tidak_ada_proses_menggantung() {
    let app = App::start(&[]).await;
    let (st, j, _) = app.api("GET", "/api/voice/f5", None).await;
    assert_eq!(st, 200);
    assert_eq!(j["installed"], false);
    assert_eq!(j["running"], false);
    // rekaman kecil → 400
    let r = app.raw("POST", "/api/voice/f5/voices?name=x", vec![0u8; 100], "application/octet-stream").await;
    assert_eq!(r.status().as_u16(), 400);
    // rekaman cukup besar tapi mesin belum ada → 501 NO_F5 dengan pesan yang jelas
    let r = app.raw("POST", "/api/voice/f5/voices?name=x", vec![0u8; 5000], "application/octet-stream").await;
    assert_eq!(r.status().as_u16(), 501);
    let j: Value = r.json().await.unwrap();
    assert_eq!(j["code"], "NO_F5");
    assert!(j["error"].as_str().unwrap().contains("Pasang mesin suara"));
    let (st, j, _) = app.api("POST", "/api/voice/tts", Some(json!({ "text": "halo", "engine": "f5tts" }))).await;
    assert_eq!((st, j["code"].as_str()), (501, Some("NO_F5")));
    // TTS browser → 501 BROWSER_TTS (tanpa server)
    let (st, j, _) = app.api("POST", "/api/voice/tts", Some(json!({ "text": "halo" }))).await;
    assert_eq!((st, j["code"].as_str()), (501, Some("BROWSER_TTS")));
    // teks kosong → galat biasa
    let (st, j, _) = app.api("POST", "/api/voice/tts", Some(json!({ "text": "  " }))).await;
    assert_eq!(st, 502);
    assert_eq!(j["error"], "Teks kosong.");
    // STT tanpa mesin apa pun → 501 NO_STT; rekaman < 800 byte → teks kosong tanpa galat
    let r = app.raw("POST", "/api/voice/stt", wav(5000), "audio/wav").await;
    assert_eq!(r.status().as_u16(), 501);
    assert_eq!(r.json::<Value>().await.unwrap()["code"], "NO_STT");
    let r = app.raw("POST", "/api/voice/stt", vec![0u8; 100], "audio/wav").await;
    assert_eq!(r.status().as_u16(), 200);
    assert_eq!(r.json::<Value>().await.unwrap(), json!({ "text": "", "ms": 0 }));
    // whisper dipilih tapi biner/model tidak ada → galat jelas (bukan menggantung)
    app.api("PUT", "/api/settings", Some(json!({ "voice": { "stt": { "kind": "whisper.cpp" } } }))).await;
    let r = app.raw("POST", "/api/voice/stt", wav(5000), "audio/wav").await;
    assert_eq!(r.status().as_u16(), 502);
    assert!(r.json::<Value>().await.unwrap()["error"].as_str().unwrap().contains("whisper-server tidak ditemukan"));
    let (_, w, _) = app.api("POST", "/api/voice/warmup", None).await;
    assert_eq!(w["ok"], false);
    // unduhan model: ukuran tak dikenal ditolak
    let (st, j, _) = app.api("POST", "/api/voice/whisper-model", Some(json!({ "size": "raksasa" }))).await;
    assert_eq!(st, 400);
    assert_eq!(j["error"], "Ukuran model tidak dikenal.");
    // pekerjaan/suara tidak ada
    assert_eq!(app.api("GET", "/api/voice/f5/jobs/tidak-ada", None).await.0, 404);
    assert_eq!(app.api("PUT", "/api/voice/f5/voices/tidak-ada", Some(json!({ "name": "x" }))).await.0, 404);
    assert_eq!(app.get_raw("/api/voice/f5/voices/tidak-ada/audio/ref", None).await.status().as_u16(), 404);
    // semua rute /api/voice/* sudah terdaftar (tidak ada NOT_PORTED)
    for (m, p) in [("GET", "/api/voice/status"), ("GET", "/api/voice/f5"), ("DELETE", "/api/voice/f5/install"), ("DELETE", "/api/voice/whisper-model"), ("POST", "/api/voice/warmup")] {
        let (st, j, _) = app.api(m, p, None).await;
        assert_ne!(j["code"], "NOT_PORTED", "{m} {p}");
        assert_eq!(st, 200, "{m} {p}");
    }
}

#[tokio::test]
async fn f5_unggah_rekaman_jadi_suara_siap_lalu_uji_tts_dan_stt() {
    let py = need_python!();
    let dir = tmp("f5fake-");
    let script = dir.join("fake_sidecar.py");
    std::fs::write(&script, FAKE_SIDECAR).unwrap();
    let app = App::start(&[("NEVA_VOICE_PYTHON", py), ("NEVA_VOICE_SCRIPT", script.display().to_string()), ("FAKE_VOICE_SLOW", "250".into())]).await;

    let (_, st, _) = app.api("GET", "/api/voice/f5", None).await;
    assert_eq!(st["installed"], true);
    assert_eq!(st["voices"], json!([]));
    assert_eq!(st["preset"], "indof5");
    assert_eq!(st["sttModel"], "large-v3-turbo");
    assert_eq!(st["englishOnlyWarning"], false); // bawaan multibahasa, cocok untuk bahasa id
    // sisa tes ini memeriksa alur model distil (hanya Inggris)
    app.api("PUT", "/api/settings", Some(json!({ "voice": { "stt": { "distil": { "model": "distil-large-v3" } } } }))).await;
    let (_, st, _) = app.api("GET", "/api/voice/f5", None).await;
    assert_eq!(st["englishOnlyWarning"], true);

    assert_eq!(app.raw("POST", "/api/voice/f5/voices?name=x", vec![0u8; 100], "application/octet-stream").await.status().as_u16(), 400);

    let audio = wav(6000);
    let r0 = app.raw("POST", "/api/voice/f5/voices?name=Suara%20Uji&filename=rekam.wav", audio.clone(), "application/octet-stream").await;
    assert_eq!(r0.status().as_u16(), 200);
    let mut job: Value = r0.json().await.unwrap();
    assert_eq!(job["state"], "running");
    let keys: Vec<&str> = job["steps"].as_array().unwrap().iter().map(|s| s["key"].as_str().unwrap()).collect();
    assert_eq!(keys, ["simpan", "baca", "transkrip", "model", "contoh"]);
    // sedang berjalan → rekaman kedua ditolak 409
    assert_eq!(app.raw("POST", "/api/voice/f5/voices?name=lain", audio.clone(), "application/octet-stream").await.status().as_u16(), 409);

    let id = job["id"].as_str().unwrap().to_string();
    let mut seen = std::collections::BTreeSet::new();
    for _ in 0..80 {
        if job["state"] != "running" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(120)).await;
        job = app.api("GET", &format!("/api/voice/f5/jobs/{id}"), None).await.1;
        for s in job["steps"].as_array().unwrap() {
            if s["state"] == "run" {
                seen.insert(s["key"].as_str().unwrap().to_string());
            }
        }
    }
    assert_eq!(job["state"], "done", "{job}");
    assert!(seen.len() >= 2, "langkah harus terlihat berjalan satu per satu: {seen:?}");
    assert!(job["steps"].as_array().unwrap().iter().all(|s| s["state"] == "ok"), "{}", job["steps"]);
    assert!(job["steps"][1]["detail"].as_str().unwrap().contains("9.5 dtk dipakai dari 31.2 dtk"), "{}", job["steps"][1]);
    assert!(job["steps"][2]["detail"].as_str().unwrap().contains("distil-large-v3|id"), "{}", job["steps"][2]);
    // Log nyata (bukan animasi): tiap langkah tercatat dengan waktu, urut, dan hasil akhirnya.
    let log: Vec<String> = job["log"].as_array().expect("job harus punya log").iter().map(|l| l["m"].as_str().unwrap().to_string()).collect();
    assert!(log.iter().any(|m| m.starts_with("▶ Menyimpan rekaman")), "{log:?}");
    assert!(log.iter().any(|m| m.starts_with("✔ Memuat model F5-TTS")), "{log:?}");
    assert!(log.iter().any(|m| m.starts_with("✔ Membuat contoh suara")), "{log:?}");
    let ts: Vec<u64> = job["log"].as_array().unwrap().iter().map(|l| l["t"].as_u64().unwrap()).collect();
    assert!(ts.windows(2).all(|w| w[0] <= w[1]), "log harus urut waktu: {ts:?}");

    let (_, st, _) = app.api("GET", "/api/voice/f5", None).await;
    assert_eq!(st["voices"].as_array().unwrap().len(), 1);
    let v = st["voices"][0].clone();
    let vid = v["id"].as_str().unwrap().to_string();
    assert_eq!(v["name"], "Suara Uji");
    assert_eq!(v["hasSample"], true);
    assert_eq!(v["needsReview"], true); // distil=Inggris, preset Indonesia
    assert_eq!(st["activeVoice"], vid.as_str()); // suara pertama otomatis dipakai
    assert_eq!(app.get_raw(&format!("/api/voice/f5/voices/{vid}/audio/ref"), None).await.status().as_u16(), 200);
    let smp = app.get_raw(&format!("/api/voice/f5/voices/{vid}/audio/contoh"), None).await;
    assert_eq!(smp.headers()["content-type"], "audio/wav");
    assert!(String::from_utf8_lossy(&smp.bytes().await.unwrap()).contains("Halo, aku NeVa"));
    // audio suara bisa di-seek (Range)
    let part = app.get_raw(&format!("/api/voice/f5/voices/{vid}/audio/contoh"), Some("bytes=0-3")).await;
    assert_eq!(part.status().as_u16(), 206);
    assert_eq!(&part.bytes().await.unwrap()[..], b"RIFF");
    // berkas fisik ada di folder Suara
    assert!(app.voice_dir().join("referensi").join(&vid).join("ref.wav").exists());
    assert!(app.voice_dir().join("py").join("neva_voice.py").exists());

    // uji TTS tanpa mengaktifkan F5 (engine paksa) → audio + angka waktu
    let t1 = app.client.post(format!("{}/api/voice/tts", app.base)).header("Cookie", format!("neva_token={}", app.token)).json(&json!({ "text": "selamat pagi", "voiceId": vid, "engine": "f5tts" })).send().await.unwrap();
    assert_eq!(t1.status().as_u16(), 200);
    assert_eq!(t1.headers()["x-neva-ms"], "1234");
    assert_eq!(t1.headers()["x-neva-audio-sec"], "2.5");
    let body = String::from_utf8_lossy(&t1.bytes().await.unwrap()).to_string();
    assert!(body.starts_with("RIFFxxxxWAVE|indof5|halo ini rekaman ") && body.ends_with("|selamat pagi"), "{body}");
    assert_eq!(app.api("POST", "/api/voice/tts", Some(json!({ "text": "halo" }))).await.0, 501); // tts.kind masih browser

    // aktifkan F5-TTS + distil-whisper
    app.api("PUT", "/api/settings", Some(json!({ "voice": { "tts": { "kind": "f5tts" }, "stt": { "kind": "distil-whisper", "lang": "en" } } }))).await;
    let (_, s, _) = app.api("GET", "/api/voice/status", None).await;
    assert_eq!((s["tts"]["kind"].as_str(), s["tts"]["ready"].as_bool()), (Some("f5tts"), Some(true)));
    assert_eq!((s["stt"]["kind"].as_str(), s["stt"]["ready"].as_bool()), (Some("distil-whisper"), Some(true)));
    assert_eq!(s["f5"]["running"], true);
    assert_eq!(app.api("POST", "/api/voice/tts", Some(json!({ "text": "halo dunia" }))).await.0, 200);
    let s1: Value = app.raw("POST", "/api/voice/stt", wav(4000), "audio/wav").await.json().await.unwrap();
    assert_eq!(s1["engine"], "distil-whisper");
    assert!(s1["text"].as_str().unwrap().ends_with("(distil-large-v3|en) ok"), "{s1}");
    assert_eq!(app.api("POST", "/api/voice/warmup", None).await.1["ok"], true);

    // sunting teks rekaman: contoh lama dibuang, needsReview hilang; ganti nama
    let (st, u, _) = app.api("PUT", &format!("/api/voice/f5/voices/{vid}"), Some(json!({ "refText": "Teks yang benar.", "name": "Baru" }))).await;
    assert_eq!(st, 200);
    assert_eq!((u["refText"].as_str(), u["needsReview"].as_bool(), u["hasSample"].as_bool(), u["name"].as_str()), (Some("Teks yang benar."), Some(false), Some(false), Some("Baru")));
    let t2 = app.api("POST", "/api/voice/tts", Some(json!({ "text": "cek" }))).await;
    assert!(t2.2.ends_with("|Teks yang benar.|cek"), "{}", t2.2);

    // hapus → suara aktif dikosongkan, berkas hilang
    app.api("DELETE", &format!("/api/voice/f5/voices/{vid}"), None).await;
    let (_, st, _) = app.api("GET", "/api/voice/f5", None).await;
    assert_eq!(st["voices"], json!([]));
    assert_eq!(st["activeVoice"], "");
    assert!(!app.voice_dir().join("referensi").join(&vid).exists());
    let (st, j, _) = app.api("POST", "/api/voice/tts", Some(json!({ "text": "x", "engine": "f5tts" }))).await;
    assert_eq!(st, 502); // tak ada suara → pesan jelas
    assert!(j["error"].as_str().unwrap().contains("Belum ada suara F5-TTS"));
    assert!(!app.api("GET", "/api/state", None).await.2.contains("rahasia"));
}

#[tokio::test]
async fn f5_rekaman_gagal_tidak_meninggalkan_sisa() {
    let py = need_python!();
    let dir = tmp("f5bad-");
    // sidecar yang menolak /prep
    let script = dir.join("bad.py");
    std::fs::write(&script, FAKE_SIDECAR.replace("if u.path == '/prep':", "if u.path == '/prep':\n            return self.js({'error': 'rekaman rusak'}, 500)\n        if False:")).unwrap();
    let app = App::start(&[("NEVA_VOICE_PYTHON", py), ("NEVA_VOICE_SCRIPT", script.display().to_string())]).await;
    let r = app.raw("POST", "/api/voice/f5/voices?name=Rusak", wav(6000), "application/octet-stream").await;
    let mut job: Value = r.json().await.unwrap();
    let id = job["id"].as_str().unwrap().to_string();
    for _ in 0..60 {
        if job["state"] != "running" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        job = app.api("GET", &format!("/api/voice/f5/jobs/{id}"), None).await.1;
    }
    assert_eq!(job["state"], "error", "{job}");
    assert!(job["error"].as_str().unwrap().contains("rekaman rusak"));
    assert_eq!(job["steps"][1]["state"], "err");
    assert!(!app.voice_dir().join("referensi").join(&id).exists(), "gagal sebelum jadi profil: tidak boleh ada sisa");
    // setelah gagal, rekaman baru boleh diproses lagi (tidak terkunci)
    let r = app.raw("POST", "/api/voice/f5/voices?name=Lagi", wav(6000), "application/octet-stream").await;
    assert_eq!(r.status().as_u16(), 200);
}

#[cfg(unix)]
#[tokio::test]
async fn whisper_cpp_tiruan_stt_lalu_semua_proses_anak_berhenti_saat_aplikasi_ditutup() {
    let py = need_python!();
    let dir = tmp("wfake-");
    let script = dir.join("fake_whisper.py");
    std::fs::write(&script, FAKE_WHISPER).unwrap();
    let pid_file = dir.join("whisper.pid");
    let args_file = dir.join("whisper.args");
    let mut app = App::start(&[("FAKE_PID_FILE", pid_file.display().to_string()), ("FAKE_ARGS_FILE", args_file.display().to_string())]).await;
    // whisper-server tiruan + model ggml tiruan di folder Suara
    write_exec(&app.voice_dir(), "whisper-server", &py, &script);
    std::fs::write(app.voice_dir().join("ggml-small.bin"), b"model").unwrap();
    std::fs::write(app.voice_dir().join("ggml-base.bin"), b"model").unwrap();

    let (_, s, _) = app.api("GET", "/api/voice/status", None).await;
    assert_eq!(s["stt"]["kind"], "whisper.cpp");
    assert_eq!(s["stt"]["ready"], true);
    assert!(s["stt"]["model"].as_str().unwrap().ends_with("ggml-small.bin"), "model 'small' diutamakan: {}", s["stt"]["model"]);
    assert_eq!(s["stt"]["running"], false);

    let r = app.raw("POST", "/api/voice/stt?wake=1", wav(5000), "audio/wav").await;
    assert_eq!(r.status().as_u16(), 200);
    let j: Value = r.json().await.unwrap();
    assert_eq!(j["engine"], "whisper.cpp");
    assert_eq!(j["text"], "Hai Neva, tolong buka folder proyek. (ok|multipart)"); // [BLANK_AUDIO] dibuang, multipart benar
    let args = std::fs::read_to_string(&args_file).unwrap();
    assert!(args.contains("-m") && args.contains("ggml-small.bin") && args.contains("--host 127.0.0.1") && args.contains("-l id") && args.ends_with("-nt"), "{args}");
    assert_eq!(app.api("GET", "/api/voice/status", None).await.1["stt"]["running"], true);

    // pemanggilan kedua memakai proses yang sama (tidak menjalankan ulang)
    let pid1 = std::fs::read_to_string(&pid_file).unwrap();
    let r = app.raw("POST", "/api/voice/stt", wav(5000), "audio/webm").await;
    assert_eq!(r.status().as_u16(), 200);
    assert_eq!(std::fs::read_to_string(&pid_file).unwrap(), pid1);
    assert_eq!(app.api("POST", "/api/voice/warmup", None).await.1["ok"], true);

    // aplikasi ditutup → whisper-server ikut berhenti
    let pid: u32 = pid1.trim().parse().unwrap();
    assert!(pid_alive(pid));
    app.stop();
    assert!(wait_for(|| !pid_alive(pid), 5000).await, "whisper-server menggantung setelah aplikasi ditutup");
}

#[cfg(unix)]
#[tokio::test]
async fn sidecar_f5_berhenti_saat_aplikasi_ditutup() {
    let py = need_python!();
    let dir = tmp("f5pid-");
    let script = dir.join("fake_sidecar.py");
    std::fs::write(&script, FAKE_SIDECAR).unwrap();
    let pid_file = dir.join("sidecar.pid");
    let mut app = App::start(&[("NEVA_VOICE_PYTHON", py), ("NEVA_VOICE_SCRIPT", script.display().to_string()), ("FAKE_SIDECAR_PID_FILE", pid_file.display().to_string())]).await;
    app.api("PUT", "/api/settings", Some(json!({ "voice": { "stt": { "kind": "distil-whisper" } } }))).await;
    let r = app.raw("POST", "/api/voice/stt", wav(4000), "audio/wav").await;
    assert_eq!(r.status().as_u16(), 200);
    let pid: u32 = std::fs::read_to_string(&pid_file).unwrap().trim().parse().unwrap();
    assert!(pid_alive(pid));
    app.stop();
    assert!(wait_for(|| !pid_alive(pid), 5000).await, "sidecar menggantung setelah aplikasi ditutup");
}

#[cfg(unix)]
#[tokio::test]
async fn piper_tiruan_menghasilkan_wav_dan_pesan_jelas_bila_tidak_lengkap() {
    let py = need_python!();
    let dir = tmp("pfake-");
    let script = dir.join("fake_piper.py");
    std::fs::write(&script, FAKE_PIPER).unwrap();
    let text_file = dir.join("piper.txt");
    let app = App::start(&[("FAKE_PIPER_TEXT", text_file.display().to_string())]).await;
    app.api("PUT", "/api/settings", Some(json!({ "voice": { "tts": { "kind": "piper" } } }))).await;
    // belum ada piper/suara → pesan jelas, bukan menggantung
    let (st, j, _) = app.api("POST", "/api/voice/tts", Some(json!({ "text": "halo" }))).await;
    assert_eq!(st, 502);
    assert!(j["error"].as_str().unwrap().contains("piper tidak ditemukan"), "{j}");
    assert_eq!(app.api("GET", "/api/voice/status", None).await.1["tts"]["ready"], false);
    write_exec(&app.voice_dir(), "piper", &py, &script);
    let (st, j, _) = app.api("POST", "/api/voice/tts", Some(json!({ "text": "halo" }))).await;
    assert_eq!(st, 502);
    assert!(j["error"].as_str().unwrap().contains("Suara Piper belum lengkap"), "{j}");
    std::fs::write(app.voice_dir().join("id.onnx"), b"onnx").unwrap();
    assert_eq!(app.api("GET", "/api/voice/status", None).await.1["tts"]["ready"], false); // belum ada .onnx.json
    std::fs::write(app.voice_dir().join("id.onnx.json"), b"{}").unwrap();
    let (_, s, _) = app.api("GET", "/api/voice/status", None).await;
    assert_eq!(s["tts"]["ready"], true);
    assert!(s["tts"]["voice"].as_str().unwrap().ends_with("id.onnx"));
    let r = app.raw("POST", "/api/voice/tts", serde_json::to_vec(&json!({ "text": "selamat pagi" })).unwrap(), "application/json").await;
    assert_eq!(r.status().as_u16(), 200);
    assert_eq!(r.headers()["content-type"], "audio/wav");
    let b = r.bytes().await.unwrap();
    assert_eq!(&b[..4], b"RIFF");
    assert_eq!(b.len(), 44 + 3200);
    assert_eq!(std::fs::read_to_string(&text_file).unwrap(), "selamat pagi\n");
}

#[derive(Default)]
struct Seen {
    stt_auth: Option<String>,
    stt_body_ok: bool,
    tts_body: Option<Value>,
    tts_auth: Option<String>,
}

#[tokio::test]
async fn server_openai_kompatibel_untuk_stt_dan_tts_kunci_tidak_bocor() {
    let seen = Arc::new(Mutex::new(Seen::default()));
    async fn stt(State(s): State<Arc<Mutex<Seen>>>, h: HeaderMap, body: Bytes) -> Response {
        let t = String::from_utf8_lossy(&body).to_string();
        let mut g = s.lock().unwrap();
        g.stt_auth = h.get("authorization").and_then(|v| v.to_str().ok()).map(String::from);
        g.stt_body_ok = h.get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").starts_with("multipart/form-data") && t.contains("name=\"model\"\r\n\r\nwhisper-1") && t.contains("name=\"language\"\r\n\r\nid") && t.contains("name=\"file\"; filename=\"rekaman.wav\"");
        axum::Json(json!({ "text": " halo dari server  [MUSIK] (tepuk tangan) openai " })).into_response()
    }
    async fn tts(State(s): State<Arc<Mutex<Seen>>>, h: HeaderMap, body: Bytes) -> Response {
        let mut g = s.lock().unwrap();
        g.tts_auth = h.get("authorization").and_then(|v| v.to_str().ok()).map(String::from);
        g.tts_body = serde_json::from_slice(&body).ok();
        let mut r = Response::new(Body::from(b"RIFFfake-openai-audio".to_vec()));
        r.headers_mut().insert("content-type", HeaderValue::from_static("audio/wav"));
        r
    }
    let port = serve(Router::new().route("/v1/audio/transcriptions", post(stt)).route("/v1/audio/speech", post(tts)).with_state(seen.clone())).await;
    let app = App::start(&[]).await;
    let url = format!("http://127.0.0.1:{port}/");
    app.api("PUT", "/api/settings", Some(json!({ "voice": { "stt": { "kind": "openai", "url": url, "apiKey": "rahasia-stt-123" }, "tts": { "kind": "openai", "url": url, "apiKey": "rahasia-tts-456", "voice": "nova", "rate": 1.25 } } }))).await;

    let (_, s, _) = app.api("GET", "/api/voice/status", None).await;
    assert_eq!((s["stt"]["kind"].as_str(), s["stt"]["ready"].as_bool(), s["tts"]["ready"].as_bool()), (Some("openai"), Some(true), Some(true)));
    let r = app.raw("POST", "/api/voice/stt", wav(5000), "audio/wav").await;
    assert_eq!(r.status().as_u16(), 200);
    let j: Value = r.json().await.unwrap();
    assert_eq!(j["text"], "halo dari server openai");
    assert_eq!(j["engine"], "openai");
    {
        let g = seen.lock().unwrap();
        assert_eq!(g.stt_auth.as_deref(), Some("Bearer rahasia-stt-123"));
        assert!(g.stt_body_ok, "badan multipart STT salah");
    }
    let r = app.raw("POST", "/api/voice/tts", serde_json::to_vec(&json!({ "text": "selamat siang" })).unwrap(), "application/json").await;
    assert_eq!(r.status().as_u16(), 200);
    assert_eq!(r.headers()["content-type"], "audio/wav");
    assert_eq!(&r.bytes().await.unwrap()[..], b"RIFFfake-openai-audio");
    {
        let g = seen.lock().unwrap();
        assert_eq!(g.tts_auth.as_deref(), Some("Bearer rahasia-tts-456"));
        assert_eq!(g.tts_body.clone().unwrap(), json!({ "model": "tts-1", "input": "selamat siang", "voice": "nova", "response_format": "wav", "speed": 1.25 }));
    }
    // kunci tidak pernah keluar ke UI
    let st = app.api("GET", "/api/state", None).await.2;
    assert!(!st.contains("rahasia-stt-123") && !st.contains("rahasia-tts-456"), "kunci bocor di /api/state");
    let ss = app.api("GET", "/api/voice/status", None).await.2;
    assert!(!ss.contains("rahasia"), "kunci bocor di /api/voice/status");
    // alamat server suara kosong → pesan jelas
    app.api("PUT", "/api/settings", Some(json!({ "voice": { "tts": { "url": "" } } }))).await;
    let (st, j, _) = app.api("POST", "/api/voice/tts", Some(json!({ "text": "x" }))).await;
    assert_eq!(st, 502);
    assert_eq!(j["error"], "Alamat server suara belum diisi.");
}

#[tokio::test]
async fn unduh_model_whisper_progres_selesai_dan_bisa_dibatalkan() {
    async fn tiny() -> Response {
        Response::new(Body::from(vec![7u8; 300_000]))
    }
    async fn slow() -> Response {
        let s = futures_util::stream::unfold(0u32, |i| async move {
            if i >= 100 {
                return None;
            }
            tokio::time::sleep(Duration::from_millis(40)).await;
            Some((Ok::<Bytes, std::io::Error>(Bytes::from(vec![1u8; 10_000])), i + 1))
        });
        let mut r = Response::new(Body::from_stream(s));
        r.headers_mut().insert("content-length", HeaderValue::from(1_000_000u64));
        r
    }
    let port = serve(Router::new().route("/ggerganov/whisper.cpp/resolve/main/ggml-tiny.bin", get(tiny)).route("/ggerganov/whisper.cpp/resolve/main/ggml-base.bin", get(slow))).await;
    let app = App::start(&[("NEVA_HF_BASE", format!("http://127.0.0.1:{port}"))]).await;

    let (st, j, _) = app.api("POST", "/api/voice/whisper-model", Some(json!({ "size": "tiny" }))).await;
    assert_eq!(st, 200);
    assert_eq!(j["state"], "downloading");
    assert_eq!(j["size"], "tiny");
    let mut last = Value::Null;
    for _ in 0..100 {
        last = app.api("GET", "/api/voice/status", None).await.1["install"].clone();
        if last["state"] != "downloading" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(last["state"], "ready", "{last}");
    assert_eq!((last["done"].as_u64(), last["total"].as_u64()), (Some(300_000), Some(300_000)));
    assert_eq!(std::fs::metadata(app.voice_dir().join("ggml-tiny.bin")).unwrap().len(), 300_000);
    let (_, s, _) = app.api("GET", "/api/voice/status", None).await;
    assert!(s["stt"]["model"].as_str().unwrap().ends_with("ggml-tiny.bin"));

    // unduhan lambat: yang kedua ditolak selagi berjalan, lalu dibatalkan
    let (st, j, _) = app.api("POST", "/api/voice/whisper-model", Some(json!({ "size": "base" }))).await;
    assert_eq!((st, j["state"].as_str()), (200, Some("downloading")));
    let (st, j, _) = app.api("POST", "/api/voice/whisper-model", Some(json!({ "size": "small" }))).await;
    assert_eq!(st, 400);
    assert_eq!(j["error"], "Unduhan model suara sedang berjalan.");
    tokio::time::sleep(Duration::from_millis(400)).await;
    let mid = app.api("GET", "/api/voice/status", None).await.1["install"].clone();
    assert_eq!(mid["state"], "downloading");
    assert!(mid["done"].as_u64().unwrap() > 0 && mid["total"].as_u64() == Some(1_000_000), "{mid}");
    assert_eq!(app.api("DELETE", "/api/voice/whisper-model", None).await.1["ok"], true);
    let mut st = Value::Null;
    for _ in 0..60 {
        st = app.api("GET", "/api/voice/status", None).await.1["install"].clone();
        if st["state"] != "downloading" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(st["state"], "idle", "{st}");
    assert!(!app.voice_dir().join("ggml-base.bin").exists(), "unduhan yang dibatalkan tidak boleh tampak sebagai model utuh");
}

#[tokio::test]
async fn api_file_mendukung_range_untuk_audio_besar() {
    let app = App::start(&[]).await;
    let f = app.home.join("workspace").join("klip.wav");
    let data: Vec<u8> = (0..5000u32).map(|i| (i % 251) as u8).collect();
    std::fs::write(&f, &data).unwrap();
    let url = format!("/api/file?path={}", f.display());

    let full = app.get_raw(&url, None).await;
    assert_eq!(full.status().as_u16(), 200);
    assert_eq!(full.headers()["accept-ranges"], "bytes");
    assert_eq!(full.headers()["content-length"], "5000");
    assert!(full.headers().get("content-security-policy").is_some());
    assert_eq!(full.bytes().await.unwrap().to_vec(), data);

    let p = app.get_raw(&url, Some("bytes=100-199")).await;
    assert_eq!(p.status().as_u16(), 206);
    assert_eq!(p.headers()["content-range"], "bytes 100-199/5000");
    assert_eq!(p.headers()["content-length"], "100");
    assert_eq!(p.bytes().await.unwrap().to_vec(), data[100..200].to_vec());

    let open = app.get_raw(&url, Some("bytes=4990-")).await;
    assert_eq!(open.status().as_u16(), 206);
    assert_eq!(open.headers()["content-range"], "bytes 4990-4999/5000");
    assert_eq!(open.bytes().await.unwrap().to_vec(), data[4990..].to_vec());

    let tail = app.get_raw(&url, Some("bytes=-16")).await;
    assert_eq!(tail.status().as_u16(), 206);
    assert_eq!(tail.bytes().await.unwrap().to_vec(), data[4984..].to_vec());

    let bad = app.get_raw(&url, Some("bytes=9000-")).await;
    assert_eq!(bad.status().as_u16(), 416);
    assert_eq!(bad.headers()["content-range"], "bytes */5000");

    // keamanan tetap: di luar folder yang diizinkan ditolak, tipe tak dikenal ditolak
    assert_eq!(app.get_raw("/api/file?path=/etc/passwd", None).await.status().as_u16(), 403);
    let t = app.home.join("workspace").join("x.exe");
    std::fs::write(&t, b"x").unwrap();
    assert_eq!(app.get_raw(&format!("/api/file?path={}", t.display()), None).await.status().as_u16(), 415);
    assert_eq!(app.get_raw(&format!("/api/file?path={}/tidak-ada.wav", app.home.join("workspace").display()), None).await.status().as_u16(), 404);
}
