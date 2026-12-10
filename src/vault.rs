//! Vault Obsidian: percakapan, memori, sumber web, berkas yang disentuh, dan pengetahuan ditulis sebagai catatan Markdown
//! di satu folder yang bisa dibuka langsung di Obsidian; dari situ dibangun graf (tautan [[wiki]], tag, folder).
//! Port dari `server/vault/index.js`. Belum dipindah: graphify (graf konsep berbasis Python).

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Local, Utc};
use regex::Regex;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use crate::config::atomic_write;
use crate::home::s;
use crate::registry;

pub const F_CHAT: &str = "Percakapan";
pub const F_MEM: &str = "Memori";
pub const F_SRC: &str = "Sumber";
pub const F_FILE: &str = "Berkas";
pub const F_MODEL: &str = "Model";
pub const F_KNOW: &str = "Pengetahuan";
const FOLDERS: [&str; 6] = [F_CHAT, F_MEM, F_SRC, F_FILE, F_MODEL, F_KNOW];

/// (folder, key, label, warna)
const TYPES: [(&str, &str, &str, &str); 6] = [
    (F_CHAT, "percakapan", "Percakapan", "#5EC4B6"),
    (F_MEM, "memori", "Memori", "#F2B84B"),
    (F_SRC, "sumber", "Sumber web", "#6AA9FF"),
    (F_FILE, "berkas", "Berkas", "#B68CFF"),
    (F_MODEL, "model", "Model", "#FF7A90"),
    (F_KNOW, "pengetahuan", "Pengetahuan", "#7BE495"),
];
const EXTRA: [(&str, &str, &str); 5] = [
    ("konsep", "Konsep (graphify)", "#FFFFFF"),
    ("lain", "Catatan lain", "#9AA5B1"),
    ("hub", "Pusat", "#E8F1F8"),
    ("tag", "Tag", "#8FA3B5"),
    ("hilang", "Tautan belum ada", "#566070"),
];

pub fn type_map() -> Value {
    let mut m = Map::new();
    for (_, key, label, color) in TYPES {
        m.insert(key.into(), json!({ "key": key, "label": label, "color": color }));
    }
    for (key, label, color) in EXTRA {
        m.insert(key.into(), json!({ "key": key, "label": label, "color": color }));
    }
    Value::Object(m)
}

fn type_key(folder: &str) -> &'static str {
    TYPES.iter().find(|t| t.0 == folder).map(|t| t.1).unwrap_or("lain")
}

