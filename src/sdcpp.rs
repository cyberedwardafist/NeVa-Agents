//! Pembuat gambar & video dari berkas GGUF/safetensors lewat stable-diffusion.cpp (`sd-cli`).
//! Model apa pun yang dipilih pengguna: tiap model menyimpan "slot" berkasnya sendiri
//! (model utama, VAE, encoder teks, dll) dan argumen tambahan bebas.
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tokio::sync::watch;

use crate::config::Store;
use crate::home::s;
use crate::tools::{ToolDef, ToolOut};

/// slot berkas → opsi sd-cli
const SLOTS: [(&str, &str); 8] = [
    ("model", "-m"),
    ("diffusion", "--diffusion-model"),
    ("high_noise", "--high-noise-diffusion-model"),
    ("vae", "--vae"),
    ("t5xxl", "--t5xxl"),
    ("llm", "--llm"),
    ("clip_l", "--clip_l"),
    ("clip_g", "--clip_g"),
];

/// Nama slot untuk formulir (berkas pendamping diminta langsung di formulir tambah model).
const SLOT_LABEL: [(&str, &str, &str); 8] = [
    ("model", "Model (checkpoint)", "Berkas model utama (.gguf atau .safetensors)."),
    ("diffusion", "Model difusi", "Berkas model utama (.gguf), mis. Wan, Qwen-Image, Flux, Z-Image."),
    ("high_noise", "Model noise tinggi", "Khusus Wan 2.2: berkas kedua (high-noise) selain berkas utama (low-noise)."),
    ("vae", "VAE", "Pasangan model (mis. wan_2.1_vae, ae.safetensors, qwen_image_vae)."),
    ("t5xxl", "Encoder teks (umt5 / T5-XXL)", "umt5 untuk Wan, T5-XXL untuk Flux."),
    ("llm", "Encoder teks LLM", "Qwen2.5-VL untuk Qwen-Image, Qwen3 untuk Z-Image."),
    ("clip_l", "CLIP-L", "Encoder teks kecil untuk Flux dan SD3."),
    ("clip_g", "CLIP-G", "Encoder teks untuk SDXL/SD3 bila tidak tertanam."),
];

/// Resep model: jenis, berkas wajib/opsional, dan isian bawaan. Pengguna tetap bisa mengubah semuanya.
struct Preset {
    id: &'static str,
    label: &'static str,
    kind: &'static str,
    req: &'static [&'static str],
    opt: &'static [&'static str],
    args: &'static str,
    cfg: f64,
    w: i64,
    h: i64,
    steps: i64,
    frames: i64,
    hint: &'static str,
}

const PRESETS: [Preset; 8] = [
    Preset { id: "sdxl", label: "SDXL / turunannya", kind: "image", req: &["model"], opt: &["vae"], args: "", cfg: 7.0, w: 1024, h: 1024, steps: 25, frames: 0, hint: "Satu berkas checkpoint sudah cukup." },
    Preset { id: "sd15", label: "SD 1.5", kind: "image", req: &["model"], opt: &["vae"], args: "", cfg: 7.0, w: 512, h: 512, steps: 25, frames: 0, hint: "Satu berkas checkpoint sudah cukup." },
    Preset { id: "flux", label: "Flux", kind: "image", req: &["diffusion", "vae", "clip_l", "t5xxl"], opt: &[], args: "--sampling-method euler", cfg: 1.0, w: 1024, h: 1024, steps: 20, frames: 0, hint: "Butuh VAE, CLIP-L, dan T5-XXL di samping model." },
    Preset { id: "qwen-image", label: "Qwen-Image", kind: "image", req: &["diffusion", "vae", "llm"], opt: &[], args: "--sampling-method euler --flow-shift 3", cfg: 2.5, w: 1024, h: 1024, steps: 20, frames: 0, hint: "Butuh encoder teks Qwen2.5-VL dan VAE di samping model." },
    Preset { id: "z-image", label: "Z-Image", kind: "image", req: &["diffusion", "vae", "llm"], opt: &[], args: "--sampling-method euler", cfg: 1.0, w: 1024, h: 1024, steps: 9, frames: 0, hint: "Butuh encoder teks Qwen3 dan VAE di samping model (versi turbo: sekitar 9 langkah)." },
    Preset { id: "wan21", label: "Wan 2.1 / 2.2 (satu model)", kind: "video", req: &["diffusion", "vae", "t5xxl"], opt: &[], args: "--sampling-method euler --flow-shift 3.0", cfg: 6.0, w: 832, h: 480, steps: 25, frames: 33, hint: "Butuh encoder teks umt5 dan VAE Wan di samping model." },
    Preset { id: "wan22", label: "Wan 2.2 (dua model)", kind: "video", req: &["diffusion", "high_noise", "vae", "t5xxl"], opt: &[], args: "--sampling-method euler --flow-shift 3.0", cfg: 4.0, w: 832, h: 480, steps: 25, frames: 33, hint: "Wan 2.2 14B memakai dua berkas model (noise rendah dan tinggi), plus umt5 dan VAE." },
    Preset { id: "custom", label: "Lainnya (isi sendiri)", kind: "", req: &[], opt: &["model", "diffusion", "high_noise", "vae", "t5xxl", "llm", "clip_l", "clip_g"], args: "", cfg: 0.0, w: 0, h: 0, steps: 0, frames: 0, hint: "Isi berkas sesuai kebutuhan modelmu; argumen tambahan boleh diisi bebas." },
];

/// Ringkasan resep untuk modul lain (rencana pemasangan).
pub struct PresetInfo {
    pub label: &'static str,
    pub req: &'static [&'static str],
}

pub fn preset_info(id: &str) -> Option<PresetInfo> {
    preset(id).map(|p| PresetInfo { label: p.label, req: p.req })
}

fn preset(id: &str) -> Option<&'static Preset> {
    PRESETS.iter().find(|p| p.id == id)
}

/// Daftar resep + nama slot untuk formulir.
pub fn presets_json() -> Value {
    json!({
        "presets": PRESETS.iter().map(|p| json!({ "id": p.id, "label": p.label, "kind": p.kind, "req": p.req, "opt": p.opt, "hint": p.hint })).collect::<Vec<_>>(),
        "slots": SLOT_LABEL.iter().map(|(k, l, h)| json!({ "key": k, "label": l, "hint": h })).collect::<Vec<_>>(),
    })
}

pub fn models(settings: &Value) -> Vec<Value> {
    settings["media"]["models"].as_array().cloned().unwrap_or_default()
}

pub fn find(settings: &Value, key: &str) -> Option<Value> {
    models(settings).into_iter().find(|m| m["id"].as_str() == Some(key) || m["name"].as_str() == Some(key))
}

/// "sdcpp" (mesin bawaan NeVa), "ollama", atau "api".
pub fn via_of(m: &Value) -> &str {
    match m["via"].as_str() {
        Some("ollama") => "ollama",
        Some("api") => "api",
        Some("comfy") => "comfy",
        _ => "sdcpp",
    }
}

/// Model tanpa rahasia, untuk layar (kunci API tidak pernah dikirim ke UI).
pub fn public_model(m: &Value) -> Value {
    let mut v = m.clone();
    if let Some(o) = v.as_object_mut() {
        let has = o.get("apiKey").and_then(Value::as_str).is_some_and(|k| !k.is_empty());
        o.remove("apiKey");
        o.insert("hasKey".into(), json!(has));
    }
    v
}

