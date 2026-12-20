//! Pengecekan kemampuan model yang BERDASAR BUKTI, bukan tebakan nama.
//!
//! Kemampuan (`image`, `video`, `svg`) disimpan di model sebagai `caps.<jenis> = { v: bool, src, why, at }`.
//! Tidak ada entri = BELUM DIKETAHUI (bukan "tidak bisa"), dan model yang belum diketahui tidak ditawarkan otomatis
//! untuk gambar/video. Sumber bukti, dari yang terkuat:
//!   1. `user`   : pengguna menandai sendiri (`mediaOut`).
//!   2. `probe`  : diuji sungguhan (model diminta membuat SVG lalu hasilnya divalidasi; API diminta membuat gambar).
//!   3. `server` : server melaporkan sendiri (Ollama `capabilities`/arsitektur, atau `output_modalities` di daftar model API).
//!   4. `file`   : isi berkas model dibaca (header GGUF / safetensors): arsitektur dan nama tensornya.

use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::Path;

use serde_json::{json, Value};

/// Temuan satu sumber bukti. `None` = sumber itu tidak tahu (bukan "tidak").
#[derive(Debug, Clone, PartialEq)]
pub struct Finding {
    pub image: Option<bool>,
    pub video: Option<bool>,
    pub src: &'static str,
    pub why: String,
}

impl Finding {
    fn new(src: &'static str, image: Option<bool>, video: Option<bool>, why: impl Into<String>) -> Self {
        Finding { image, video, src, why: why.into() }
    }

    /// Bentuk yang disimpan di model: `{ image: {v,src,why,at}, video: {...} }` (hanya jenis yang diketahui).
    pub fn to_caps(&self, at: u64) -> Value {
        let mut o = serde_json::Map::new();
        for (k, v) in [("image", self.image), ("video", self.video)] {
            if let Some(v) = v {
                o.insert(k.into(), json!({ "v": v, "src": self.src, "why": self.why, "at": at }));
            }
        }
        Value::Object(o)
    }
}

const SRC_RANK: [&str; 5] = ["file", "server", "probe", "user", ""];

fn rank(src: &str) -> usize {
    SRC_RANK.iter().position(|s| *s == src).unwrap_or(0)
}

/// Gabungkan temuan baru ke `caps` yang sudah ada. Sumber yang lebih kuat tidak ditimpa sumber yang lebih lemah.
pub fn merge_caps(old: &Value, new: &Value) -> Value {
    let mut out = old.as_object().cloned().unwrap_or_default();
    for (k, nv) in new.as_object().into_iter().flatten() {
        let keep_old = out.get(k).is_some_and(|ov| rank(ov["src"].as_str().unwrap_or("")) > rank(nv["src"].as_str().unwrap_or("")));
        if !keep_old {
            out.insert(k.clone(), nv.clone());
        }
    }
    Value::Object(out)
}

/// Putusan untuk satu jenis (`image`, `video`, `svg`): `Some(true/false)` bila diketahui, `None` bila belum.
/// Tanda pengguna (`mediaOut`) selalu menang.
pub fn verdict(model: &Value, kind: &str) -> Option<bool> {
    if let Some(list) = model["mediaOut"].as_array() {
        return Some(list.iter().any(|x| x.as_str() == Some(kind)));
    }
    model["caps"][kind]["v"].as_bool()
}

/// Kalimat singkat untuk UI: dari mana kita tahu.
pub fn why(model: &Value, kind: &str) -> String {
    if model["mediaOut"].is_array() {
        return "ditandai pengguna".into();
    }
    model["caps"][kind]["why"].as_str().unwrap_or("").to_string()
}

// ───────────────────────── Baca isi berkas model ─────────────────────────

const DIFF_IMAGE: [&str; 11] = ["flux", "sd1", "sd2", "sdxl", "sd3", "aura", "hidream", "lumina2", "qwen_image", "z_image", "chroma"];
const DIFF_VIDEO: [&str; 4] = ["wan", "ltxv", "hyvid", "hunyuan_video"];

/// Arsitektur GGUF → (jenis, nama keluarga). `None` = arsitektur tidak dikenal.
fn classify_arch(arch: &str) -> Option<(&'static str, String)> {
    let a = arch.to_lowercase();
    if DIFF_VIDEO.contains(&a.as_str()) {
        return Some(("video", a));
    }
    if DIFF_IMAGE.contains(&a.as_str()) {
        return Some(("image", a));
    }
    if a == "clip" || a == "mmproj" {
        return Some(("companion", a));
    }
    None
}

