//! Rencana pemasangan model gambar/video: kenali jenis model dari ISI berkasnya, cari berkas pendamping
//! (VAE, encoder teks, ...) lewat API Hugging Face, lalu periksa ruang disk sebelum apa pun diunduh.
//! Semuanya aturan dan pemeriksaan nyata (tanpa AI): tautan hanya dipakai bila benar-benar ada.

use std::path::{Path, PathBuf};
use std::time::Duration;

use regex::Regex;
use serde_json::{json, Value};

use crate::hf;

/// Sisa ruang yang harus tetap kosong setelah unduhan (supaya Windows/aplikasi lain tidak kehabisan ruang).
pub const DISK_MARGIN: u64 = 1 << 30;
/// Berapa awal berkas yang dibaca untuk mengenali jenisnya.
const PEEK: usize = 4 << 20;
/// Batas ukuran header safetensors yang masih wajar dibaca.
const MAX_HEADER: usize = 64 << 20;

// ---------------------------------------------------------------- baca header berkas

#[derive(Debug, Default, Clone)]
pub struct Header {
    /// `general.architecture` (GGUF) atau `modelspec.architecture` (safetensors), huruf kecil.
    pub arch: Option<String>,
    pub names: Vec<String>,
}

#[derive(Debug)]
pub enum Peek {
    Ok(Header),
    /// Header lebih panjang dari yang sudah dibaca: butuh sekian byte dari awal berkas.
    Need(usize),
    No,
}

struct Rd<'a> {
    b: &'a [u8],
    p: usize,
}

impl<'a> Rd<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.p.checked_add(n)?;
        let s = self.b.get(self.p..end)?;
        self.p = end;
        Some(s)
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }
    fn string(&mut self) -> Option<String> {
        let n = self.u64()? as usize;
        if n > 1 << 24 {
            return None;
        }
        Some(String::from_utf8_lossy(self.take(n)?).into_owned())
    }
    /// Lewati satu nilai metadata GGUF menurut tipenya.
    fn skip(&mut self, ty: u32) -> Option<()> {
        match ty {
            0 | 1 | 7 => self.take(1).map(|_| ()),
            2 | 3 => self.take(2).map(|_| ()),
            4..=6 => self.take(4).map(|_| ()),
            10..=12 => self.take(8).map(|_| ()),
            8 => self.string().map(|_| ()),
            9 => {
                let et = self.u32()?;
                let n = self.u64()?;
                for _ in 0..n {
                    self.skip(et)?;
                }
                Some(())
            }
            _ => None,
        }
    }
}

/// Baca awal berkas GGUF: arsitektur + nama-nama tensor. Daftar nama yang terpotong tetap berguna.
pub fn parse_gguf(b: &[u8]) -> Option<Header> {
    if b.get(..4)? != b"GGUF" {
        return None;
    }
    let mut r = Rd { b, p: 4 };
    let ver = r.u32()?;
    if !(2..=3).contains(&ver) {
        return None;
    }
    let n_tensors = r.u64()?;
    let n_kv = r.u64()?;
    let mut h = Header::default();
    for _ in 0..n_kv {
        let Some(key) = r.string() else { return Some(h) };
        let Some(ty) = r.u32() else { return Some(h) };
        if ty == 8 {
            let Some(v) = r.string() else { return Some(h) };
            if key == "general.architecture" {
                h.arch = Some(v.to_lowercase());
            }
        } else if r.skip(ty).is_none() {
            return Some(h);
        }
    }
    for _ in 0..n_tensors.min(200_000) {
        let Some(name) = r.string() else { break };
        let Some(nd) = r.u32() else { break };
        if nd > 8 || r.take(nd as usize * 8 + 4 + 8).is_none() {
            break;
        }
        h.names.push(name);
    }
    Some(h)
}

/// Baca header safetensors (8 byte panjang + JSON).
pub fn parse_safetensors(b: &[u8]) -> Peek {
    let Some(len) = b.get(..8).map(|x| u64::from_le_bytes(x.try_into().unwrap())) else { return Peek::No };
    let len = len as usize;
    if len < 2 || len > MAX_HEADER {
        return Peek::No;
    }
    let Some(j) = b.get(8..8 + len) else { return Peek::Need(8 + len) };
    let Ok(v) = serde_json::from_slice::<Value>(j) else { return Peek::No };
    let Some(o) = v.as_object() else { return Peek::No };
    let mut h = Header::default();
    for (k, val) in o {
        if k == "__metadata__" {
            h.arch = val["modelspec.architecture"].as_str().map(|s| s.to_lowercase());
        } else {
            h.names.push(k.clone());
        }
    }
    Peek::Ok(h)
}

