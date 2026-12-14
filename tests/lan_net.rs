//! Tes integrasi Bagian 3 (v2.5.0): jaringan LAN, uji kecepatan, kesiapan laptop 2, pemasangan dari laptop utama.
//! Dua proses `neva-agents --server` dijalankan di mesin ini: satu jadi laptop 2 (pembantu), satu laptop utama.
//! Keduanya lewat 127.0.0.1 (alamat loopback diterima sebagai alamat pribadi), jadi tanda tangan HMAC, penjaga
//! (`guard`), rute `/lan/net/*` dan `/lan/prov/*` benar-benar dilewati. Pemasangan nyata (unduhan) tidak dijalankan.

use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};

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

fn rand_id() -> u128 {
    use std::sync::atomic::{AtomicU32, Ordering};
    static N: AtomicU32 = AtomicU32::new(0);
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos() + N.fetch_add(1, Ordering::SeqCst) as u128
}

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("neva-lan-{tag}-{}-{}", std::process::id(), rand_id()));
    fs::create_dir_all(&d).unwrap();
    d
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

fn start(prep: impl FnOnce(&Path)) -> App {
    let home = tmp("home");
    prep(&home);
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_neva-agents"));
    cmd.arg("--server").stdout(Stdio::piped()).stderr(Stdio::null()).env("NEVA_HOME", &home).env("NEVA_PORT", free_port().to_string());
    let mut child = cmd.spawn().expect("biner tidak bisa dijalankan");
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
    let (base, token) = url.split_once("/?t=").unwrap();
    App { child, _out: out, base: base.to_string(), token: token.to_string(), home, client: reqwest::Client::new() }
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
}

/// Alat palsu supaya kesiapan membacanya: Node + npm dan uv, dengan tata letak sesuai OS
/// (Windows: `node\node.exe` + `npm.cmd`, `uv\uv.exe`; lainnya: `node/bin/node` + `npm`, `uv/uv`).
fn fake_tools(home: &Path) {
    let node_root = home.join("engine").join("node");
    let uv = home.join("engine").join("uv");
    fs::create_dir_all(&uv).unwrap();
    if cfg!(windows) {
        fs::create_dir_all(&node_root).unwrap();
        fs::write(node_root.join("node.exe"), "").unwrap();
        fs::write(node_root.join("npm.cmd"), "").unwrap();
        fs::write(uv.join("uv.exe"), "").unwrap();
    } else {
        let bin = node_root.join("bin");
        fs::create_dir_all(&bin).unwrap();
        fs::write(bin.join("node"), "").unwrap();
        fs::write(bin.join("npm"), "").unwrap();
        fs::write(uv.join("uv"), "").unwrap();
    }
    fs::write(node_root.join(".versi"), "v22.0.0").unwrap();
    fs::write(uv.join(".versi"), "0.5.0").unwrap();
}

/// Laptop 2 (berbagi menyala) + laptop utama yang sudah dipasangkan ke sana.
async fn pair() -> (App, App) {
    let helper = start(fake_tools);
    let port = free_port();
    assert_eq!(helper.api("PUT", "/api/settings", Some(json!({ "lan": { "port": port } }))).await.0, 200);
    let (code, v) = helper.api("POST", "/api/lan", Some(json!({ "share": true }))).await;
    assert_eq!(code, 200, "{v}");
    let key = v["key"].as_str().expect("kunci").to_string();
    assert_eq!(v["port"], json!(port));

    let main = start(|_| {});
    let (code, v) = main.api("POST", "/api/lan/helper", Some(json!({ "code": format!("127.0.0.1:{port}#{key}") }))).await;
    assert_eq!(code, 200, "{v}");
    assert_eq!(v["mode"], json!(2), "{v}");
    (helper, main)
}

#[tokio::test]
async fn laptop_2_menampilkan_kode_per_adaptor_firewall_dan_kesiapan() {
    let (helper, main) = pair().await;

    // sisi laptop 2: kode berlabel jenis adaptor, firewall dan kesiapan ikut di layar pembantu
    let (_, v) = helper.api("GET", "/api/lan", None).await;
    assert_eq!(v["prefer"], json!("kabel"));
    for c in v["codes"].as_array().unwrap() {
        assert!(["kabel", "wifi", "lain"].contains(&c["kind"].as_str().unwrap()), "{c}");
        assert!(c["code"].as_str().unwrap().contains('#') && c["recommended"].is_boolean(), "{c}");
    }
    assert!(["ok", "manual", "unknown"].contains(&v["host"]["firewall"].as_str().unwrap()), "{}", v["host"]);
    assert!(v["host"]["firewallCmd"].as_str().unwrap().contains("netsh advfirewall firewall add rule name=\"NeVa LAN\""));
    let tools = &v["host"]["ready"]["tools"];
    assert_eq!(tools["node"], json!(true), "{tools}");
    assert_eq!(tools["uv"], json!(true), "{tools}");
    assert_eq!(tools["git"], json!(false), "{tools}");
    assert_eq!(tools["python"], json!(false), "{tools}");

    // sisi utama: kemampuan laptop 2 (v2, mcp, box, ready) terbaca lewat /lan/ping
    let (_, v) = main.api("GET", "/api/lan", None).await;
    let hp = &v["helper"];
    assert_eq!(hp["v"], json!(2), "{hp}");
    assert!(hp["mcp"].is_boolean() && hp["box"].is_boolean(), "{hp}");
    assert_eq!(hp["ready"]["node"], json!(true), "{hp}");
    assert_eq!(hp["ready"]["git"], json!(false), "{hp}");
    for k in ["python", "node", "uv", "git", "wsl", "box", "ollama", "llama", "suara", "comfyui"] {
        assert!(hp["ready"][k].is_boolean(), "kunci kesiapan {k} hilang: {hp}");
    }
    drop(helper);
}