/// Nama tensor → (jenis, keluarga). Bukti dari bentuk jaringan itu sendiri.
pub fn classify_tensors(names: &[String]) -> Option<(&'static str, &'static str)> {
    let has = |s: &str| names.iter().any(|n| n.contains(s));
    if has("txt_in.individual_token_refiner") {
        return Some(("video", "hunyuan-video"));
    }
    if has("patch_embedding") && (has("blocks.0.self_attn") || has("blocks.0.cross_attn")) {
        return Some(("video", "wan"));
    }
    if has("double_blocks.0") && has("single_blocks.0") {
        return Some(("image", "flux"));
    }
    if has("cap_embedder") && has("noise_refiner") {
        return Some(("image", "z-image"));
    }
    if has("transformer_blocks.0.img_mod") && has("txt_in") {
        return Some(("image", "qwen-image"));
    }
    if has("conditioner.embedders") || (has("label_emb") && has("input_blocks")) {
        return Some(("image", "sdxl"));
    }
    if has("input_blocks") && (has("first_stage_model") || has("middle_block")) {
        return Some(("image", "sd1/sd2"));
    }
    // Model bahasa: GGUF (token_embd + blk.N) atau HF (embed_tokens + layers.N.self_attn)
    if (has("token_embd.weight") && has("blk.0.")) || (has("embed_tokens") && has("layers.0.self_attn")) {
        return Some(("text", "bahasa"));
    }
    None
}

fn finding_from(kind: &str, fam: &str, how: &str) -> Finding {
    match kind {
        "image" => Finding::new("file", Some(true), Some(false), format!("{how}: keluarga {fam}, model gambar")),
        "video" => Finding::new("file", Some(false), Some(true), format!("{how}: keluarga {fam}, model video")),
        "text" => Finding::new("file", Some(false), Some(false), format!("{how}: model bahasa (teks), tidak punya jaringan pembuat gambar/video")),
        _ => Finding::new("file", Some(false), Some(false), format!("{how}: berkas pendamping ({fam}), bukan pembuat gambar/video")),
    }
}

/// Baca header berkas lokal (.gguf / .safetensors). `None` bila bukan format itu, rusak, atau tidak dikenali.
pub fn inspect_file(path: &Path) -> Option<Finding> {
    let ext = path.extension()?.to_string_lossy().to_lowercase();
    match ext.as_str() {
        "gguf" => inspect_gguf(path),
        "safetensors" => inspect_safetensors(path),
        _ => None,
    }
}

fn rd<const N: usize>(r: &mut impl Read) -> Option<[u8; N]> {
    let mut b = [0u8; N];
    r.read_exact(&mut b).ok()?;
    Some(b)
}
fn rd_u32(r: &mut impl Read) -> Option<u32> {
    rd::<4>(r).map(u32::from_le_bytes)
}
fn rd_u64(r: &mut impl Read) -> Option<u64> {
    rd::<8>(r).map(u64::from_le_bytes)
}
fn rd_str(r: &mut impl Read, max: u64) -> Option<String> {
    let n = rd_u64(r)?;
    if n > max {
        return None;
    }
    let mut v = vec![0u8; n as usize];
    r.read_exact(&mut v).ok()?;
    Some(String::from_utf8_lossy(&v).into_owned())
}

