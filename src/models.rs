//! Utilitas model: deteksi kuantisasi, pemeriksaan berkas .gguf lokal, bentuk publik model (port dari hf.js/local.js/index.js).

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use regex::Regex;
use serde_json::{json, Value};

use crate::home::{resolve, s};

pub fn detect_quant(name: &str) -> Option<String> {
    let base = Regex::new(r"(?i)\.gguf$").unwrap().replace(name, "").into_owned();
    let base = Regex::new(r"(?i)-\d{5}-of-\d{5}$").unwrap().replace(&base, "").into_owned();
    let re = Regex::new(r"(?i)(UD-)?(IQ\d(?:_[A-Z0-9]+)*|MXFP4(?:_MOE)?|Q\d(?:_K(?:_[A-Z]+)?|_\d|_[A-Z]+)?|BF16|F16|F32)").unwrap();
    for c in re.captures_iter(&base) {
        let whole = c.get(0)?;
        // setara lookahead (?![A-Za-z0-9])
        let next = base[whole.end()..].chars().next();
        if next.map(|ch| ch.is_ascii_alphanumeric()).unwrap_or(false) {
            continue;
        }
        let ud = c.get(1).map(|m| m.as_str()).unwrap_or("");
        let q = c.get(2).map(|m| m.as_str().to_uppercase()).unwrap_or_default();
        return Some(format!("{ud}{q}"));
    }
    None
}

pub fn pretty_size(n: u64) -> String {
    let n = n as f64;
    if n >= 1e9 {
        format!("{:.1} GB", n / 1e9)
    } else if n >= 1e6 {
        format!("{:.0} MB", n / 1e6)
    } else {
        format!("{:.0} KB", n / 1e3)
    }
}

fn is_gguf(p: &Path) -> bool {
    let mut b = [0u8; 4];
    fs::File::open(p).and_then(|mut f| f.read_exact(&mut b)).is_ok() && &b == b"GGUF"
}

pub fn inspect_local(input: &str) -> Result<Value, String> {
    let t = input.trim().trim_matches(|c| c == '"' || c == '\'');
    if t.is_empty() {
        return Err("Pilih berkas .gguf dulu.".into());
    }
    let p = resolve(t);
    let md = fs::metadata(&p).map_err(|_| format!("Berkas tidak ditemukan: {}", p.display()))?;
    if md.is_dir() {
        return Err("Itu sebuah folder. Pilih berkas .gguf di dalamnya.".into());
    }
    let fname = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if !fname.to_lowercase().ends_with(".gguf") {
        return Err("Berkas harus berekstensi .gguf.".into());
    }
    if fname.to_lowercase().contains("mmproj") {
        return Err("Ini berkas proyektor gambar (mmproj), bukan model utamanya. Pilih GGUF model utamanya — mmproj yang cocok terdeteksi otomatis di folder yang sama.".into());
    }
    if !is_gguf(&p) {
        return Err("Berkas ini bukan GGUF yang valid (header \"GGUF\" tidak ada). Mungkin unduhannya belum selesai atau rusak.".into());
    }
    let shard = Regex::new(r"(?i)^(.*)-(\d{5})-of-(\d{5})\.gguf$").unwrap();
    let mut parts: Vec<(PathBuf, u64)> = Vec::new();
    let mut missing: Vec<String> = Vec::new();
    let name: String;
    if let Some(c) = shard.captures(&fname) {
        let total: u32 = c[3].parse().unwrap_or(1);
        let dir = p.parent().map(Path::to_path_buf).unwrap_or_default();
        for i in 1..=total {
            let n = format!("{}-{:05}-of-{}.gguf", &c[1], i, &c[3]);
            let f = dir.join(&n);
            match fs::metadata(&f) {
                Ok(m) => parts.push((f, m.len())),
                Err(_) => missing.push(n),
            }
        }
        name = c[1].to_string();
    } else {
        parts.push((p.clone(), md.len()));
        name = Regex::new(r"(?i)\.gguf$").unwrap().replace(&fname, "").into_owned();
    }
    let size: u64 = parts.iter().map(|x| x.1).sum();
    let first = parts.first().map(|x| s(&x.0)).unwrap_or_else(|| s(&p));
    let partial = Regex::new(r"(?i)\.(part|crdownload)$").unwrap().is_match(&s(&p));
    // mmproj (proyektor gambar) di folder yang sama: model vision = berkas utama + mmproj, jadi satu paket.
    let mut cands: Vec<(i32, PathBuf, u64)> = Vec::new();
    if let Some(dir) = p.parent() {
        if let Ok(rd) = fs::read_dir(dir) {
            for e in rd.flatten() {
                let n = e.file_name().to_string_lossy().into_owned();
                let l = n.to_lowercase();
                if l.ends_with(".gguf") && l.contains("mmproj") {
                    if let Ok(m2) = e.metadata() {
                        if m2.is_file() {
                            cands.push((crate::hf::mmproj_score(&name, &n, true), e.path(), m2.len()));
                        }
                    }
                }
            }
        }
    }
    cands.sort_by(|a, b| b.0.cmp(&a.0));
    let mmproj_files: Vec<Value> = cands
        .iter()
        .map(|(_, f, sz)| json!({ "path": s(f), "name": f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), "size": sz }))
        .collect();
    let mmproj_suggested = cands.first().map(|c| s(&c.1));
    Ok(json!({
        "mmprojFiles": mmproj_files, "mmprojSuggested": mmproj_suggested,
        "path": first, "name": name, "quant": detect_quant(&fname), "size": size,
        "parts": parts.iter().map(|(f, sz)| json!({ "path": s(f), "size": sz })).collect::<Vec<_>>(),
        "complete": missing.is_empty(), "missing": missing, "partial": partial,
    }))
}

