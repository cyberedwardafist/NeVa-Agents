//! Konektor ke aplikasi lokal: AnythingLLM, ComfyUI, Upscayl, Buzz (port dari `server/connectors/index.js`).
//! Tools hanya tersedia bila `settings.connectors.<id>.enabled` menyala.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, SystemTime};

use regex::Regex;
use serde_json::{json, Map, Value};
use tokio::process::Command;
use tokio::sync::watch;

use crate::chatstream::wait_abort;
use crate::engine::which_on_path;
use crate::hf::pct_encode;
use crate::home::{resolve, s};
use crate::tools::{ToolCtx, ToolDef, ToolOut};

const NAMES: [&str; 4] = ["anythingllm_ask", "comfyui_generate", "upscayl_run", "buzz_transcribe"];

pub fn is_connector(name: &str) -> bool {
    NAMES.contains(&name)
}

fn cfg<'a>(settings: &'a Value, id: &str) -> Option<&'a Value> {
    let c = &settings["connectors"][id];
    if c["enabled"].as_bool() == Some(true) { Some(c) } else { None }
}

fn base(u: &Value) -> String {
    u.as_str().unwrap_or("").trim_end_matches('/').to_string()
}

fn txt(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}

fn tail(t: &str, n: usize) -> String {
    let c = t.chars().count();
    if c > n { t.chars().skip(c - n).collect() } else { t.to_string() }
}

/// Alur kerja teks→gambar bawaan ComfyUI (identik dengan `comfyWorkflow` di Node).
pub fn comfy_workflow(a: &Value, checkpoint: &str) -> Value {
    let seed = a["seed"].as_i64().unwrap_or_else(random_seed);
    json!({
        "3": { "class_type": "KSampler", "inputs": { "seed": seed, "steps": a["steps"].as_i64().unwrap_or(25), "cfg": 7, "sampler_name": "euler", "scheduler": "normal", "denoise": 1,
            "model": ["4", 0], "positive": ["6", 0], "negative": ["7", 0], "latent_image": ["5", 0] } },
        "4": { "class_type": "CheckpointLoaderSimple", "inputs": { "ckpt_name": checkpoint } },
        "5": { "class_type": "EmptyLatentImage", "inputs": { "width": a["width"].as_i64().unwrap_or(1024), "height": a["height"].as_i64().unwrap_or(1024), "batch_size": 1 } },
        "6": { "class_type": "CLIPTextEncode", "inputs": { "text": txt(&a["prompt"]), "clip": ["4", 1] } },
        "7": { "class_type": "CLIPTextEncode", "inputs": { "text": a["negative"].as_str().unwrap_or("blurry, low quality, watermark, text"), "clip": ["4", 1] } },
        "8": { "class_type": "VAEDecode", "inputs": { "samples": ["3", 0], "vae": ["4", 2] } },
        "9": { "class_type": "SaveImage", "inputs": { "filename_prefix": "NeVa", "images": ["8", 0] } },
    })
}

fn random_seed() -> i64 {
    (rand::random::<u32>() >> 1) as i64
}

/// Ganti `{{nama}}` di seluruh string pada templat workflow; penanda tak dikenal dibiarkan.
pub fn fill_template(node: &Value, vars: &Map<String, Value>) -> Value {
    match node {
        Value::String(t) => {
            let re = Regex::new(r"\{\{(\w+)\}\}").unwrap();
            Value::String(
                re.replace_all(t, |c: &regex::Captures| match vars.get(&c[1]) {
                    Some(Value::String(x)) => x.clone(),
                    Some(other) => other.to_string(),
                    None => c[0].to_string(),
                })
                .into_owned(),
            )
        }
        Value::Array(a) => Value::Array(a.iter().map(|x| fill_template(x, vars)).collect()),
        Value::Object(o) => Value::Object(o.iter().map(|(k, v)| (k.clone(), fill_template(v, vars))).collect()),
        other => other.clone(),
    }
}

