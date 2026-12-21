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
        return Err("Ini berkas proyektor gambar (mmproj), bukan modelnya. Pilih GGUF utamanya — mmproj di folder yang sama ditemukan otomatis.".into());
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
    let dir = p.parent().map(Path::to_path_buf).unwrap_or_default();
    let cands = find_mmproj(&dir, &name);
    Ok(json!({
        "path": first, "name": name, "quant": detect_quant(&fname), "size": size,
        "parts": parts.iter().map(|(f, sz)| json!({ "path": s(f), "size": sz })).collect::<Vec<_>>(),
        "complete": missing.is_empty(), "missing": missing, "partial": partial,
        "mmprojCandidates": cands,
        // Dipasang otomatis hanya bila namanya benar-benar cocok dengan modelnya; mmproj model lain di folder yang sama tetap jadi pilihan manual.
        "mmproj": cands.first().filter(|c| c["score"].as_u64().unwrap_or(0) > 0).map(|c| c["path"].clone()).unwrap_or(Value::Null),
    }))
}

/// Kata-kata bermakna dari nama model (tanpa penanda kuantisasi), untuk mencocokkan mmproj-nya.
fn name_tokens(name: &str) -> Vec<String> {
    let quant = Regex::new(r"(?i)^(i?q\d.*|f16|f32|bf16|gguf|it|instruct|k|m|s|l|xl|xs)$").unwrap();
    name.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|t| t.len() >= 2 && !quant.is_match(t)).map(String::from).collect()
}

/// Urutan pilihan mmproj: F16 paling umum dipakai, lalu BF16, Q8_0, F32, sisanya.
fn mmproj_precision(file: &str) -> u8 {
    let f = file.to_lowercase();
    if f.contains("bf16") { 1 } else if f.contains("f16") { 0 } else if f.contains("q8") { 2 } else if f.contains("f32") { 3 } else { 4 }
}

/// Cari berkas proyektor gambar (`*mmproj*.gguf`) di folder yang sama dengan model. Terbaik lebih dulu:
/// yang namanya paling mirip dengan model, lalu presisi (F16 > BF16 > Q8_0 > F32), lalu nama.
pub fn find_mmproj(dir: &Path, model_name: &str) -> Vec<Value> {
    let toks = name_tokens(model_name);
    let Ok(rd) = fs::read_dir(dir) else { return vec![] };
    let mut found: Vec<(usize, u8, String, PathBuf, u64)> = Vec::new();
    for e in rd.flatten() {
        let f = e.file_name().to_string_lossy().into_owned();
        let low = f.to_lowercase();
        if !low.contains("mmproj") || !low.ends_with(".gguf") {
            continue;
        }
        let path = e.path();
        let Ok(md) = e.metadata() else { continue };
        if !md.is_file() || !is_gguf(&path) {
            continue;
        }
        let score = toks.iter().filter(|t| low.contains(t.as_str())).count();
        found.push((score, mmproj_precision(&f), f, path, md.len()));
    }
    found.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
    found.into_iter().map(|(score, _, name, path, size)| json!({ "path": s(&path), "name": name, "size": size, "score": score })).collect()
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
        "files": m["files"].as_array().map(|a| a.len()),
        "loaded": loaded,
    });
    out["caps"] = m["caps"].clone();
    out["mediaOut"] = m["mediaOut"].clone();
    if openai {
        out["baseUrl"] = json!(base);
        out["apiHost"] = json!(host_of(base));
        out["hasKey"] = json!(has_key);
    }
    out
}

#[cfg(test)]
mod mmproj_tests {
    use super::*;

    fn fake_gguf(p: &Path) {
        let mut b = b"GGUF".to_vec();
        b.extend_from_slice(&[0u8; 64]);
        fs::write(p, b).unwrap();
    }

    #[test]
    fn mmproj_di_folder_yang_sama_dipilih_yang_paling_cocok() {
        let d = std::env::temp_dir().join(format!("neva-mmproj-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        fake_gguf(&d.join("Inkling-2-Mini-Q4_K_M.gguf"));
        fake_gguf(&d.join("mmproj-Inkling-2-Mini-F32.gguf"));
        fake_gguf(&d.join("mmproj-Inkling-2-Mini-F16.gguf"));
        fake_gguf(&d.join("mmproj-lain-model-F16.gguf"));
        fs::write(d.join("mmproj-rusak.gguf"), b"bukan gguf").unwrap();
        let info = inspect_local(&s(&d.join("Inkling-2-Mini-Q4_K_M.gguf"))).unwrap();
        let c = info["mmprojCandidates"].as_array().unwrap();
        assert_eq!(c.len(), 3, "berkas rusak harus diabaikan");
        assert!(info["mmproj"].as_str().unwrap().ends_with("mmproj-Inkling-2-Mini-F16.gguf"));
        assert!(c[1]["name"].as_str().unwrap().contains("F32"));
        // memilih mmproj sebagai model utama → pesan jelas, bukan lanjut diam-diam
        let e = inspect_local(&s(&d.join("mmproj-Inkling-2-Mini-F16.gguf"))).unwrap_err();
        assert!(e.contains("proyektor gambar"));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn mmproj_model_lain_tidak_dipasang_otomatis() {
        let d = std::env::temp_dir().join(format!("neva-mmproj-lain-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        fake_gguf(&d.join("deepseek-r1-7b-Q4_K_M.gguf"));
        fake_gguf(&d.join("mmproj-Inkling-2-Mini-F16.gguf"));
        let info = inspect_local(&s(&d.join("deepseek-r1-7b-Q4_K_M.gguf"))).unwrap();
        assert_eq!(info["mmprojCandidates"].as_array().unwrap().len(), 1, "tetap tersedia untuk dipilih manual");
        assert!(info["mmproj"].is_null(), "tidak cocok nama: jangan dipasang otomatis");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn model_tanpa_mmproj_tidak_berubah() {
        let d = std::env::temp_dir().join(format!("neva-nommproj-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        fake_gguf(&d.join("Teks-Saja-Q4_K_M.gguf"));
        let info = inspect_local(&s(&d.join("Teks-Saja-Q4_K_M.gguf"))).unwrap();
        assert!(info["mmprojCandidates"].as_array().unwrap().is_empty());
        assert!(info["mmproj"].is_null());
        let _ = fs::remove_dir_all(&d);
    }
}
