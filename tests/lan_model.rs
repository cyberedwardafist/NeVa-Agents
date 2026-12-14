//! Tes integrasi v2.5.2: laptop utama mengirim model suara (cache Hugging Face) ke laptop 2 lewat LAN.
//! Dua proses `neva-agents --server` sungguhan lewat 127.0.0.1: tanda tangan HMAC, `guard`, dan rute `/lan/model/*` ikut terlewati.
//! NeVa mengarahkan `HF_HOME` ke `<folder data>/cache/huggingface`, jadi tiap proses punya cache sendiri (utama dan laptop 2 terpisah).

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

fn start() -> App {
    let home = tmp("home");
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
    /// Cache Hugging Face proses ini (dipakai sidecar suara).
    fn hf(&self) -> PathBuf {
        let d = self.home.join("cache").join("huggingface");
        fs::create_dir_all(&d).unwrap();
        d
    }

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

/// Laptop 2 (berbagi menyala) + laptop utama yang sudah dipasangkan ke sana.
async fn pair() -> (App, App) {
    let helper = start();
    let port = free_port();
    assert_eq!(helper.api("PUT", "/api/settings", Some(json!({ "lan": { "port": port } }))).await.0, 200);
    let (code, v) = helper.api("POST", "/api/lan", Some(json!({ "share": true }))).await;
    assert_eq!(code, 200, "{v}");
    let key = v["key"].as_str().expect("kunci").to_string();
    assert_eq!(v["port"], json!(port));

    let main = start();
    let (code, v) = main.api("POST", "/api/lan/helper", Some(json!({ "code": format!("127.0.0.1:{port}#{key}") }))).await;
    assert_eq!(code, 200, "{v}");
    assert_eq!(v["mode"], json!(2), "{v}");
    (helper, main)
}


const REV: &str = "0123456789abcdef0123456789abcdef01234567";

fn pattern(n: usize, seed: u8) -> Vec<u8> {
    (0..n).map(|i| ((i * 31 + (i >> 8) * 7) as u8).wrapping_add(seed)).collect()
}

/// Isi satu repo di cache HF: refs/main + snapshots/<rev>/<berkas>.
fn put_repo(cache: &Path, repo: &str, files: &[(&str, &[u8])]) {
    let root = cache.join(format!("models--{}", repo.replace('/', "--")));
    fs::create_dir_all(root.join("refs")).unwrap();
    fs::create_dir_all(root.join("blobs")).unwrap();
    fs::write(root.join("refs").join("main"), REV).unwrap();
    for (rel, data) in files {
        let p = root.join("snapshots").join(REV).join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, data).unwrap();
    }
}

fn snap(cache: &Path, repo: &str, rel: &str) -> PathBuf {
    cache.join(format!("models--{}", repo.replace('/', "--"))).join("snapshots").join(REV).join(rel)
}

