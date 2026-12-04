//! Penyimpanan chat: satu berkas JSON per percakapan di <data>/chats (port dari `server/store.js`).
//! Chat disimpan sebagai `serde_json::Value` supaya bentuknya identik dengan versi Node.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use rand::RngCore;
use serde_json::{json, Value};

use crate::config::atomic_write;

pub fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

pub fn uid(prefix: &str) -> String {
    let mut b = [0u8; 4];
    rand::thread_rng().fill_bytes(&mut b);
    let rnd: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!("{prefix}{:x}{rnd}", now_ms())
}

fn file(dir: &Path, id: &str) -> PathBuf {
    let clean: String = id.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-').collect();
    dir.join(format!("{clean}.json"))
}

fn read_json(p: &Path) -> Option<Value> {
    let t = fs::read_to_string(p).ok()?;
    serde_json::from_str(t.trim_start_matches('\u{feff}')).ok()
}

pub fn create_chat(dir: &Path, model_id: Value, cwd: Value) -> Value {
    let now = now_ms();
    let mut chat = json!({
        "id": uid("c_"), "title": "Percakapan baru", "modelId": model_id, "cwd": cwd,
        "createdAt": now, "updatedAt": now, "pinned": false, "messages": [], "tasks": [], "pending": null
    });
    let _ = save(dir, &mut chat);
    chat
}

pub fn get_chat(dir: &Path, id: &str) -> Option<Value> {
    if id.is_empty() {
        return None;
    }
    read_json(&file(dir, id))
}

pub fn save(dir: &Path, chat: &mut Value) -> std::io::Result<()> {
    chat["updatedAt"] = json!(now_ms());
    let id = chat["id"].as_str().unwrap_or("").to_string();
    atomic_write(&file(dir, &id), &serde_json::to_string(chat).unwrap_or_default())
}

pub fn list_chats(dir: &Path) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    if let Ok(rd) = fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().and_then(|x| x.to_str()) != Some("json") {
                continue;
            }
            let Some(c) = read_json(&p) else { continue };
            out.push(json!({
                "id": c["id"], "title": c["title"], "updatedAt": c["updatedAt"], "createdAt": c["createdAt"],
                "pinned": c["pinned"].as_bool().unwrap_or(false), "modelId": c["modelId"],
                "pending": !c["pending"].is_null() && c["pending"] != json!(false),
                "count": c["messages"].as_array().map(|a| a.len()).unwrap_or(0),
            }));
        }
    }
    out.sort_by(|a, b| {
        let pa = a["pinned"].as_bool().unwrap_or(false);
        let pb = b["pinned"].as_bool().unwrap_or(false);
        let ua = a["updatedAt"].as_u64().unwrap_or(0);
        let ub = b["updatedAt"].as_u64().unwrap_or(0);
        pb.cmp(&pa).then(ub.cmp(&ua))
    });
    out
}

pub fn delete_chat(dir: &Path, id: &str) -> bool {
    fs::remove_file(file(dir, id)).is_ok()
}

pub fn search_chats(dir: &Path, q: &str) -> Vec<Value> {
    let needle = q.to_lowercase();
    let needle = needle.trim();
    if needle.is_empty() {
        return vec![];
    }
    let mut res: Vec<Value> = Vec::new();
    for meta in list_chats(dir) {
        let Some(c) = get_chat(dir, meta["id"].as_str().unwrap_or("")) else { continue };
        let title = c["title"].as_str().unwrap_or("").to_string();
        let mut hit: Option<String> = if title.to_lowercase().contains(needle) { Some(title.clone()) } else { None };
        if hit.is_none() {
            for m in c["messages"].as_array().into_iter().flatten() {
                let Some(t) = m["content"].as_str() else { continue };
                let lt = t.to_lowercase();
                if let Some(i) = lt.find(needle) {
                    let idx = lt[..i].chars().count();
                    let snippet: String = lt.chars().skip(idx.saturating_sub(40)).take(120).collect();
                    hit = Some(snippet.split_whitespace().collect::<Vec<_>>().join(" "));
                    break;
                }
            }
        }
        if let Some(h) = hit {
            res.push(json!({ "id": c["id"], "title": c["title"], "snippet": h, "updatedAt": c["updatedAt"] }));
        }
    }
    res.truncate(30);
    res
}