pub fn safe_name(t: &str, max: usize) -> String {
    let re = Regex::new(r#"[\\/:*?"<>|#^\[\]\r\n\t]+"#).unwrap();
    let a = re.replace_all(t, " ");
    let a = a.split_whitespace().collect::<Vec<_>>().join(" ");
    let a: String = a.chars().take(max).collect();
    let a = a.trim_end_matches(['.', ' ']).to_string();
    if a.is_empty() { "tanpa-judul".to_string() } else { a }
}

fn yml(v: &Value) -> String {
    match v {
        Value::Array(a) => format!("[{}]", a.iter().map(|x| serde_json::to_string(&x.as_str().map(String::from).unwrap_or_else(|| x.to_string())).unwrap_or_default()).collect::<Vec<_>>().join(", ")),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        Value::String(t) => serde_json::to_string(t).unwrap_or_default(),
        _ => "\"\"".to_string(),
    }
}

fn fm(pairs: &[(&str, Value)]) -> String {
    let lines: Vec<String> = pairs
        .iter()
        .filter(|(_, v)| !(v.is_null() || v.as_str() == Some("")))
        .map(|(k, v)| format!("{k}: {}", yml(v)))
        .collect();
    format!("---\n{}\n---\n", lines.join("\n"))
}

fn write_once(p: &Path, text: &str) {
    if !p.exists() {
        if let Some(d) = p.parent() {
            let _ = fs::create_dir_all(d);
        }
        let _ = fs::write(p, text);
    }
}

fn rel_of(vault: &Path, abs: &Path) -> String {
    abs.strip_prefix(vault).map(|r| s(r).replace('\\', "/")).unwrap_or_else(|_| s(abs))
}

fn inside_vault(vault: &Path, abs: &Path) -> bool {
    crate::storage::inside(abs, vault) && !crate::storage::same(abs, vault)
}

pub fn init_vault(vault: &Path) {
    for f in FOLDERS {
        let _ = fs::create_dir_all(vault.join(f));
    }
    let ob = vault.join(".obsidian");
    let _ = fs::create_dir_all(&ob);
    write_once(&ob.join("app.json"), &serde_json::to_string_pretty(&json!({ "alwaysUpdateLinks": true, "newFileLocation": "folder", "newFileFolderPath": F_KNOW, "showFrontmatter": true })).unwrap_or_default());
    let groups: Vec<Value> = TYPES
        .iter()
        .map(|t| json!({ "query": format!("path:{}", t.0), "color": { "a": 1, "rgb": i64::from_str_radix(t.3.trim_start_matches('#'), 16).unwrap_or(0) } }))
        .collect();
    write_once(
        &ob.join("graph.json"),
        &serde_json::to_string_pretty(&json!({
            "collapse-filter": false, "search": "", "showTags": false, "showAttachments": false, "hideUnresolved": false, "showOrphans": true,
            "collapse-color-groups": false, "colorGroups": groups, "collapse-display": false, "showArrow": false,
            "textFadeMultiplier": -0.5, "nodeSizeMultiplier": 1.1, "lineSizeMultiplier": 0.8, "collapse-forces": false,
            "centerStrength": 0.4, "repelStrength": 12, "linkStrength": 1, "linkDistance": 220, "scale": 0.9, "close": false,
        }))
        .unwrap_or_default(),
    );
    write_once(&vault.join(".graphifyignore"), ".obsidian/\n.neva/\nPengetahuan/GRAPH_REPORT.md\n");
    write_once(
        &vault.join("NeVa.md"),
        &format!(
            "{}# Vault NeVa Agents\n\nFolder ini ditulis otomatis oleh NeVa Agents dan bisa dibuka langsung sebagai vault di Obsidian (*Open folder as vault*).\n\n| Folder | Isi |\n|---|---|\n| `{F_CHAT}/` | satu catatan per percakapan (pesan, hasil alat, tautan ke sumber dan berkas) |\n| `{F_MEM}/` | memori bersama tentang pengguna (dipakai di semua percakapan) |\n| `{F_SRC}/` | halaman web dan hasil pencarian yang dibaca agen |\n| `{F_FILE}/` | satu catatan per berkas yang dibaca atau diubah agen |\n| `{F_MODEL}/` | model yang dipakai menjawab |\n| `{F_KNOW}/` | pengetahuan yang disimpan agen (`note_save`) |\n\nCatatan percakapan ditulis ulang tiap kali percakapan berubah. Tulis catatanmu sendiri di folder lain atau di `{F_KNOW}/`; NeVa tidak menimpanya.\n",
            fm(&[("tags", json!(["neva", "beranda"]))])
        ),
    );
}

// ---------------------------------------------------------------- catatan percakapan

fn date_of(ts: u64) -> String {
    DateTime::<Utc>::from_timestamp_millis(ts as i64).map(|d| d.format("%Y-%m-%d").to_string()).unwrap_or_default()
}

fn time_of(ts: u64) -> String {
    DateTime::<Utc>::from_timestamp_millis(ts as i64).map(|d| d.with_timezone(&Local).format("%H.%M").to_string()).unwrap_or_default()
}

fn iso_of(ts: u64) -> String {
    DateTime::<Utc>::from_timestamp_millis(ts as i64).map(|d| d.to_rfc3339()).unwrap_or_default()
}

fn callout(kind: &str, title: &str, body: &str, folded: bool) -> String {
    let lines: Vec<String> = body.split('\n').map(|l| format!("> {l}")).collect();
    format!("> [!{kind}]{} {title}\n{}\n", if folded { "-" } else { "" }, lines.join("\n"))
}

fn clip(t: &str, n: usize) -> String {
    let c = t.chars().count();
    if c > n { format!("{}\n… (dipotong, {c} karakter)", t.chars().take(n).collect::<String>()) } else { t.to_string() }
}

fn host_of(u: &str) -> String {
    reqwest::Url::parse(u).ok().and_then(|x| x.host_str().map(|h| h.trim_start_matches("www.").to_string())).unwrap_or_else(|| "web".into())
}

fn file_note(p: &Path) -> String {
    let h: String = Sha256::digest(s(p).to_lowercase().as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
    format!("{} ({})", safe_name(&p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), 40), &h[..4])
}

#[derive(Default)]
struct Links {
    file: Vec<String>,
    src: Vec<String>,
    mem: Vec<String>,
    model: Vec<String>,
}

fn push_uniq(v: &mut Vec<String>, x: String) {
    if !v.contains(&x) {
        v.push(x);
    }
}

/// Kumpulkan tautan dan buat catatan pendukung (berkas, sumber, model) dari isi percakapan.
fn collect(vault: &Path, models_dir: Option<&Path>, chat: &Value) -> Links {
    let mut links = Links::default();
    let topic_re = Regex::new(r"[^a-z0-9_-]+").unwrap();
    let make = |folder: &str, name: &str, content: String| write_once(&vault.join(folder).join(format!("{name}.md")), &content);
    let cwd = PathBuf::from(chat["cwd"].as_str().unwrap_or("."));
    for m in chat["messages"].as_array().into_iter().flatten() {
        if m["role"].as_str() != Some("assistant") {
            continue;
        }
        if let Some(mid) = m["model"].as_str() {
            let mo = models_dir.and_then(|d| registry::get(d, mid));
            let name = mo.as_ref().and_then(|x| x["name"].as_str()).unwrap_or(mid).to_string();
            let nm = safe_name(&name, 50);
            push_uniq(&mut links.model, nm.clone());
            make(F_MODEL, &nm, format!("{}# {name}\n\nModel yang dipakai NeVa menjawab. Lihat tautan balik (*backlinks*) untuk percakapan yang memakainya.\n", fm(&[("tags", json!(["neva", "model"])), ("model_id", json!(mid)), ("sumber", mo.as_ref().map(|x| x["source"].clone()).unwrap_or(Value::Null)), ("kuantisasi", mo.as_ref().map(|x| x["quant"].clone()).unwrap_or(Value::Null))])));
        }
        for c in m["toolCalls"].as_array().into_iter().flatten() {
            let name = c["name"].as_str().unwrap_or("");
            let a: Value = match &c["args"] {
                Value::String(t) => serde_json::from_str(t).unwrap_or_else(|_| json!({})),
                other => other.clone(),
            };
            let res = c["result"]["text"].as_str().unwrap_or("");
            let now = chrono::Utc::now().to_rfc3339();
            if matches!(name, "read_file" | "write_file" | "edit_file" | "create_office") && a["path"].as_str().is_some() {
                let abs = crate::home::resolve(cwd.join(a["path"].as_str().unwrap_or("")));
                if inside_vault(vault, &abs) {
                    continue;
                }
                let nm = file_note(&abs);
                push_uniq(&mut links.file, nm.clone());
                let base = abs.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                make(F_FILE, &nm, format!("{}# {base}\n\n`{}`\n\nBerkas ini dibaca atau diubah agen NeVa. Lihat tautan balik untuk percakapan terkait.\n", fm(&[("tags", json!(["neva", "berkas"])), ("path", json!(s(&abs))), ("pertama_disentuh", json!(now))]), abs.display()));
            } else if name == "web_fetch" && a["url"].as_str().is_some() {
                let url = a["url"].as_str().unwrap_or("");
                let tail: Vec<String> = reqwest::Url::parse(url).ok().map(|u| u.path_segments().map(|p| p.filter(|x| !x.is_empty()).map(String::from).collect::<Vec<String>>()).unwrap_or_default()).unwrap_or_default();
                let tail2 = tail.iter().rev().take(2).rev().cloned().collect::<Vec<_>>().join(" ");
                let nm = safe_name(&format!("{} {}", host_of(url), tail2), 70);
                push_uniq(&mut links.src, nm.clone());
                make(F_SRC, &nm, format!("{}# {nm}\n\n<{url}>\n\n## Cuplikan\n\n{}\n", fm(&[("tags", json!(["neva", "sumber"])), ("url", json!(url)), ("diambil", json!(now))]), clip(res, 3500)));
            } else if name == "web_search" && a["query"].as_str().is_some() {
                let q = a["query"].as_str().unwrap_or("");
                let nm = safe_name(&format!("Pencarian {q}"), 70);
                push_uniq(&mut links.src, nm.clone());
                make(F_SRC, &nm, format!("{}# {nm}\n\n{}\n", fm(&[("tags", json!(["neva", "sumber", "pencarian"])), ("kueri", json!(q)), ("dicari", json!(now))]), clip(res, 3500)));
            } else if name == "memory_save" {
                let topic = a["topic"].as_str().unwrap_or("umum").to_lowercase();
                let t = topic_re.replace_all(&topic, "-").trim_matches('-').to_string();
                push_uniq(&mut links.mem, safe_name(if t.is_empty() { "umum" } else { &t }, 60));
            }
        }
    }
    links
}

pub fn render_chat(vault: &Path, models_dir: Option<&Path>, chat: &Value) -> String {
    let links = collect(vault, models_dir, chat);
    let mut body: Vec<String> = Vec::new();
    for m in chat["messages"].as_array().into_iter().flatten() {
        let ts = m["ts"].as_u64().unwrap_or(0);
        match m["role"].as_str() {
            Some("user") => {
                let imgs = m["images"].as_array().map(|a| a.len()).unwrap_or(0);
                let text = m["content"].as_str().filter(|t| !t.is_empty()).unwrap_or("(gambar)");
                let extra = if imgs > 0 { format!("\n\n({imgs} gambar terlampir)") } else { String::new() };
                body.push(callout("question", &format!("Kamu · {}", time_of(ts)), &format!("{text}{extra}"), false));
            }
            Some("assistant") => {
                let mname = m["model"].as_str().map(|id| models_dir.and_then(|d| registry::get(d, id)).and_then(|x| x["name"].as_str().map(String::from)).unwrap_or_else(|| id.to_string()));
                let head = format!("**NeVa** · {}{}", time_of(ts), mname.map(|n| format!(" · {n}")).unwrap_or_default());
                let content = m["content"].as_str().unwrap_or("").trim().to_string();
                let shown = if content.is_empty() { m["error"].as_str().map(|e| format!("*(galat: {e})*")).unwrap_or_default() } else { content };
                let mut sct = format!("{head}\n\n{shown}\n");
                for c in m["toolCalls"].as_array().into_iter().flatten() {
                    let icon = match c["status"].as_str() {
                        Some("done") => "abstract",
                        Some("denied") => "warning",
                        _ => "failure",
                    };
                    let args = c["args"].as_str().map(String::from).unwrap_or_else(|| c["args"].to_string());
                    let desc = c["desc"].as_str().map(|d| format!(" · {}", d.replace('\n', " ").chars().take(90).collect::<String>())).unwrap_or_default();
                    let a2 = clip(&args, 240).replace('`', "'").replace('\n', " ");
                    let res = clip(c["result"]["text"].as_str().unwrap_or("(tanpa hasil)"), 700);
                    sct.push('\n');
                    sct.push_str(&callout(icon, &format!("`{}`{desc}", c["name"].as_str().unwrap_or("")), &format!("Argumen: `{a2}`\n\n```\n{res}\n```"), true));
                }
                body.push(sct);
            }
            _ => {}
        }
    }
    let mut related: Vec<String> = Vec::new();
    for (label, folder, set) in [("Model", F_MODEL, &links.model), ("Sumber", F_SRC, &links.src), ("Berkas", F_FILE, &links.file), ("Memori", F_MEM, &links.mem)] {
        if !set.is_empty() {
            related.push(format!("- **{label}:** {}", set.iter().map(|n| format!("[[{folder}/{n}]]")).collect::<Vec<_>>().join(" · ")));
        }
    }
    let tasks = chat["tasks"].as_array().filter(|t| !t.is_empty()).map(|t| {
        format!("\n## Tugas\n{}\n", t.iter().map(|x| format!("- [{}] {}", if x["status"].as_str() == Some("completed") { "x" } else { " " }, x["text"].as_str().unwrap_or(""))).collect::<Vec<_>>().join("\n"))
    }).unwrap_or_default();
    let title = chat["title"].as_str().unwrap_or("Percakapan");
    format!(
        "{}# {title}\n\n{}{tasks}\n## Percakapan\n\n{}\n",
        fm(&[
            ("neva_id", chat["id"].clone()),
            ("judul", json!(title)),
            ("dibuat", json!(iso_of(chat["createdAt"].as_u64().unwrap_or(0)))),
            ("diperbarui", json!(iso_of(chat["updatedAt"].as_u64().unwrap_or(0)))),
            ("pesan", json!(chat["messages"].as_array().map(|a| a.len()).unwrap_or(0))),
            ("tags", json!(["neva", "percakapan"])),
        ]),
        if related.is_empty() { String::new() } else { format!("## Terkait\n{}\n", related.join("\n")) },
        body.join("\n\n")
    )
}

fn chat_file_for(dir: &Path, id: &str) -> Option<String> {
    let suffix = format!("({id}).md");
    fs::read_dir(dir).ok()?.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).find(|n| n.ends_with(&suffix))
}