pub fn peek_bytes(b: &[u8], file_name: &str) -> Peek {
    if file_name.to_lowercase().ends_with(".gguf") || b.starts_with(b"GGUF") {
        return parse_gguf(b).map(Peek::Ok).unwrap_or(Peek::No);
    }
    parse_safetensors(b)
}

// ---------------------------------------------------------------- jenis model

/// Resep (id di sdcpp.rs) dan cara mengenalinya: "isi berkas" atau "nama berkas".
pub fn detect(h: Option<&Header>, file_name: &str) -> Option<(&'static str, &'static str)> {
    let low = file_name.to_lowercase();
    let wan = |by: &'static str| {
        let two = (low.contains("2.2") || low.contains("2_2") || low.contains("wan22")) && (low.contains("high") || low.contains("low") || low.contains("a14b"));
        (if two { "wan22" } else { "wan21" }, by)
    };
    if let Some(h) = h {
        let has = |s: &str| h.names.iter().any(|n| n.contains(s));
        if let Some(a) = h.arch.as_deref() {
            let hit = if a == "flux" || a == "chroma" || a.contains("flux") {
                Some("flux")
            } else if a.starts_with("wan") {
                return Some(wan("isi berkas"));
            } else if a.contains("qwen") && a.contains("image") {
                Some("qwen-image")
            } else if a.contains("z_image") || a.contains("z-image") || a == "zimage" || a == "lumina2" {
                Some("z-image")
            } else if a.contains("xl") {
                Some("sdxl")
            } else if a == "sd1" || a.contains("stable-diffusion-v1") {
                Some("sd15")
            } else {
                None
            };
            if let Some(id) = hit {
                return Some((id, "isi berkas"));
            }
        }
        if has("noise_refiner") {
            return Some(("z-image", "isi berkas"));
        }
        if has("txt_norm") && has("transformer_blocks.") {
            return Some(("qwen-image", "isi berkas"));
        }
        if has("double_blocks.") && has("single_blocks.") {
            return Some(("flux", "isi berkas"));
        }
        if has("patch_embedding") && (has("cross_attn") || has("self_attn")) {
            return Some(wan("isi berkas"));
        }
        if has("conditioner.embedders.1") || has("add_embedding") {
            return Some(("sdxl", "isi berkas"));
        }
        if has("cond_stage_model") && !has("conditioner.embedders") {
            return Some(("sd15", "isi berkas"));
        }
    }
    if low.contains("flux") {
        Some(("flux", "nama berkas"))
    } else if low.contains("qwen") && low.contains("image") {
        Some(("qwen-image", "nama berkas"))
    } else if low.contains("z-image") || low.contains("z_image") || low.contains("zimage") {
        Some(("z-image", "nama berkas"))
    } else if low.contains("wan") {
        Some(wan("nama berkas"))
    } else if low.contains("sdxl") || low.contains("_xl") || low.contains("-xl") || low.contains("xl_") {
        Some(("sdxl", "nama berkas"))
    } else if low.contains("sd15") || low.contains("sd1.5") || low.contains("v1-5") || low.contains("sd_1.5") {
        Some(("sd15", "nama berkas"))
    } else {
        None
    }
}

// ---------------------------------------------------------------- berkas pendamping

struct Cand {
    repo: &'static str,
    path: &'static str,
}

const fn c(repo: &'static str, path: &'static str) -> Cand {
    Cand { repo, path }
}