#[tokio::test]
async fn jaringan_adaptor_dan_perintah_penyiapan_kabel() {
    let (helper, main) = pair().await;
    let (code, n) = main.api("GET", "/api/lan/net", None).await;
    assert_eq!(code, 200, "{n}");
    assert!(n["adapters"].is_array() && n["helperAdapters"].is_array(), "{n}");
    assert_eq!(n["helperConnected"], json!(true));
    assert_eq!(n["prefer"], json!("kabel"));
    assert!(["ok", "manual", "unknown"].contains(&n["helperFirewall"].as_str().unwrap_or("?")), "{n}");
    for a in n["adapters"].as_array().unwrap().iter().chain(n["helperAdapters"].as_array().unwrap()) {
        assert!(a["name"].is_string() && a["ip"].is_string() && a["prefix"].is_u64() && a["linkLocal"].is_boolean() && a["up"].is_boolean(), "{a}");
        assert!(["kabel", "wifi", "lain"].contains(&a["kind"].as_str().unwrap()), "{a}");
    }
    let s = &n["setup"];
    assert_eq!(s["role"], json!("main"));
    assert_eq!((s["thisIp"].as_str(), s["otherIp"].as_str(), s["mask"].as_str()), (Some("192.168.1.10"), Some("192.168.1.20"), Some("255.255.255.0")));
    assert!(s["cmdThis"].as_str().unwrap().starts_with("netsh interface ipv4 set address name=\""), "{s}");
    assert!(s["cmdThis"].as_str().unwrap().ends_with("static 192.168.1.10 255.255.255.0"), "{s}");
    assert!(s["cmdOther"].as_str().unwrap().ends_with("static 192.168.1.20 255.255.255.0"), "{s}");
    assert!(s["cmdUndo"].as_str().unwrap().ends_with("source=dhcp"));

    // di laptop 2 perannya terbalik: IP-nya .20
    let (_, h) = helper.api("GET", "/api/lan/net?fresh=1", None).await;
    assert_eq!(h["setup"]["role"], json!("helper"));
    assert_eq!(h["setup"]["thisIp"], json!("192.168.1.20"));
}

#[tokio::test]
async fn uji_kecepatan_lewat_kabel_loopback() {
    let (_helper, main) = pair().await;
    let (code, r) = main.api("POST", "/api/lan/net/speed", Some(json!({ "mb": 4 }))).await;
    assert_eq!(code, 200, "{r}");
    assert_eq!(r["ok"], json!(true));
    assert_eq!(r["mb"], json!(4));
    assert!(r["bytes"].as_u64().unwrap() >= 4 * 1024 * 1024, "{r}");
    assert!(r["mbps"].as_u64().unwrap() > 0 && r["secs"].as_f64().unwrap() > 0.0, "{r}");
    assert!(["gigabit", "cepat", "lambat"].contains(&r["grade"].as_str().unwrap()), "{r}");
    assert!(r["message"].as_str().unwrap().starts_with('≈'), "{r}");
    assert!(r["latencyMs"].is_u64(), "{r}");

    // di atas batas dijepit ke 64 MB (muatan tidak pernah lebih besar dari itu)
    let (code, r) = main.api("POST", "/api/lan/net/speed", Some(json!({ "mb": 100000 }))).await;
    assert_eq!(code, 200, "{r}");
    assert_eq!(r["mb"], json!(64));
    assert!(r["bytes"].as_u64().unwrap() < 65 * 1024 * 1024);
}

