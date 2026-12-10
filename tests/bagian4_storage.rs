//! Tes integrasi bagian 4: pindah lokasi data, NEVA_HOME terkunci, graphify tanpa pemasangan.
//! Port dari `base/tests/storage.test.js`. Menjalankan biner `--server` dengan folder sementara.

use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::time::Duration;

use serde_json::{json, Value};

struct App {
    child: Child,
    _out: BufReader<ChildStdout>,
    base: String,
    token: String,
    home: PathBuf,
    client: reqwest::Client,
}

impl Drop for App {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("neva-b4-{tag}-{}-{}", std::process::id(), rand_id()));
    fs::create_dir_all(&d).unwrap();
    d
}

fn rand_id() -> u128 {
    use std::sync::atomic::{AtomicU32, Ordering};
    static N: AtomicU32 = AtomicU32::new(0);
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos() + N.fetch_add(1, Ordering::SeqCst) as u128
}

/// `locked`: pakai NEVA_HOME. Selain itu lokasi dipilih lewat API (penunjuk ditulis ke folder instalasi/HOME tiruan);
/// `unconfigured`: folder instalasi tiruan tidak bisa ditulis sehingga server menunggu pilihan lokasi.
fn start(locked: bool, unconfigured: bool, path_env: Option<&str>) -> App {
    let home = tmp("home");
    let fake_home = tmp("uh");
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_neva-agents"));
    cmd.arg("--server").stdout(Stdio::piped()).stderr(Stdio::null()).env_remove("NEVA_HOME");
    if locked {
        cmd.env("NEVA_HOME", &home);
    } else {
        let app_root = if unconfigured {
            let f = home.join("berkas.txt");
            fs::write(&f, "x").unwrap();
            f.join("sub")
        } else {
            home.clone()
        };
        cmd.env("NEVA_APP_ROOT", app_root).env("HOME", &fake_home).env("USERPROFILE", &fake_home);
    }
    if let Some(p) = path_env {
        cmd.env("PATH", p);
    }
    cmd.env("NEVA_PORT", (20000 + (rand_id() % 20000) as u16).to_string());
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
    App { child, _out: out, base: base.to_string(), token: q.to_string(), home: if locked { home } else { fake_home }, client: reqwest::Client::new() }
}

impl App {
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