/// Calon berkas pendamping per resep dan slot, urut dari yang paling disarankan. Tiap calon DICEK dulu ke Hugging Face.
fn candidates(preset: &str, slot: &str) -> &'static [Cand] {
    const WAN_VAE: &[Cand] = &[c("Comfy-Org/Wan_2.1_ComfyUI_repackaged", "split_files/vae/wan_2.1_vae.safetensors")];
    const WAN_T5: &[Cand] = &[
        c("city96/umt5-xxl-encoder-gguf", "umt5-xxl-encoder-Q8_0.gguf"),
        c("city96/umt5-xxl-encoder-gguf", "umt5-xxl-encoder-Q5_K_M.gguf"),
        c("Comfy-Org/Wan_2.1_ComfyUI_repackaged", "split_files/text_encoders/umt5_xxl_fp8_e4m3fn_scaled.safetensors"),
    ];
    const FLUX_VAE: &[Cand] = &[c("second-state/FLUX.1-dev-GGUF", "ae.safetensors"), c("black-forest-labs/FLUX.1-schnell", "ae.safetensors")];
    const FLUX_CLIP: &[Cand] = &[c("comfyanonymous/flux_text_encoders", "clip_l.safetensors"), c("second-state/FLUX.1-dev-GGUF", "clip_l.safetensors")];
    const FLUX_T5: &[Cand] = &[
        c("second-state/FLUX.1-dev-GGUF", "t5xxl-Q8_0.gguf"),
        c("comfyanonymous/flux_text_encoders", "t5xxl_fp16.safetensors"),
        c("comfyanonymous/flux_text_encoders", "t5xxl_fp8_e4m3fn.safetensors"),
    ];
    const QWEN_VAE: &[Cand] = &[c("Comfy-Org/Qwen-Image_ComfyUI", "split_files/vae/qwen_image_vae.safetensors")];
    const QWEN_LLM: &[Cand] = &[
        c("unsloth/Qwen2.5-VL-7B-Instruct-GGUF", "Qwen2.5-VL-7B-Instruct-Q8_0.gguf"),
        c("unsloth/Qwen2.5-VL-7B-Instruct-GGUF", "Qwen2.5-VL-7B-Instruct-Q4_K_M.gguf"),
        c("Comfy-Org/Qwen-Image_ComfyUI", "split_files/text_encoders/qwen_2.5_vl_7b_fp8_scaled.safetensors"),
    ];
    const Z_VAE: &[Cand] = &[c("Comfy-Org/z_image_turbo", "split_files/vae/ae.safetensors"), c("black-forest-labs/FLUX.1-schnell", "ae.safetensors")];
    const Z_LLM: &[Cand] = &[
        c("unsloth/Qwen3-4B-Instruct-2507-GGUF", "Qwen3-4B-Instruct-2507-Q8_0.gguf"),
        c("Comfy-Org/z_image_turbo", "split_files/text_encoders/qwen_3_4b.safetensors"),
    ];
    match (preset, slot) {
        ("wan21" | "wan22", "vae") => WAN_VAE,
        ("wan21" | "wan22", "t5xxl") => WAN_T5,
        ("flux", "vae") => FLUX_VAE,
        ("flux", "clip_l") => FLUX_CLIP,
        ("flux", "t5xxl") => FLUX_T5,
        ("qwen-image", "vae") => QWEN_VAE,
        ("qwen-image", "llm") => QWEN_LLM,
        ("z-image", "vae") => Z_VAE,
        ("z-image", "llm") => Z_LLM,
        _ => &[],
    }
}

/// Dari daftar berkas satu repo, pilih pendamping untuk slot (hanya VAE / CLIP-L / T5 yang polanya jelas).
pub fn pick_same_repo(files: &[(String, u64)], slot: &str) -> Option<(String, u64)> {
    let pat = match slot {
        "vae" => r"(?i)(^|/)([^/]*vae[^/]*|ae)\.safetensors$",
        "clip_l" => r"(?i)(^|/)clip_l[^/]*\.safetensors$",
        "t5xxl" => r"(?i)(^|/)[^/]*(t5xxl|umt5)[^/]*\.(gguf|safetensors)$",
        _ => return None,
    };
    let re = Regex::new(pat).ok()?;
    let mut hits: Vec<&(String, u64)> = files.iter().filter(|(p, _)| re.is_match(p)).collect();
    hits.sort_by_key(|(p, _)| (!p.to_lowercase().ends_with(".gguf"), p.len(), p.clone()));
    hits.first().map(|(p, s)| (p.clone(), *s))
}

/// (repo, revisi) dari tautan berkas Hugging Face (…/resolve|blob/<rev>/<path>), untuk jenis berkas apa pun.
pub fn hf_file_repo(url: &str) -> Option<(String, String)> {
    let u = reqwest::Url::parse(url).ok()?;
    let host = u.host_str()?.to_lowercase();
    let base_host = reqwest::Url::parse(&hf::hf_base()).ok().and_then(|b| b.host_str().map(String::from)).unwrap_or_default();
    if !(host == "huggingface.co" || host == "hf.co" || host.ends_with(".huggingface.co") || host == base_host) {
        return None;
    }
    let parts: Vec<String> = u.path().split('/').filter(|x| !x.is_empty()).map(hf::pct_decode).collect();
    if parts.len() >= 5 && matches!(parts[2].as_str(), "resolve" | "blob") {
        Some((format!("{}/{}", parts[0], parts[1]), parts[3].clone()))
    } else {
        None
    }
}