pub fn public_models(settings: &Value) -> Vec<Value> {
    models(settings).iter().map(public_model).collect()
}

/// Buang kunci API model gambar dari salinan pengaturan yang dikirim ke layar.
pub fn strip_keys(settings: &mut Value) {
    if let Some(a) = settings["media"]["models"].as_array_mut() {
        for m in a {
            if let Some(o) = m.as_object_mut() {
                let has = o.get("apiKey").and_then(Value::as_str).is_some_and(|k| !k.is_empty());
                o.remove("apiKey");
                o.insert("hasKey".into(), json!(has));
            }
        }
    }
}

/// Bentuk model gambar/video seperti yang dibaca `run_agent` (`cx.model`): id, nama, jenis. Dipakai pemilih model di
/// `runs::start_run` supaya id "sd_…" dari daftar model gambar bisa dijadikan model sebuah chat.
pub fn run_model(settings: &Value, id: &str) -> Option<Value> {
    find(settings, id).filter(|m| m["id"].as_str() == Some(id)).map(|m| json!({ "id": m["id"], "name": m["name"], "kind": m["kind"], "via": "media", "source": "media", "ctx": 4096 }))
}

const FILE_EXT: [&str; 6] = [".gguf", ".safetensors", ".ckpt", ".pt", ".pth", ".bin"];

/// Periksa isian pengguna dan bentuk entri model. Berkas dipakai di tempatnya (tidak disalin).
/// `via`: "sdcpp" (bawaan NeVa, berkas GGUF dkk), "ollama" (nama model di Ollama), "api" (server OpenAI-compatible).
pub fn validate(b: &Value) -> Result<Value, String> {
    let name = b["name"].as_str().map(str::trim).filter(|n| !n.is_empty()).ok_or("Nama model kosong.")?;
    let kind = match b["kind"].as_str() {
        Some(k @ ("image" | "video")) => k,
        _ => return Err("Jenis harus image atau video.".into()),
    };
    let via = match b["via"].as_str() {
        None | Some("sdcpp") | Some("llama.cpp") | Some("builtin") => "sdcpp",
        Some("ollama") => "ollama",
        Some("api") => "api",
        Some("comfy") => "comfy",
        Some(_) => return Err("Mesin tidak dikenal (pilih bawaan NeVa, ComfyUI, Ollama, atau API).".into()),
    };
    let id = format!("sd_{}", crate::store::now_ms());
    let added = crate::store::now_ms();
    let n = |k: &str| b[k].as_i64().filter(|v| *v > 0);
    if via == "comfy" {
        return validate_comfy(b, name, kind, id, added);
    }
    if via != "sdcpp" {
        if kind == "video" {
            return Err(if via == "ollama" { "Ollama belum bisa membuat video. Pilih jenis Gambar, atau pakai mesin bawaan NeVa untuk video." } else { "Server API yang kompatibel dengan OpenAI belum punya jalur video yang baku. Pilih jenis Gambar, atau pakai mesin bawaan NeVa untuk video." }.into());
        }
        let model_name = b["modelName"].as_str().map(str::trim).filter(|x| !x.is_empty()).ok_or("Isi nama model di server (mis. x/z-image-turbo atau gpt-image-1).")?;
        let mut out = json!({ "id": id, "name": name, "kind": kind, "via": via, "modelName": model_name, "w": n("w"), "h": n("h"), "addedAt": added });
        if via == "api" {
            let base = b["baseUrl"].as_str().map(|u| u.trim().trim_end_matches('/')).filter(|u| u.starts_with("http://") || u.starts_with("https://")).ok_or("Alamat API harus diawali http:// atau https://.")?;
            out["baseUrl"] = json!(base);
            out["apiKey"] = json!(b["apiKey"].as_str().unwrap_or("").trim());
        }
        return Ok(out);
    }
    let pid = b["preset"].as_str().unwrap_or("custom");
    let pr = preset(pid).ok_or("Resep model tidak dikenal.")?;
    if !pr.kind.is_empty() && pr.kind != kind {
        return Err(format!("Resep {} untuk jenis {}.", pr.label, if pr.kind == "video" { "Video" } else { "Gambar" }));
    }
    let mut files = serde_json::Map::new();
    for (slot, _) in SLOTS {
        if let Some(p) = b["files"][slot].as_str().map(str::trim).filter(|p| !p.is_empty()) {
            if !Path::new(p).is_file() {
                return Err(format!("Berkas {slot} tidak ditemukan: {p}"));
            }
            if !FILE_EXT.iter().any(|e| p.to_lowercase().ends_with(e)) {
                return Err(format!("Berkas {slot} bukan model (.gguf / .safetensors / .ckpt): {p}"));
            }
            files.insert(slot.into(), json!(p));
        }
    }
    let missing: Vec<&str> = pr.req.iter().copied().filter(|r| !files.contains_key(*r)).collect();
    if !missing.is_empty() {
        let names: Vec<&str> = missing.iter().map(|m| SLOT_LABEL.iter().find(|x| x.0 == *m).map(|x| x.1).unwrap_or(m)).collect();
        return Err(format!("{} butuh berkas pendamping: {}.", pr.label, names.join(", ")));
    }
    if !files.contains_key("model") && !files.contains_key("diffusion") {
        return Err("Isi berkas model utama (model atau diffusion).".into());
    }
    let pick = |k: &str, d: i64| n(k).or(if d > 0 { Some(d) } else { None });
    let args = b["args"].as_str().map(str::trim).filter(|a| !a.is_empty()).unwrap_or(pr.args);
    Ok(json!({
        "id": id, "name": name, "kind": kind, "via": "sdcpp", "preset": pid, "files": files,
        "args": args, "negative": b["negative"].as_str().unwrap_or(""),
        "w": pick("w", pr.w), "h": pick("h", pr.h), "steps": pick("steps", pr.steps), "frames": pick("frames", pr.frames), "fps": n("fps"),
        "cfg": b["cfg"].as_f64().or(if pr.cfg > 0.0 { Some(pr.cfg) } else { None }),
        "addedAt": added,
    }))
}

/// Model untuk ComfyUI. Gambar: satu checkpoint (SD 1.5 / SDXL). Video: Wan 2.1 = model + encoder teks umt5 + VAE.
/// Tiap berkas boleh sudah ada di ComfyUI (`comfy.<slot>` = namanya) atau berkas di komputer (`files.<slot>`) yang disalin ke sana.
/// Daftar salinan ikut dikembalikan di `copy` untuk dikerjakan server, lalu dibuang dari entri.
fn validate_comfy(b: &Value, name: &str, kind: &str, id: String, added: u64) -> Result<Value, String> {
    let video = kind == "video";
    let slots: &[(&str, &str, &str)] = if video {
        &[("model", "diffusion_models", "model Wan 2.1"), ("clip", "text_encoders", "encoder teks umt5"), ("vae", "vae", "VAE Wan")]
    } else {
        &[("model", "checkpoints", "checkpoint")]
    };
    let (mut names, mut copy) = (serde_json::Map::new(), Vec::new());
    for (slot, ty, label) in slots {
        if let Some(p) = b["files"][slot].as_str().map(str::trim).filter(|p| !p.is_empty()) {
            let path = Path::new(p);
            let file = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if !path.is_file() {
                return Err(format!("Berkas {label} tidak ditemukan: {p}"));
            }
            if !["safetensors", "ckpt", "pt", "pth"].iter().any(|e| file.to_lowercase().ends_with(&format!(".{e}"))) {
                return Err(format!("Berkas {label} harus .safetensors, .ckpt, .pt, atau .pth: {p}"));
            }
            names.insert((*slot).into(), json!(file));
            copy.push(json!({ "path": p, "type": ty }));
        } else if let Some(n) = b["comfy"][slot].as_str().map(str::trim).filter(|n| !n.is_empty()) {
            names.insert((*slot).into(), json!(n));
        } else {
            return Err(format!("Isi {label}: pilih berkas dari komputer atau yang sudah ada di ComfyUI."));
        }
    }
    let n = |k: &str| b[k].as_i64().filter(|v| *v > 0);
    Ok(json!({
        "id": id, "name": name, "kind": kind, "via": "comfy", "family": if video { "wan" } else { "checkpoint" },
        "comfyName": names["model"], "comfyClip": names.get("clip"), "comfyVae": names.get("vae"),
        "w": n("w"), "h": n("h"), "steps": n("steps"), "frames": n("frames"), "addedAt": added, "copy": copy,
    }))
}