/// Lewati satu nilai GGUF bertipe `t`; kembalikan teksnya bila bertipe string (untuk membaca `general.architecture`).
fn gguf_value<R: Read + Seek>(r: &mut R, t: u32, budget: &mut u64) -> Option<Option<String>> {
    fn skip<R: Seek>(r: &mut R, n: i64) -> Option<Option<String>> {
        r.seek(SeekFrom::Current(n)).ok().map(|_| None)
    }
    match t {
        0 | 1 | 7 => skip(r, 1),
        2 | 3 => skip(r, 2),
        4 | 5 | 6 => skip(r, 4),
        10 | 11 | 12 => skip(r, 8),
        8 => {
            let n = rd_u64(r)?;
            if n > (1 << 28) {
                return None;
            }
            if n <= 256 {
                let mut v = vec![0u8; n as usize];
                r.read_exact(&mut v).ok()?;
                Some(Some(String::from_utf8_lossy(&v).into_owned()))
            } else {
                r.seek(SeekFrom::Current(n as i64)).ok()?;
                Some(None)
            }
        }
        9 => {
            let et = rd_u32(r)?;
            let len = rd_u64(r)?;
            if len > 20_000_000 {
                return None;
            }
            let size = match et {
                0 | 1 | 7 => Some(1),
                2 | 3 => Some(2),
                4 | 5 | 6 => Some(4),
                10 | 11 | 12 => Some(8),
                _ => None,
            };
            if let Some(s) = size {
                r.seek(SeekFrom::Current((s * len) as i64)).ok()?;
            } else {
                for _ in 0..len {
                    *budget = budget.checked_sub(1)?;
                    gguf_value(r, et, budget)?;
                }
            }
            Some(None)
        }
        _ => None,
    }
}

fn inspect_gguf(path: &Path) -> Option<Finding> {
    let mut r = BufReader::new(File::open(path).ok()?);
    if &rd::<4>(&mut r)? != b"GGUF" {
        return None;
    }
    let ver = rd_u32(&mut r)?;
    if !(2..=3).contains(&ver) {
        return None;
    }
    let tensors = rd_u64(&mut r)?;
    let kvs = rd_u64(&mut r)?;
    if kvs > 100_000 || tensors > 200_000 {
        return None;
    }
    let mut arch: Option<String> = None;
    let mut budget: u64 = 5_000_000;
    for _ in 0..kvs {
        let key = rd_str(&mut r, 4096)?;
        let t = rd_u32(&mut r)?;
        let val = gguf_value(&mut r, t, &mut budget)?;
        if key == "general.architecture" {
            arch = val;
        }
    }
    if let Some(a) = arch.as_deref() {
        if let Some((kind, fam)) = classify_arch(a) {
            return Some(finding_from(kind, &fam, &format!("GGUF arsitektur \"{a}\"")));
        }
    }
    // Arsitektur tidak dikenal (atau tidak ditulis, mis. hasil konversi stable-diffusion.cpp): lihat nama tensornya.
    let mut names: Vec<String> = Vec::new();
    for _ in 0..tensors {
        let name = rd_str(&mut r, 4096)?;
        let nd = rd_u32(&mut r)?;
        if nd > 8 {
            return None;
        }
        r.seek(SeekFrom::Current(nd as i64 * 8 + 4 + 8)).ok()?;
        names.push(name);
    }
    let (kind, fam) = classify_tensors(&names)?;
    Some(finding_from(kind, fam, "GGUF nama tensor"))
}

fn inspect_safetensors(path: &Path) -> Option<Finding> {
    let mut f = File::open(path).ok()?;
    let n = rd_u64(&mut f)?;
    if n == 0 || n > 200 * 1024 * 1024 {
        return None;
    }
    let mut buf = vec![0u8; n as usize];
    f.read_exact(&mut buf).ok()?;
    let v: Value = serde_json::from_slice(&buf).ok()?;
    let names: Vec<String> = v.as_object()?.keys().filter(|k| k.as_str() != "__metadata__").cloned().collect();
    let (kind, fam) = classify_tensors(&names)?;
    Some(finding_from(kind, fam, "safetensors nama tensor"))
}

// ───────────────────────── Dilaporkan server ─────────────────────────

/// Jawaban Ollama `/api/show`. Ollama menyebut kemampuan modelnya sendiri; bila memuat `completion` tanpa `image`,
/// modelnya memang hanya teks. Arsitektur model juga diperiksa.
pub fn from_ollama_show(v: &Value) -> Option<Finding> {
    let caps: Vec<String> = v["capabilities"].as_array()?.iter().filter_map(|c| c.as_str().map(|s| s.to_lowercase())).collect();
    if caps.is_empty() {
        return None;
    }
    let has = |names: &[&str]| caps.iter().any(|c| names.contains(&c.as_str()));
    let img = has(&["image", "images", "image_generation", "image-generation"]);
    let vid = has(&["video", "video_generation", "video-generation"]);
    if img || vid {
        return Some(Finding::new("server", Some(img), Some(vid), format!("Ollama melaporkan kemampuan: {}", caps.join(", "))));
    }
    if let Some((kind, fam)) = v["model_info"]["general.architecture"].as_str().and_then(classify_arch) {
        if kind == "image" || kind == "video" {
            return Some(Finding::new("server", Some(kind == "image"), Some(kind == "video"), format!("Ollama: arsitektur {fam}")));
        }
    }
    if has(&["completion", "embedding"]) {
        return Some(Finding::new("server", Some(false), Some(false), format!("Ollama melaporkan kemampuan: {} (tanpa gambar/video)", caps.join(", "))));
    }
    None
}