/// Tools konektor yang sedang menyala.
pub fn tools(settings: &Value) -> Vec<ToolDef> {
    let mut out = Vec::new();
    if cfg(settings, "anythingllm").is_some() {
        out.push(ToolDef {
            name: "anythingllm_ask",
            risk: "net",
            description: "Tanya basis pengetahuan/dokumen pengguna di AnythingLLM (RAG). Mengembalikan jawaban + sumber.".into(),
            schema: json!({ "type": "object", "properties": { "question": { "type": "string" }, "workspace": { "type": "string", "description": "slug workspace (opsional, bawaan dari Pengaturan)" } }, "required": ["question"] }),
        });
    }
    if cfg(settings, "comfyui").is_some() {
        out.push(ToolDef {
            name: "comfyui_generate",
            risk: "net",
            description: "Buat gambar atau video lewat ComfyUI lokal. Gambar memakai checkpoint ComfyUI; video memakai workflow bawaan Wan 2.1 teks→video (butuh model Wan, encoder umt5, dan VAE Wan), atau workflow milik pengguna. Hasil disimpan di folder kerja dan ditampilkan.".into(),
            schema: json!({ "type": "object", "properties": { "prompt": { "type": "string" }, "kind": { "type": "string", "enum": ["image", "video"], "description": "isi video bila yang diminta video" }, "negative": { "type": "string" }, "width": { "type": "integer" }, "height": { "type": "integer" }, "steps": { "type": "integer" }, "seed": { "type": "integer" }, "on": { "type": "string", "enum": ["local"] } }, "required": ["prompt"] }),
        });
    }
    if cfg(settings, "upscayl").is_some() {
        out.push(ToolDef {
            name: "upscayl_run",
            risk: "exec",
            description: "Perbesar/pertajam gambar dengan Upscayl (upscayl-bin). scale 2/3/4.".into(),
            schema: json!({ "type": "object", "properties": { "input": { "type": "string" }, "output": { "type": "string" }, "scale": { "type": "integer" }, "model": { "type": "string", "description": "mis. realesrgan-x4plus, remacri" } }, "required": ["input"] }),
        });
    }
    if cfg(settings, "buzz").is_some() {
        out.push(ToolDef {
            name: "buzz_transcribe",
            risk: "exec",
            description: "Transkripsi audio/video ke teks memakai Buzz (Whisper offline). Hasil .txt disimpan di samping berkas.".into(),
            schema: json!({ "type": "object", "properties": { "file": { "type": "string" }, "language": { "type": "string", "description": "kode bahasa, mis. id, en" }, "model_size": { "type": "string", "enum": ["tiny", "base", "small", "medium", "large"] } }, "required": ["file"] }),
        });
    }
    out
}

/// Ringkasan untuk dialog persetujuan (`describe` di Node).
pub fn describe(name: &str, a: &Value) -> Option<String> {
    match name {
        "upscayl_run" => Some(format!("Upscayl {}", txt(&a["input"]))),
        "buzz_transcribe" => Some(format!("Buzz transkripsi {}", txt(&a["file"]))),
        _ => None,
    }
}

async fn send(rb: reqwest::RequestBuilder, abort: &mut watch::Receiver<bool>) -> Result<reqwest::Response, String> {
    tokio::select! {
        r = rb.send() => r.map_err(|e| e.to_string()),
        _ = wait_abort(abort) => Err("Dibatalkan".to_string()),
    }
}

async fn pause(ms: u64, abort: &mut watch::Receiver<bool>) -> Result<(), String> {
    tokio::select! {
        _ = tokio::time::sleep(Duration::from_millis(ms)) => Ok(()),
        _ = wait_abort(abort) => Err("Dibatalkan".to_string()),
    }
}

/// Jalankan program luar; keluaran = stdout + stderr. Dihentikan bila batas waktu habis atau pengguna membatalkan.
async fn run_process(bin: &Path, args: &[String], timeout: Duration, cwd: Option<&Path>, abort: &mut watch::Receiver<bool>) -> Result<(Option<i32>, String), String> {
    let mut cmd = Command::new(bin);
    cmd.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    if let Some(d) = cwd {
        cmd.current_dir(d);
    }
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    let child = cmd.spawn().map_err(|e| format!("Tidak bisa menjalankan {}: {e}", bin.display()))?;
    tokio::select! {
        r = tokio::time::timeout(timeout, child.wait_with_output()) => match r {
            Ok(Ok(o)) => Ok((o.status.code(), format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)))),
            Ok(Err(e)) => Err(e.to_string()),
            Err(_) => Err(format!("{} melewati batas waktu {} menit.", bin.display(), timeout.as_secs() / 60)),
        },
        _ = wait_abort(abort) => Err("Dibatalkan".to_string()),
    }
}