/// Buat lewat ComfyUI lokal dengan berkas yang disebut model terdaftar. ComfyUI dinyalakan otomatis bila perlu.
async fn generate_comfy(st: &Store, workspace: Option<&Path>, settings: &Value, m: &Value, a: &Value, abort: &mut watch::Receiver<bool>, images: &mut Vec<String>) -> Result<ToolOut, String> {
    if !crate::comfy::installed(st) {
        return Err("ComfyUI belum terpasang. NeVa memasangnya otomatis setelah model ComfyUI ditambahkan; tunggu sampai selesai (Model → Gambar & video → Lanjutan menunjukkan kemajuannya), lalu coba lagi.".into());
    }
    crate::comfy::global().ensure_running(st, abort).await?;
    let mut stg = settings.clone();
    stg["connectors"]["comfyui"]["enabled"] = json!(true);
    stg["connectors"]["comfyui"]["workflowPath"] = json!(""); // model terdaftar yang dipakai, bukan workflow lama
    if stg["connectors"]["comfyui"]["url"].as_str().unwrap_or("").is_empty() {
        stg["connectors"]["comfyui"]["url"] = json!(crate::comfy::url_of(st));
    }
    let mut aa = a.clone();
    if let Some(o) = aa.as_object_mut() {
        o.insert("kind".into(), json!(kind_of(m)));
        o.insert("checkpoint".into(), json!(if kind_of(m) == "image" { m["comfyName"].clone() } else { Value::Null }));
        o.insert("unet".into(), if kind_of(m) == "video" { m["comfyName"].clone() } else { Value::Null });
        o.insert("clip".into(), m["comfyClip"].clone());
        o.insert("vae".into(), m["comfyVae"].clone());
        for (k, mk) in [("width", "w"), ("height", "h"), ("steps", "steps"), ("frames", "frames")] {
            if let Some(v) = m[mk].as_i64().filter(|v| *v > 0) {
                o.entry(k).or_insert(json!(v));
            }
        }
    }
    crate::connectors::comfy_generate(&stg, workspace, &aa, abort, images).await
}

fn exe_of(st: &Store) -> Option<PathBuf> {
    st.locations().dir("engine").as_deref().and_then(crate::runtimes::sdcpp_exe)
}

/// "image" atau "video" dari entri model.
fn kind_of(m: &Value) -> &'static str {
    if m["kind"].as_str() == Some("video") {
        "video"
    } else {
        "image"
    }
}

/// Model terpilih untuk satu jenis ("image" | "video"). Seperti model chat: boleh banyak model, satu yang dipakai.
/// Bila pilihan belum ada atau modelnya sudah dihapus, model pertama jenis itu yang dipakai.
pub fn active_id(settings: &Value, kind: &str) -> Option<String> {
    let list = models(settings);
    if let Some(w) = settings["media"]["active"][kind].as_str().filter(|i| !i.is_empty()) {
        if list.iter().any(|m| m["id"].as_str() == Some(w) && kind_of(m) == kind) {
            return Some(w.to_string());
        }
    }
    list.iter().find(|m| kind_of(m) == kind).and_then(|m| m["id"].as_str().map(String::from))
}

/// Apakah NeVa menanyakan model mana yang dipakai saat gambar/video diminta di chat ("tanya", bawaan) atau langsung memakai yang terpilih.
pub fn ask_first(settings: &Value) -> bool {
    settings["media"]["ask"].as_str() != Some("otomatis")
}

/// Model satu jenis untuk kartu pilihan di chat; yang terpilih paling atas.
pub fn pick_options(settings: &Value, kind: &str) -> Vec<Value> {
    let act = active_id(settings, kind);
    let mut v: Vec<Value> = models(settings)
        .iter()
        .filter(|m| kind_of(m) == kind)
        .map(|m| json!({ "id": m["id"], "name": m["name"], "via": via_of(m), "active": act.as_deref() == m["id"].as_str() }))
        .collect();
    v.sort_by_key(|o| o["active"].as_bool() != Some(true));
    v
}

/// Pengecekan kemampuan: apakah model chat yang sedang dipakai sendiri bisa membuat gambar?
/// Jawabannya entri model gambar siap pakai (lewat server API-nya sendiri), atau `None` bila tidak (atau belum) terbukti.
/// Dasarnya BUKTI yang tersimpan di model (`caps`, lihat `caps.rs`): laporan server (mis. `output_modalities`), uji nyata,
/// atau tanda pengguna (`mediaOut`). Nama model tidak lagi dipakai sebagai dasar. Video lewat API belum punya jalur baku,
/// jadi hanya model video terdaftar yang bisa.
pub fn chat_media_entry(settings: &Value, model: &Value, kind: &str) -> Option<Value> {
    if kind != "image" || model["source"].as_str() != Some("openai") {
        return None;
    }
    let api_name = model["apiName"].as_str().filter(|n| !n.is_empty())?;
    if crate::caps::verdict(model, "image") != Some(true) {
        return None;
    }
    let eng = &settings["engine"];
    let pick = |own: &str, fallback: &str| model[own].as_str().filter(|v| !v.is_empty()).or_else(|| eng[fallback].as_str()).unwrap_or("").trim().to_string();
    let base = pick("baseUrl", "openaiUrl");
    if !(base.starts_with("http://") || base.starts_with("https://")) {
        return None;
    }
    Some(json!({ "id": "chat", "name": model["name"].as_str().unwrap_or(api_name), "kind": "image", "via": "api", "modelName": api_name, "baseUrl": base, "apiKey": pick("apiKey", "openaiKey") }))
}