pub fn sync_chat(vault: &Path, models_dir: Option<&Path>, chat: &Value) -> Option<String> {
    let id = chat["id"].as_str()?;
    let dir = vault.join(F_CHAT);
    fs::create_dir_all(&dir).ok()?;
    let nm = format!("{} {} ({id}).md", date_of(chat["createdAt"].as_u64().unwrap_or(0)), safe_name(chat["title"].as_str().unwrap_or(""), 60));
    if let Some(old) = chat_file_for(&dir, id) {
        if old != nm {
            let _ = fs::rename(dir.join(&old), dir.join(&nm));
        }
    }
    atomic_write(&dir.join(&nm), &render_chat(vault, models_dir, chat)).ok()?;
    Some(nm)
}

pub fn remove_chat(vault: &Path, id: &str) {
    let dir = vault.join(F_CHAT);
    if let Some(n) = chat_file_for(&dir, id) {
        let _ = fs::remove_file(dir.join(n));
    }
}

/// Catatan pengetahuan (alat note_save). Mengembalikan (rel, dibuat_baru).
pub fn save_note(vault: &Path, title: &str, content: &str, links: &[String], tags: &[String], append: bool) -> Result<(String, bool), String> {
    init_vault(vault);
    let nm = safe_name(title, 80);
    let abs = vault.join(F_KNOW).join(format!("{nm}.md"));
    let link_line = links.iter().map(|l| format!("[[{}]]", l.trim_start_matches("[[").trim_end_matches("]]"))).collect::<Vec<_>>().join(" · ");
    let tag_clean: Vec<String> = tags.iter().map(|t| t.trim_start_matches('#').to_string()).collect();
    let tag_line = tag_clean.iter().map(|t| format!("#{}", t.split_whitespace().collect::<Vec<_>>().join("-"))).collect::<Vec<_>>().join(" ");
    if append && abs.exists() {
        use std::io::Write;
        let mut f = fs::OpenOptions::new().append(true).open(&abs).map_err(|e| e.to_string())?;
        let stamp = Local::now().format("%d/%m/%Y %H.%M").to_string();
        let mut txt = format!("\n\n---\n*{stamp}*\n\n{}\n", content.trim());
        if !link_line.is_empty() {
            txt.push_str(&format!("\nTerkait: {link_line}\n"));
        }
        if !tag_line.is_empty() {
            txt.push_str(&format!("\n{tag_line}\n"));
        }
        f.write_all(txt.as_bytes()).map_err(|e| e.to_string())?;
        return Ok((rel_of(vault, &abs), false));
    }
    let existed = abs.exists();
    let mut all_tags = vec!["neva".to_string(), "pengetahuan".to_string()];
    all_tags.extend(tag_clean);
    let text = format!(
        "{}# {title}\n\n{}\n{}",
        fm(&[("tags", json!(all_tags)), ("dibuat", json!(Utc::now().to_rfc3339()))]),
        content.trim(),
        if link_line.is_empty() { String::new() } else { format!("\n## Terkait\n{link_line}\n") }
    );
    atomic_write(&abs, &text).map_err(|e| e.to_string())?;
    Ok((rel_of(vault, &abs), !existed))
}

