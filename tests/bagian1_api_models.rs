//! Bagian 1 — model API + katalog/konektor, lewat biner sungguhan (`--server`, `NEVA_HOME` sementara).
//! Port dari `base/tests/e2e-api-models.test.js` dan bagian konektor `e2e-safety.test.js`.
//! BELUM DIKOMPILASI/DIJALANKAN di lingkungan penulis (tidak ada cargo).

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};

use axum::http::{header, HeaderMap};
use axum::response::IntoResponse;
use axum::routing::get;
use axum::Router;
use serde_json::{json, Value};

const SECRET: &str = "sk-rahasia-123";

struct App {
    child: Child,
    home: std::path::PathBuf,
    base: String,
    token: String,
}

impl Drop for App {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.home);
    }
}

fn start_app() -> App {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let home = std::env::temp_dir().join(format!("neva-b1-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    let port = 20000 + (nanos % 20000) as u16;
    let mut child = Command::new(env!("CARGO_BIN_EXE_neva-agents"))
        .arg("--server")
        .env("NEVA_HOME", &home)
        .env("NEVA_PORT", port.to_string())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("biner tidak bisa dijalankan");
    let out = child.stdout.take().unwrap();
    let mut url = String::new();
    for line in BufReader::new(out).lines().map_while(Result::ok) {
        if let Some(i) = line.find("http://") {
            url = line[i..].trim().to_string();
            break;
        }
    }
    assert!(!url.is_empty(), "server tidak mencetak alamat");
    let u = reqwest::Url::parse(&url).unwrap();
    let token = u.query_pairs().find(|(k, _)| k == "t").map(|(_, v)| v.into_owned()).unwrap();
    let base = format!("http://{}:{}", u.host_str().unwrap(), u.port().unwrap());
    App { child, home, base, token }
}

impl App {
    async fn api(&self, method: &str, path: &str, body: Option<Value>) -> (u16, Value, String) {
        let c = reqwest::Client::new();
        let m = reqwest::Method::from_bytes(method.as_bytes()).unwrap();
        let mut rb = c.request(m, format!("{}{path}", self.base)).header("Cookie", format!("neva_token={}", self.token));
        if let Some(b) = body {
            rb = rb.json(&b);
        }
        let r = rb.send().await.unwrap();
        let st = r.status().as_u16();
        let text = r.text().await.unwrap_or_default();
        let j = serde_json::from_str(&text).unwrap_or(Value::Null);
        (st, j, text)
    }
}

type Seen = Arc<Mutex<Vec<(String, Option<String>)>>>;

/// Server API tiruan: GET /v1/models → 2 model; POST chat → aliran "Halo dari API". Mencatat header Authorization.
async fn fake_api() -> (String, Seen) {
    let seen: Seen = Arc::new(Mutex::new(Vec::new()));
    let s1 = seen.clone();
    let s2 = seen.clone();
    let app = Router::new()
        .route(
            "/v1/models",
            get(move |h: HeaderMap| {
                let s = s1.clone();
                async move {
                    s.lock().unwrap().push(("/v1/models".into(), h.get("authorization").and_then(|v| v.to_str().ok()).map(String::from)));
                    axum::Json(json!({ "data": [{ "id": "gpt-test" }, { "id": "lain" }] }))
                }
            }),
        )
        .route(
            "/v1/chat/completions",
            axum::routing::post(move |h: HeaderMap| {
                let s = s2.clone();
                async move {
                    s.lock().unwrap().push(("/v1/chat/completions".into(), h.get("authorization").and_then(|v| v.to_str().ok()).map(String::from)));
                    let body = format!(
                        "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
                        json!({ "choices": [{ "delta": { "content": "Halo dari API" } }] }),
                        json!({ "choices": [{ "delta": {}, "finish_reason": "stop" }], "usage": { "prompt_tokens": 3, "completion_tokens": 4 } })
                    );
                    ([(header::CONTENT_TYPE, "text/event-stream")], body).into_response()
                }
            }),
        );
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        let _ = axum::serve(l, app).await;
    });
    (format!("http://127.0.0.1:{port}/v1"), seen)
}