/// Periksa berkas mmproj (proyektor gambar) pilihan pengguna: harus .gguf yang valid. Hasil: (lokasi, ukuran).
pub fn inspect_mmproj(input: &str) -> Result<(PathBuf, u64), String> {
    let t = input.trim().trim_matches(|c| c == '"' || c == '\'');
    if t.is_empty() {
        return Err("Pilih berkas mmproj (.gguf) dulu.".into());
    }
    let p = resolve(t);
    let md = fs::metadata(&p).map_err(|_| format!("Berkas mmproj tidak ditemukan: {}", p.display()))?;
    if !md.is_file() || !s(&p).to_lowercase().ends_with(".gguf") {
        return Err("mmproj harus berkas .gguf.".into());
    }
    if !is_gguf(&p) {
        return Err("Berkas mmproj ini bukan GGUF yang valid. Mungkin unduhannya belum selesai atau rusak.".into());
    }
    Ok((p, md.len()))
}

fn host_of(u: &str) -> String {
    let after = u.split_once("://").map(|x| x.1).unwrap_or(u);
    after.split('/').next().unwrap_or("").to_string()
}

/// Mesin untuk satu model: pilihan per model, kalau belum ada ikut pengaturan umum.
pub fn via_of(m: &Value, settings: &Value) -> &'static str {
    if m["source"].as_str() == Some("ollama") {
        return "ollama";
    }
    match m["via"].as_str() {
        Some("ollama") => "ollama",
        Some("llama.cpp") => "llama.cpp",
        _ => {
            if settings["engine"]["kind"].as_str() == Some("ollama") { "ollama" } else { "llama.cpp" }
        }
    }
}

pub fn ctx_of(m: &Value) -> u64 {
    if m["source"].as_str() == Some("openai") {
        let c = m["ctx"].as_u64().unwrap_or(0);
        if m["ctxSet"].as_bool() == Some(true) || (c != 0 && c != 8192) { c } else { 128_000 }
    } else {
        m["ctx"].as_u64().unwrap_or(8192)
    }
}

/// Bentuk model yang dikirim ke UI (tanpa kunci API).
pub fn public_model(m: &Value, settings: &Value, loaded: bool) -> Value {
    let openai = m["source"].as_str() == Some("openai");
    let via = via_of(m, settings);
    let base = m["baseUrl"].as_str().filter(|b| !b.is_empty()).or_else(|| settings["engine"]["openaiUrl"].as_str()).unwrap_or("");
    let has_key = m["apiKey"].as_str().map(|k| !k.is_empty()).unwrap_or(false)
        || settings["engine"]["openaiKey"].as_str().map(|k| !k.is_empty()).unwrap_or(false);
    let missing = m["source"].as_str() == Some("local")
        && !(m["inOllama"].as_bool() == Some(true) && via == "ollama")
        && m["paths"].as_array().into_iter().flatten().filter_map(Value::as_str).any(|p| !Path::new(p).exists());
    // Model Ollama dari tautan: GGUF unduhan sudah dihapus, yang tersisa hanya salinan di Ollama. Kalau itu juga hilang → perlu file lagi.
    let mm_path = m["mmprojPath"].as_str().filter(|x| !x.is_empty());
    let vision = m["source"].as_str() == Some("local") && via == "llama.cpp" && mm_path.is_some();
    let mm_missing = vision && mm_path.map(|p| !Path::new(p).exists()).unwrap_or(false);
    let ollama_only = m["ollamaOnly"].as_bool() == Some(true);
    let gone = ollama_only && m["inOllama"].as_bool() != Some(true);
    let mut out = json!({
        "id": m["id"], "name": m["name"], "source": m["source"], "repo": m["repo"], "quant": m["quant"], "size": m["size"],
        "ctx": if openai { json!(ctx_of(m)) } else { m["ctx"].clone() },
        "gpuLayers": m["gpuLayers"], "extraArgs": m["extraArgs"], "addedAt": m["addedAt"], "apiName": m["apiName"],
        "linked": m["linked"].as_bool().unwrap_or(false),
        "via": if openai { "api" } else { via },
        "inOllama": m["inOllama"].as_bool().unwrap_or(false),
        "missing": missing || gone,
        "ollamaOnly": ollama_only,
        "ollamaGone": gone,
        "vision": vision, "mmprojMissing": mm_missing,
        "mmprojName": if vision { mm_path.and_then(|p| Path::new(p).file_name()).map(|n| n.to_string_lossy().into_owned()) } else { None },
        "files": m["files"].as_array().map(|a| a.len()),
        "loaded": loaded,
    });
    if openai {
        out["baseUrl"] = json!(base);
        out["apiHost"] = json!(host_of(base));
        out["hasKey"] = json!(has_key);
    }
    out
}