// ---------------------------------------------------------------- membaca & mencari

#[derive(Clone)]
pub struct Note {
    pub rel: String,
    pub name: String,
    pub title: String,
    pub folder: String,
    pub mtime: u64,
    pub size: u64,
    pub links: Vec<String>,
    pub tags: Vec<String>,
    pub chat_id: Option<String>,
    pub snippet: String,
    pub text: String,
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_dir() {
            walk(&e.path(), out);
        } else if ft.is_file() && name.to_lowercase().ends_with(".md") {
            out.push(e.path());
        }
    }
}

fn strip_code(t: &str) -> String {
    let a = Regex::new(r"(?s)```.*?```").unwrap().replace_all(t, " ").into_owned();
    Regex::new(r"`[^`\n]*`").unwrap().replace_all(&a, " ").into_owned()
}

fn strip_fm(t: &str) -> String {
    Regex::new(r"(?s)^---\r?\n.*?\r?\n---\r?\n?").unwrap().replace(t, "").into_owned()
}

fn parse_fm(t: &str) -> Map<String, Value> {
    let mut o = Map::new();
    let Some(m) = Regex::new(r"(?s)^---\r?\n(.*?)\r?\n---").unwrap().captures(t) else { return o };
    let lines: Vec<&str> = m[1].lines().collect();
    let kv = Regex::new(r"^([A-Za-z0-9_-]+):\s*(.*)$").unwrap();
    let mut i = 0;
    while i < lines.len() {
        if let Some(c) = kv.captures(lines[i]) {
            let v = c[2].trim().to_string();
            if v.is_empty() {
                let mut arr = Vec::new();
                while i + 1 < lines.len() && lines[i + 1].trim_start().starts_with("- ") {
                    i += 1;
                    arr.push(json!(lines[i].trim_start().trim_start_matches("- ").trim_matches(|c| c == '"' || c == '\'')));
                }
                o.insert(c[1].to_string(), Value::Array(arr));
            } else if v.starts_with('[') && v.ends_with(']') {
                let val = serde_json::from_str::<Value>(&v).unwrap_or_else(|_| {
                    Value::Array(v[1..v.len() - 1].split(',').map(|x| x.trim().trim_matches(|c| c == '"' || c == '\'')).filter(|x| !x.is_empty()).map(|x| json!(x)).collect())
                });
                o.insert(c[1].to_string(), val);
            } else {
                o.insert(c[1].to_string(), serde_json::from_str::<Value>(&v).unwrap_or_else(|_| json!(v.trim_matches(|c| c == '"' || c == '\''))));
            }
        }
        i += 1;
    }
    o
}

