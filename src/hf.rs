//! Hugging Face: baca tautan model, daftar varian GGUF, probe ukuran (port dari `server/models/hf.js`).

use std::time::Duration;

use regex::Regex;
use serde_json::{json, Value};

use crate::models::detect_quant;

pub fn hf_base() -> String {
    std::env::var("NEVA_HF_BASE").unwrap_or_else(|_| "https://huggingface.co".into()).trim_end_matches('/').to_string()
}

pub fn pct_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            let hex = std::str::from_utf8(&b[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok());
            if let Some(v) = hex {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn pct_encode(s: &str) -> String {
    let mut out = String::new();
    for &c in s.as_bytes() {
        if c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.' | b'~') {
            out.push(c as char);
        } else {
            out.push_str(&format!("%{c:02X}"));
        }
    }
    out
}

pub fn resolve_url(repo: &str, rev: &str, path: &str) -> String {
    let p: Vec<String> = path.split('/').map(pct_encode).collect();
    format!("{}/{}/resolve/{}/{}", hf_base(), repo, pct_encode(if rev.is_empty() { "main" } else { rev }), p.join("/"))
}

#[derive(Debug, Clone)]
pub enum Parsed {
    Repo { repo: String, rev: String, quant: Option<String> },
    File { repo: String, rev: String, path: String },
    Direct { url: String, path: String },
}

pub fn parse_model_input(raw: &str) -> Result<Parsed, String> {
    let s = raw.trim().trim_matches(|c| c == '"' || c == '\'').to_string();
    if s.is_empty() {
        return Err("Tautan kosong.".into());
    }
    let re1 = Regex::new(r"(?i)^(?:https?://)?(?:hf\.co|huggingface\.co)/([^/\s]+)/([^/\s:?#]+)(?::([A-Za-z0-9_.-]+))?/?$").unwrap();
    if let Some(m) = re1.captures(&s) {
        return Ok(Parsed::Repo { repo: format!("{}/{}", &m[1], &m[2]), rev: "main".into(), quant: m.get(3).map(|x| x.as_str().to_string()) });
    }
    let re2 = Regex::new(r"^([A-Za-z0-9][\w.-]*)/([\w.-]+)(?::([A-Za-z0-9_.-]+))?$").unwrap();
    if let Some(m) = re2.captures(&s) {
        if !Regex::new(r"(?i)^https?:").unwrap().is_match(&s) && !s.contains(".gguf") {
            return Ok(Parsed::Repo { repo: format!("{}/{}", &m[1], &m[2]), rev: "main".into(), quant: m.get(3).map(|x| x.as_str().to_string()) });
        }
    }
    let has_scheme = Regex::new(r"(?i)^[a-z][a-z0-9+.-]*://").unwrap().is_match(&s);
    if has_scheme && !Regex::new(r"(?i)^https?://").unwrap().is_match(&s) {
        return Err("Hanya tautan http/https.".into());
    }
    let full = if has_scheme { s.clone() } else { format!("https://{s}") };
    let u = reqwest::Url::parse(&full).map_err(|_| "Tautan tidak valid.".to_string())?;
    if u.scheme() != "http" && u.scheme() != "https" {
        return Err("Hanya tautan http/https.".into());
    }
    let host = u.host_str().unwrap_or("").to_lowercase();
    let base_host = reqwest::Url::parse(&hf_base()).ok().and_then(|b| b.host_str().map(String::from)).unwrap_or_default();
    let is_hf = host == "huggingface.co" || host == "hf.co" || host.ends_with(".huggingface.co") || host == base_host;
    let parts: Vec<String> = u.path().split('/').filter(|x| !x.is_empty()).map(pct_decode).collect();
    if is_hf && parts.len() >= 4 && matches!(parts[2].as_str(), "resolve" | "blob" | "raw") {
        let path = parts[4..].join("/");
        if !path.to_lowercase().ends_with(".gguf") {
            return Err("Tautan ini bukan berkas .gguf.".into());
        }
        return Ok(Parsed::File { repo: format!("{}/{}", parts[0], parts[1]), rev: parts[3].clone(), path });
    }
    if is_hf && parts.len() >= 2 {
        let rev = if parts.get(2).map(String::as_str) == Some("tree") && parts.get(3).is_some() { parts[3].clone() } else { "main".into() };
        return Ok(Parsed::Repo { repo: format!("{}/{}", parts[0], parts[1]), rev, quant: None });
    }
    if u.path().to_lowercase().ends_with(".gguf") {
        return Ok(Parsed::Direct { url: u.to_string(), path: parts.last().cloned().unwrap_or_default() });
    }
    Err("Tautan tidak dikenali. Tempel tautan berkas .gguf dari Hugging Face.".into())
}

fn client() -> reqwest::Client {
    reqwest::Client::builder().user_agent("NeVaAgents").build().unwrap_or_default()
}

fn auth(rb: reqwest::RequestBuilder, token: &str) -> reqwest::RequestBuilder {
    if token.is_empty() { rb } else { rb.bearer_auth(token) }
}

#[derive(Debug, Clone)]
pub struct Variant {
    pub key: String,
    pub name: String,
    pub quant: Option<String>,
    pub size: u64,
    pub complete: bool,
    /// (path, size, sha256, url)
    pub files: Vec<FileRef>,
}

#[derive(Debug, Clone)]
pub struct FileRef {
    pub path: String,
    pub size: u64,
    pub sha256: Option<String>,
    pub url: String,
}

#[derive(Debug, Clone)]
pub struct Plan {
    pub source: &'static str,
    pub repo: Option<String>,
    pub rev: Option<String>,
    pub variants: Vec<Variant>,
    pub mmproj: Vec<FileRef>,
    pub chosen: Option<Variant>,
    pub needs_pick: bool,
}

fn group_variants(repo: &str, rev: &str, entries: &[Value]) -> (Vec<Variant>, Vec<FileRef>) {
    let shard = Regex::new(r"(?i)^(.*)-(\d{5})-of-(\d{5})\.gguf$").unwrap();
    struct G {
        key: String,
        total: usize,
        parts: Vec<(usize, FileRef)>,
    }
    let mut groups: Vec<G> = Vec::new();
    let mut mmproj: Vec<FileRef> = Vec::new();
    for f in entries {
        let path = f["path"].as_str().unwrap_or("").to_string();
        let size = f["lfs"]["size"].as_u64().or_else(|| f["size"].as_u64()).unwrap_or(0);
        let sha = f["lfs"]["oid"].as_str().map(String::from);
        let base = path.rsplit('/').next().unwrap_or("").to_string();
        let fr = FileRef { url: resolve_url(repo, rev, &path), path: path.clone(), size, sha256: sha };
        if base.to_lowercase().contains("mmproj") {
            mmproj.push(fr);
            continue;
        }
        let dir = match path.rfind('/') {
            Some(i) => path[..=i].to_string(),
            None => String::new(),
        };
        let (key, idx, total) = match shard.captures(&base) {
            Some(c) => (format!("{dir}{}", &c[1]), c[2].parse().unwrap_or(1), c[3].parse().unwrap_or(1)),
            None => (path.clone(), 1usize, 1usize),
        };
        match groups.iter_mut().find(|g| g.key == key) {
            Some(g) => g.parts.push((idx, fr)),
            None => groups.push(G { key, total, parts: vec![(idx, fr)] }),
        }
    }
    let mut out: Vec<Variant> = groups
        .into_iter()
        .map(|mut g| {
            g.parts.sort_by_key(|p| p.0);
            let first = g.parts[0].1.path.rsplit('/').next().unwrap_or("").to_string();
            Variant {
                name: g.key.rsplit('/').next().unwrap_or("").trim_end_matches(".gguf").to_string(),
                quant: detect_quant(&first),
                size: g.parts.iter().map(|p| p.1.size).sum(),
                complete: g.parts.len() == g.total,
                files: g.parts.into_iter().map(|p| p.1).collect(),
                key: g.key,
            }
        })
        .collect();
    out.sort_by_key(|v| v.size);
    (out, mmproj)
}

pub async fn list_repo_gguf(repo: &str, rev: &str, token: &str) -> Result<(Vec<Variant>, Vec<FileRef>), String> {
    let url = format!("{}/api/models/{}/tree/{}?recursive=1", hf_base(), repo, pct_encode(rev));
    let r = auth(client().get(&url), token).timeout(Duration::from_secs(20)).send().await.map_err(|e| format!("Tidak bisa menghubungi Hugging Face: {e}"))?;
    match r.status().as_u16() {
        401 | 403 => return Err("Repo ini butuh login/izin. Isi token Hugging Face di Pengaturan.".into()),
        404 => return Err("Repo tidak ditemukan di Hugging Face.".into()),
        s if !(200..300).contains(&s) => return Err(format!("Hugging Face membalas {s}.")),
        _ => {}
    }
    let tree: Value = r.json().await.map_err(|e| e.to_string())?;
    let files: Vec<Value> = tree
        .as_array()
        .into_iter()
        .flatten()
        .filter(|e| e["type"].as_str() == Some("file") && e["path"].as_str().map(|p| p.to_lowercase().ends_with(".gguf")).unwrap_or(false))
        .cloned()
        .collect();
    Ok(group_variants(repo, rev, &files))
}

pub struct Probe {
    pub size: u64,
    pub sha256: Option<String>,
}

pub async fn probe(url: &str, token: &str) -> Result<Probe, String> {
    let r = auth(client().get(url).header("Range", "bytes=0-0"), token)
        .timeout(Duration::from_secs(20))
        .send()
        .await
        .map_err(|e| format!("Tidak bisa menghubungi server: {e}"))?;
    let st = r.status().as_u16();
    if st == 401 || st == 403 {
        return Err("Akses ditolak (butuh token Hugging Face atau menyetujui lisensi model).".into());
    }
    if st == 404 {
        return Err("Berkas tidak ditemukan (404). Periksa tautannya.".into());
    }
    if !(st == 200 || st == 206) {
        return Err(format!("Server membalas {st}."));
    }
    let h = r.headers().clone();
    let get = |k: &str| h.get(k).and_then(|v| v.to_str().ok()).map(String::from);
    let mut size = if st == 206 {
        get("content-range").and_then(|c| c.rsplit('/').next().and_then(|n| n.parse::<u64>().ok())).unwrap_or(0)
    } else {
        get("content-length").and_then(|n| n.parse().ok()).unwrap_or(0)
    };
    if let Some(l) = get("x-linked-size").and_then(|n| n.parse::<u64>().ok()) {
        if l > size {
            size = l;
        }
    }
    let etag = get("x-linked-etag").or_else(|| get("etag")).unwrap_or_default().trim_start_matches("W/").replace('"', "");
    let sha = if etag.len() == 64 && etag.chars().all(|c| c.is_ascii_hexdigit()) { Some(etag.to_lowercase()) } else { None };
    Ok(Probe { size, sha256: sha })
}

pub async fn plan_from_input(raw: &str, token: &str, quant_pick: Option<&str>) -> Result<Plan, String> {
    let shard = Regex::new(r"(?i)^(.*)-(\d{5})-of-(\d{5})\.gguf$").unwrap();
    match parse_model_input(raw)? {
        Parsed::Repo { repo, rev, quant } => {
            let (variants, mmproj) = list_repo_gguf(&repo, &rev, token).await?;
            if variants.is_empty() {
                return Err("Repo ini tidak punya berkas .gguf.".into());
            }
            let want = quant.or_else(|| quant_pick.map(String::from));
            let chosen = want.and_then(|w| variants.iter().find(|v| v.quant.as_deref().map(|q| q.eq_ignore_ascii_case(&w)).unwrap_or(false)).cloned());
            let needs_pick = chosen.is_none();
            Ok(Plan { source: "repo", repo: Some(repo), rev: Some(rev), variants, mmproj, chosen, needs_pick })
        }
        Parsed::File { repo, rev, path } => {
            let base = path.rsplit('/').next().unwrap_or("").to_string();
            if let Some(sh) = shard.captures(&base) {
                let (variants, mmproj) = list_repo_gguf(&repo, &rev, token).await?;
                let dir = match path.rfind('/') {
                    Some(i) => path[..=i].to_string(),
                    None => String::new(),
                };
                if let Some(v) = variants.iter().find(|x| x.key == format!("{dir}{}", &sh[1])).cloned() {
                    return Ok(Plan { source: "repo", repo: Some(repo), rev: Some(rev), variants: vec![v.clone()], mmproj, chosen: Some(v), needs_pick: false });
                }
            }
            let url = resolve_url(&repo, &rev, &path);
            let pr = probe(&url, token).await?;
            let v = Variant {
                key: path.clone(),
                name: base.trim_end_matches(".gguf").to_string(),
                quant: detect_quant(&base),
                size: pr.size,
                complete: true,
                files: vec![FileRef { path, size: pr.size, sha256: pr.sha256, url }],
            };
            Ok(Plan { source: "file", repo: Some(repo), rev: Some(rev), variants: vec![v.clone()], mmproj: vec![], chosen: Some(v), needs_pick: false })
        }
        Parsed::Direct { url, path } => {
            let pr = probe(&url, token).await?;
            let v = Variant {
                key: path.clone(),
                name: path.trim_end_matches(".gguf").to_string(),
                quant: detect_quant(&path),
                size: pr.size,
                complete: true,
                files: vec![FileRef { path, size: pr.size, sha256: pr.sha256, url }],
            };
            Ok(Plan { source: "direct", repo: None, rev: None, variants: vec![v.clone()], mmproj: vec![], chosen: Some(v), needs_pick: false })
        }
    }
}

pub fn suggest_name(v: &Variant, repo: Option<&str>) -> String {
    let cleaned = Regex::new(r"(?i)[-_.]?(ggml-model|model)[-_.]?").unwrap().replace_all(&v.name, "-").into_owned();
    let cleaned = Regex::new(r"-+").unwrap().replace_all(&cleaned, "-").trim_matches('-').to_string();
    let base = if cleaned.is_empty() { v.name.clone() } else { cleaned };
    let short = repo
        .and_then(|r| r.split('/').nth(1))
        .map(|s| Regex::new(r"(?i)[-_]?GGUF$").unwrap().replace(s, "").into_owned())
        .unwrap_or_default();
    let prefix: String = short.to_lowercase().chars().take(8).collect();
    let picked = if !short.is_empty() && !base.to_lowercase().contains(&prefix) {
        format!("{short} {}", v.quant.clone().unwrap_or_default())
    } else {
        base
    };
    picked.trim().to_string()
}

/// Skor kecocokan sebuah berkas mmproj dengan model (makin tinggi makin cocok): nama mirip, satu folder, presisi F16 > BF16 > Q8 > F32.
pub fn mmproj_score(model_name: &str, mm_file: &str, same_dir: bool) -> i32 {
    let tok = |t: &str| -> Vec<String> { t.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|x| x.len() >= 2).map(String::from).collect() };
    let skip = ["gguf", "mmproj", "f16", "bf16", "f32", "q8", "q4", "q5", "q6", "it", "instruct"];
    let mt = tok(model_name);
    let overlap = tok(mm_file).iter().filter(|x| !skip.contains(&x.as_str()) && mt.contains(*x)).count() as i32;
    let l = mm_file.to_lowercase();
    let prec = if l.contains("bf16") { 40 } else if l.contains("f16") { 50 } else if l.contains("q8") { 30 } else if l.contains("f32") { 20 } else { 10 };
    overlap * 10 + prec + if same_dir { 100 } else { 0 }
}

