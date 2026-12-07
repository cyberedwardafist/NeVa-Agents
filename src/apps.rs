//! Aplikasi yang bisa dihubungkan ke NeVa (port dari `server/apps.js`): pencarian katalog + pembuat konfigurasi server MCP.

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use regex::Regex;
use serde_json::{json, Map, Value};

use crate::catalog::catalog;
use crate::error::ApiError;
use crate::safety;
use crate::safety_api::scan_connector_report;
use crate::server::AppState;

pub const CATEGORIES: [&str; 5] = ["Pengembangan", "Produktivitas", "Data", "Web & Pencarian", "Desain & Media"];

pub fn find_app(id: &str) -> Option<Value> {
    catalog()["apps"].as_array()?.iter().find(|a| a["id"].as_str() == Some(id)).cloned()
}

fn fill(s: &str, vars: &Map<String, Value>) -> String {
    let re = Regex::new(r"\{([A-Z0-9_]+)\}").unwrap();
    re.replace_all(s, |c: &regex::Captures| match vars.get(&c[1]).and_then(Value::as_str) {
        Some(v) => v.to_string(),
        None => c[0].to_string(),
    })
    .into_owned()
}

fn clean_values(app: &Value, values: &Value) -> Result<Map<String, Value>, String> {
    let mut out = Map::new();
    for f in app["fields"].as_array().into_iter().flatten() {
        let key = f["key"].as_str().unwrap_or("");
        let v = values[key].as_str().map(|s| s.trim().to_string()).unwrap_or_default();
        if v.is_empty() && f["optional"].as_bool() != Some(true) {
            return Err(format!("Isi dulu: {}", f["label"].as_str().unwrap_or(key)));
        }
        out.insert(key.to_string(), Value::String(v));
    }
    Ok(out)
}

/// Bangun konfigurasi server MCP dari katalog + isian. Bagian kosong (arg/env/header) dibuang.
/// `exe` = jalur biner ini (untuk Cursor: `neva-agents --mcp-cursor`).
pub fn build_app_config(app: &Value, values: &Value, exe: &str) -> Result<Value, String> {
    if app["kind"].as_str() != Some("mcp") {
        return Err("Bukan aplikasi MCP.".into());
    }
    let mut vars = clean_values(app, values)?;
    vars.insert("EXE".into(), json!(exe));
    let c = &app["config"];
    let mut cfg = Map::new();
    if let Some(cmd) = c["command"].as_str() {
        cfg.insert("command".into(), json!(fill(cmd, &vars)));
    }
    if let Some(args) = c["args"].as_array() {
        let a: Vec<Value> = args.iter().filter_map(Value::as_str).map(|x| fill(x, &vars)).filter(|x| !x.is_empty()).map(Value::String).collect();
        cfg.insert("args".into(), Value::Array(a));
    }
    if let Some(u) = c["url"].as_str() {
        cfg.insert("url".into(), json!(fill(u, &vars)));
    }
    let map = |o: &Value| -> Map<String, Value> {
        o.as_object()
            .into_iter()
            .flatten()
            .map(|(k, v)| (k.clone(), Value::String(fill(v.as_str().unwrap_or(""), &vars))))
            .filter(|(_, v)| v.as_str() != Some(""))
            .collect()
    };
    let env = if c["env"].is_object() { map(&c["env"]) } else { Map::new() };
    if !env.is_empty() {
        cfg.insert("env".into(), Value::Object(env));
    }
    if c["headers"].is_object() {
        let h = map(&c["headers"]);
        if !h.is_empty() {
            cfg.insert("headers".into(), Value::Object(h));
        }
    }
    Ok(Value::Object(cfg))
}

/// Nilai untuk konektor bawaan (`settings.connectors[id]`). Rahasia kosong = tidak diubah.
pub fn builtin_values(app: &Value, values: &Value) -> Result<Value, String> {
    let mut out = Map::new();
    let fields = app["fields"].as_array().cloned().unwrap_or_default();
    for f in &fields {
        let key = f["key"].as_str().unwrap_or("");
        let v = values[key].as_str().map(|s| s.trim().to_string()).unwrap_or_default();
        if f["secret"].as_bool() == Some(true) && v.is_empty() {
            continue;
        }
        out.insert(key.to_string(), Value::String(v));
    }
    for f in &fields {
        let key = f["key"].as_str().unwrap_or("");
        let optional = f["optional"].as_bool() == Some(true);
        let secret = f["secret"].as_bool() == Some(true);
        let filled = out.get(key).and_then(Value::as_str).map(|s| !s.is_empty()).unwrap_or(false);
        if !optional && !secret && !filled {
            return Err(format!("Isi dulu: {}", f["label"].as_str().unwrap_or(key)));
        }
    }
    Ok(Value::Object(out))
}

/// Katalog untuk klien: tanpa rincian internal `config`, dengan ringkasan perintah `cmd`.
pub fn public_catalog() -> Value {
    let c = catalog();
    let apps: Vec<Value> = c["apps"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|a| {
            let mut o = a.as_object().cloned().unwrap_or_default();
            let cfg = o.remove("config");
            let cmd = match cfg {
                Some(cfg) if cfg.is_object() => {
                    if let Some(u) = cfg["url"].as_str() {
                        json!(u)
                    } else {
                        let cmdname = match cfg["command"].as_str() {
                            Some("{EXE}") => "neva-agents",
                            Some(x) => x,
                            None => "",
                        };
                        let mut parts = vec![cmdname.to_string()];
                        parts.extend(cfg["args"].as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from));
                        json!(parts.join(" "))
                    }
                }
                _ => Value::Null,
            };
            o.insert("cmd".into(), cmd);
            Value::Object(o)
        })
        .collect();
    json!({ "skills": c["skills"], "categories": CATEGORIES, "apps": apps })
}