pub fn scan_notes(vault: &Path) -> Vec<Note> {
    let mut files = Vec::new();
    walk(vault, &mut files);
    let link_re = Regex::new(r"\[\[([^\]\n]+?)\]\]").unwrap();
    let tag_re = Regex::new(r"(?m)(?:^|[\s(])#([\p{L}\p{N}_/-]*\p{L}[\p{L}\p{N}_/-]*)").unwrap();
    let head_re = Regex::new(r"(?m)^#\s+(.+)$").unwrap();
    let heading_line_re = Regex::new(r"(?m)^#.*$").unwrap();
    let md_mark_re = Regex::new(r"[>*_`\[\]]").unwrap();
    let mut notes = Vec::new();
    for abs in files {
        let Ok(md) = fs::metadata(&abs) else { continue };
        let Ok(text) = fs::read_to_string(&abs) else { continue };
        let front = parse_fm(&text);
        let body = strip_fm(&text);
        let plain = strip_code(&body);
        let rel = rel_of(vault, &abs);
        let mut links: Vec<String> = Vec::new();
        for c in link_re.captures_iter(&plain) {
            let l = c[1].split('|').next().unwrap_or("").split('#').next().unwrap_or("").trim().to_string();
            if !l.is_empty() && !links.contains(&l) {
                links.push(l);
            }
        }
        let mut tags: Vec<String> = front.get("tags").and_then(Value::as_array).map(|a| a.iter().map(|x| x.as_str().map(String::from).unwrap_or_else(|| x.to_string())).collect()).unwrap_or_default();
        for c in tag_re.captures_iter(&plain) {
            let t = c[1].to_string();
            if !tags.contains(&t) {
                tags.push(t);
            }
        }
        let folder = rel.split_once('/').map(|x| x.0.to_string()).unwrap_or_default();
        let base = abs.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let heading = head_re.captures(&body).map(|c| c[1].trim().to_string());
        let snippet_src = heading_line_re.replace_all(&body, "").into_owned();
        let snippet: String = md_mark_re.replace_all(&snippet_src, "").split_whitespace().collect::<Vec<_>>().join(" ").chars().take(220).collect();
        notes.push(Note {
            title: front.get("judul").and_then(Value::as_str).map(String::from).or(heading).unwrap_or_else(|| base.clone()),
            name: base,
            rel,
            folder,
            mtime: md.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis() as u64).unwrap_or(0),
            size: md.len(),
            links,
            tags,
            chat_id: front.get("neva_id").and_then(Value::as_str).map(String::from),
            snippet,
            text: body.chars().take(6000).collect(),
        });
    }
    notes
}