#[tokio::test(flavor = "multi_thread")]
async fn api_list_add_api_kunci_tidak_bocor_dan_registri_0600() {
    let (base, seen) = fake_api().await;
    let app = start_app();

    let (st, j, text) = app.api("POST", "/api/models/api-list", Some(json!({ "baseUrl": base, "apiKey": SECRET }))).await;
    assert_eq!(st, 200, "{text}");
    assert_eq!(j["models"], json!(["gpt-test", "lain"]));
    assert_eq!(seen.lock().unwrap().iter().find(|s| s.0 == "/v1/models").unwrap().1.as_deref(), Some(format!("Bearer {SECRET}").as_str()));

    let (st, a, text) = app.api("POST", "/api/models/add-api", Some(json!({ "baseUrl": base, "apiKey": SECRET, "names": ["gpt-test"] }))).await;
    assert_eq!(st, 200, "{text}");
    assert_eq!(a[0]["via"], "api");
    assert_eq!(a[0]["hasKey"], true);
    assert_eq!(a[0]["ctx"], 128000);
    assert!(!text.contains(SECRET));

    let (_, _, state_text) = app.api("GET", "/api/state", None).await;
    assert!(!state_text.contains(SECRET), "kunci tidak boleh muncul di /api/state");

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(app.home.join("models").join("registry.json")).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    let id = a[0]["id"].as_str().unwrap().to_string();
    let (st, t, text) = app.api("POST", &format!("/api/models/{id}/test"), Some(json!({}))).await;
    assert_eq!(st, 200, "{text}");
    assert_eq!(t["ok"], true);
    assert_eq!(t["listed"], true);
    assert_eq!(t["count"], 2);

    // duplikat (apiName + baseUrl sama) ditolak
    let (st, e, _) = app.api("POST", "/api/models/add-api", Some(json!({ "baseUrl": base, "apiKey": SECRET, "names": ["gpt-test"] }))).await;
    assert_eq!(st, 400);
    assert!(e["error"].as_str().unwrap().contains("sudah ada"));
    // tanpa nama
    let (st, e, _) = app.api("POST", "/api/models/add-api", Some(json!({ "baseUrl": base, "names": [] }))).await;
    assert_eq!(st, 400);
    assert!(e["error"].as_str().unwrap().contains("minimal satu nama"));
}

#[tokio::test(flavor = "multi_thread")]
async fn ctx_pengguna_ditandai_ctxset_dan_kunci_bisa_diganti_tanpa_bocor() {
    let (base, _) = fake_api().await;
    let app = start_app();
    let (_, a, _) = app.api("POST", "/api/models/add-api", Some(json!({ "baseUrl": base, "apiKey": SECRET, "names": ["m1"] }))).await;
    let id = a[0]["id"].as_str().unwrap().to_string();
    let (st, p, text) = app.api("PATCH", &format!("/api/models/{id}"), Some(json!({ "ctx": 8192 }))).await;
    assert_eq!(st, 200, "{text}");
    assert_eq!(p["ctx"], 8192, "ctx pilihan pengguna dihormati walau sama dengan nilai lama");
    let (st, p, text) = app.api("PATCH", &format!("/api/models/{id}"), Some(json!({ "apiKey": "kunci-baru", "clearKey": false }))).await;
    assert_eq!(st, 200, "{text}");
    assert_eq!(p["hasKey"], true);
    assert!(!text.contains("kunci-baru"));
    let (_, p, _) = app.api("PATCH", &format!("/api/models/{id}"), Some(json!({ "clearKey": true }))).await;
    assert_eq!(p["hasKey"], false);
}

#[tokio::test(flavor = "multi_thread")]
async fn http_ke_host_luar_dengan_kunci_ditahan_dan_force_melanjutkan() {
    let app = start_app();
    let body = json!({ "baseUrl": "http://api.contoh.invalid/v1", "apiKey": SECRET, "names": ["x"] });
    let (st, j, _) = app.api("POST", "/api/models/add-api", Some(body.clone())).await;
    assert_eq!(st, 409);
    assert_eq!(j["code"], "UNSAFE");
    assert_eq!(j["report"]["kind"], "api");
    // dengan force gerbang terlewati (tambah model tidak menghubungi server)
    let mut forced = body;
    forced["force"] = json!(true);
    let (st, _, text) = app.api("POST", "/api/models/add-api", Some(forced)).await;
    assert_eq!(st, 200, "{text}");
    // alamat tidak valid
    let (st, e, _) = app.api("POST", "/api/models/api-list", Some(json!({ "baseUrl": "bukan url" }))).await;
    assert_eq!(st, 400);
    assert!(e["error"].as_str().unwrap().contains("Alamat API tidak valid"));
}

#[tokio::test(flavor = "multi_thread")]
async fn model_bukan_api_dan_tidak_ada_membalas_404() {
    let app = start_app();
    let (st, e, _) = app.api("POST", "/api/models/tidak-ada/test", Some(json!({}))).await;
    assert_eq!(st, 404);
    assert_eq!(e["error"], "Bukan model API.");
    let (st, _, _) = app.api("POST", "/api/models/tidak-ada/relink", Some(json!({ "path": "x.gguf" }))).await;
    assert_eq!(st, 404);
}