// ---------------------------------------------------------------- rute

type Res = Result<Json<Value>, ApiError>;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/catalog", get(catalog_get))
        .route("/api/apps/:id/connect", post(connect))
        .route("/api/apps/:id/disconnect", post(disconnect))
}

async fn catalog_get() -> Json<Value> {
    Json(public_catalog())
}

fn unknown() -> ApiError {
    ApiError::new(StatusCode::NOT_FOUND, "Aplikasi tidak dikenal.")
}

fn mcp_dir(st: &AppState) -> Result<std::path::PathBuf, ApiError> {
    st.store.dir("mcp").ok_or_else(|| ApiError::bad("Pilih lokasi penyimpanan dulu."))
}

/// kind `mcp` → disimpan sebagai server MCP bernama sama dengan id aplikasi;
/// kind `builtin` → konektor bawaan, disimpan di `settings.connectors[id]`.
async fn connect(State(st): State<AppState>, Path(id): Path<String>, body: Bytes) -> Res {
    let app = find_app(&id).ok_or_else(unknown)?;
    let b: Value = serde_json::from_slice(&body).unwrap_or_else(|_| json!({}));
    let force = b["force"].as_bool() == Some(true);
    if app["kind"].as_str() == Some("mcp") {
        let exe = std::env::current_exe().map(|p| crate::home::s(&p)).unwrap_or_else(|_| "neva-agents".to_string());
        let cfg = build_app_config(&app, &b["values"], &exe)?;
        let mut servers = Map::new();
        servers.insert(id.clone(), cfg);
        safety::gate(&safety::scan_mcp(&servers), force, None)?;
        st.mcp.save_servers(&mcp_dir(&st)?, servers).await?;
    } else {
        let values = builtin_values(&app, &b["values"])?;
        let existing = st.store.load_settings()["connectors"][id.as_str()].clone();
        safety::gate(&scan_connector_report(&app, &values, &existing), force, None)?;
        let mut v = values.as_object().cloned().unwrap_or_default();
        v.insert("enabled".into(), json!(true));
        st.store.save_settings(&json!({ "connectors": { (id.clone()): Value::Object(v) } }))?;
    }
    Ok(Json(json!({ "ok": true })))
}

async fn disconnect(State(st): State<AppState>, Path(id): Path<String>) -> Res {
    let app = find_app(&id).ok_or_else(unknown)?;
    if app["kind"].as_str() == Some("mcp") {
        st.mcp.remove_server(&mcp_dir(&st)?, &id).await?;
    } else {
        st.store.save_settings(&json!({ "connectors": { (id.clone()): { "enabled": false } } }))?;
    }
    Ok(Json(json!({ "ok": true })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_memakai_biner_sendiri() {
        let a = find_app("cursor").unwrap();
        let cfg = build_app_config(&a, &json!({}), "C:\\neva\\neva-agents.exe").unwrap();
        assert_eq!(cfg["command"], "C:\\neva\\neva-agents.exe");
        assert_eq!(cfg["args"], json!(["--mcp-cursor"]));
        assert!(cfg.get("env").is_none(), "env kosong dibuang");
    }

    #[test]
    fn github_butuh_token_dan_header_terisi() {
        let a = find_app("github").unwrap();
        assert!(build_app_config(&a, &json!({}), "x").unwrap_err().contains("Personal Access Token"));
        let cfg = build_app_config(&a, &json!({ "TOKEN": " ghp_abc " }), "x").unwrap();
        assert_eq!(cfg["headers"]["Authorization"], "Bearer ghp_abc");
        assert_eq!(cfg["url"], "https://api.githubcopilot.com/mcp/");
    }

    #[test]
    fn filesystem_mengisi_argumen_dan_membuang_yang_kosong() {
        let a = find_app("filesystem").unwrap();
        let cfg = build_app_config(&a, &json!({ "FOLDER": "D:\\Proyek" }), "x").unwrap();
        assert_eq!(cfg["args"], json!(["-y", "@modelcontextprotocol/server-filesystem", "D:\\Proyek"]));
    }

    #[test]
    fn builtin_rahasia_kosong_dilewati_dan_wajib_diisi() {
        let a = find_app("anythingllm").unwrap();
        let v = builtin_values(&a, &json!({ "url": "http://127.0.0.1:3001", "workspace": "dok" })).unwrap();
        assert!(v.get("apiKey").is_none());
        assert_eq!(v["workspace"], "dok");
        assert!(builtin_values(&a, &json!({ "url": "" })).unwrap_err().contains("URL AnythingLLM"));
    }

    #[test]
    fn katalog_publik_tanpa_config() {
        let p = public_catalog();
        let apps = p["apps"].as_array().unwrap();
        assert!(apps.iter().all(|a| a.get("config").is_none()));
        let cur = apps.iter().find(|a| a["id"] == "cursor").unwrap();
        assert_eq!(cur["cmd"], "neva-agents --mcp-cursor");
        let any = apps.iter().find(|a| a["id"] == "anythingllm").unwrap();
        assert!(any["cmd"].is_null());
    }
}