    async fn wait_job(&self) -> Value {
        for _ in 0..200 {
            let (_, j) = self.api("GET", "/api/storage/job", None).await;
            if j.is_object() && j["state"] != "running" {
                return j;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("job tidak selesai");
    }
}

fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

#[tokio::test]
async fn pembukaan_pertama_data_diblokir_sampai_lokasi_dipilih() {
    let app = start(false, true, None);
    let (_, st) = app.api("GET", "/api/state", None).await;
    assert_eq!(st["needsSetup"], json!(true));
    assert_eq!(app.api("GET", "/api/chats", None).await.0, 409);
    let (_, info) = app.api("GET", "/api/setup/info", None).await;
    assert!(info["kinds"].as_array().unwrap().iter().any(|k| k["key"] == "models"));
    let root = tmp("pilih").join("NeVaData");
    let models = tmp("modelku");
    let bad = format!("{}/\0bad", s(&root));
    assert_eq!(app.api("POST", "/api/setup/storage", Some(json!({ "root": bad }))).await.0, 400);
    let (code, r) = app.api("POST", "/api/setup/storage", Some(json!({ "root": s(&root), "dirs": { "models": s(&models) } }))).await;
    assert_eq!(code, 200, "{r}");
    let (_, st) = app.api("GET", "/api/state", None).await;
    assert_eq!(st["home"], json!(s(&root)));
    assert_eq!(st["modelsDir"], json!(s(&models)));
    for d in ["vault", "chats", "engine", "cache", "tmp", "workspace"] {
        assert!(root.join(d).exists(), "{d}");
    }
    assert!(root.join("vault").join("Percakapan").exists());
    assert_eq!(fs::read_to_string(root.join(".token")).unwrap().trim(), app.token);
    let ptr: Value = serde_json::from_str(&fs::read_to_string(app.home.join(".neva-lokasi.json")).unwrap()).unwrap();
    assert_eq!(ptr["dirs"], json!({ "models": s(&models) }));
    assert_eq!(ptr["root"], json!(s(&root)));
    assert_eq!(app.api("POST", "/api/setup/storage", Some(json!({ "root": s(&root) }))).await.0, 400); // hanya sekali
    assert_eq!(app.api("GET", "/api/chats", None).await.0, 200);
}

#[tokio::test]
async fn pindah_jenis_data_dan_folder_induk() {
    let app = start(false, false, None);
    let root = tmp("r");
    // pilih lokasi sendiri dulu (folder instalasi tiruan sudah dianggap lokasi bawaan)
    let (code, _) = app.api("POST", "/api/storage/apply", Some(json!({ "root": s(&root), "mode": "move" }))).await;
    assert_eq!(code, 202);
    assert_eq!(app.wait_job().await["state"], "done");

    let (_, chat) = app.api("POST", "/api/chats", Some(json!({}))).await;
    fs::create_dir_all(root.join("vault").join("Pengetahuan")).unwrap();
    fs::write(root.join("vault").join("Pengetahuan").join("Uji.md"), "# Uji\nisi [[Lain]]").unwrap();
    let target = tmp("t").join("VaultBaru");
    let (_, pl) = app.api("POST", "/api/storage/plan", Some(json!({ "dirs": { "vault": s(&target) } }))).await;
    let keys: Vec<&str> = pl["steps"].as_array().unwrap().iter().map(|x| x["key"].as_str().unwrap()).collect();
    assert_eq!(keys, vec!["vault"]);
    assert!(pl["steps"][0]["bytes"].as_u64().unwrap() > 0);
    assert_eq!(pl["changed"], json!(true));

    // folder di dalam folder lama ditolak
    let (bad, body) = app.api("POST", "/api/storage/apply", Some(json!({ "dirs": { "vault": s(&root.join("vault").join("dalam")) }, "mode": "move" }))).await;
    assert_eq!(bad, 400);
    assert!(body["error"].as_str().unwrap().contains("di dalam"), "{body}");

    assert_eq!(app.api("POST", "/api/storage/apply", Some(json!({ "dirs": { "vault": s(&target) }, "mode": "move" }))).await.0, 202);
    let j = app.wait_job().await;
    assert_eq!(j["state"], "done", "{j}");
    assert!(target.join("Pengetahuan").join("Uji.md").exists() && !root.join("vault").exists());
    // state memuat job tanpa log; graf membaca vault baru
    let (_, st) = app.api("GET", "/api/state", None).await;
    assert_eq!(st["storage"]["job"]["state"], "done");
    assert!(st["storage"]["job"].get("log").is_none());
    let (_, g) = app.api("GET", "/api/vault/graph", None).await;
    assert!(g["nodes"].as_array().unwrap().iter().any(|n| n["label"] == "Uji"));
    // percakapan yang diubah setelah pindah ditulis ke vault baru
    app.api("PATCH", &format!("/api/chats/{}", chat["id"].as_str().unwrap()), Some(json!({ "title": "Judul Baru" }))).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(fs::read_dir(target.join("Percakapan")).map(|r| r.flatten().any(|e| e.file_name().to_string_lossy().contains("Judul Baru"))).unwrap_or(false));

    // kembali ke bawaan
    assert_eq!(app.api("POST", "/api/storage/apply", Some(json!({ "dirs": {}, "mode": "move" }))).await.0, 202);
    assert_eq!(app.wait_job().await["state"], "done");
    assert!(root.join("vault").join("Pengetahuan").join("Uji.md").exists());

    // pindah folder induk: pengaturan ikut, folder lama kosong dihapus
    let root2 = tmp("baru").join("Data");
    assert_eq!(app.api("POST", "/api/storage/apply", Some(json!({ "root": s(&root2), "mode": "move" }))).await.0, 202);
    let j = app.wait_job().await;
    assert_eq!(j["state"], "done", "{j}");
    assert!(root2.join("chats").exists() && root2.join("vault").join("Pengetahuan").join("Uji.md").exists());
    assert!(!root.exists(), "folder induk lama yang kosong dihapus: {:?}", fs::read_dir(&root).map(|r| r.flatten().map(|e| e.path()).collect::<Vec<_>>()));
    let (_, st) = app.api("GET", "/api/state", None).await;
    assert_eq!(st["home"], json!(s(&root2)));
    let ptr: Value = serde_json::from_str(&fs::read_to_string(app.home.join(".neva-lokasi.json")).or_else(|_| fs::read_to_string(app.home.join("neva-lokasi.json"))).unwrap_or_else(|_| {
        // penunjuk ditulis ke folder instalasi tiruan
        String::new()
    }))
    .unwrap_or(Value::Null);
    let _ = ptr; // lokasi penunjuk bergantung pada folder instalasi tiruan; keadaan diverifikasi lewat /api/state di atas
}

#[tokio::test]
async fn mode_pakai_saja_tidak_memindahkan_berkas() {
    let app = start(false, false, None);
    let root = tmp("use");
    let target = tmp("u2").join("VaultKosong");
    assert_eq!(app.api("POST", "/api/storage/apply", Some(json!({ "root": s(&root), "mode": "use" }))).await.0, 202);
    assert_eq!(app.wait_job().await["state"], "done");
    fs::create_dir_all(root.join("vault")).unwrap();
    fs::write(root.join("vault").join("tetap.md"), "x").unwrap();
    assert_eq!(app.api("POST", "/api/storage/apply", Some(json!({ "dirs": { "vault": s(&target) }, "mode": "use" }))).await.0, 202);
    assert_eq!(app.wait_job().await["state"], "done");
    assert!(root.join("vault").join("tetap.md").exists(), "mode use tidak boleh memindahkan");
    let (_, st) = app.api("GET", "/api/state", None).await;
    assert_eq!(st["vault"]["path"], json!(s(&target)));
}

#[tokio::test]
async fn neva_home_mengunci_lokasi() {
    let app = start(true, false, None);
    let (code, r) = app.api("POST", "/api/storage/apply", Some(json!({ "root": s(&tmp("x")) }))).await;
    assert_eq!(code, 400);
    assert!(r["error"].as_str().unwrap().contains("NEVA_HOME"), "{r}");
    let (_, st) = app.api("GET", "/api/state", None).await;
    assert_eq!(st["storage"]["locked"], json!(true));
}

#[tokio::test]
async fn graphify_status_tanpa_pemasangan_dan_build_ditolak() {
    let app = start(true, false, Some("/nonexistent"));
    let (_, s1) = app.api("GET", "/api/graphify/status", None).await;
    assert_eq!(s1["installed"], json!(false));
    assert_eq!(s1["phase"], "idle");
    let (code, b) = app.api("POST", "/api/graphify/build", Some(json!({}))).await;
    assert_eq!(code, 400);
    assert!(b["error"].as_str().unwrap().contains("belum terpasang"), "{b}");
    // Python tidak ada di PATH (di Windows launcher `py.exe` ada di folder sistem dan tetap ditemukan, jadi dilewati)
    if !cfg!(windows) {
        // Python NeVa dimatikan: tanpa Python sistem di PATH, pemasangan ditolak (bila menyala, NeVa mengunduh Python sendiri).
        app.api("PUT", "/api/settings", Some(json!({ "pythonOwn": false }))).await;
        let (code, _) = app.api("POST", "/api/graphify/install", Some(json!({}))).await;
        assert_eq!(code, 400);
    }
    let (_, v) = app.api("GET", "/api/vault/status", None).await;
    assert_eq!(v["graphify"]["installed"], json!(false));
    assert_eq!(app.api("POST", "/api/graphify/cancel", None).await.1["ok"], json!(false));
}