/// Tool pembuat gambar/video selalu ada: engine dipasang NeVa sendiri dan model dipilih pengguna, jadi model chat
/// tidak perlu memeriksa apa pun. Deskripsinya memuat daftar model yang terdaftar supaya model chat tahu yang mana yang ada.
pub fn tools(st: &Store) -> Vec<ToolDef> {
    let settings = st.load_settings();
    let mut desc = String::from("Buat gambar atau video dari model gambar/video yang didaftarkan pengguna di Model → Gambar & video. Mesinnya dipasang dan dinyalakan NeVa sendiri: jangan periksa mesin, checkpoint, atau berkas. Hasil disimpan di folder kerja dan tampil di chat. ");
    for (kind, label) in [("image", "Gambar"), ("video", "Video")] {
        let opts = pick_options(&settings, kind);
        if opts.is_empty() {
            desc.push_str(&format!("{label}: belum ada model. "));
        } else {
            let names: Vec<String> = opts.iter().map(|o| format!("{}{}", o["name"].as_str().unwrap_or(""), if o["active"].as_bool() == Some(true) { " (terpilih)" } else { "" })).collect();
            desc.push_str(&format!("{label}: {}. ", names.join(", ")));
        }
    }
    desc.push_str("Isi `model` hanya bila pengguna menyebut nama modelnya; selain itu kosongkan — NeVa memakai model terpilih atau menanyakan pengguna lebih dulu. Bila jenis yang diminta belum punya model, sampaikan agar pengguna menambahkannya di Model → Gambar & video; jangan mencoba alat lain. Hanya bila pengguna jelas meminta gambar vektor/SVG, isi `model` dengan \"svg\" (kamu sendiri lalu menulis berkas SVG).");
    vec![ToolDef {
        name: "sdcpp_generate",
        risk: "write",
        description: desc,
        schema: json!({ "type": "object", "properties": { "prompt": { "type": "string" }, "kind": { "type": "string", "enum": ["image", "video"] }, "model": { "type": "string", "description": "nama atau id model terdaftar (hanya bila pengguna menyebutnya)" }, "negative": { "type": "string" }, "width": { "type": "integer" }, "height": { "type": "integer" }, "steps": { "type": "integer" }, "seed": { "type": "integer" }, "frames": { "type": "integer", "description": "jumlah frame video" } }, "required": ["prompt"] }),
    }]
}

/// Susun argumen sd-cli. Terpisah dari proses supaya bisa diuji.
pub fn build_args(m: &Value, a: &Value, out: &Path) -> Vec<String> {
    let video = m["kind"].as_str() == Some("video");
    let pick = |k: &str, own: &str, d: i64| a[k].as_i64().filter(|v| *v > 0).or_else(|| m[own].as_i64()).unwrap_or(d);
    let mut v: Vec<String> = vec!["-M".into(), if video { "vid_gen" } else { "img_gen" }.into()];
    for (slot, flag) in SLOTS {
        if let Some(p) = m["files"][slot].as_str() {
            v.extend([flag.to_string(), p.to_string()]);
        }
    }
    v.extend(["-p".into(), a["prompt"].as_str().unwrap_or("").to_string()]);
    let neg = a["negative"].as_str().filter(|n| !n.is_empty()).or_else(|| m["negative"].as_str().filter(|n| !n.is_empty()));
    if let Some(n) = neg {
        v.extend(["-n".into(), n.to_string()]);
    }
    let (dw, dh) = if video { (832, 480) } else { (1024, 1024) };
    v.extend(["-W".into(), (pick("width", "w", dw) / 8 * 8).to_string(), "-H".into(), (pick("height", "h", dh) / 8 * 8).to_string()]);
    v.extend(["--steps".into(), pick("steps", "steps", if video { 25 } else { 20 }).to_string()]);
    if let Some(c) = m["cfg"].as_f64() {
        v.extend(["--cfg-scale".into(), c.to_string()]);
    }
    // Tanpa -s, sd-cli selalu memakai seed 42 (gambar sama persis tiap kali); nilai negatif = acak.
    v.extend(["-s".into(), a["seed"].as_i64().unwrap_or(-1).to_string()]);
    if video {
        v.extend(["--video-frames".into(), pick("frames", "frames", 33).to_string(), "--fps".into(), pick("fps", "fps", 16).to_string()]);
    }
    v.extend(["--diffusion-fa".into(), "--offload-to-cpu".into()]);
    v.extend(crate::engine::split_args(m["args"].as_str().unwrap_or("")));
    v.extend(["-o".into(), s(out)]);
    v
}

/// Total ukuran berkas semua slot model (model utama, VAE, encoder teks, dst).
pub fn model_bytes(m: &Value) -> u64 {
    SLOTS.iter().filter_map(|(slot, _)| m["files"][*slot].as_str()).filter_map(|p| std::fs::metadata(p).ok()).map(|x| x.len()).sum()
}

fn hint(log: &str) -> &'static str {
    let l = log.to_lowercase();
    if l.contains("out of memory") || l.contains("failed to allocate") || l.contains("alloc") && l.contains("fail") {
        "Memori tidak cukup: kecilkan ukuran (-W/-H), kurangi frame, atau pakai kuantisasi lebih kecil."
    } else if l.contains("assert") || l.contains("unknown model") || l.contains("get tensor") {
        "Model atau berkas pendampingnya tidak cocok (mis. encoder teks atau VAE salah) — atau mesin perlu diperbarui."
    } else {
        ""
    }
}