fn client() -> reqwest::Client {
    reqwest::Client::builder().user_agent("NeVaAgents").build().unwrap_or_default()
}

fn dest_name(url: &str) -> String {
    crate::sdcpp::plan_download(url).map(|(_, n)| n).unwrap_or_default()
}

/// Isi satu repo (path, ukuran). Gagal = kosong; pencarian pendamping lalu jatuh ke daftar calon.
async fn repo_files(repo: &str, rev: &str, token: &str) -> Vec<(String, u64)> {
    let url = format!("{}/api/models/{}/tree/{}?recursive=1", hf::hf_base(), repo, hf::pct_encode(rev));
    let mut rq = client().get(&url).timeout(Duration::from_secs(20));
    if !token.is_empty() {
        rq = rq.bearer_auth(token);
    }
    let Ok(r) = rq.send().await else { return vec![] };
    if !r.status().is_success() {
        return vec![];
    }
    let Ok(v) = r.json::<Value>().await else { return vec![] };
    v.as_array()
        .into_iter()
        .flatten()
        .filter(|e| e["type"].as_str() == Some("file"))
        .filter_map(|e| Some((e["path"].as_str()?.to_string(), e["lfs"]["size"].as_u64().or_else(|| e["size"].as_u64()).unwrap_or(0))))
        .collect()
}

/// Ambil awal berkas jarak jauh (Range) + ukuran total bila server menyebutnya.
async fn fetch_range(url: &str, token: &str, n: usize) -> Result<(Vec<u8>, u64), String> {
    let mut rq = client().get(url).header("Range", format!("bytes=0-{}", n - 1)).timeout(Duration::from_secs(30));
    if !token.is_empty() && url.contains("huggingface.co") {
        rq = rq.bearer_auth(token);
    }
    let r = rq.send().await.map_err(|e| format!("Tidak bisa menghubungi server: {e}"))?;
    let st = r.status().as_u16();
    if !(st == 200 || st == 206) {
        return Err(format!("Server membalas {st}."));
    }
    let total = r.headers().get("content-range").and_then(|v| v.to_str().ok()).and_then(|c| c.rsplit('/').next().and_then(|n| n.parse::<u64>().ok())).or_else(|| r.content_length()).unwrap_or(0);
    let mut buf = r.bytes().await.map_err(|e| e.to_string())?.to_vec();
    buf.truncate(n);
    Ok((buf, total))
}

async fn peek_remote(url: &str, name: &str, token: &str) -> (Option<Header>, u64) {
    let Ok((b, total)) = fetch_range(url, token, PEEK).await else { return (None, 0) };
    match peek_bytes(&b, name) {
        Peek::Ok(h) => (Some(h), total),
        Peek::Need(n) if n <= MAX_HEADER => match fetch_range(url, token, n).await {
            Ok((b2, t2)) => (if let Peek::Ok(h) = peek_bytes(&b2, name) { Some(h) } else { None }, t2.max(total)),
            Err(_) => (None, total),
        },
        _ => (None, total),
    }
}

fn peek_local(path: &Path) -> Option<Header> {
    use std::io::Read;
    let mut f = std::fs::File::open(path).ok()?;
    let name = path.file_name()?.to_string_lossy().to_string();
    let mut buf = vec![0u8; PEEK];
    let n = f.read(&mut buf).ok()?;
    buf.truncate(n);
    match peek_bytes(&buf, &name) {
        Peek::Ok(h) => Some(h),
        Peek::Need(need) if need <= MAX_HEADER => {
            let mut f = std::fs::File::open(path).ok()?;
            let mut b2 = vec![0u8; need];
            let n = f.read(&mut b2).ok()?;
            b2.truncate(n);
            if let Peek::Ok(h) = peek_bytes(&b2, &name) {
                Some(h)
            } else {
                None
            }
        }
        _ => None,
    }
}

// ---------------------------------------------------------------- ruang disk

