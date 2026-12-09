//! Catatan pemakaian token: jumlah token masuk/keluar per hari dan per model, disimpan di `pemakaian-token.json`
//! (berkas akar, sejajar dengan `pengaturan.json`, ikut berpindah bersama lokasi data).
//!
//! Catatan sengaja berdiri sendiri dari daftar model: nama model ikut disimpan saat pencatatan, jadi pemakaian
//! model yang sudah dihapus tetap tampil di halaman Token dan ditandai "sudah tidak ada".

use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;

use serde_json::{json, Map, Value};

use crate::config::atomic_write;
use crate::store::now_ms;

pub const FILE: &str = "pemakaian-token.json";
static LOCK: Mutex<()> = Mutex::new(());

fn read(path: &Path) -> Value {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(t.trim_start_matches('\u{feff}')).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({ "v": 1, "days": {}, "models": {} }))
}

fn today() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}

/// Engine untuk label: model API (source "openai") dihitung sebagai "api".
pub fn via_label(model: &Value, via: &str) -> &'static str {
    if model["source"].as_str() == Some("openai") {
        "api"
    } else if via == "ollama" {
        "ollama"
    } else {
        "llama.cpp"
    }
}

/// Tambahkan satu pemakaian ke hari ini. `root` = folder akar penyimpanan. Galat tulis diabaikan (best-effort).
pub fn record(root: &Path, model: &Value, via: &str, prompt: u64, completion: u64) {
    record_on(root, &today(), model, via, prompt, completion);
}

pub fn record_on(root: &Path, day: &str, model: &Value, via: &str, prompt: u64, completion: u64) {
    let Some(id) = model["id"].as_str().filter(|s| !s.is_empty()) else { return };
    if prompt == 0 && completion == 0 {
        return;
    }
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let path = root.join(FILE);
    let mut db = read(&path);
    if !db["days"].is_object() {
        db["days"] = json!({});
    }
    if !db["models"].is_object() {
        db["models"] = json!({});
    }
    let slot = &mut db["days"][day][id];
    let n = |v: &Value, k: &str| v[k].as_u64().unwrap_or(0);
    let (i, o, c) = (n(slot, "i") + prompt, n(slot, "o") + completion, n(slot, "n") + 1);
    *slot = json!({ "i": i, "o": o, "n": c });
    let name = model["name"].as_str().unwrap_or(id);
    let meta = &mut db["models"][id];
    if !meta.is_object() {
        *meta = json!({ "first": day });
    }
    meta["name"] = json!(name);
    meta["via"] = json!(via_label(model, via));
    meta["last"] = json!(day);
    if let Some(o) = meta.as_object_mut() {
        o.remove("removedAt"); // dipakai lagi = ada lagi
    }
    let _ = atomic_write(&path, &db.to_string());
}