fn ok(text: impl Into<String>) -> Result<ToolOut, String> {
    Ok(ToolOut { text: text.into(), is_error: false, tasks: None })
}

fn fail(text: impl Into<String>) -> Result<ToolOut, String> {
    Ok(ToolOut { text: text.into(), is_error: true, tasks: None })
}

pub async fn run(settings: &Value, workspace: Option<&Path>, name: &str, a: &Value, ctx: &mut ToolCtx) -> Result<ToolOut, String> {
    let mut abort = ctx.abort.clone();
    match name {
        "anythingllm_ask" => {
            let c = cfg(settings, "anythingllm").ok_or("Konektor AnythingLLM belum dinyalakan.")?;
            let ws = if !txt(&a["workspace"]).is_empty() { txt(&a["workspace"]) } else { txt(&c["workspace"]) };
            if ws.is_empty() {
                return Err("Isi slug workspace AnythingLLM di Pengaturan → Konektor.".into());
            }
            let rb = reqwest::Client::new()
                .post(format!("{}/api/v1/workspace/{}/chat", base(&c["url"]), pct_encode(ws)))
                .bearer_auth(txt(&c["apiKey"]))
                .json(&json!({ "message": a["question"], "mode": "query" }));
            let r = send(rb, &mut abort).await?;
            if !r.status().is_success() {
                let st = r.status().as_u16();
                let t: String = r.text().await.unwrap_or_default().chars().take(200).collect();
                return Err(format!("AnythingLLM membalas {st}: {t}"));
            }
            let j: Value = r.json().await.map_err(|e| e.to_string())?;
            let src: Vec<String> = j["sources"]
                .as_array()
                .into_iter()
                .flatten()
                .take(5)
                .map(|x| format!("- {}", x["title"].as_str().filter(|t| !t.is_empty()).or_else(|| x["url"].as_str().filter(|t| !t.is_empty())).unwrap_or("sumber")))
                .collect();
            let answer = j["textResponse"].as_str().filter(|t| !t.is_empty()).unwrap_or("(kosong)");
            ok(if src.is_empty() { answer.to_string() } else { format!("{answer}\n\nSumber:\n{}", src.join("\n")) })
        }
        "comfyui_generate" => comfy_generate(settings, workspace, a, &mut abort, &mut ctx.images).await,
        "upscayl_run" => {
            let c = cfg(settings, "upscayl").ok_or("Konektor Upscayl belum dinyalakan.")?;
            let bin = if !txt(&c["binary"]).is_empty() { Some(PathBuf::from(txt(&c["binary"]))) } else { which_on_path(if cfg!(windows) { "upscayl-bin.exe" } else { "upscayl-bin" }) };
            let Some(bin) = bin else {
                return Err("Isi lokasi upscayl-bin di Pengaturan → Konektor (ada di folder resources/bin milik aplikasi Upscayl).".into());
            };
            let scale = a["scale"].as_i64().filter(|n| *n > 0).unwrap_or(4);
            let inp = resolve(ctx.cwd.join(txt(&a["input"])));
            let outp = if !txt(&a["output"]).is_empty() {
                resolve(ctx.cwd.join(txt(&a["output"])))
            } else {
                let stem = inp.file_stem().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default();
                inp.with_file_name(format!("{stem}-x{scale}.png"))
            };
            let mut args = vec!["-i".to_string(), s(&inp), "-o".into(), s(&outp), "-s".into(), scale.to_string(), "-n".into(), a["model"].as_str().filter(|m| !m.is_empty()).unwrap_or("realesrgan-x4plus").to_string()];
            if !txt(&c["models"]).is_empty() {
                args.push("-m".into());
                args.push(txt(&c["models"]).to_string());
            }
            let (code, out) = run_process(&bin, &args, Duration::from_secs(20 * 60), bin.parent(), &mut abort).await?;
            if code != Some(0) || !outp.exists() {
                return fail(format!("Upscayl gagal: {}", tail(&out, 600)));
            }
            ok(format!("Selesai: {}", s(&outp)))
        }
        "buzz_transcribe" => {
            let c = cfg(settings, "buzz").ok_or("Konektor Buzz belum dinyalakan.")?;
            let bin = if !txt(&c["binary"]).is_empty() { Some(PathBuf::from(txt(&c["binary"]))) } else { which_on_path(if cfg!(windows) { "buzz.exe" } else { "buzz" }) };
            let Some(bin) = bin else {
                return Err("Isi lokasi buzz di Pengaturan → Konektor, atau pasang Buzz (pip install buzz-captions).".into());
            };
            let f = resolve(ctx.cwd.join(txt(&a["file"])));
            let size = a["model_size"].as_str().filter(|m| !m.is_empty()).unwrap_or("small");
            let mut args: Vec<String> = ["add", "--task", "transcribe", "--model-type", "whisper", "--model-size", size, "--txt", "--hide-gui"].iter().map(|x| x.to_string()).collect();
            if !txt(&a["language"]).is_empty() {
                args.push("--language".into());
                args.push(txt(&a["language"]).to_string());
            }
            args.push(s(&f));
            let (_, out) = run_process(&bin, &args, Duration::from_secs(60 * 60), None, &mut abort).await?;
            if let Some(t) = newest_transcript(&f) {
                let body: String = std::fs::read_to_string(&t).unwrap_or_default().chars().take(6000).collect();
                return ok(format!("Transkrip: {}\n\n{body}", s(&t)));
            }
            fail(format!("Buzz selesai tanpa berkas teks. Keluaran: {}", tail(&out, 500)))
        }
        other => Err(format!("Tool \"{other}\" tidak ada.")),
    }
}