/// Satu entri daftar model server API (`/models`). Hanya server yang menyebut modalitas keluaran yang dipercaya
/// (mis. OpenRouter: `architecture.output_modalities`). OpenAI sendiri tidak menyebutnya → `None` (belum diketahui).
pub fn from_api_entry(e: &Value) -> Option<Finding> {
    let arr = e["architecture"]["output_modalities"].as_array().or_else(|| e["output_modalities"].as_array()).or_else(|| e["modalities"]["output"].as_array())?;
    let outs: Vec<String> = arr.iter().filter_map(|x| x.as_str().map(|s| s.to_lowercase())).collect();
    if outs.is_empty() {
        return None;
    }
    Some(Finding::new("server", Some(outs.iter().any(|o| o == "image")), Some(outs.iter().any(|o| o == "video")), format!("server melaporkan keluaran: {}", outs.join(", "))))
}

// ───────────────────────── Uji nyata ─────────────────────────

/// Prompt uji SVG: model diminta menggambar sesuatu yang bisa diperiksa strukturnya.
pub const SVG_PROBE_PROMPT: &str = "Gambar rumah sederhana dengan matahari, sebagai SVG. Balas HANYA dengan kode SVG lengkap (mulai <svg, akhiri </svg>), tanpa penjelasan.";

/// Ambil SVG dari balasan model (boleh di dalam ```pagar kode```) dan periksa: akar `<svg`, tag seimbang,
/// tanpa skrip, dan minimal 3 bentuk gambar. Hasil: SVG bersih, atau alasan gagal.
pub fn validate_svg(reply: &str) -> Result<String, String> {
    let lower = reply.to_lowercase();
    let start = lower.find("<svg").ok_or("tidak ada tag <svg>")?;
    let end = lower.rfind("</svg>").ok_or("tidak ada penutup </svg>")? + "</svg>".len();
    if end <= start {
        return Err("urutan tag <svg> salah".into());
    }
    let svg = &reply[start..end];
    let l = svg.to_lowercase();
    if l.contains("<script") || l.contains("javascript:") || l.contains(" onload=") || l.contains(" onclick=") {
        return Err("memuat skrip".into());
    }
    let shapes = ["<rect", "<circle", "<ellipse", "<line", "<polyline", "<polygon", "<path", "<text"];
    let count: usize = shapes.iter().map(|s| l.matches(s).count()).sum();
    if count < 3 {
        return Err(format!("hanya {count} bentuk gambar (minimal 3)"));
    }
    // Keseimbangan tag: setiap <nama ...> bukan self-closing harus punya penutup.
    let mut stack: Vec<String> = Vec::new();
    let b = svg.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] != b'<' {
            i += 1;
            continue;
        }
        let rest = &svg[i..];
        if rest.starts_with("<!--") {
            i += rest.find("-->").ok_or("komentar tidak ditutup")? + 3;
            continue;
        }
        let close = rest.find('>').ok_or("tag tidak ditutup")?;
        let tag = &rest[1..close];
        i += close + 1;
        if tag.starts_with('?') || tag.starts_with('!') {
            continue;
        }
        if let Some(name) = tag.strip_prefix('/') {
            let name = name.trim().to_lowercase();
            if stack.pop().as_deref() != Some(name.as_str()) {
                return Err(format!("tag </{name}> tidak berpasangan"));
            }
        } else if !tag.ends_with('/') {
            let name: String = tag.split(|c: char| c.is_whitespace()).next().unwrap_or("").to_lowercase();
            stack.push(name);
        }
    }
    if !stack.is_empty() {
        return Err(format!("tag <{}> tidak ditutup", stack.last().unwrap()));
    }
    Ok(svg.to_string())
}

pub fn svg_caps(ok: bool, why: &str, at: u64) -> Value {
    json!({ "svg": { "v": ok, "src": "probe", "why": why, "at": at } })
}