pub fn search_notes(vault: &Path, query: &str, limit: usize) -> Vec<Value> {
    let terms: Vec<String> = query.to_lowercase().split_whitespace().filter(|t| t.chars().count() > 1).map(String::from).collect();
    if terms.is_empty() {
        return vec![];
    }
    let mut out: Vec<(i64, Value)> = Vec::new();
    for n in scan_notes(vault) {
        let hay = format!("{}\n{}", n.title, n.text).to_lowercase();
        let mut score = 0i64;
        for t in &terms {
            if n.title.to_lowercase().contains(t.as_str()) {
                score += 5;
            }
            score += (hay.matches(t.as_str()).count() as i64).min(6);
            if n.tags.iter().any(|x| x.to_lowercase().contains(t.as_str())) {
                score += 3;
            }
        }
        if score > 0 {
            let snippet = match hay.find(terms[0].as_str()) {
                Some(i) => {
                    let idx = hay[..i].chars().count();
                    n.text.chars().skip(idx.saturating_sub(60)).take(220).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ")
                }
                None => n.snippet.clone(),
            };
            out.push((score, json!({ "rel": n.rel, "title": n.title, "score": score, "snippet": snippet })));
        }
    }
    out.sort_by_key(|x| std::cmp::Reverse(x.0));
    out.into_iter().take(limit).map(|x| x.1).collect()
}

pub fn read_note(vault: &Path, rel: &str) -> Result<Value, String> {
    let abs = crate::home::resolve(vault.join(rel));
    if !inside_vault(vault, &abs) || !s(&abs).to_lowercase().ends_with(".md") {
        return Err("Catatan di luar vault.".into());
    }
    let text = fs::read_to_string(&abs).map_err(|_| "Catatan tidak ditemukan.".to_string())?;
    Ok(json!({ "rel": rel_of(vault, &abs), "text": text.chars().take(24000).collect::<String>() }))
}

pub fn count_notes(vault: &Path) -> usize {
    let mut f = Vec::new();
    walk(vault, &mut f);
    f.len()
}

// ---------------------------------------------------------------- graf

pub fn build_graph(vault: &Path) -> Value {
    build_graph_with(vault, None)
}