/// Semua berkas keluaran ComfyUI: gambar, plus video dari node video (kuncinya `gifs`/`videos` pada sebagian node).
fn output_media(outs: &Map<String, Value>) -> Vec<&Value> {
    outs.values().flat_map(|o| ["images", "gifs", "videos"].into_iter().flat_map(move |k| o[k].as_array().into_iter().flatten())).collect()
}

/// `.txt` terbaru di samping berkas (nama diawali nama berkas), hanya bila dibuat dalam 1 jam terakhir.
fn newest_transcript(f: &Path) -> Option<PathBuf> {
    let dir = f.parent()?;
    let stem = f.file_stem()?.to_string_lossy().into_owned();
    let mut found: Vec<(SystemTime, PathBuf)> = std::fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .filter(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            n.starts_with(&stem) && n.ends_with(".txt")
        })
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    found.sort_by_key(|x| std::cmp::Reverse(x.0));
    let (m, p) = found.into_iter().next()?;
    let fresh = SystemTime::now().duration_since(m).map(|d| d < Duration::from_secs(3600)).unwrap_or(true);
    if fresh { Some(p) } else { None }
}

pub(crate) async fn comfy_generate(settings: &Value, workspace: Option<&Path>, a: &Value, abort: &mut watch::Receiver<bool>, images: &mut Vec<String>) -> Result<ToolOut, String> {
    let c = cfg(settings, "comfyui").ok_or("Konektor ComfyUI belum dinyalakan.")?;
    let url = base(&c["url"]);
    let client = reqwest::Client::new();
    let video = a["kind"].as_str() == Some("video");
    // Ukuran bawaan dari halaman Model → Gambar & video (GPU kecil lebih cocok 512).
    let mut a = a.clone();
    if let (Some(size), Some(o)) = (c["size"].as_i64().filter(|n| *n > 0), a.as_object_mut()) {
        o.entry("width").or_insert(json!(size));
        o.entry("height").or_insert(json!(size));
    }
    let a = &a;
    let graph = if !txt(&c["workflowPath"]).is_empty() {
        let raw = std::fs::read_to_string(txt(&c["workflowPath"])).map_err(|e| format!("Workflow tidak terbaca: {e}"))?;
        let tpl: Value = serde_json::from_str(raw.trim_start_matches('\u{feff}')).map_err(|e| format!("Workflow bukan JSON yang valid: {e}"))?;
        let mut vars = Map::new();
        vars.insert("prompt".into(), json!(txt(&a["prompt"])));
        vars.insert("negative".into(), json!(txt(&a["negative"])));
        vars.insert("seed".into(), json!(a["seed"].as_i64().unwrap_or_else(random_seed)));
        vars.insert("width".into(), json!(a["width"].as_i64().filter(|n| *n > 0).unwrap_or(1024)));
        vars.insert("height".into(), json!(a["height"].as_i64().filter(|n| *n > 0).unwrap_or(1024)));
        vars.insert("steps".into(), json!(a["steps"].as_i64().filter(|n| *n > 0).unwrap_or(25)));
        fill_template(&tpl, &vars)
    } else if video {
        wan_graph(&client, &url, a, abort).await?
    } else {
        // Model terdaftar (Model → Gambar & video) menyebut checkpoint-nya sendiri; kalau tidak, pengaturan lama / yang pertama ada.
        let mut ckpt = a["checkpoint"].as_str().filter(|x| !x.is_empty()).map(String::from).unwrap_or_else(|| txt(&c["checkpoint"]).to_string());
        if ckpt.is_empty() {
            let oi = match send(client.get(format!("{url}/object_info/CheckpointLoaderSimple")), abort).await {
                Ok(r) => r.json::<Value>().await.ok(),
                Err(_) => None,
            };
            ckpt = oi.as_ref().and_then(|o| o["CheckpointLoaderSimple"]["input"]["required"]["ckpt_name"][0][0].as_str()).unwrap_or("").to_string();
        }
        if ckpt.is_empty() {
            return Err("ComfyUI tidak punya checkpoint. Tambahkan model di halaman Model → Gambar & video, atau isi workflow sendiri di Pengaturan → Konektor.".into());
        }
        comfy_workflow(a, &ckpt)
    };
    let q = send(client.post(format!("{url}/prompt")).json(&json!({ "prompt": graph })), abort).await?;
    if !q.status().is_success() {
        let st = q.status().as_u16();
        let t: String = q.text().await.unwrap_or_default().chars().take(300).collect();
        return Err(format!("ComfyUI menolak workflow ({st}): {t}"));
    }
    let qj: Value = q.json().await.map_err(|e| e.to_string())?;
    let pid = qj["prompt_id"].as_str().ok_or("ComfyUI tidak mengembalikan prompt_id.")?.to_string();
    let deadline = std::time::Instant::now() + Duration::from_secs(if video { 60 * 60 } else { 15 * 60 });
    while std::time::Instant::now() < deadline {
        if *abort.borrow() {
            return Err("Dibatalkan".into());
        }
        let h: Value = match send(client.get(format!("{url}/history/{pid}")), abort).await {
            Ok(r) => r.json().await.unwrap_or_else(|_| json!({})),
            Err(e) if e == "Dibatalkan" => return Err(e),
            Err(_) => json!({}),
        };
        let rec = &h[&pid];
        if rec["status"]["status_str"].as_str() == Some("error") {
            return Err("ComfyUI melaporkan galat saat membuat gambar.".into());
        }
        if let Some(outs) = rec["outputs"].as_object() {
            let mut files: Vec<String> = Vec::new();
            for im in output_media(outs) {
                let fname = txt(&im["filename"]);
                let img = send(
                    client.get(format!("{url}/view")).query(&[("filename", fname), ("subfolder", txt(&im["subfolder"])), ("type", im["type"].as_str().filter(|t| !t.is_empty()).unwrap_or("output"))]),
                    abort,
                )
                .await?;
                let bytes = img.bytes().await.map_err(|e| e.to_string())?;
                let ws = workspace.ok_or("Pilih lokasi penyimpanan dulu.")?;
                // nama berkas dari server tidak dipercaya: ambil bagian akhirnya saja (cegah path traversal)
                let safe = Path::new(fname).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "gambar.png".into());
                let ms = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
                let dest = ws.join("gambar").join(format!("{ms}-{safe}"));
                if let Some(p) = dest.parent() {
                    std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
                }
                std::fs::write(&dest, &bytes).map_err(|e| e.to_string())?;
                files.push(s(&dest));
            }
            if !files.is_empty() {
                images.extend(files.iter().cloned()); // ditampilkan UI lewat result.images (bagian 2)
                return ok(format!("{} dibuat:\n{}", if video { "Video" } else { "Gambar" }, files.join("\n")));
            }
        }
        pause(1500, abort).await?;
    }
    Err("ComfyUI terlalu lama.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keluaran_video_ikut_diambil() {
        let o = json!({ "1": { "images": [{ "filename": "a.png" }] }, "2": { "gifs": [{ "filename": "b.mp4" }] }, "3": { "videos": [{ "filename": "c.webm" }] } });
        let n: Vec<&str> = output_media(o.as_object().unwrap()).iter().filter_map(|x| x["filename"].as_str()).collect();
        assert_eq!(n, ["a.png", "b.mp4", "c.webm"]);
    }

    #[test]
    fn tools_hanya_untuk_konektor_yang_menyala() {
        let none = json!({ "connectors": { "anythingllm": { "enabled": false }, "buzz": { "enabled": false } } });
        assert!(tools(&none).is_empty());
        let on = json!({ "connectors": { "anythingllm": { "enabled": true }, "comfyui": { "enabled": true }, "upscayl": { "enabled": true }, "buzz": { "enabled": true } } });
        let names: Vec<&str> = tools(&on).iter().map(|t| t.name).collect();
        assert_eq!(names, vec!["anythingllm_ask", "comfyui_generate", "upscayl_run", "buzz_transcribe"]);
        let risks: Vec<&str> = tools(&on).iter().map(|t| t.risk).collect();
        assert_eq!(risks, vec!["net", "net", "exec", "exec"]);
    }

    #[test]
    fn templat_workflow_diisi_dan_penanda_asing_dibiarkan() {
        let tpl = json!({ "a": "{{prompt}} {{seed}}", "b": ["{{width}}x{{height}}", "{{tak_dikenal}}"], "c": 5 });
        let mut v = Map::new();
        v.insert("prompt".into(), json!("kucing"));
        v.insert("seed".into(), json!(7));
        v.insert("width".into(), json!(512));
        v.insert("height".into(), json!(256));
        let out = fill_template(&tpl, &v);
        assert_eq!(out["a"], "kucing 7");
        assert_eq!(out["b"][0], "512x256");
        assert_eq!(out["b"][1], "{{tak_dikenal}}");
        assert_eq!(out["c"], 5);
    }

    #[test]
    fn workflow_bawaan_punya_tujuh_simpul_dan_checkpoint() {
        let w = comfy_workflow(&json!({ "prompt": "gunung", "seed": 42, "width": 640 }), "model.safetensors");
        assert_eq!(w.as_object().unwrap().len(), 7);
        assert_eq!(w["4"]["inputs"]["ckpt_name"], "model.safetensors");
        assert_eq!(w["3"]["inputs"]["seed"], 42);
        assert_eq!(w["5"]["inputs"]["width"], 640);
        assert_eq!(w["5"]["inputs"]["height"], 1024);
        assert_eq!(w["6"]["inputs"]["text"], "gunung");
    }

    #[test]
    fn ringkasan_persetujuan() {
        assert_eq!(describe("upscayl_run", &json!({ "input": "a.png" })).as_deref(), Some("Upscayl a.png"));
        assert_eq!(describe("buzz_transcribe", &json!({ "file": "r.mp3" })).as_deref(), Some("Buzz transkripsi r.mp3"));
        assert!(describe("comfyui_generate", &json!({})).is_none());
    }
}