pub fn image_probe_caps(ok: bool, why: &str, at: u64) -> Value {
    json!({ "image": { "v": ok, "src": "probe", "why": why, "at": at } })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn tmp(name: &str, bytes: &[u8]) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!("neva-caps-{}-{name}", std::process::id()));
        std::fs::File::create(&p).unwrap().write_all(bytes).unwrap();
        p
    }

    fn gguf(arch: Option<&str>, tensors: &[&str]) -> Vec<u8> {
        let mut b = b"GGUF".to_vec();
        b.extend(3u32.to_le_bytes());
        b.extend((tensors.len() as u64).to_le_bytes());
        let kv = if arch.is_some() { 2u64 } else { 1 };
        b.extend(kv.to_le_bytes());
        // kv pertama: array string besar (meniru tokenizer)
        let k = b"tokenizer.ggml.tokens";
        b.extend((k.len() as u64).to_le_bytes());
        b.extend(k);
        b.extend(9u32.to_le_bytes());
        b.extend(8u32.to_le_bytes());
        b.extend(2u64.to_le_bytes());
        for t in ["ab", "cde"] {
            b.extend((t.len() as u64).to_le_bytes());
            b.extend(t.as_bytes());
        }
        if let Some(a) = arch {
            let k = b"general.architecture";
            b.extend((k.len() as u64).to_le_bytes());
            b.extend(k);
            b.extend(8u32.to_le_bytes());
            b.extend((a.len() as u64).to_le_bytes());
            b.extend(a.as_bytes());
        }
        for t in tensors {
            b.extend((t.len() as u64).to_le_bytes());
            b.extend(t.as_bytes());
            b.extend(2u32.to_le_bytes());
            b.extend(4u64.to_le_bytes());
            b.extend(4u64.to_le_bytes());
            b.extend(0u32.to_le_bytes());
            b.extend(0u64.to_le_bytes());
        }
        b
    }

    fn safet(names: &[&str]) -> Vec<u8> {
        let mut m = serde_json::Map::new();
        m.insert("__metadata__".into(), json!({}));
        for n in names {
            m.insert((*n).into(), json!({ "dtype": "F16", "shape": [1], "data_offsets": [0, 2] }));
        }
        let h = serde_json::to_vec(&Value::Object(m)).unwrap();
        let mut b = (h.len() as u64).to_le_bytes().to_vec();
        b.extend(h);
        b.extend([0u8, 0]);
        b
    }

    #[test]
    fn gguf_arsitektur_dibaca_walau_ada_array_besar() {
        let f = inspect_file(&tmp("flux.gguf", &gguf(Some("flux"), &["x"]))).unwrap();
        assert_eq!((f.image, f.video, f.src), (Some(true), Some(false), "file"));
        let f = inspect_file(&tmp("wan.gguf", &gguf(Some("wan"), &[]))).unwrap();
        assert_eq!((f.image, f.video), (Some(false), Some(true)));
        let f = inspect_file(&tmp("llm.gguf", &gguf(Some("gemma3"), &["token_embd.weight", "blk.0.attn_q.weight"]))).unwrap();
        assert_eq!((f.image, f.video), (Some(false), Some(false)));
        let f = inspect_file(&tmp("proj.gguf", &gguf(Some("clip"), &[]))).unwrap();
        assert_eq!((f.image, f.video), (Some(false), Some(false)));
    }

    #[test]
    fn gguf_tanpa_arsitektur_dikenali_dari_tensor() {
        let f = inspect_file(&tmp("sdcpp.gguf", &gguf(None, &["model.diffusion_model.double_blocks.0.img_attn.qkv.weight", "model.diffusion_model.single_blocks.0.linear1.weight"]))).unwrap();
        assert_eq!(f.image, Some(true));
        // arsitektur tidak dikenal dan tensor tidak informatif → tidak tahu, bukan "tidak bisa"
        assert!(inspect_file(&tmp("aneh.gguf", &gguf(Some("mamba9"), &["foo"]))).is_none());
    }

    #[test]
    fn safetensors_dikenali_dari_nama_tensor() {
        let sdxl = safet(&["conditioner.embedders.0.transformer.x", "model.diffusion_model.input_blocks.0.0.weight"]);
        assert_eq!(inspect_file(&tmp("a.safetensors", &sdxl)).unwrap().image, Some(true));
        let sd15 = safet(&["model.diffusion_model.input_blocks.0.0.weight", "first_stage_model.decoder.conv_in.weight"]);
        assert_eq!(inspect_file(&tmp("b.safetensors", &sd15)).unwrap().image, Some(true));
        let wan = safet(&["patch_embedding.weight", "blocks.0.self_attn.q.weight"]);
        let f = inspect_file(&tmp("c.safetensors", &wan)).unwrap();
        assert_eq!((f.image, f.video), (Some(false), Some(true)));
        let llm = safet(&["model.embed_tokens.weight", "model.layers.0.self_attn.q_proj.weight"]);
        assert_eq!(inspect_file(&tmp("d.safetensors", &llm)).unwrap().image, Some(false));
        assert!(inspect_file(&tmp("e.txt", b"halo")).is_none());
        assert!(inspect_file(&tmp("f.gguf", b"bukan gguf")).is_none());
    }

    #[test]
    fn ollama_melaporkan_kemampuan() {
        let f = from_ollama_show(&json!({ "capabilities": ["completion", "vision", "tools"] })).unwrap();
        assert_eq!((f.image, f.video), (Some(false), Some(false)));
        let f = from_ollama_show(&json!({ "capabilities": ["image"] })).unwrap();
        assert_eq!(f.image, Some(true));
        assert!(from_ollama_show(&json!({})).is_none());
        let f = from_ollama_show(&json!({ "capabilities": ["vision"], "model_info": { "general.architecture": "z_image" } })).unwrap();
        assert_eq!(f.image, Some(true));
    }

    #[test]
    fn api_hanya_dipercaya_bila_server_menyebut_modalitas() {
        let f = from_api_entry(&json!({ "id": "x", "architecture": { "output_modalities": ["text", "image"] } })).unwrap();
        assert_eq!((f.image, f.video), (Some(true), Some(false)));
        assert_eq!(from_api_entry(&json!({ "output_modalities": ["text"] })).unwrap().image, Some(false));
        // OpenAI: hanya id → belum diketahui, bukan ditebak dari namanya
        assert!(from_api_entry(&json!({ "id": "gpt-image-1", "object": "model" })).is_none());
    }

    #[test]
    fn sumber_kuat_tidak_ditimpa_sumber_lemah() {
        let old = json!({ "image": { "v": true, "src": "probe", "why": "uji", "at": 1 } });
        let weak = Finding::new("file", Some(false), Some(false), "x").to_caps(2);
        let m = merge_caps(&old, &weak);
        assert_eq!(m["image"]["v"], json!(true));
        assert_eq!(m["video"]["v"], json!(false));
        let strong = Finding::new("server", Some(false), None, "y").to_caps(3);
        assert_eq!(merge_caps(&m, &strong)["image"]["v"], json!(true)); // server < probe
    }

    #[test]
    fn tanda_pengguna_menang_atas_semuanya() {
        let m = json!({ "mediaOut": ["image"], "caps": { "image": { "v": false, "src": "file" } } });
        assert_eq!(verdict(&m, "image"), Some(true));
        assert_eq!(verdict(&m, "video"), Some(false));
        let m = json!({ "caps": { "svg": { "v": true } } });
        assert_eq!(verdict(&m, "svg"), Some(true));
        assert_eq!(verdict(&m, "image"), None);
    }

    #[test]
    fn svg_divalidasi_sungguhan() {
        let ok = "Ini:\n```svg\n<svg viewBox=\"0 0 10 10\" xmlns=\"http://www.w3.org/2000/svg\"><rect x=\"1\" y=\"1\" width=\"3\" height=\"3\"/><circle cx=\"5\" cy=\"5\" r=\"2\"/><g><path d=\"M0 0L5 5\"/></g></svg>\n```";
        assert!(validate_svg(ok).unwrap().starts_with("<svg"));
        assert!(validate_svg("maaf, saya tidak bisa menggambar").is_err());
        assert!(validate_svg("<svg><rect/><rect/><rect/>").is_err()); // tidak ditutup
        assert!(validate_svg("<svg><g><rect/><rect/><rect/></svg>").is_err()); // tag tidak berpasangan
        assert!(validate_svg("<svg><rect/></svg>").is_err()); // terlalu sedikit bentuk
        assert!(validate_svg("<svg><script>x</script><rect/><rect/><rect/></svg>").is_err());
    }
}