#[tokio::test]
async fn satu_uji_kecepatan_sekaligus() {
    let (_helper, main) = pair().await;
    // dua uji besar bersamaan: yang kedua ditolak dengan pesan jelas, yang pertama tetap selesai
    let (a, b) = tokio::join!(main.api("POST", "/api/lan/net/speed", Some(json!({ "mb": 64 }))), main.api("POST", "/api/lan/net/speed", Some(json!({ "mb": 64 }))));
    let codes = [a.0, b.0];
    assert!(codes.contains(&200), "satu harus berhasil: {a:?} {b:?}");
    if codes.contains(&400) {
        let bad = if a.0 == 400 { &a.1 } else { &b.1 };
        assert!(bad["error"].as_str().unwrap().contains("sedang berjalan"), "{bad}");
    }
    // sesudah selesai boleh lagi
    assert_eq!(main.api("POST", "/api/lan/net/speed", Some(json!({ "mb": 1 }))).await.0, 200);
}

#[tokio::test]
async fn daftar_kelengkapan_laptop_2_dibaca_dari_laptop_utama() {
    let (_helper, main) = pair().await;
    let (code, p) = main.api("GET", "/api/lan/helper/provision", None).await;
    assert_eq!(code, 200, "{p}");
    assert_eq!(p["ok"], json!(true));
    assert_eq!(p["run"]["running"], json!(false));
    let items = p["items"].as_array().unwrap();
    let get = |id: &str| items.iter().find(|i| i["id"] == json!(id)).unwrap_or_else(|| panic!("{id} hilang"));
    assert!(get("node")["installed"].is_string(), "Node palsu harus terbaca: {}", get("node"));
    assert_eq!(get("git")["installed"], Value::Null);
    // model AI tidak lewat LAN: llama.cpp dan Ollama tidak tercentang untuk laptop 2, alat dasar wajib
    assert_eq!(get("llama")["checked"], json!(false));
    assert_eq!(get("ollama")["checked"], json!(false));
    assert_eq!(get("comfyui")["checked"], json!(true));
    assert_eq!(get("python")["required"], json!(true));

    // batalkan saat tidak ada yang berjalan: aman
    let (code, c) = main.api("POST", "/api/lan/helper/provision/cancel", Some(json!({}))).await;
    assert_eq!(code, 200, "{c}");
    assert_eq!(c["running"], json!(false), "{c}");
}

#[tokio::test]
async fn tanpa_laptop_2_semua_rute_baru_menolak_dengan_jelas() {
    let solo = start(|_| {});
    let (code, n) = solo.api("GET", "/api/lan/net", None).await;
    assert_eq!(code, 200, "{n}");
    assert_eq!(n["helperConnected"], json!(false));
    assert_eq!(n["helperAdapters"], json!([]));
    assert_eq!(n["warnWifi"], json!(false));
    for (m, path) in [("POST", "/api/lan/net/speed"), ("GET", "/api/lan/helper/provision"), ("POST", "/api/lan/helper/provision"), ("POST", "/api/lan/helper/provision/cancel")] {
        let (code, e) = solo.api(m, path, Some(json!({}))).await;
        assert_eq!(code, 400, "{path}: {e}");
        assert!(e["error"].as_str().unwrap().contains("tidak terhubung"), "{path}: {e}");
    }
}

#[tokio::test]
async fn sakelar_lan_prefer_mcp_dan_box() {
    let app = start(|_| {});
    let (_, v) = app.api("GET", "/api/lan", None).await;
    // bawaan: mcp aktif, box mati, prefer kabel
    assert_eq!((v["mcp"].clone(), v["box"].clone(), v["prefer"].clone()), (json!(true), json!(false), json!("kabel")));
    assert_eq!(app.api("PUT", "/api/settings", Some(json!({ "lan": { "prefer": "auto", "box": true, "mcp": false } }))).await.0, 200);
    let (_, v) = app.api("GET", "/api/lan", None).await;
    assert_eq!((v["mcp"].clone(), v["box"].clone(), v["prefer"].clone()), (json!(false), json!(true), json!("auto")));
    // nilai prefer yang ngawur dibaca sebagai kabel
    app.api("PUT", "/api/settings", Some(json!({ "lan": { "prefer": "ngawur" } }))).await;
    assert_eq!(app.api("GET", "/api/lan", None).await.1["prefer"], json!("kabel"));
    let _ = &app.home;
}

#[tokio::test]
async fn rute_laptop_2_baru_tidak_bisa_dipanggil_tanpa_tanda_tangan() {
    let (helper, _main) = pair().await;
    let (_, v) = helper.api("GET", "/api/lan", None).await;
    let port = v["port"].as_u64().unwrap();
    let c = reqwest::Client::new();
    for path in ["/lan/net/speed", "/lan/net/info", "/lan/prov/start", "/lan/prov/status", "/lan/prov/cancel"] {
        let r = c.post(format!("http://127.0.0.1:{port}{path}")).header("content-type", "application/json").body("{\"mb\":1}").send().await.unwrap();
        assert_eq!(r.status().as_u16(), 401, "{path} harus di belakang guard");
    }
}