async fn wait_job(main: &App) -> Value {
    for _ in 0..600 {
        let (code, v) = main.api("GET", "/api/lan/helper/model", None).await;
        assert_eq!(code, 200, "{v}");
        let j = &v["job"];
        if j["finished"] == json!(true) && j["running"] == json!(false) {
            return j.clone();
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    panic!("pengiriman model tidak selesai");
}

#[tokio::test]
async fn model_dikirim_ke_laptop_2_utuh_dan_bisa_dilanjutkan() {
    let (helper, main) = pair().await;
    let (hf_main, hf_helper) = (main.hf(), helper.hf());
    // 40 MB = 3 potongan (16 MB); plus berkas kecil di subfolder dan satu repo yang belum utuh.
    let big = pattern(40 * 1024 * 1024 + 123, 1);
    let vocab = b"a\nb\nc\n".to_vec();
    put_repo(&hf_main, "o/model", &[("m.pt", &big), ("sub/vocab.txt", &vocab)]);
    put_repo(&hf_main, "o/half", &[("x.bin", b"xx")]);
    fs::write(hf_main.join("models--o--half").join("blobs").join("abc.incomplete"), b"..").unwrap();

    // status: laptop 2 mendukung, o/model lengkap tapi belum ada di laptop 2, o/half tidak lengkap
    let (code, v) = main.api("GET", "/api/lan/helper/model", None).await;
    assert_eq!(code, 200, "{v}");
    assert_eq!(v["connected"], json!(true), "{v}");
    assert_eq!(v["supported"], json!(true), "{v}");
    let find = |v: &Value, r: &str| v["repos"].as_array().unwrap().iter().find(|x| x["repo"] == json!(r)).cloned().unwrap_or(Value::Null);
    let m = find(&v, "o/model");
    assert_eq!(m["complete"], json!(true), "{v}");
    assert_eq!(m["onHelper"], json!(false), "{v}");
    assert_eq!(m["size"], json!(big.len() + vocab.len()));
    assert_eq!(find(&v, "o/half")["complete"], json!(false), "{v}");

    // kirim semua yang lengkap
    let (code, v) = main.api("POST", "/api/lan/helper/model", Some(json!({}))).await;
    assert_eq!(code, 200, "{v}");
    let j = wait_job(&main).await;
    assert_eq!(j["error"], Value::Null, "{j}");
    assert_eq!(j["sent"], j["total"], "{j}");
    assert_eq!(j["reposDone"], json!(1), "{j}");
    assert_eq!(fs::read(snap(&hf_helper, "o/model", "m.pt")).unwrap(), big);
    assert_eq!(fs::read(snap(&hf_helper, "o/model", "sub/vocab.txt")).unwrap(), vocab);
    assert_eq!(fs::read_to_string(hf_helper.join("models--o--model").join("refs").join("main")).unwrap(), REV);
    assert!(!hf_helper.join("models--o--half").exists(), "repo yang belum utuh tidak boleh dikirim");
    let leftovers: Vec<_> = fs::read_dir(snap(&hf_helper, "o/model", "sub")).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().ends_with(".neva-part")).collect();
    assert!(leftovers.is_empty());

    // status sekarang: sudah ada di laptop 2
    let (_, v) = main.api("GET", "/api/lan/helper/model", None).await;
    assert_eq!(find(&v, "o/model")["onHelper"], json!(true), "{v}");

    // kirim lagi tanpa perubahan: tidak ada yang dikirim ulang, tetap sukses
    let (code, _) = main.api("POST", "/api/lan/helper/model", Some(json!({ "repos": ["o/model"] }))).await;
    assert_eq!(code, 200);
    let j = wait_job(&main).await;
    assert_eq!(j["error"], Value::Null, "{j}");
    assert_eq!(j["sent"], j["total"], "{j}");

    // putus di tengah jalan: berkas hilang, tersisa separuh yang benar → dilanjutkan
    fs::remove_file(snap(&hf_helper, "o/model", "m.pt")).unwrap();
    let part = snap(&hf_helper, "o/model", "m.pt.neva-part");
    fs::write(&part, &big[..20_000_000]).unwrap();
    let (code, v) = main.api("POST", "/api/lan/helper/model", Some(json!({}))).await;
    assert_eq!(code, 200, "{v}");
    let j = wait_job(&main).await;
    assert_eq!(j["error"], Value::Null, "{j}");
    assert_eq!(fs::read(snap(&hf_helper, "o/model", "m.pt")).unwrap(), big);
    assert!(!part.exists());

    // sisa rusak (isinya salah): sha256 tidak cocok → dibuang dan dikirim ulang dari awal otomatis
    fs::remove_file(snap(&hf_helper, "o/model", "m.pt")).unwrap();
    fs::write(&part, vec![0u8; 5_000_000]).unwrap();
    let (code, v) = main.api("POST", "/api/lan/helper/model", Some(json!({}))).await;
    assert_eq!(code, 200, "{v}");
    let j = wait_job(&main).await;
    assert_eq!(j["error"], Value::Null, "{j}");
    assert_eq!(fs::read(snap(&hf_helper, "o/model", "m.pt")).unwrap(), big);
    assert!(!part.exists());
    drop(helper);
}

#[tokio::test]
async fn kirim_model_ditolak_dengan_pesan_jelas_bila_cache_kosong() {
    let (helper, main) = pair().await;
    let (code, v) = main.api("POST", "/api/lan/helper/model", Some(json!({}))).await;
    assert_eq!(code, 400, "{v}");
    assert!(v["error"].as_str().unwrap().contains("Tidak ada model"), "{v}");
    // setelah ditolak, status menunjukkan galatnya dan tidak ada yang berjalan
    let (_, v) = main.api("GET", "/api/lan/helper/model", None).await;
    assert_eq!(v["job"]["running"], json!(false), "{v}");
    assert!(v["repos"].as_array().unwrap().is_empty(), "{v}");
    drop(helper);
}

/// v2.5.3: permintaan tanpa tanda tangan ke `/lan/f5/warm` dan `/lan/f5/log` ditolak (guard menolak semua jalur, jadi ini bukan bukti rute terdaftar); tanpa F5 terpasang, `caps.f5Warm` mati
/// sehingga laptop utama tidak menyerahkan pemuatan model ke laptop 2 (jatuh ke laptop ini).
#[tokio::test]
async fn rute_f5_laptop_2_terlindungi_dan_kemampuan_mati_tanpa_f5() {
    let helper = start();
    let port = free_port();
    assert_eq!(helper.api("PUT", "/api/settings", Some(json!({ "lan": { "port": port } }))).await.0, 200);
    let (code, v) = helper.api("POST", "/api/lan", Some(json!({ "share": true }))).await;
    assert_eq!(code, 200, "{v}");
    let c = reqwest::Client::new();
    let get = c.get(format!("http://127.0.0.1:{port}/lan/f5/log?since=0")).send().await.unwrap();
    assert_eq!(get.status().as_u16(), 401, "rute log harus ada dan menolak permintaan tanpa tanda tangan");
    let post = c.post(format!("http://127.0.0.1:{port}/lan/f5/warm")).body("{}").send().await.unwrap();
    assert_eq!(post.status().as_u16(), 401, "rute warm harus ada dan menolak permintaan tanpa tanda tangan");

    // Dipasangkan ke laptop utama: status laptop 2 tidak menawarkan f5Warm karena F5 belum terpasang.
    let key = v["key"].as_str().expect("kunci").to_string();
    let main = start();
    let (code, r) = main.api("POST", "/api/lan/helper", Some(json!({ "code": format!("127.0.0.1:{port}#{key}") }))).await;
    assert_eq!(code, 200, "{r}");
    let (_, st) = main.api("GET", "/api/lan", None).await;
    assert_ne!(st["helper"]["f5Warm"], json!(true), "{st}");
}