fn node_files(oi: &Value, node: &str, field: &str) -> Vec<String> {
    oi[node]["input"]["required"][field][0].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(String::from)).collect()
}

fn pick(list: &[String], must: &[&str]) -> Option<String> {
    list.iter().find(|n| must.iter().all(|m| n.to_lowercase().contains(m))).cloned()
}

/// Workflow video bawaan: Wan 2.1 teks→video dengan simpul inti ComfyUI. Berkas model dicari otomatis.
async fn wan_graph(client: &reqwest::Client, url: &str, a: &Value, abort: &mut watch::Receiver<bool>) -> Result<Value, String> {
    let mut oi = json!({});
    for n in ["UNETLoader", "CLIPLoader", "VAELoader"] {
        if let Ok(r) = send(client.get(format!("{url}/object_info/{n}")), abort).await {
            if let Ok(v) = r.json::<Value>().await {
                oi[n] = v[n].clone();
            }
        }
    }
    let unet = node_files(&oi, "UNETLoader", "unet_name");
    let unet = pick(&unet, &["wan", "t2v"]).or_else(|| pick(&unet, &["wan"]));
    let clip = pick(&node_files(&oi, "CLIPLoader", "clip_name"), &["umt5"]);
    let vae = pick(&node_files(&oi, "VAELoader", "vae_name"), &["wan"]);
    // Model terdaftar menyebut berkasnya sendiri; pencarian otomatis hanya cadangan.
    let over = |k: &str| a[k].as_str().filter(|x| !x.is_empty()).map(String::from);
    let (unet, clip, vae) = (over("unet").or(unet), over("clip").or(clip), over("vae").or(vae));
    let (Some(unet), Some(clip), Some(vae)) = (unet.clone(), clip.clone(), vae.clone()) else {
        let mut miss = Vec::new();
        if unet.is_none() { miss.push("model Wan 2.1 teks→video (folder diffusion_models)"); }
        if clip.is_none() { miss.push("encoder teks umt5_xxl (folder text_encoders)"); }
        if vae.is_none() { miss.push("VAE Wan (wan_2.1_vae, folder vae)"); }
        return Err(format!("Video belum bisa dibuat, ComfyUI belum punya: {}. Tambahkan lewat Model → Gambar & video.", miss.join("; ")));
    };
    let r16 = |k: &str, d: i64| (a[k].as_i64().filter(|n| *n > 0).unwrap_or(d) / 16 * 16).max(256);
    let (w, h) = (r16("width", 832), r16("height", 480));
    let neg = a["negative"].as_str().filter(|s| !s.is_empty()).unwrap_or("blurry, low quality, distorted, static, watermark, text");
    Ok(json!({
        "1": { "class_type": "UNETLoader", "inputs": { "unet_name": unet, "weight_dtype": "default" } },
        "2": { "class_type": "CLIPLoader", "inputs": { "clip_name": clip, "type": "wan", "device": "default" } },
        "3": { "class_type": "VAELoader", "inputs": { "vae_name": vae } },
        "4": { "class_type": "CLIPTextEncode", "inputs": { "text": txt(&a["prompt"]), "clip": ["2", 0] } },
        "5": { "class_type": "CLIPTextEncode", "inputs": { "text": neg, "clip": ["2", 0] } },
        "6": { "class_type": "EmptyHunyuanLatentVideo", "inputs": { "width": w, "height": h, "length": a["frames"].as_i64().filter(|n| *n > 0).unwrap_or(33), "batch_size": 1 } },
        "7": { "class_type": "ModelSamplingSD3", "inputs": { "model": ["1", 0], "shift": 8.0 } },
        "8": { "class_type": "KSampler", "inputs": { "model": ["7", 0], "seed": a["seed"].as_i64().unwrap_or_else(random_seed), "steps": a["steps"].as_i64().filter(|n| *n > 0).unwrap_or(25), "cfg": 6.0, "sampler_name": "uni_pc", "scheduler": "simple", "positive": ["4", 0], "negative": ["5", 0], "latent_image": ["6", 0], "denoise": 1.0 } },
        "9": { "class_type": "VAEDecode", "inputs": { "samples": ["8", 0], "vae": ["3", 0] } },
        "10": { "class_type": "CreateVideo", "inputs": { "images": ["9", 0], "fps": 16.0 } },
        "11": { "class_type": "SaveVideo", "inputs": { "video": ["10", 0], "filename_prefix": "neva/video", "format": "auto", "codec": "auto" } }
    }))
}