/// mmproj yang paling cocok untuk varian ini (None bila repo tidak punya mmproj).
pub fn pick_mmproj(list: &[FileRef], v: &Variant) -> Option<FileRef> {
    let dir_of = |p: &str| p.rsplit_once('/').map(|x| x.0.to_string()).unwrap_or_default();
    let vdir = v.files.first().map(|f| dir_of(&f.path)).unwrap_or_default();
    list.iter()
        .max_by_key(|f| mmproj_score(&v.name, f.path.rsplit('/').next().unwrap_or(""), dir_of(&f.path) == vdir))
        .cloned()
}

pub fn variant_json(v: &Variant, repo: Option<&str>) -> Value {
    json!({
        "key": v.key, "name": v.name, "quant": v.quant, "size": v.size, "sizePretty": crate::models::pretty_size(v.size),
        "parts": v.files.len(), "complete": v.complete, "suggestedName": suggest_name(v, repo),
    })
}

#[cfg(test)]
mod mmproj_tests {
    use super::*;

    #[test]
    fn pilih_mmproj_utamakan_nama_mirip_dan_f16() {
        let fr = |p: &str| FileRef { path: p.to_string(), size: 1, sha256: None, url: String::new() };
        let list = vec![fr("mmproj-Lain-F32.gguf"), fr("mmproj-Inkling-2-Mini-BF16.gguf"), fr("mmproj-Inkling-2-Mini-F16.gguf")];
        let v = Variant { key: "Inkling-2-Mini-Q4_K_M.gguf".into(), name: "Inkling-2-Mini-Q4_K_M".into(), quant: None, size: 1, complete: true, files: vec![fr("Inkling-2-Mini-Q4_K_M.gguf")] };
        let got = pick_mmproj(&list, &v).unwrap();
        assert_eq!(got.path, "mmproj-Inkling-2-Mini-F16.gguf");
    }
}