fn idstr(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// Graf vault; `graphify` = hasil `Graphify::load_graph` (graf konsep) yang digabung bila ada.
pub fn build_graph_with(vault: &Path, graphify: Option<&Value>) -> Value {
    let notes = scan_notes(vault);
    let mut nodes: Vec<Value> = Vec::new();
    let mut links: Vec<Value> = Vec::new();
    let hub_id = |f: &str| format!("hub:{}", if f.is_empty() { "lain" } else { f });
    nodes.push(json!({ "id": "hub:neva", "label": "NeVa", "type": "hub", "hub": true }));
    let mut folders: Vec<String> = Vec::new();
    for n in &notes {
        if !folders.contains(&n.folder) {
            folders.push(n.folder.clone());
        }
    }
    for f in FOLDERS {
        if !folders.iter().any(|x| x == f) {
            folders.push(f.to_string());
        }
    }
    for f in &folders {
        nodes.push(json!({ "id": hub_id(f), "label": if f.is_empty() { "Akar vault" } else { f.as_str() }, "type": type_key(f), "hub": true }));
        links.push(json!({ "source": "hub:neva", "target": hub_id(f), "kind": "folder" }));
    }
    let mut id_of: HashMap<String, String> = HashMap::new();
    for n in &notes {
        let id = format!("n:{}", n.rel);
        let label = if n.title.chars().count() > 46 { format!("{}…", n.title.chars().take(44).collect::<String>()) } else { n.title.clone() };
        let mut node = json!({ "id": id, "label": label, "type": type_key(&n.folder), "rel": n.rel, "mtime": n.mtime, "size": n.size, "snippet": n.snippet, "tags": n.tags.iter().take(6).collect::<Vec<_>>() });
        if let Some(c) = &n.chat_id {
            node["chatId"] = json!(c);
        }
        nodes.push(node);
        id_of.insert(n.rel.trim_end_matches(".md").to_lowercase(), id.clone());
        id_of.entry(n.name.to_lowercase()).or_insert_with(|| id.clone());
        links.push(json!({ "source": id, "target": hub_id(&n.folder), "kind": "folder" }));
    }
    let mut ghosts: HashMap<String, String> = HashMap::new();
    let mut seen_l: HashSet<String> = HashSet::new();
    let mut tag_ids: HashMap<String, String> = HashMap::new();
    for n in &notes {
        let id = format!("n:{}", n.rel);
        for l in &n.links {
            let key = l.trim_end_matches(".md").trim_end_matches(".MD").to_lowercase();
            let base = key.rsplit('/').next().unwrap_or("").to_string();
            let to = match id_of.get(&key).or_else(|| id_of.get(&base)) {
                Some(t) => t.clone(),
                None => {
                    if ghosts.len() > 400 && !ghosts.contains_key(&key) {
                        continue;
                    }
                    match ghosts.get(&key) {
                        Some(g) => g.clone(),
                        None => {
                            let g = format!("g:{key}");
                            ghosts.insert(key.clone(), g.clone());
                            nodes.push(json!({ "id": g, "label": l.rsplit('/').next().unwrap_or(l), "type": "hilang", "ghost": true }));
                            g
                        }
                    }
                }
            };
            if to == id || !seen_l.insert(format!("{id}>{to}")) {
                continue;
            }
            links.push(json!({ "source": id, "target": to, "kind": "tautan" }));
        }
        for tg in &n.tags {
            if tg == "neva" {
                continue;
            }
            let tid = match tag_ids.get(tg) {
                Some(t) => t.clone(),
                None => {
                    let t = format!("t:{tg}");
                    tag_ids.insert(tg.clone(), t.clone());
                    nodes.push(json!({ "id": t, "label": format!("#{tg}"), "type": "tag", "tag": true }));
                    t
                }
            };
            links.push(json!({ "source": id, "target": tid, "kind": "tag" }));
        }
    }
    // tag yang hanya dipakai satu catatan tidak menghubungkan apa pun: buang agar graf tidak ramai
    let mut use_count: HashMap<String, usize> = HashMap::new();
    for l in &links {
        if l["kind"].as_str() == Some("tag") {
            *use_count.entry(l["target"].as_str().unwrap_or("").to_string()).or_insert(0) += 1;
        }
    }
    let drop: HashSet<String> = use_count.into_iter().filter(|(_, c)| *c < 2).map(|(t, _)| t).collect();
    let mut nodes: Vec<Value> = nodes.into_iter().filter(|n| !drop.contains(n["id"].as_str().unwrap_or(""))).collect();
    let mut links: Vec<Value> = links.into_iter().filter(|l| !drop.contains(l["target"].as_str().unwrap_or(""))).collect();
    let mut gstats = Value::Null;
    if let Some(gf) = graphify.filter(|g| g["graph"].is_object()) {
        let g = &gf["graph"];
        let empty = vec![];
        let gn = g["nodes"].as_array().unwrap_or(&empty);
        let gl = g["links"].as_array().unwrap_or(&empty);
        let mut deg: HashMap<String, u64> = HashMap::new();
        for l in gl {
            *deg.entry(idstr(&l["source"])).or_insert(0) += 1;
            *deg.entry(idstr(&l["target"])).or_insert(0) += 1;
        }
        let mut ranked: Vec<&Value> = gn.iter().collect();
        ranked.sort_by_key(|n| std::cmp::Reverse(deg.get(&idstr(&n["id"])).copied().unwrap_or(0)));
        ranked.truncate(1800);
        let mut keep: HashMap<String, String> = HashMap::new();
        for n in ranked {
            let raw = idstr(&n["id"]);
            let id = format!("g:{raw}");
            keep.insert(raw.clone(), id.clone());
            let label: String = if n["label"].is_null() { raw.clone() } else { idstr(&n["label"]) }.chars().take(46).collect();
            nodes.push(json!({ "id": id, "label": label, "type": "konsep", "community": n["community"], "file": n["source_file"], "graphify": true }));
            if let Some(sf) = n["source_file"].as_str() {
                let key = sf.replace('\\', "/");
                let key = key.trim_end_matches(".md").trim_end_matches(".MD").to_lowercase();
                if let Some(src) = id_of.get(&key) {
                    links.push(json!({ "source": id, "target": src, "kind": "sumber" }));
                }
            }
        }
        for l in gl {
            if let (Some(a), Some(b)) = (keep.get(&idstr(&l["source"])), keep.get(&idstr(&l["target"]))) {
                links.push(json!({ "source": a, "target": b, "kind": "graphify", "label": l["relation"], "conf": l["confidence"] }));
            }
        }
        gstats = json!({ "nodes": keep.len(), "links": gl.len(), "builtAt": gf["builtAt"] });
    }
    let mut degree: HashMap<String, u64> = HashMap::new();
    for l in &links {
        *degree.entry(l["source"].as_str().unwrap_or("").to_string()).or_insert(0) += 1;
        *degree.entry(l["target"].as_str().unwrap_or("").to_string()).or_insert(0) += 1;
    }
    let nodes: Vec<Value> = nodes
        .into_iter()
        .map(|mut n| {
            let d = degree.get(n["id"].as_str().unwrap_or("")).copied().unwrap_or(0);
            n["degree"] = json!(d);
            n
        })
        .collect();
    let wiki = links.iter().filter(|l| l["kind"].as_str() == Some("tautan")).count();
    json!({ "nodes": nodes, "links": links, "stats": { "notes": notes.len(), "links": wiki, "ghosts": ghosts.len(), "graphify": gstats } })
}

/// Tetangga satu catatan di graf (alat graph_query).
pub fn neighbors_text(vault: &Path, query: &str) -> String {
    let g = build_graph(vault);
    let q = query.to_lowercase();
    let nodes = g["nodes"].as_array().cloned().unwrap_or_default();
    let normal = |n: &&Value| n["hub"].as_bool() != Some(true) && n["tag"].as_bool() != Some(true);
    let label = |n: &Value| n["label"].as_str().unwrap_or("").to_lowercase();
    let start = nodes
        .iter()
        .filter(normal)
        .find(|n| label(n) == q || n["rel"].as_str().map(|r| r.to_lowercase().ends_with(&format!("{q}.md"))).unwrap_or(false))
        .or_else(|| nodes.iter().filter(normal).find(|n| label(n).contains(q.as_str())));
    let Some(start) = start else { return "Tidak ada simpul yang cocok. Coba note_search untuk pencarian teks.".into() };
    let by_id: HashMap<&str, &Value> = nodes.iter().filter_map(|n| n["id"].as_str().map(|i| (i, n))).collect();
    let sid = start["id"].as_str().unwrap_or("");
    let mut items: Vec<String> = Vec::new();
    for l in g["links"].as_array().into_iter().flatten() {
        if l["kind"].as_str() == Some("folder") {
            continue;
        }
        let (dir, other) = if l["source"].as_str() == Some(sid) {
            ("→", l["target"].as_str())
        } else if l["target"].as_str() == Some(sid) {
            ("←", l["source"].as_str())
        } else {
            continue;
        };
        if let Some(n) = other.and_then(|o| by_id.get(o)) {
            let rel = n["rel"].as_str().map(|r| format!("  [{r}]")).unwrap_or_default();
            items.push(format!("{dir} {}: {}{rel}", l["kind"].as_str().unwrap_or(""), n["label"].as_str().unwrap_or("")));
        }
        if items.len() >= 20 {
            break;
        }
    }
    let head = format!("[tautan vault] {}{}", start["label"].as_str().unwrap_or(""), start["rel"].as_str().map(|r| format!("  ({r})")).unwrap_or_default());
    format!("{head}\n{}", if items.is_empty() { "(belum ada tautan)".to_string() } else { items.join("\n") })
}
