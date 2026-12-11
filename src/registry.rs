//! Daftar model terpasang: <models>/registry.json (port dari `server/models/registry.js`).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

use crate::home::{resolve, s};
use crate::store::{now_ms, uid};
use crate::storage;

fn file(dir: &Path) -> PathBuf {
    dir.join("registry.json")
}

fn read(dir: &Path) -> Vec<Value> {
    fs::read_to_string(file(dir))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(t.trim_start_matches('\u{feff}')).ok())
        .and_then(|v| v.get("models").and_then(Value::as_array).cloned())
        .unwrap_or_default()
}

/// Tulis atomik (tmp lalu rename) dengan izin 0600 di Unix: berkas ini menyimpan kunci API model.
fn write(dir: &Path, models: &[Value]) -> io::Result<()> {
    let data = serde_json::to_string_pretty(&json!({ "models": models })).unwrap_or_default();
    let f = file(dir);
    fs::create_dir_all(dir)?;
    let tmp = f.with_extension(format!("{}.tmp", std::process::id()));
    fs::write(&tmp, data)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
    }
    fs::rename(&tmp, &f)
}

/// Tambahkan jalur absolut (`paths`, `mmprojPath`) untuk model lokal.
pub fn with_abs(dir: &Path, m: &Value) -> Value {
    if m["source"].as_str() != Some("local") {
        return m.clone();
    }
    let mut out = m.clone();
    let paths: Vec<Value> = m["files"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|f| Value::String(s(&resolve(dir.join(f)))))
        .collect();
    out["paths"] = Value::Array(paths);
    out["mmprojPath"] = match m["mmproj"].as_str() {
        Some(f) if !f.is_empty() => Value::String(s(&resolve(dir.join(f)))),
        _ => Value::Null,
    };
    out
}

pub fn list(dir: &Path) -> Vec<Value> {
    read(dir).iter().map(|m| with_abs(dir, m)).collect()
}

pub fn get(dir: &Path, id: &str) -> Option<Value> {
    list(dir).into_iter().find(|m| m["id"].as_str() == Some(id))
}

pub fn slug(name: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for ch in name.to_lowercase().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch);
            dash = false;
        } else if !dash {
            out.push('-');
            dash = true;
        }
    }
    let t = out.trim_matches('-');
    let t: String = t.chars().take(48).collect();
    let t = t.trim_matches('-').to_string();
    if t.is_empty() { "model".to_string() } else { t }
}

pub fn add(dir: &Path, entry: Value) -> io::Result<Value> {
    let mut models = read(dir);
    let name = entry["name"].as_str().unwrap_or("model").to_string();
    let mut id = entry["id"].as_str().map(String::from).unwrap_or_else(|| slug(&name));
    while models.iter().any(|m| m["id"].as_str() == Some(&id)) {
        let u = uid("");
        id = format!("{}-{}", slug(&name), &u[u.len() - 4..]); // 4 digit acak (bagian awal uid itu cap waktu, bukan acak)
    }
    let mut m: Map<String, Value> = Map::new();
    m.insert("ctx".into(), json!(8192));
    m.insert("gpuLayers".into(), Value::Null);
    m.insert("extraArgs".into(), json!(""));
    m.insert("addedAt".into(), json!(now_ms()));
    if let Value::Object(e) = entry {
        m.extend(e);
    }
    m.insert("id".into(), Value::String(id));
    let v = Value::Object(m);
    models.push(v.clone());
    write(dir, &models)?;
    Ok(with_abs(dir, &v))
}

pub fn update(dir: &Path, id: &str, patch: &Value) -> io::Result<Option<Value>> {
    let mut models = read(dir);
    let Some(i) = models.iter().position(|m| m["id"].as_str() == Some(id)) else { return Ok(None) };
    if let (Some(cur), Some(p)) = (models[i].as_object_mut(), patch.as_object()) {
        for (k, v) in p {
            cur.insert(k.clone(), v.clone());
        }
        cur.insert("id".into(), Value::String(id.to_string()));
    }
    write(dir, &models)?;
    Ok(Some(with_abs(dir, &models[i])))
}

/// Hapus model dari daftar (dan berkas terkelolanya). Hasil: (berhasil, berkas terkelola yang gagal dihapus, mis. terkunci di Windows).
/// `extra`: folder lain yang berkasnya juga dikelola NeVa (mis. `ollama-gguf/`); model "dipakai di tempat" tetap tidak disentuh.
pub fn remove_report(dir: &Path, id: &str, delete_files: bool, extra: &[PathBuf]) -> (bool, Vec<String>) {
    let mut locked: Vec<String> = Vec::new();
    let models = read(dir);
    let Some(m) = models.iter().find(|x| x["id"].as_str() == Some(id)).cloned() else { return (false, locked) };
    let rest: Vec<Value> = models.into_iter().filter(|x| x["id"].as_str() != Some(id)).collect();
    if write(dir, &rest).is_err() {
        return (false, locked);
    }
    if delete_files && m["source"].as_str() == Some("local") {
        let mut files: Vec<String> = m["files"].as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect();
        if let Some(mm) = m["mmproj"].as_str() {
            files.push(mm.to_string());
        }
        for f in files {
            let abs = resolve(dir.join(&f));
            // Model "dipakai di tempat": berkas asli milik pengguna, tidak pernah dihapus.
            let managed = storage::inside(&abs, dir) || (m["linked"].as_bool() != Some(true) && extra.iter().any(|r| storage::inside(&abs, r)));
            if managed && abs.exists() && fs::remove_file(&abs).is_err() {
                locked.push(abs.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or(f));
            }
        }
    }
    (true, locked)
}