/// Ringkasan untuk UI. `live` = id model yang masih terdaftar -> berkasnya hilang (true) atau ada (false).
pub fn summary(root: &Path, live: &HashMap<String, bool>) -> Value {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let path = root.join(FILE);
    let mut db = read(&path);
    let empty = Map::new();
    let days_in = db["days"].as_object().unwrap_or(&empty).clone();
    let metas = db["models"].as_object().unwrap_or(&empty).clone();

    // total per model + hari teratas per hari
    #[derive(Default)]
    struct Agg {
        i: u64,
        o: u64,
        n: u64,
        days: u64,
        first: String,
        last: String,
    }
    let mut agg: HashMap<String, Agg> = HashMap::new();
    let mut days: Vec<Value> = Vec::new();
    let mut keys: Vec<&String> = days_in.keys().collect();
    keys.sort();
    for d in keys {
        let (mut ti, mut to, mut tn) = (0u64, 0u64, 0u64);
        let mut top: Option<(&String, u64)> = None;
        for (id, v) in days_in[d].as_object().unwrap_or(&empty) {
            let (i, o, n) = (v["i"].as_u64().unwrap_or(0), v["o"].as_u64().unwrap_or(0), v["n"].as_u64().unwrap_or(0));
            ti += i;
            to += o;
            tn += n;
            if top.map(|t| i + o > t.1).unwrap_or(true) {
                top = Some((id, i + o));
            }
            let a = agg.entry(id.clone()).or_default();
            a.i += i;
            a.o += o;
            a.n += n;
            a.days += 1;
            if a.first.is_empty() || d.as_str() < a.first.as_str() {
                a.first = d.clone();
            }
            if d.as_str() > a.last.as_str() {
                a.last = d.clone();
            }
        }
        let top_name = top.map(|(id, _)| metas.get(id).and_then(|m| m["name"].as_str()).unwrap_or(id.as_str()).to_string());
        days.push(json!({ "d": d, "i": ti, "o": to, "n": tn, "top": top_name }));
    }

    // tandai model yang tidak ada lagi (sekali, dengan tanggalnya) lalu simpan
    let mut dirty = false;
    let mut models: Vec<Value> = Vec::new();
    for (id, a) in &agg {
        let meta = metas.get(id).cloned().unwrap_or_else(|| json!({}));
        let removed = !live.contains_key(id);
        let missing = live.get(id).copied().unwrap_or(false);
        let mut removed_at = meta["removedAt"].as_u64();
        if removed && removed_at.is_none() {
            removed_at = Some(now_ms());
            db["models"][id.as_str()]["removedAt"] = json!(removed_at);
            dirty = true;
        } else if !removed && removed_at.is_some() {
            if let Some(o) = db["models"][id.as_str()].as_object_mut() {
                o.remove("removedAt");
            }
            removed_at = None;
            dirty = true;
        }
        models.push(json!({
            "id": id, "name": meta["name"].as_str().unwrap_or(id), "via": meta["via"].as_str().unwrap_or("llama.cpp"),
            "in": a.i, "out": a.o, "total": a.i + a.o, "calls": a.n, "days": a.days, "first": a.first, "last": a.last,
            "removed": removed, "removedAt": removed_at, "missing": missing,
        }));
    }
    if dirty {
        let _ = atomic_write(&path, &db.to_string());
    }
    models.sort_by(|a, b| b["total"].as_u64().cmp(&a["total"].as_u64()).then(a["name"].as_str().cmp(&b["name"].as_str())));
    json!({ "days": days, "models": models, "today": today() })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("neva-usage-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn mencatat_menjumlah_dan_menandai_model_yang_hilang() {
        let root = tmp("a");
        let a = json!({ "id": "qwen", "name": "Qwen3-8B", "source": "local" });
        let b = json!({ "id": "gpt", "name": "gpt-4o-mini", "source": "openai" });
        record_on(&root, "2026-12-07", &a, "ollama", 100, 20);
        record_on(&root, "2026-12-08", &a, "ollama", 50, 10);
        record_on(&root, "2026-12-08", &b, "llama.cpp", 5, 5);
        record_on(&root, "2026-12-08", &b, "llama.cpp", 0, 0); // diabaikan

        // "qwen" masih terdaftar (berkas ada), "gpt" sudah dihapus
        let live: HashMap<String, bool> = HashMap::from([("qwen".to_string(), false)]);
        let s = summary(&root, &live);
        let ms = s["models"].as_array().unwrap();
        assert_eq!(ms.len(), 2);
        assert_eq!(ms[0]["id"], "qwen");
        assert_eq!(ms[0]["total"], 180);
        assert_eq!(ms[0]["days"], 2);
        assert_eq!(ms[0]["removed"], false);
        assert_eq!(ms[1]["id"], "gpt");
        assert_eq!(ms[1]["via"], "api");
        assert_eq!(ms[1]["removed"], true);
        assert!(ms[1]["removedAt"].as_u64().is_some());
        let ds = s["days"].as_array().unwrap();
        assert_eq!(ds.len(), 2);
        assert_eq!(ds[1]["d"], "2026-12-08");
        assert_eq!(ds[1]["i"], 55);
        assert_eq!(ds[1]["top"], "Qwen3-8B");

        // model dipasang lagi dengan id yang sama -> tanda hapus dilepas
        let live2: HashMap<String, bool> = HashMap::from([("qwen".to_string(), false), ("gpt".to_string(), true)]);
        let s2 = summary(&root, &live2);
        let g = s2["models"].as_array().unwrap().iter().find(|m| m["id"] == "gpt").unwrap().clone();
        assert_eq!(g["removed"], false);
        assert_eq!(g["missing"], true);
        assert!(g["removedAt"].is_null());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn berkas_rusak_tidak_membuat_panik() {
        let root = tmp("b");
        std::fs::write(root.join(FILE), "{{ bukan json").unwrap();
        let s = summary(&root, &HashMap::new());
        assert_eq!(s["days"].as_array().unwrap().len(), 0);
        record_on(&root, "2026-12-08", &json!({ "id": "x", "name": "X" }), "llama.cpp", 1, 1);
        assert_eq!(summary(&root, &HashMap::from([("x".to_string(), false)]))["models"][0]["total"], 2);
        let _ = std::fs::remove_dir_all(&root);
    }
}
