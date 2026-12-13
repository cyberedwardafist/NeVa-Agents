//! Penelusur folder untuk dialog pilih lokasi / pilih berkas (port dari `roots()` dan `browse()` di models/local.js).

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::home::{resolve, s};

pub fn roots() -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    let home = dirs::home_dir();
    if let Some(h) = &home {
        out.push(json!({ "name": "Folder rumah", "path": s(h), "kind": "home" }));
        for n in ["Downloads", "Unduhan", "Documents", "Desktop"] {
            let p = h.join(n);
            if p.exists() {
                out.push(json!({ "name": n, "path": s(&p), "kind": "dir" }));
            }
        }
    }
    if cfg!(windows) {
        for c in b'C'..=b'Z' {
            let d = format!("{}:\\", c as char);
            if Path::new(&d).exists() {
                out.push(json!({ "name": format!("Drive {d}"), "path": d, "kind": "drive" }));
            }
        }
    } else {
        out.push(json!({ "name": "Sistem berkas (/)", "path": "/", "kind": "drive" }));
        let user = std::env::var("USER").unwrap_or_default();
        let run_media = format!("/run/media/{user}");
        for base in ["/media", "/mnt", "/Volumes", run_media.as_str()] {
            if let Ok(rd) = fs::read_dir(base) {
                for e in rd.flatten() {
                    if e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                        out.push(json!({ "name": e.file_name().to_string_lossy(), "path": s(&e.path()), "kind": "drive" }));
                    }
                }
            }
        }
    }
    out
}

pub fn browse(dir: &str, exts: &[&str]) -> Result<Value, String> {
    if dir.is_empty() {
        return Ok(json!({ "path": "", "parent": null, "roots": roots(), "entries": [] }));
    }
    let abs = resolve(dir);
    let rd = fs::read_dir(&abs).map_err(|e| format!("Tidak bisa membuka folder: {e}"))?;
    let mut dirs_: Vec<(String, PathBuf)> = Vec::new();
    let mut files: Vec<(String, PathBuf, u64)> = Vec::new();
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') && !name.starts_with("..") {
            continue;
        }
        let p = e.path();
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_dir() {
            dirs_.push((name, p));
        } else if exts.iter().any(|x| name.to_lowercase().ends_with(&format!(".{x}"))) {
            let size = e.metadata().map(|m| m.len()).unwrap_or(0);
            files.push((name, p, size));
        }
    }
    dirs_.sort_by_key(|a| a.0.to_lowercase());
    files.sort_by_key(|a| a.0.to_lowercase());
    let mut entries: Vec<Value> = dirs_
        .into_iter()
        .map(|(n, p)| json!({ "type": "dir", "name": n, "path": s(&p) }))
        .collect();
    entries.extend(files.into_iter().map(|(n, p, sz)| json!({ "type": "file", "name": n, "path": s(&p), "size": sz })));
    let parent = abs.parent().map(s).unwrap_or_default();
    Ok(json!({ "path": s(&abs), "parent": parent, "roots": [], "entries": entries }))
}