/// Sisa ruang di drive tempat `dir` berada (naik ke folder induk yang sudah ada).
pub fn free_space(dir: &Path) -> Option<u64> {
    let mut cur: PathBuf = dir.to_path_buf();
    loop {
        if cur.exists() {
            return fs2::available_space(&cur).ok();
        }
        if !cur.pop() {
            return None;
        }
    }
}

pub fn human(n: u64) -> String {
    let g = n as f64 / (1u64 << 30) as f64;
    if g >= 1.0 {
        format!("{g:.1} GB")
    } else {
        format!("{:.0} MB", n as f64 / (1u64 << 20) as f64)
    }
}

/// Pesan galat bila ruang tidak cukup untuk `need` byte (ditambah sisa aman); None bila cukup / tidak bisa diukur.
pub fn disk_error(dir: &Path, need: u64) -> Option<String> {
    let free = free_space(dir)?;
    if free < need.saturating_add(DISK_MARGIN) {
        Some(format!("Ruang disk tidak cukup: butuh {} (ditambah sisa aman {}), tersisa {} di {}.", human(need), human(DISK_MARGIN), human(free), dir.display()))
    } else {
        None
    }
}

// ---------------------------------------------------------------- rencana

fn slot_label(slot: &str) -> &'static str {
    match slot {
        "vae" => "VAE",
        "t5xxl" => "Encoder teks (umt5 / T5-XXL)",
        "clip_l" => "CLIP-L",
        "llm" => "Encoder teks LLM",
        "high_noise" => "Model noise tinggi",
        "diffusion" => "Model difusi",
        "model" => "Model (checkpoint)",
        _ => "Berkas",
    }
}