#[tokio::test(flavor = "multi_thread")]
async fn katalog_lengkap_dan_tanpa_config_internal() {
    let app = start_app();
    let (st, j, _) = app.api("GET", "/api/catalog", None).await;
    assert_eq!(st, 200);
    assert_eq!(j["skills"].as_array().unwrap().len(), 5);
    assert_eq!(j["apps"].as_array().unwrap().len(), 19);
    assert_eq!(j["categories"].as_array().unwrap().len(), 5);
    assert!(j["apps"].as_array().unwrap().iter().all(|a| a.get("config").is_none()));
}

#[tokio::test(flavor = "multi_thread")]
async fn konektor_url_jauh_tanpa_enkripsi_ditahan_lokal_langsung_aktif() {
    let app = start_app();
    let far = json!({ "values": { "url": "http://contoh.invalid:3001", "apiKey": "k", "workspace": "dok" } });
    let (st, j, _) = app.api("POST", "/api/apps/anythingllm/connect", Some(far)).await;
    assert_eq!(st, 409);
    assert_eq!(j["report"]["kind"], "connector");
    let (_, s, _) = app.api("GET", "/api/state", None).await;
    assert_eq!(s["settings"]["connectors"]["anythingllm"]["enabled"], false);

    let local = json!({ "values": { "url": "http://127.0.0.1:3001", "apiKey": "k", "workspace": "dok" } });
    let (st, _, text) = app.api("POST", "/api/apps/anythingllm/connect", Some(local)).await;
    assert_eq!(st, 200, "{text}");
    let (_, s, state_text) = app.api("GET", "/api/state", None).await;
    assert_eq!(s["settings"]["connectors"]["anythingllm"]["enabled"], true);
    assert!(!state_text.contains("\"apiKey\":\"k\""), "kunci konektor harus tersamar");

    let (st, _, _) = app.api("POST", "/api/apps/anythingllm/disconnect", None).await;
    assert_eq!(st, 200);
    let (_, s, _) = app.api("GET", "/api/state", None).await;
    assert_eq!(s["settings"]["connectors"]["anythingllm"]["enabled"], false);

    let (st, _, _) = app.api("POST", "/api/apps/tidak-ada/connect", Some(json!({}))).await;
    assert_eq!(st, 404);
}

#[tokio::test(flavor = "multi_thread")]
async fn jalan_pintas_lewat_put_settings_tidak_melewati_pemeriksaan_konektor() {
    let app = start_app();
    let patch = json!({ "connectors": { "upscayl": { "enabled": true, "binary": "powershell.exe" } } });
    let (st, j, _) = app.api("PUT", "/api/settings", Some(patch.clone())).await;
    assert_eq!(st, 409);
    assert_eq!(j["code"], "UNSAFE");
    let mut forced = patch;
    forced["force"] = json!(true);
    let (st, _, _) = app.api("PUT", "/api/settings", Some(forced)).await;
    assert_eq!(st, 200);
}

#[tokio::test(flavor = "multi_thread")]
async fn alamat_openai_global_diperiksa_hanya_bila_berubah() {
    let app = start_app();
    let bad = json!({ "engine": { "openaiUrl": "http://api.contoh.invalid/v1", "openaiKey": "kunci-global" } });
    let (st, j, _) = app.api("PUT", "/api/settings", Some(bad.clone())).await;
    assert_eq!(st, 409);
    assert_eq!(j["report"]["kind"], "api");
    let mut forced = bad;
    forced["force"] = json!(true);
    let (st, _, _) = app.api("PUT", "/api/settings", Some(forced)).await;
    assert_eq!(st, 200);
    // simpan ulang URL yang sama tanpa mengubah kunci: tidak bertanya lagi
    let (st, _, text) = app.api("PUT", "/api/settings", Some(json!({ "engine": { "openaiUrl": "http://api.contoh.invalid/v1" } }))).await;
    assert_eq!(st, 200, "{text}");
}

#[tokio::test(flavor = "multi_thread")]
async fn import_external_butuh_url_dan_mengimpor_model() {
    let (base, _) = fake_api().await;
    let app = start_app();
    let (st, e, _) = app.api("POST", "/api/models/import-external", Some(json!({}))).await;
    assert_eq!(st, 400);
    assert!(e["error"].as_str().unwrap().contains("URL server OpenAI-compatible"));
    let (st, _, _) = app.api("PUT", "/api/settings", Some(json!({ "engine": { "openaiUrl": base } }))).await;
    assert_eq!(st, 200);
    let (st, j, text) = app.api("POST", "/api/models/import-external", Some(json!({}))).await;
    assert_eq!(st, 200, "{text}");
    assert_eq!(j.as_array().unwrap().len(), 2);
    assert_eq!(j[0]["via"], "api");
}