/// Apakah permintaan ini akan dijalankan lewat sd-cli lokal (memakai GPU di komputer ini)? Dipakai untuk memutuskan
/// perlu-tidaknya melepas model chat dari memori lebih dulu.
pub fn uses_local_engine(settings: &Value, a: &Value) -> bool {
    let want = if a["kind"].as_str() == Some("video") { "video" } else { "image" };
    let named = if a["_chat"].is_object() {
        Some(a["_chat"].clone())
    } else {
        a["model"].as_str().map(str::trim).filter(|k| !k.is_empty()).and_then(|k| {
            find(settings, k).or_else(|| models(settings).into_iter().find(|m| m["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(k))))
        })
    };
    named.or_else(|| active_id(settings, want).and_then(|id| find(settings, &id))).is_some_and(|m| via_of(&m) == "sdcpp")
}

pub async fn generate(st: &Store, workspace: Option<&Path>, a: &Value, abort: &mut watch::Receiver<bool>, images: &mut Vec<String>) -> Result<ToolOut, String> {
    let settings = st.load_settings();
    let want = if a["kind"].as_str() == Some("video") { "video" } else { "image" };
    let mut note = String::new();
    // Urutan: model yang disebut pengguna → model terpilih untuk jenisnya. Nama yang tidak dikenal tidak membuat galat.
    // `_chat`: pengguna memilih model chat itu sendiri (sudah dicek kemampuannya oleh NeVa, tidak diisi oleh model).
    let named = if a["_chat"].is_object() {
        Some(a["_chat"].clone())
    } else {
        a["model"].as_str().map(str::trim).filter(|k| !k.is_empty()).and_then(|k| {
            find(&settings, k).or_else(|| models(&settings).into_iter().find(|m| m["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(k))))
        })
    };
    if named.is_none() {
        if let Some(k) = a["model"].as_str().map(str::trim).filter(|k| !k.is_empty()) {
            note = format!(" (model \"{k}\" tidak terdaftar, dipakai model terpilih)");
        }
    }
    let m = named
        .or_else(|| active_id(&settings, want).and_then(|id| find(&settings, &id)))
        .ok_or_else(|| format!("Belum ada model {} yang ditambahkan. Minta pengguna membuka Model → Gambar & video lalu menekan Tambah model.", if want == "video" { "video" } else { "gambar" }))?;
    if via_of(&m) == "comfy" {
        let mut out = generate_comfy(st, workspace, &settings, &m, a, abort, images).await?;
        out.text = format!("{}{note}", out.text.replacen(" dibuat:", &format!(" dibuat dengan {}:", m["name"].as_str().unwrap_or("model")), 1));
        return Ok(out);
    }
    // Mesin bawaan dipasang saat instalasi/pembaruan; bila ternyata belum ada, dipasang sekarang tanpa merepotkan pengguna.
    let mut exe = exe_of(st);
    if via_of(&m) == "sdcpp" && exe.is_none() {
        let eng = st.locations().dir("engine").ok_or("Pilih lokasi penyimpanan dulu.")?;
        crate::runtimes::ensure_sdcpp(&eng, &|_l: String| {}).await.map_err(|e| format!("Mesin gambar & video belum terpasang dan gagal dipasang otomatis: {e}"))?;
        exe = exe_of(st);
    }
    let ws = workspace.ok_or("Pilih lokasi penyimpanan dulu.")?;
    let video = m["kind"].as_str() == Some("video");
    let out: PathBuf = ws.join(if video { "video" } else { "gambar" }).join(format!("neva-{}.{}", crate::store::now_ms(), if video { "webm" } else { "png" }));
    std::fs::create_dir_all(out.parent().unwrap()).map_err(|e| e.to_string())?;
    if via_of(&m) != "sdcpp" {
        generate_remote(&settings, &m, a, &out, abort).await?;
        images.push(s(&out));
        return Ok(ToolOut { text: format!("Gambar dibuat dengan {}{note}:\n{}", m["name"].as_str().unwrap_or("model"), s(&out)), is_error: false, tasks: None });
    }
    let exe = exe.ok_or("Mesin stable-diffusion.cpp belum dipasang.")?;
    // Berkas model bisa ada di disk eksternal yang sedang dicabut: katakan itu, bukan galat sd-cli yang samar.
    for (slot, _) in SLOTS {
        if let Some(p) = m["files"][slot].as_str().filter(|p| !p.is_empty() && !Path::new(p).exists()) {
            return Err(crate::resources::missing_message(p));
        }
    }
    let mut cmd = Command::new(&exe);
    let mut args = build_args(&m, a, &out);
    // Pengaturan → Sumber daya: sesuaikan mode hemat VRAM dan pilihan GPU (tidak berubah bila fitur mati).
    if let Some(t) = crate::resources::sd_tune(&settings, model_bytes(&m), video).await {
        t.apply(&mut args);
        for (k, v) in &t.env {
            cmd.env(k, v);
        }
    }
    cmd.args(args).current_dir(exe.parent().unwrap_or(Path::new("."))).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000);
    let mut child = cmd.spawn().map_err(|e| format!("sd-cli tidak bisa dijalankan: {e}"))?;
    let (mut so, mut se) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
    let log = tokio::spawn(async move {
        let (mut a, mut b) = (Vec::new(), Vec::new());
        let _ = tokio::join!(so.read_to_end(&mut a), se.read_to_end(&mut b));
        a.extend(b);
        String::from_utf8_lossy(&a).into_owned()
    });
    let limit = Duration::from_secs(if video { 60 * 60 } else { 20 * 60 });
    let status = tokio::select! {
        r = child.wait() => r.map_err(|e| e.to_string())?,
        _ = crate::chatstream::wait_abort(abort) => { let _ = child.kill().await; return Err("Dibatalkan".into()); }
        _ = tokio::time::sleep(limit) => { let _ = child.kill().await; return Err("Terlalu lama, dihentikan.".into()); }
    };
    let text = log.await.unwrap_or_default();
    if status.success() && out.is_file() {
        images.push(s(&out));
        return Ok(ToolOut { text: format!("{} dibuat dengan {}{note}:\n{}", if video { "Video" } else { "Gambar" }, m["name"].as_str().unwrap_or("model"), s(&out)), is_error: false, tasks: None });
    }
    let tail: String = text.lines().rev().take(6).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("\n");
    Err(format!("sd-cli gagal (kode {}).\n{}\n{}", status.code().unwrap_or(-1), tail, hint(&text)).trim().to_string())
}

// ---------------------------------------------------------------- Ollama & API (gambar saja)

/// Dekode base64 standar (dengan atau tanpa padding, spasi diabaikan). Tanpa crate tambahan.
pub fn b64_decode(src: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(src.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in src.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' | b'\n' | b'\r' | b' ' => continue,
            _ => return None,
        };
        acc = (acc << 6) | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

/// Alamat dan badan permintaan /images/generations. Terpisah supaya bisa diuji.
pub fn remote_request(settings: &Value, m: &Value, a: &Value) -> (String, Value) {
    let ollama = via_of(m) == "ollama";
    let base = if ollama {
        let u = settings["engine"]["ollamaUrl"].as_str().filter(|u| !u.is_empty()).unwrap_or("http://127.0.0.1:11434");
        format!("{}/v1", u.trim_end_matches('/').trim_end_matches("/v1"))
    } else {
        m["baseUrl"].as_str().unwrap_or("").trim_end_matches('/').to_string()
    };
    let size = |k: &str, own: &str| a[k].as_i64().filter(|v| *v > 0).or_else(|| m[own].as_i64()).unwrap_or(1024) / 8 * 8;
    let name = m["modelName"].as_str().unwrap_or("");
    let mut body = json!({ "model": name, "prompt": a["prompt"].as_str().unwrap_or(""), "n": 1, "size": format!("{}x{}", size("width", "w"), size("height", "h")) });
    // gpt-image-* menolak response_format (selalu base64); Ollama hanya mendukung b64_json.
    if !name.starts_with("gpt-image") {
        body["response_format"] = json!("b64_json");
    }
    (format!("{base}/images/generations"), body)
}

async fn generate_remote(settings: &Value, m: &Value, a: &Value, out: &Path, abort: &mut watch::Receiver<bool>) -> Result<(), String> {
    let (url, body) = remote_request(settings, m, a);
    let c = reqwest::Client::builder().user_agent("NeVaAgents").build().map_err(|e| e.to_string())?;
    let mut rq = c.post(&url).json(&body).timeout(Duration::from_secs(15 * 60));
    if let Some(k) = m["apiKey"].as_str().filter(|k| !k.is_empty()) {
        rq = rq.bearer_auth(k);
    }
    let who = if via_of(m) == "ollama" { "Ollama" } else { "Server API" };
    let resp = tokio::select! {
        r = rq.send() => r.map_err(|e| format!("{who} tidak bisa dihubungi: {e}"))?,
        _ = crate::chatstream::wait_abort(abort) => return Err("Dibatalkan".into()),
    };
    let code = resp.status();
    let v: Value = resp.json().await.map_err(|e| format!("Balasan {who} bukan JSON: {e}"))?;
    if !code.is_success() {
        let msg = v["error"]["message"].as_str().or(v["error"].as_str()).unwrap_or("tanpa keterangan");
        let hint = if via_of(m) == "ollama" { " Pastikan Ollama versi terbaru dan modelnya model gambar (ollama pull ...); fitur gambar di Ollama masih eksperimental." } else { "" };
        return Err(format!("{who} membalas {}: {msg}.{hint}", code.as_u16()));
    }
    let first = &v["data"][0];
    let bytes = if let Some(b) = first["b64_json"].as_str() {
        b64_decode(b).ok_or("Data gambar dari server rusak.")?
    } else if let Some(u) = first["url"].as_str() {
        c.get(u).timeout(Duration::from_secs(120)).send().await.map_err(|e| e.to_string())?.bytes().await.map_err(|e| e.to_string())?.to_vec()
    } else {
        return Err(format!("{who} tidak mengirim gambar (data kosong)."));
    };
    std::fs::write(out, bytes).map_err(|e| e.to_string())
}

// ---------------------------------------------------------------- unduh berkas model dari tautan

static DL: OnceLock<Mutex<HashMap<String, Value>>> = OnceLock::new();
static DL_STOP: OnceLock<Mutex<Vec<String>>> = OnceLock::new();

fn dl_map() -> &'static Mutex<HashMap<String, Value>> {
    DL.get_or_init(|| Mutex::new(HashMap::new()))
}

fn dl_set(id: &str, patch: Value) {
    if let Some(e) = dl_map().lock().unwrap().get_mut(id) {
        if let (Some(o), Some(p)) = (e.as_object_mut(), patch.as_object()) {
            for (k, v) in p {
                o.insert(k.clone(), v.clone());
            }
        }
    }
}

pub fn downloads() -> Vec<Value> {
    let mut v: Vec<Value> = dl_map().lock().unwrap().values().cloned().collect();
    v.sort_by_key(|x| x["startedAt"].as_i64().unwrap_or(0));
    v
}

pub fn download_cancel(id: &str) {
    DL_STOP.get_or_init(|| Mutex::new(Vec::new())).lock().unwrap().push(id.to_string());
}

fn stopped(id: &str) -> bool {
    DL_STOP.get().is_some_and(|l| l.lock().unwrap().iter().any(|x| x == id))
}

/// Tautan "blob" Hugging Face → tautan unduhan langsung; nama berkas dari ujung alamat.
pub fn plan_download(url: &str) -> Result<(String, String), String> {
    let u = url.trim();
    if !(u.starts_with("https://") || u.starts_with("http://")) {
        return Err("Tempel tautan lengkap berkas modelnya (https://…).".into());
    }
    let u = if u.contains("huggingface.co/") || u.starts_with(&crate::hf::hf_base()) { u.replace("/blob/", "/resolve/") } else { u.to_string() };
    let tail = u.split(['?', '#']).next().unwrap_or("").rsplit('/').next().unwrap_or("");
    let name: String = tail.chars().map(|c| if c.is_ascii_alphanumeric() || "._-+".contains(c) { c } else { '_' }).collect();
    if !FILE_EXT.iter().any(|e| name.to_lowercase().ends_with(e)) {
        return Err("Tautan harus mengarah ke satu berkas model (.gguf / .safetensors), bukan halaman repo.".into());
    }
    Ok((u, name))
}

/// Mulai unduhan di latar belakang. Kembalian: entri unduhan (id, state, done, total, path).
pub fn start_download(dir: PathBuf, url: &str, hf_token: String) -> Result<Value, String> {
    let (url, name) = plan_download(url)?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let dest = dir.join(&name);
    let id = format!("dl_{}", crate::store::now_ms());
    let size = std::fs::metadata(&dest).map(|m| m.len()).ok().filter(|n| *n > 0);
    let entry = json!({ "id": id, "name": name, "url": url, "state": if size.is_some() { "done" } else { "running" }, "done": size.unwrap_or(0), "total": size.unwrap_or(0), "path": s(&dest), "existed": size.is_some(), "startedAt": crate::store::now_ms() });
    dl_map().lock().unwrap().insert(id.clone(), entry.clone());
    if size.is_some() {
        return Ok(entry);
    }
    let sid = id.clone();
    tokio::spawn(async move {
        let r = fetch_to(&sid, &url, &dest, &hf_token).await;
        match r {
            Ok(()) => dl_set(&sid, json!({ "state": "done" })),
            Err(e) => dl_set(&sid, json!({ "state": if e == "Dibatalkan" { "cancelled" } else { "error" }, "error": e })),
        }
    });
    Ok(entry)
}

async fn fetch_to(id: &str, url: &str, dest: &Path, token: &str) -> Result<(), String> {
    let c = reqwest::Client::builder().user_agent("NeVaAgents").build().map_err(|e| e.to_string())?;
    let mut rq = c.get(url);
    if url.contains("huggingface.co") && !token.is_empty() {
        rq = rq.bearer_auth(token);
    }
    let mut r = rq.send().await.map_err(|e| format!("Tautan tidak bisa dihubungi: {e}"))?;
    if !r.status().is_success() {
        let hint = if matches!(r.status().as_u16(), 401 | 403) { " Model ini mungkin perlu login: isi Token Hugging Face di Pengaturan." } else { "" };
        return Err(format!("Server membalas {}.{hint}", r.status().as_u16()));
    }
    let total = r.content_length().unwrap_or(0);
    // Ruang disk diperiksa SEBELUM menulis satu byte pun: lebih baik gagal di awal daripada di tengah unduhan belasan GB.
    if total > 0 {
        let have = std::fs::metadata(dest.with_extension("part")).map(|m| m.len()).unwrap_or(0);
        if let Some(e) = crate::mediaplan::disk_error(dest.parent().unwrap_or(Path::new(".")), total.saturating_sub(have)) {
            return Err(e);
        }
    }
    dl_set(id, json!({ "total": total }));
    let part = dest.with_extension("part");
    let mut f = tokio::fs::File::create(&part).await.map_err(|e| e.to_string())?;
    let mut done = 0u64;
    let mut tick = std::time::Instant::now();
    loop {
        if stopped(id) {
            drop(f);
            let _ = tokio::fs::remove_file(&part).await;
            return Err("Dibatalkan".into());
        }
        match r.chunk().await.map_err(|e| format!("Unduhan terputus: {e}"))? {
            Some(b) => {
                tokio::io::AsyncWriteExt::write_all(&mut f, &b).await.map_err(|e| format!("Gagal menulis ke disk: {e}"))?;
                done += b.len() as u64;
                if tick.elapsed() > Duration::from_millis(400) {
                    dl_set(id, json!({ "done": done }));
                    tick = std::time::Instant::now();
                }
            }
            None => break,
        }
    }
    tokio::io::AsyncWriteExt::flush(&mut f).await.map_err(|e| e.to_string())?;
    drop(f);
    tokio::fs::rename(&part, dest).await.map_err(|e| e.to_string())?;
    dl_set(id, json!({ "done": done, "total": done }));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn argumen_wan_22_dua_berkas_dan_video() {
        let m = json!({ "kind": "video", "files": { "diffusion": "low.gguf", "high_noise": "high.gguf", "vae": "v.safetensors", "t5xxl": "umt5.gguf" }, "args": "--flow-shift 3.0" });
        let v = build_args(&m, &json!({ "prompt": "kucing" }), Path::new("o.webm"));
        let j = v.join(" ");
        for want in ["-M vid_gen", "--diffusion-model low.gguf", "--high-noise-diffusion-model high.gguf", "--vae v.safetensors", "--t5xxl umt5.gguf", "-W 832 -H 480", "--video-frames 33", "--flow-shift 3.0", "-s -1", "-o o.webm"] {
            assert!(j.contains(want), "{want} tidak ada di: {j}");
        }
    }

    #[test]
    fn gambar_qwen_image_dan_validasi() {
        let m = json!({ "kind": "image", "files": { "diffusion": "q.gguf", "llm": "l.gguf" }, "cfg": 2.5 });
        let j = build_args(&m, &json!({ "prompt": "x", "width": 1023 }), Path::new("o.png")).join(" ");
        assert!(build_args(&m, &json!({ "prompt": "x", "seed": 7 }), Path::new("o.png")).join(" ").contains("-s 7"));
        assert!(j.contains("-M img_gen") && j.contains("--llm l.gguf") && j.contains("-W 1016 -H 1024") && j.contains("--cfg-scale 2.5"));
        assert!(validate(&json!({ "name": "a", "kind": "image", "files": {} })).is_err());
        assert!(validate(&json!({ "name": "a", "kind": "audio", "files": { "model": "x" } })).is_err());
    }

    #[test]
    fn model_chat_hanya_ditawarkan_bila_terbukti_bisa_membuat_gambar() {
        let st = json!({ "engine": { "openaiUrl": "https://api.openai.com/v1", "openaiKey": "sk-x" } });
        let api = |n: &str| json!({ "name": n, "source": "openai", "apiName": n });
        let proven = |n: &str| {
            let mut m = api(n);
            m["caps"] = json!({ "image": { "v": true, "src": "server", "why": "server melaporkan keluaran: text, image" } });
            m
        };
        // model lokal tidak pernah; nama model saja BUKAN bukti (gpt-image-1 tanpa bukti belum ditawarkan)
        assert!(chat_media_entry(&st, &json!({ "name": "Gemma 4", "source": "local" }), "image").is_none());
        assert!(chat_media_entry(&st, &api("gpt-image-1"), "image").is_none());
        assert!(chat_media_entry(&st, &api("gpt-4o"), "image").is_none());
        // terbukti bisa: kunci/alamat jatuh ke pengaturan mesin
        let e = chat_media_entry(&st, &proven("gpt-image-1"), "image").unwrap();
        assert_eq!((e["via"].as_str(), e["modelName"].as_str(), e["baseUrl"].as_str(), e["apiKey"].as_str()), (Some("api"), Some("gpt-image-1"), Some("https://api.openai.com/v1"), Some("sk-x")));
        // terbukti tidak bisa
        let mut no = api("x");
        no["caps"] = json!({ "image": { "v": false, "src": "probe" } });
        assert!(chat_media_entry(&st, &no, "image").is_none());
        // video tidak pernah lewat model chat
        assert!(chat_media_entry(&st, &proven("gpt-image-1"), "video").is_none());
        // tanda pengguna menang atas bukti, ke dua arah
        let mut m = api("model-kustom");
        m["mediaOut"] = json!(["image"]);
        assert!(chat_media_entry(&st, &m, "image").is_some());
        let mut m = proven("gpt-image-1");
        m["mediaOut"] = json!([]);
        assert!(chat_media_entry(&st, &m, "image").is_none());
        // tanpa alamat server yang valid: tidak ditawarkan
        assert!(chat_media_entry(&json!({}), &proven("dall-e-3"), "image").is_none());
    }


    #[test]
    fn model_terpilih_per_jenis_dengan_cadangan() {
        let st = json!({ "media": { "models": [
            { "id": "sd_1", "name": "SDXL", "kind": "image", "via": "sdcpp" },
            { "id": "sd_2", "name": "Flux", "kind": "image", "via": "sdcpp" },
            { "id": "sd_3", "name": "Wan", "kind": "video", "via": "sdcpp" } ], "active": { "image": "sd_2" } } });
        assert_eq!(active_id(&st, "image").as_deref(), Some("sd_2"));
        assert_eq!(active_id(&st, "video").as_deref(), Some("sd_3"));
        let gone = json!({ "media": { "models": st["media"]["models"].clone(), "active": { "image": "sd_99", "video": "sd_1" } } });
        assert_eq!(active_id(&gone, "image").as_deref(), Some("sd_1"), "pilihan hilang → model pertama");
        assert_eq!(active_id(&gone, "video").as_deref(), Some("sd_3"), "id jenis lain tidak dipakai");
        assert!(active_id(&json!({}), "image").is_none());
        let o = pick_options(&st, "image");
        assert_eq!(o.len(), 2);
        assert_eq!(o[0]["id"], "sd_2", "yang terpilih paling atas");
        assert!(ask_first(&json!({})) && ask_first(&json!({ "media": { "ask": "tanya" } })) && !ask_first(&json!({ "media": { "ask": "otomatis" } })));
    }

    #[test]
    fn model_comfyui_memakai_nama_berkas_dan_daftar_salinan() {
        let dir = std::env::temp_dir().join(format!("neva-cf-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ck = dir.join("juggernaut.safetensors");
        std::fs::write(&ck, b"x").unwrap();
        // gambar: berkas dari komputer disalin, namanya dicatat
        let m = validate(&json!({ "name": "Jug", "kind": "image", "via": "comfy", "files": { "model": ck.to_str().unwrap() } })).unwrap();
        assert_eq!((m["via"].as_str(), m["family"].as_str(), m["comfyName"].as_str()), (Some("comfy"), Some("checkpoint"), Some("juggernaut.safetensors")));
        assert_eq!(m["copy"][0]["type"], "checkpoints");
        // sudah ada di ComfyUI: tanpa salinan
        let m = validate(&json!({ "name": "Jug", "kind": "image", "via": "comfy", "comfy": { "model": "a.safetensors" } })).unwrap();
        assert!(m["copy"].as_array().unwrap().is_empty() && m["comfyName"] == "a.safetensors");
        // video Wan butuh tiga berkas
        let e = validate(&json!({ "name": "W", "kind": "video", "via": "comfy", "comfy": { "model": "wan.safetensors" } })).unwrap_err();
        assert!(e.contains("encoder teks"), "{e}");
        let m = validate(&json!({ "name": "W", "kind": "video", "via": "comfy", "comfy": { "model": "wan.safetensors", "clip": "umt5.safetensors", "vae": "wan_vae.safetensors" } })).unwrap();
        assert_eq!((m["family"].as_str(), m["comfyClip"].as_str(), m["comfyVae"].as_str()), (Some("wan"), Some("umt5.safetensors"), Some("wan_vae.safetensors")));
        // berkas salah jenis / tidak ada
        assert!(validate(&json!({ "name": "x", "kind": "image", "via": "comfy", "files": { "model": "/tidak/ada.safetensors" } })).is_err());
        let gguf = dir.join("a.gguf");
        std::fs::write(&gguf, b"x").unwrap();
        assert!(validate(&json!({ "name": "x", "kind": "image", "via": "comfy", "files": { "model": gguf.to_str().unwrap() } })).unwrap_err().contains(".safetensors"));
        assert_eq!(via_of(&m), "comfy");
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn tmp(name: &str) -> String {
        let p = std::env::temp_dir().join(format!("neva-sd-test-{}-{name}", std::process::id()));
        std::fs::write(&p, b"x").unwrap();
        p.to_string_lossy().into_owned()
    }

    #[test]
    fn berkas_pendamping_wajib_dan_pesan_jelas() {
        let m = tmp("wan.gguf");
        let e = validate(&json!({ "name": "w", "kind": "video", "preset": "wan21", "files": { "diffusion": m } })).unwrap_err();
        assert!(e.contains("Encoder teks") && e.contains("VAE"), "{e}");
        let (u, v, t) = (tmp("u.safetensors"), tmp("v.safetensors"), tmp("t.gguf"));
        let ok = validate(&json!({ "name": "w", "kind": "video", "preset": "wan21", "files": { "diffusion": m, "vae": v, "t5xxl": t } })).unwrap();
        assert_eq!(ok["via"], "sdcpp");
        assert_eq!(ok["frames"], 33);
        assert!(ok["args"].as_str().unwrap().contains("--flow-shift"));
        let _ = u;
        assert!(validate(&json!({ "name": "g", "kind": "image", "preset": "wan21", "files": { "diffusion": m } })).unwrap_err().contains("Video"));
        assert!(validate(&json!({ "name": "x", "kind": "image", "files": { "model": tmp("x.txt") } })).unwrap_err().contains("bukan model"));
    }

    #[test]
    fn ollama_dan_api_hanya_gambar() {
        assert!(validate(&json!({ "name": "o", "kind": "video", "via": "ollama", "modelName": "x" })).is_err());
        assert!(validate(&json!({ "name": "o", "kind": "image", "via": "ollama" })).is_err());
        let o = validate(&json!({ "name": "o", "kind": "image", "via": "ollama", "modelName": "x/z-image-turbo" })).unwrap();
        assert_eq!(o["via"], "ollama");
        assert!(validate(&json!({ "name": "a", "kind": "image", "via": "api", "modelName": "m", "baseUrl": "ftp://x" })).is_err());
        let a = validate(&json!({ "name": "a", "kind": "image", "via": "api", "modelName": "gpt-image-1", "baseUrl": "https://api.openai.com/v1/", "apiKey": "sk-1" })).unwrap();
        assert_eq!(a["baseUrl"], "https://api.openai.com/v1");
        let p = public_model(&a);
        assert!(p.get("apiKey").is_none() && p["hasKey"] == true);
    }

    #[test]
    fn permintaan_gambar_jarak_jauh() {
        let st = json!({ "engine": { "ollamaUrl": "http://127.0.0.1:11434/" } });
        let o = json!({ "via": "ollama", "modelName": "x/z-image-turbo", "w": 1024, "h": 768 });
        let (url, body) = remote_request(&st, &o, &json!({ "prompt": "kucing" }));
        assert_eq!(url, "http://127.0.0.1:11434/v1/images/generations");
        assert_eq!(body["size"], "1024x768");
        assert_eq!(body["response_format"], "b64_json");
        let g = json!({ "via": "api", "modelName": "gpt-image-1", "baseUrl": "https://api.openai.com/v1" });
        let (url, body) = remote_request(&st, &g, &json!({ "prompt": "x", "width": 1023 }));
        assert_eq!(url, "https://api.openai.com/v1/images/generations");
        assert!(body.get("response_format").is_none());
        assert_eq!(body["size"], "1016x1024");
    }

    #[test]
    fn base64_dan_tautan_unduhan() {
        assert_eq!(b64_decode("aGVsbG8gd29ybGQ=").unwrap(), b"hello world");
        assert_eq!(b64_decode("aGk").unwrap(), b"hi");
        assert!(b64_decode("a$b").is_none());
        let (u, n) = plan_download("https://huggingface.co/QuantStack/Wan2.1_T2V_1.3B-GGUF/blob/main/wan2.1-t2v-1.3b-Q4_K_M.gguf?download=true").unwrap();
        assert!(u.contains("/resolve/main/") && n == "wan2.1-t2v-1.3b-Q4_K_M.gguf");
        assert!(plan_download("https://huggingface.co/QuantStack/Wan2.1_T2V_1.3B-GGUF").is_err());
        assert!(plan_download("wan.gguf").is_err());
    }

    /// Server HTTP satu kali pakai: membalas satu permintaan dengan `body`, mengembalikan alamat dan teks permintaan yang diterima.
    fn mock(status: u16, content_type: &'static str, body: Vec<u8>) -> (String, std::sync::mpsc::Receiver<String>) {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = format!("http://{}", l.local_addr().unwrap());
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let (mut c, _) = l.accept().unwrap();
            let mut buf = vec![0u8; 16384];
            let mut got = 0;
            loop {
                let n = c.read(&mut buf[got..]).unwrap();
                got += n;
                let txt = String::from_utf8_lossy(&buf[..got]).to_string();
                if let Some(i) = txt.find("\r\n\r\n") {
                    let len = txt.to_lowercase().split("content-length:").nth(1).and_then(|x| x.trim().split("\r\n").next().and_then(|v| v.trim().parse::<usize>().ok())).unwrap_or(0);
                    if got >= i + 4 + len || n == 0 {
                        let _ = tx.send(txt);
                        break;
                    }
                }
            }
            let head = format!("HTTP/1.1 {status} X\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
            c.write_all(head.as_bytes()).unwrap();
            c.write_all(&body).unwrap();
        });
        (addr, rx)
    }

    #[tokio::test]
    async fn gambar_lewat_ollama_ditulis_ke_berkas() {
        let png = b"\x89PNG-contoh";
        let b64 = {
            const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
            let mut o = String::new();
            for ch in png.chunks(3) {
                let n = (ch[0] as u32) << 16 | (*ch.get(1).unwrap_or(&0) as u32) << 8 | *ch.get(2).unwrap_or(&0) as u32;
                for i in 0..4 {
                    if i <= ch.len() { o.push(A[(n >> (18 - 6 * i) & 63) as usize] as char) } else { o.push('=') }
                }
            }
            o
        };
        let (addr, rx) = mock(200, "application/json", json!({ "data": [{ "b64_json": b64 }] }).to_string().into_bytes());
        let st = json!({ "engine": { "ollamaUrl": addr } });
        let m = json!({ "via": "ollama", "modelName": "x/z-image-turbo", "name": "zi" });
        let out = std::env::temp_dir().join(format!("neva-sd-out-{}.png", std::process::id()));
        let (_tx, mut abort) = watch::channel(false);
        generate_remote(&st, &m, &json!({ "prompt": "kucing" }), &out, &mut abort).await.unwrap();
        assert_eq!(std::fs::read(&out).unwrap(), png);
        let req = rx.recv().unwrap();
        assert!(req.starts_with("POST /v1/images/generations") && req.contains("x/z-image-turbo") && req.contains("kucing"), "{req}");
    }

    #[tokio::test]
    async fn kesalahan_server_jadi_pesan_yang_jelas() {
        let (addr, _rx) = mock(404, "application/json", json!({ "error": { "message": "model not found" } }).to_string().into_bytes());
        let m = json!({ "via": "api", "modelName": "m", "baseUrl": addr, "apiKey": "k" });
        let (_tx, mut abort) = watch::channel(false);
        let e = generate_remote(&json!({}), &m, &json!({ "prompt": "x" }), &std::env::temp_dir().join("neva-sd-none.png"), &mut abort).await.unwrap_err();
        assert!(e.contains("model not found"), "{e}");
    }

    #[tokio::test]
    async fn unduh_dari_tautan_menaruh_berkas() {
        let (addr, _rx) = mock(200, "application/octet-stream", vec![7u8; 5000]);
        let dir = std::env::temp_dir().join(format!("neva-sd-dl-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let e = start_download(dir.clone(), &format!("{addr}/x/umt5-test.gguf"), String::new()).unwrap();
        let id = e["id"].as_str().unwrap().to_string();
        for _ in 0..100 {
            if downloads().iter().any(|d| d["id"] == id.as_str() && d["state"] == "done") {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let d = downloads().into_iter().find(|d| d["id"] == id.as_str()).unwrap();
        assert_eq!(d["state"], "done", "{d}");
        assert_eq!(std::fs::metadata(dir.join("umt5-test.gguf")).unwrap().len(), 5000);
        assert!(!dir.join("umt5-test.part").exists());
    }
}