/// Susun rencana untuk satu berkas utama (tautan atau lokasi di komputer).
pub async fn plan(source: &str, media_dir: &Path, token: &str) -> Result<Value, String> {
    let source = source.trim();
    if source.is_empty() {
        return Err("Isi tautan atau lokasi berkas modelnya dulu.".into());
    }
    let is_url = source.starts_with("http://") || source.starts_with("https://");
    let (name, header, main_size, url) = if is_url {
        let (url, name) = crate::sdcpp::plan_download(source)?;
        let (h, total) = peek_remote(&url, &name, token).await;
        let size = if total > 0 { total } else { hf::probe(&url, token).await.map(|p| p.size).unwrap_or(0) };
        (name, h, size, Some(url))
    } else {
        let p = PathBuf::from(source);
        if !p.is_file() {
            return Err("Berkas itu tidak ditemukan di komputer.".into());
        }
        let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        (name, peek_local(&p), std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0), None)
    };
    let Some((preset_id, by)) = detect(header.as_ref(), &name) else {
        return Ok(json!({ "ok": true, "preset": Value::Null, "main": { "name": name, "size": main_size }, "companions": [], "missing": [], "note": "Jenis model belum dikenali dari berkasnya. Pilih resepnya di Pengaturan lanjutan." }));
    };
    let preset = crate::sdcpp::preset_info(preset_id).ok_or("Resep model tidak ditemukan.")?;
    let main_slot = if preset.req.contains(&"model") { "model" } else { "diffusion" };

    // repo asal berkas utama: berkas pendamping di repo yang sama paling cocok dengan modelnya
    let same_repo = url.as_deref().and_then(hf_file_repo);
    let same: Vec<(String, u64)> = match &same_repo {
        Some((repo, rev)) => repo_files(repo, rev, token).await,
        None => vec![],
    };

    let mut companions = vec![];
    let mut missing = vec![];
    let mut need = 0u64;
    if url.is_some() && !media_dir.join(&name).is_file() {
        need += main_size;
    }
    for slot in preset.req.iter().copied().filter(|s| *s != main_slot) {
        let mut found: Option<(String, u64, &str)> = None; // (url, ukuran, asal)
        if let (Some((repo, rev)), Some((path, size))) = (&same_repo, pick_same_repo(&same, slot)) {
            found = Some((hf::resolve_url(repo, rev, &path), size, "repo yang sama"));
        }
        if found.is_none() {
            for cand in candidates(preset_id, slot) {
                let u = hf::resolve_url(cand.repo, "main", cand.path);
                if let Ok(p) = hf::probe(&u, token).await {
                    found = Some((u, p.size, "daftar NeVa"));
                    break;
                }
            }
        }
        match found {
            Some((u, size, from)) => {
                let fname = dest_name(&u);
                let have = media_dir.join(&fname).is_file();
                if !have {
                    need += size;
                }
                companions.push(json!({ "slot": slot, "label": slot_label(slot), "url": u, "name": fname, "size": size, "have": have, "from": from }));
            }
            None => missing.push(json!({ "slot": slot, "label": slot_label(slot) })),
        }
    }
    let free = free_space(media_dir);
    let enough = free.map(|f| f >= need.saturating_add(DISK_MARGIN)).unwrap_or(true);
    let note = if !enough { disk_error(media_dir, need) } else { None };
    Ok(json!({
        "ok": true, "preset": preset_id, "label": preset.label, "by": by,
        "main": { "name": name, "size": main_size, "slot": main_slot },
        "companions": companions, "missing": missing,
        "need": need, "free": free, "enough": enough, "note": note,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gguf(arch: Option<&str>, tensors: &[&str]) -> Vec<u8> {
        let mut b = b"GGUF".to_vec();
        b.extend(3u32.to_le_bytes());
        b.extend((tensors.len() as u64).to_le_bytes());
        let kv = if arch.is_some() { 2u64 } else { 1 };
        b.extend(kv.to_le_bytes());
        let put_s = |b: &mut Vec<u8>, s: &str| {
            b.extend((s.len() as u64).to_le_bytes());
            b.extend(s.as_bytes());
        };
        // KV pengisi bertipe array agar pelewatan nilai ikut teruji
        put_s(&mut b, "tokenizer.tokens");
        b.extend(9u32.to_le_bytes());
        b.extend(8u32.to_le_bytes());
        b.extend(2u64.to_le_bytes());
        put_s(&mut b, "a");
        put_s(&mut b, "bb");
        if let Some(a) = arch {
            put_s(&mut b, "general.architecture");
            b.extend(8u32.to_le_bytes());
            put_s(&mut b, a);
        }
        for t in tensors {
            put_s(&mut b, t);
            b.extend(2u32.to_le_bytes());
            b.extend(4u64.to_le_bytes());
            b.extend(4u64.to_le_bytes());
            b.extend(0u32.to_le_bytes());
            b.extend(0u64.to_le_bytes());
        }
        b
    }

    fn safet(names: &[&str], meta: Option<(&str, &str)>) -> Vec<u8> {
        let mut o = serde_json::Map::new();
        if let Some((k, v)) = meta {
            o.insert("__metadata__".into(), json!({ k: v }));
        }
        for n in names {
            o.insert(n.to_string(), json!({ "dtype": "F16", "shape": [1], "data_offsets": [0, 2] }));
        }
        let j = serde_json::to_vec(&Value::Object(o)).unwrap();
        let mut b = (j.len() as u64).to_le_bytes().to_vec();
        b.extend(j);
        b
    }

    #[test]
    fn gguf_arsitektur_dan_tensor_terbaca() {
        let h = parse_gguf(&gguf(Some("flux"), &["double_blocks.0.x", "single_blocks.0.y"])).unwrap();
        assert_eq!(h.arch.as_deref(), Some("flux"));
        assert_eq!(h.names.len(), 2);
        assert_eq!(detect(Some(&h), "apa-saja.gguf"), Some(("flux", "isi berkas")));
        assert!(parse_gguf(b"bukan gguf").is_none());
        // terpotong di tengah daftar tensor: yang sudah terbaca tetap dipakai
        let full = gguf(None, &["patch_embedding.weight", "blocks.0.cross_attn.q.weight", "head.head.weight"]);
        let cut = &full[..full.len() - 30];
        let h = parse_gguf(cut).unwrap();
        assert!(!h.names.is_empty());
        assert_eq!(detect(Some(&h), "model.gguf").map(|x| x.0), Some("wan21"));
    }

    #[test]
    fn safetensors_dikenali_dari_nama_tensor() {
        let Peek::Ok(h) = parse_safetensors(&safet(&["conditioner.embedders.1.model.x", "model.diffusion_model.y"], None)) else { panic!() };
        assert_eq!(detect(Some(&h), "cp.safetensors"), Some(("sdxl", "isi berkas")));
        let Peek::Ok(h) = parse_safetensors(&safet(&["cond_stage_model.transformer.text_model.a", "model.diffusion_model.b"], None)) else { panic!() };
        assert_eq!(detect(Some(&h), "cp.safetensors"), Some(("sd15", "isi berkas")));
        let Peek::Ok(h) = parse_safetensors(&safet(&["x"], Some(("modelspec.architecture", "flux-1-dev")))) else { panic!() };
        assert_eq!(detect(Some(&h), "x.safetensors"), Some(("flux", "isi berkas")));
        let Peek::Ok(h) = parse_safetensors(&safet(&["noise_refiner.0.a", "layers.0.b"], None)) else { panic!() };
        assert_eq!(detect(Some(&h), "x.safetensors").map(|x| x.0), Some("z-image"));
        let Peek::Ok(h) = parse_safetensors(&safet(&["txt_norm.weight", "transformer_blocks.0.a"], None)) else { panic!() };
        assert_eq!(detect(Some(&h), "x.safetensors").map(|x| x.0), Some("qwen-image"));
        // header lebih panjang dari yang terbaca → minta bagian awal yang lebih besar
        let full = safet(&["a.b.c"], None);
        assert!(matches!(parse_safetensors(&full[..12]), Peek::Need(n) if n == full.len()));
    }

    #[test]
    fn nama_berkas_hanya_cadangan_dan_wan_22_dua_model() {
        assert_eq!(detect(None, "Wan2.1-T2V-1.3B-Q8_0.gguf"), Some(("wan21", "nama berkas")));
        assert_eq!(detect(None, "wan2.2_t2v_high_noise_14B_Q4.gguf").map(|x| x.0), Some("wan22"));
        assert_eq!(detect(None, "flux1-schnell-Q4.gguf").map(|x| x.0), Some("flux"));
        assert_eq!(detect(None, "random.safetensors"), None);
        // isi berkas mengalahkan nama yang menyesatkan
        let h = Header { arch: Some("flux".into()), names: vec![] };
        assert_eq!(detect(Some(&h), "wan-palsu.gguf"), Some(("flux", "isi berkas")));
    }

    #[test]
    fn pendamping_dalam_repo_yang_sama() {
        let f = |p: &str, s: u64| (p.to_string(), s);
        let files = vec![f("flux1-dev-Q4.gguf", 6), f("ae.safetensors", 335), f("clip_l.safetensors", 246), f("t5xxl-Q8_0.gguf", 5000), f("t5xxl_fp16.safetensors", 9800), f("README.md", 1)];
        assert_eq!(pick_same_repo(&files, "vae").unwrap().0, "ae.safetensors");
        assert_eq!(pick_same_repo(&files, "clip_l").unwrap().0, "clip_l.safetensors");
        assert_eq!(pick_same_repo(&files, "t5xxl").unwrap().0, "t5xxl-Q8_0.gguf"); // gguf lebih kecil didahulukan
        assert!(pick_same_repo(&files, "llm").is_none());
        let wan = vec![f("split_files/vae/wan_2.1_vae.safetensors", 254)];
        assert_eq!(pick_same_repo(&wan, "vae").unwrap().1, 254);
    }

    #[test]
    fn ruang_disk_diperiksa_dengan_sisa_aman() {
        let d = std::env::temp_dir();
        let free = free_space(&d).expect("ruang terukur");
        assert!(disk_error(&d, 1024).is_none());
        let msg = disk_error(&d, free).expect("harus ditolak: tidak menyisakan margin");
        assert!(msg.contains("Ruang disk tidak cukup"), "{msg}");
        assert!(free_space(&d.join("belum/ada/folder")).is_some()); // naik ke induk yang ada
        assert_eq!(human(3 << 30), "3.0 GB");
        assert_eq!(human(5 << 20), "5 MB");
    }

    use axum::http::{HeaderMap, StatusCode, Uri};
    use axum::response::{IntoResponse, Response};

    /// Server Hugging Face palsu: berkas utama (header GGUF asli), daftar repo, dan beberapa calon pendamping.
    async fn fake_hf(uri: Uri, headers: HeaderMap) -> Response {
        let path = uri.path().to_string();
        let sizes: &[(&str, u64)] = &[
            ("/org/fx/resolve/main/model-q4.gguf", 6_000_000_000),
            ("/Comfy-Org/Wan_2.1_ComfyUI_repackaged/resolve/main/split_files/vae/wan_2.1_vae.safetensors", 254_000_000),
            ("/city96/umt5-xxl-encoder-gguf/resolve/main/umt5-xxl-encoder-Q5_K_M.gguf", 4_000_000_000),
        ];
        if path == "/api/models/org/fx/tree/main" {
            return axum::Json(json!([
                { "type": "file", "path": "model-q4.gguf", "size": 1 },
                { "type": "file", "path": "ae.safetensors", "size": 335_000_000, "lfs": { "size": 335_000_000 } },
                { "type": "file", "path": "clip_l.safetensors", "size": 246_000_000 },
                { "type": "file", "path": "t5xxl-Q8_0.gguf", "size": 5_000_000_000u64 },
            ]))
            .into_response();
        }
        if path.starts_with("/api/") {
            return StatusCode::NOT_FOUND.into_response();
        }
        let Some((_, total)) = sizes.iter().find(|(p, _)| *p == path) else { return StatusCode::NOT_FOUND.into_response() };
        let range = headers.get("range").and_then(|v| v.to_str().ok()).unwrap_or("");
        let body: Vec<u8> = if path.ends_with("model-q4.gguf") && range != "bytes=0-0" {
            gguf(Some("flux"), &["double_blocks.0.a", "single_blocks.0.b"])
        } else {
            vec![0u8]
        };
        let end = body.len() - 1;
        (StatusCode::PARTIAL_CONTENT, [("content-range", format!("bytes 0-{end}/{total}"))], body).into_response()
    }

    #[tokio::test]
    async fn rencana_mengenali_jenis_dari_isi_dan_mencari_pendamping() {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, axum::Router::new().fallback(fake_hf)).await.unwrap() });
        std::env::set_var("NEVA_HF_BASE", &base);
        let dir = std::env::temp_dir().join(format!("neva-plan-{}", crate::store::now_ms()));

        // 1) Flux: jenis dari ISI berkas (nama "model-q4" tidak menyebut flux); pendamping diambil dari repo yang sama
        let p = plan(&format!("{base}/org/fx/blob/main/model-q4.gguf"), &dir, "").await.unwrap();
        assert_eq!(p["preset"], "flux", "{p}");
        assert_eq!(p["by"], "isi berkas");
        let comp = p["companions"].as_array().unwrap();
        let slots: Vec<&str> = comp.iter().map(|c| c["slot"].as_str().unwrap()).collect();
        assert_eq!(slots, ["vae", "clip_l", "t5xxl"], "{p}");
        assert!(comp.iter().all(|c| c["from"] == "repo yang sama"));
        assert!(comp[0]["url"].as_str().unwrap().ends_with("/org/fx/resolve/main/ae.safetensors"));
        assert!(p["missing"].as_array().unwrap().is_empty());
        let need = p["need"].as_u64().unwrap();
        assert_eq!(need, 6_000_000_000 + 335_000_000 + 246_000_000 + 5_000_000_000);
        let free = p["free"].as_u64().unwrap();
        assert_eq!(p["enough"].as_bool().unwrap(), free >= need + DISK_MARGIN);

        // 2) Berkas yang sudah ada di folder model tidak dihitung lagi
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("ae.safetensors"), b"x").unwrap();
        let p = plan(&format!("{base}/org/fx/blob/main/model-q4.gguf"), &dir, "").await.unwrap();
        assert_eq!(p["need"].as_u64().unwrap(), 6_000_000_000 + 246_000_000 + 5_000_000_000);
        assert_eq!(p["companions"][0]["have"], true);

        // 3) Wan lewat nama berkas: repo tanpa pendamping → daftar NeVa; calon pertama 404 → jatuh ke calon berikutnya
        let mut lokal = dir.clone();
        lokal.push("Wan2.1-T2V-1.3B-Q8_0.gguf");
        std::fs::write(&lokal, b"bukan header").unwrap();
        let p = plan(lokal.to_str().unwrap(), &dir, "").await.unwrap();
        assert_eq!(p["preset"], "wan21", "{p}");
        assert_eq!(p["by"], "nama berkas");
        let names: Vec<String> = p["companions"].as_array().unwrap().iter().map(|c| c["name"].as_str().unwrap().to_string()).collect();
        assert_eq!(names, ["wan_2.1_vae.safetensors", "umt5-xxl-encoder-Q5_K_M.gguf"], "{p}");
        assert_eq!(p["need"].as_u64().unwrap(), 254_000_000 + 4_000_000_000);

        // 4) Berkas lokal yang tidak ada → galat jelas
        assert!(plan("D:/tidak/ada.gguf", &dir, "").await.is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
