//! Kelola pet: tambah lewat zip atau `npx petdex install <slug>`, pratinjau + log pemasangan, daftarkan,
//! nonaktifkan, dan hapus.
//!
//! Alur dua langkah (seperti skill):
//!   1. `POST /api/pets/stage`        (body = berkas zip)  atau  `POST /api/pets/stage-petdex` (slug / perintah petdex)
//!      -> `{ token }`. Pekerjaan jalan di latar; status + log dibaca lewat `GET /api/pets/stage/:token`.
//!   2. `POST /api/pets/commit {token}` memindahkan hasil pemeriksaan ke perpustakaan pet (`<root>/pets/<id>/`).
//!
//! Format pet = atlas Codex: `pet.json` + `spritesheet.webp|png` berukuran tepat 1536x1872 (8 kolom x 9 baris).
//! Isi zip tidak pernah diekstrak ke path buatan zip: hanya `pet.json` dan gambarnya yang dibaca ke memori.

use std::collections::HashMap;
use std::fs;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use axum::body::{Body, Bytes};
use axum::extract::{Path as UrlPath, Query, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;

use crate::config::atomic_write;
use crate::error::ApiError;
use crate::server::AppState;

type Res = Result<Json<Value>, ApiError>;

const SHEET_W: u32 = 1536;
const SHEET_H: u32 = 1872;
const MAX_SHEET: u64 = 8 * 1024 * 1024;
const MAX_JSON: u64 = 64 * 1024;
const MAX_ZIP: usize = 40 * 1024 * 1024;
const PETDEX_TIMEOUT: Duration = Duration::from_secs(240);
const STAGE_TTL: Duration = Duration::from_secs(900);

struct Stage {
    dir: PathBuf,
    /// running | ready | error
    state: &'static str,
    log: Vec<String>,
    pet: Option<Value>,
    created: Instant,
}

fn stages() -> &'static Mutex<HashMap<String, Stage>> {
    static S: OnceLock<Mutex<HashMap<String, Stage>>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(HashMap::new()))
}

fn log_line(token: &str, line: impl Into<String>) {
    let line = line.into();
    if let Ok(mut m) = stages().lock() {
        if let Some(s) = m.get_mut(token) {
            if s.log.len() < 400 {
                s.log.push(line);
            }
        }
    }
}

fn finish(token: &str, result: Result<Value, String>) {
    if let Ok(mut m) = stages().lock() {
        if let Some(s) = m.get_mut(token) {
            match result {
                Ok(p) => {
                    s.pet = Some(p);
                    s.state = "ready";
                }
                Err(e) => {
                    s.log.push(format!("GAGAL: {e}"));
                    s.state = "error";
                }
            }
        }
    }
}

fn parse(b: &Bytes) -> Value {
    serde_json::from_slice(b).unwrap_or_else(|_| json!({}))
}

fn new_token() -> String {
    format!("{:016x}", rand::random::<u64>())
}

fn token_ok(t: &str) -> bool {
    t.len() == 16 && t.bytes().all(|c| c.is_ascii_hexdigit())
}

/// id pet: huruf kecil, angka, `-` dan `_`; 1..=64 karakter.
pub fn safe_id(s: &str) -> String {
    let mut out = String::new();
    for c in s.trim().to_lowercase().chars() {
        if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
            out.push(c);
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    let out: String = out.trim_matches('-').chars().take(64).collect();
    out
}

fn pets_root(st: &AppState) -> Result<PathBuf, ApiError> {
    st.store.dir("home").map(|h| h.join("pets")).ok_or_else(|| ApiError::bad("Pilih lokasi penyimpanan dulu."))
}

fn stage_root(st: &AppState) -> Result<PathBuf, ApiError> {
    st.store.dir("tmp").or_else(|| st.store.dir("home")).map(|t| t.join("pets-stage")).ok_or_else(|| ApiError::bad("Pilih lokasi penyimpanan dulu."))
}

fn builtin_ids() -> Vec<String> {
    crate::server::Web::get("assets/pets/pets.json")
        .and_then(|f| serde_json::from_slice::<Value>(&f.data).ok())
        .and_then(|v| v.as_array().map(|a| a.iter().filter_map(|p| p["id"].as_str().map(String::from)).collect()))
        .unwrap_or_default()
}

// ---------------------------------------------------------------- pemeriksaan berkas

/// Ukuran gambar dari header PNG / WebP (VP8, VP8L, VP8X) tanpa mendekode. Mengembalikan (lebar, tinggi, ekstensi).
pub fn image_dims(b: &[u8]) -> Option<(u32, u32, &'static str)> {
    if b.len() >= 24 && &b[0..8] == b"\x89PNG\r\n\x1a\n" {
        let w = u32::from_be_bytes(b[16..20].try_into().ok()?);
        let h = u32::from_be_bytes(b[20..24].try_into().ok()?);
        return Some((w, h, "png"));
    }
    if b.len() >= 30 && &b[0..4] == b"RIFF" && &b[8..12] == b"WEBP" {
        match &b[12..16] {
            b"VP8X" => {
                let w = 1 + (b[24] as u32 | (b[25] as u32) << 8 | (b[26] as u32) << 16);
                let h = 1 + (b[27] as u32 | (b[28] as u32) << 8 | (b[29] as u32) << 16);
                return Some((w, h, "webp"));
            }
            b"VP8L" if b[20] == 0x2f => {
                let bits = u32::from_le_bytes(b[21..25].try_into().ok()?);
                return Some(((bits & 0x3fff) + 1, ((bits >> 14) & 0x3fff) + 1, "webp"));
            }
            b"VP8 " if b[23..26] == [0x9d, 0x01, 0x2a] => {
                let w = u16::from_le_bytes(b[26..28].try_into().ok()?) as u32 & 0x3fff;
                let h = u16::from_le_bytes(b[28..30].try_into().ok()?) as u32 & 0x3fff;
                return Some((w, h, "webp"));
            }
            _ => {}
        }
    }
    None
}

/// Periksa pet.json + gambar; hasilnya (meta ternormalisasi, gambar, ekstensi). Setiap langkah ditulis ke log.
fn validate(token: &str, json_bytes: &[u8], sheet: Vec<u8>, fallback_id: &str) -> Result<(Value, Vec<u8>, &'static str), String> {
    let j: Value = serde_json::from_slice(json_bytes).map_err(|e| format!("pet.json bukan JSON yang valid ({e})."))?;
    log_line(token, "pet.json terbaca.");
    let raw_id = j["id"].as_str().filter(|s| !s.trim().is_empty()).unwrap_or(fallback_id);
    let id = safe_id(raw_id);
    if id.is_empty() {
        return Err("id pet kosong atau tidak valid.".into());
    }
    let name: String = j["displayName"].as_str().or(j["name"].as_str()).filter(|s| !s.trim().is_empty()).unwrap_or(&id).trim().chars().take(60).collect();
    let desc: String = j["description"].as_str().unwrap_or("").trim().chars().take(300).collect();
    log_line(token, format!("Pet: {name} (id: {id})"));
    let Some((w, h, ext)) = image_dims(&sheet) else {
        return Err("Gambar spritesheet harus PNG atau WebP yang valid.".into());
    };
    log_line(token, format!("Spritesheet {ext} {w}x{h}, {} KB.", sheet.len() / 1024));
    if (w, h) != (SHEET_W, SHEET_H) {
        return Err(format!("Ukuran spritesheet harus {SHEET_W}x{SHEET_H} (8 kolom x 9 baris, bingkai 192x208); ini {w}x{h}."));
    }
    log_line(token, "Ukuran atlas sesuai (1536x1872).");
    let meta = json!({ "id": id, "displayName": name, "description": desc, "spritesheetPath": format!("spritesheet.{ext}") });
    Ok((meta, sheet, ext))
}

fn read_limited(r: &mut impl Read, max: u64) -> Result<Vec<u8>, String> {
    let mut v = Vec::new();
    r.take(max + 1).read_to_end(&mut v).map_err(|e| e.to_string())?;
    if v.len() as u64 > max {
        return Err("Berkas di dalam zip terlalu besar.".into());
    }
    Ok(v)
}

fn base_lower(name: &str) -> String {
    name.rsplit(['/', '\\']).next().unwrap_or("").to_lowercase()
}

fn dir_of(name: &str) -> String {
    match name.rfind(['/', '\\']) {
        Some(i) => name[..i].to_string(),
        None => String::new(),
    }
}

/// Baca pet.json + gambar dari zip (tanpa mengekstrak ke disk).
fn read_zip(token: &str, bytes: &[u8], zip_stem: &str) -> Result<(Vec<u8>, Vec<u8>), String> {
    let mut z = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| "Berkas ini bukan zip yang valid.".to_string())?;
    log_line(token, format!("Zip dibuka: {} entri.", z.len()));
    let mut names: Vec<(usize, String)> = Vec::new();
    for i in 0..z.len() {
        let Ok(f) = z.by_index(i) else { continue };
        let n = f.name().to_string();
        if f.is_dir() || n.contains("..") || n.starts_with('/') || n.starts_with('\\') || n.contains("__MACOSX") || base_lower(&n).starts_with("._") {
            continue;
        }
        names.push((i, n));
    }
    // pet.json yang paling dangkal
    let Some((ji, jname)) = names.iter().filter(|(_, n)| base_lower(n) == "pet.json").min_by_key(|(_, n)| n.matches(['/', '\\']).count()).cloned() else {
        return Err("Tidak ada pet.json di dalam zip.".into());
    };
    log_line(token, format!("Ditemukan {jname}"));
    let json_bytes = {
        let mut f = z.by_index(ji).map_err(|e| e.to_string())?;
        read_limited(&mut f, MAX_JSON)?
    };
    let jv: Value = serde_json::from_slice(&json_bytes).unwrap_or(Value::Null);
    let dir = dir_of(&jname);
    let want = jv["spritesheetPath"].as_str().map(base_lower).filter(|s| !s.is_empty());
    let is_img = |n: &str| {
        let b = base_lower(n);
        b.ends_with(".webp") || b.ends_with(".png")
    };
    let pick = names
        .iter()
        .find(|(_, n)| dir_of(n) == dir && want.as_deref() == Some(base_lower(n).as_str()))
        .or_else(|| names.iter().find(|(_, n)| dir_of(n) == dir && base_lower(n).starts_with("spritesheet.") && is_img(n)))
        .or_else(|| names.iter().find(|(_, n)| dir_of(n) == dir && is_img(n)))
        .cloned();
    let Some((si, sname)) = pick else {
        return Err("Tidak ada gambar spritesheet (.webp / .png) di samping pet.json.".into());
    };
    log_line(token, format!("Ditemukan {sname}"));
    let sheet = {
        let mut f = z.by_index(si).map_err(|e| e.to_string())?;
        read_limited(&mut f, MAX_SHEET)?
    };
    let _ = zip_stem;
    Ok((json_bytes, sheet))
}

/// Simpan hasil yang lolos periksa ke folder stage dan buat entri pratinjau.
fn store_stage(token: &str, dir: &Path, meta: &Value, sheet: &[u8], ext: &str) -> Result<Value, String> {
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    fs::write(dir.join(format!("spritesheet.{ext}")), sheet).map_err(|e| e.to_string())?;
    atomic_write(&dir.join("pet.json"), &serde_json::to_string_pretty(meta).unwrap_or_default()).map_err(|e| e.to_string())?;
    log_line(token, "Siap ditambahkan. Periksa pratinjau, lalu klik Tambahkan.");
    Ok(json!({
        "id": meta["id"], "name": meta["displayName"], "description": meta["description"],
        "preview": format!("/api/pets/stage/{token}/sheet"),
    }))
}

// ---------------------------------------------------------------- tahap 1: stage

fn open_stage(st: &AppState) -> Result<(String, PathBuf), ApiError> {
    let root = stage_root(st)?;
    // buang stage kedaluwarsa
    if let Ok(mut m) = stages().lock() {
        let old: Vec<String> = m.iter().filter(|(_, s)| s.created.elapsed() > STAGE_TTL && s.state != "running").map(|(k, _)| k.clone()).collect();
        for k in old {
            if let Some(s) = m.remove(&k) {
                let _ = fs::remove_dir_all(&s.dir);
            }
        }
    }
    let token = new_token();
    let dir = root.join(&token);
    fs::create_dir_all(&dir)?;
    if let Ok(mut m) = stages().lock() {
        m.insert(token.clone(), Stage { dir: dir.clone(), state: "running", log: Vec::new(), pet: None, created: Instant::now() });
    }
    Ok((token, dir))
}

async fn stage_zip(State(st): State<AppState>, Query(q): Query<HashMap<String, String>>, body: Bytes) -> Res {
    if body.is_empty() {
        return Err(ApiError::bad("Berkas kosong."));
    }
    if body.len() > MAX_ZIP {
        return Err(ApiError::bad("Zip terlalu besar (maks 40 MB)."));
    }
    let (token, dir) = open_stage(&st)?;
    let fname = q.get("name").cloned().unwrap_or_else(|| "pet.zip".into());
    let stem = fname.rsplit(['/', '\\']).next().unwrap_or("pet").trim_end_matches(".zip").to_string();
    log_line(&token, format!("Menerima {fname} ({} KB).", body.len() / 1024));
    let out = read_zip(&token, &body, &stem).and_then(|(j, s)| validate(&token, &j, s, &stem)).and_then(|(meta, sheet, ext)| store_stage(&token, &dir.join("out"), &meta, &sheet, ext));
    finish(&token, out);
    Ok(Json(json!({ "token": token })))
}

/// Ambil slug dari `cubone-3d` atau `npx petdex@latest install cubone-3d` (atau `petdex install ...`).
pub fn parse_slug(input: &str) -> Result<String, String> {
    let t = input.trim();
    if t.is_empty() {
        return Err("Isi nama pet (mis. cubone-3d) atau perintah npx petdex.".into());
    }
    let words: Vec<&str> = t.split_whitespace().collect();
    let slug = if words.len() == 1 {
        words[0].to_string()
    } else {
        // hanya perintah petdex yang dikenali: [npx [-y]] petdex[@ver] install <slug>
        let pi = words.iter().position(|w| *w == "petdex" || w.starts_with("petdex@")).ok_or("Perintah harus berbentuk: npx petdex@latest install <nama-pet>")?;
        if words.get(pi + 1) != Some(&"install") || words.len() != pi + 3 {
            return Err("Perintah harus berbentuk: npx petdex@latest install <nama-pet>".into());
        }
        if words[..pi].iter().any(|w| !(*w == "npx" || *w == "-y" || *w == "--yes")) {
            return Err("Hanya perintah `npx petdex@latest install <nama-pet>` yang diizinkan.".into());
        }
        words[pi + 2].to_string()
    };
    let ok = !slug.is_empty() && slug.len() <= 64 && slug.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-' || c == b'_') && !slug.starts_with('-');
    if !ok {
        return Err("Nama pet hanya boleh huruf kecil, angka, - dan _ (mis. cubone-3d).".into());
    }
    Ok(slug)
}

async fn stage_petdex(State(st): State<AppState>, body: Bytes) -> Res {
    let b = parse(&body);
    let slug = parse_slug(b["input"].as_str().unwrap_or("")).map_err(ApiError::bad)?;
    let (token, dir) = open_stage(&st)?;
    let t2 = token.clone();
    tokio::spawn(async move {
        let r = run_petdex(&t2, &slug, &dir).await;
        finish(&t2, r);
    });
    Ok(Json(json!({ "token": token })))
}

async fn run_petdex(token: &str, slug: &str, dir: &Path) -> Result<Value, String> {
    // HOME dialihkan ke folder sementara: petdex menulis ke ~/.petdex dan ~/.codex di sana, bukan di folder asli pengguna.
    let home = dir.join("home");
    fs::create_dir_all(&home).map_err(|e| e.to_string())?;
    log_line(token, format!("$ npx -y petdex@latest install {slug}"));
    let mut cmd = if cfg!(windows) {
        let mut c = Command::new("cmd.exe");
        c.args(["/d", "/c", "npx", "-y", "petdex@latest", "install", slug]);
        c
    } else {
        let mut c = Command::new("npx");
        c.args(["-y", "petdex@latest", "install", slug]);
        c
    };
    cmd.env("HOME", &home).env("USERPROFILE", &home).env("NO_COLOR", "1").env("FORCE_COLOR", "0").env("npm_config_update_notifier", "false").env("npm_config_fund", "false");
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000);
    let mut child = cmd.spawn().map_err(|e| format!("Tidak bisa menjalankan npx ({e}). Pasang Node.js lebih dulu, atau pakai zip."))?;
    let out = child.stdout.take();
    let err = child.stderr.take();
    let t1 = token.to_string();
    let t2 = token.to_string();
    let h1 = tokio::spawn(async move {
        if let Some(o) = out {
            let mut l = BufReader::new(o).lines();
            while let Ok(Some(line)) = l.next_line().await {
                let line = line.trim_end().to_string();
                if !line.is_empty() {
                    log_line(&t1, line);
                }
            }
        }
    });
    let h2 = tokio::spawn(async move {
        if let Some(e) = err {
            let mut l = BufReader::new(e).lines();
            while let Ok(Some(line)) = l.next_line().await {
                let line = line.trim_end().to_string();
                if !line.is_empty() {
                    log_line(&t2, line);
                }
            }
        }
    });
    let status = match tokio::time::timeout(PETDEX_TIMEOUT, child.wait()).await {
        Ok(Ok(s)) => s,
        Ok(Err(e)) => return Err(e.to_string()),
        Err(_) => {
            let _ = child.kill().await;
            return Err("Waktu habis (4 menit). Periksa koneksi internet lalu coba lagi.".into());
        }
    };
    let _ = h1.await;
    let _ = h2.await;
    if !status.success() {
        return Err(format!("npx petdex berakhir dengan kode {}.", status.code().map(|c| c.to_string()).unwrap_or_else(|| "?".into())));
    }
    log_line(token, "Perintah selesai. Mencari berkas pet…");
    let found = [home.join(".petdex").join("pets").join(slug), home.join(".codex").join("pets").join(slug)].into_iter().find(|d| d.join("pet.json").is_file());
    let Some(src) = found else {
        return Err(format!("petdex tidak menghasilkan pet bernama \"{slug}\". Cek ejaan nama pet."));
    };
    log_line(token, format!("Ditemukan di {}", src.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()));
    let json_bytes = {
        let mut f = fs::File::open(src.join("pet.json")).map_err(|e| e.to_string())?;
        read_limited(&mut f, MAX_JSON)?
    };
    let jv: Value = serde_json::from_slice(&json_bytes).unwrap_or(Value::Null);
    let sheet_name = jv["spritesheetPath"].as_str().map(base_lower).filter(|n| src.join(n).is_file());
    let sheet_path = sheet_name.map(|n| src.join(n)).or_else(|| ["spritesheet.webp", "spritesheet.png"].iter().map(|n| src.join(n)).find(|p| p.is_file()));
    let Some(sp) = sheet_path else {
        return Err("Tidak ada spritesheet di hasil petdex.".into());
    };
    let sheet = {
        let mut f = fs::File::open(&sp).map_err(|e| e.to_string())?;
        read_limited(&mut f, MAX_SHEET)?
    };
    let (meta, sheet, ext) = validate(token, &json_bytes, sheet, slug)?;
    store_stage(token, &dir.join("out"), &meta, &sheet, ext)
}

// ---------------------------------------------------------------- status, pratinjau, batal

async fn stage_status(UrlPath(token): UrlPath<String>) -> Res {
    if !token_ok(&token) {
        return Err(ApiError::new(StatusCode::NOT_FOUND, "Tidak ada."));
    }
    let m = stages().lock().map_err(|_| ApiError::bad("Kesalahan internal."))?;
    let s = m.get(&token).ok_or_else(|| ApiError::new(StatusCode::GONE, "Sesi penambahan sudah kedaluwarsa. Ulangi."))?;
    Ok(Json(json!({ "state": s.state, "log": s.log, "pet": s.pet })))
}

fn image_response(path: &Path) -> Response {
    let Ok(data) = fs::read(path) else {
        return (StatusCode::NOT_FOUND, "Tidak ada.").into_response();
    };
    let mime = if path.extension().and_then(|e| e.to_str()) == Some("png") { "image/png" } else { "image/webp" };
    let mut res = Response::new(Body::from(data));
    res.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static(mime));
    res.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    res
}

fn sheet_in(dir: &Path) -> Option<PathBuf> {
    ["spritesheet.webp", "spritesheet.png"].iter().map(|n| dir.join(n)).find(|p| p.is_file())
}

async fn stage_sheet(UrlPath(token): UrlPath<String>) -> Response {
    if !token_ok(&token) {
        return (StatusCode::NOT_FOUND, "Tidak ada.").into_response();
    }
    let dir = stages().lock().ok().and_then(|m| m.get(&token).map(|s| s.dir.join("out")));
    match dir.and_then(|d| sheet_in(&d)) {
        Some(p) => image_response(&p),
        None => (StatusCode::NOT_FOUND, "Tidak ada.").into_response(),
    }
}

fn drop_stage(token: &str) {
    if !token_ok(token) {
        return;
    }
    let s = stages().lock().ok().and_then(|mut m| m.remove(token));
    if let Some(s) = s {
        let _ = fs::remove_dir_all(&s.dir);
    }
}

async fn stage_discard(body: Bytes) -> Res {
    drop_stage(parse(&body)["token"].as_str().unwrap_or(""));
    Ok(Json(json!({ "ok": true })))
}

// ---------------------------------------------------------------- perpustakaan

fn state_file(root: &Path) -> PathBuf {
    root.join("state.json")
}

fn disabled_ids(root: &Path) -> Vec<String> {
    fs::read_to_string(state_file(root))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| v["disabled"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()))
        .unwrap_or_default()
}

fn save_disabled(root: &Path, ids: &[String]) -> Result<(), String> {
    atomic_write(&state_file(root), &serde_json::to_string_pretty(&json!({ "disabled": ids })).unwrap_or_default()).map_err(|e| e.to_string())
}

/// Daftar pet buatan pengguna di perpustakaan.
pub fn list_custom(root: &Path) -> Vec<Value> {
    let mut out = Vec::new();
    let Ok(rd) = fs::read_dir(root) else { return out };
    for e in rd.flatten() {
        let dir = e.path();
        if !dir.is_dir() {
            continue;
        }
        let Some(id) = dir.file_name().map(|n| n.to_string_lossy().into_owned()) else { continue };
        if id.starts_with('.') {
            continue; // folder kerja sementara
        }
        let Some(sheet) = sheet_in(&dir) else { continue };
        let Ok(txt) = fs::read_to_string(dir.join("pet.json")) else { continue };
        let Ok(j) = serde_json::from_str::<Value>(&txt) else { continue };
        let v = fs::metadata(&sheet).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0);
        out.push(json!({
            "id": id,
            "name": j["displayName"].as_str().unwrap_or(&id),
            "description": j["description"].as_str().unwrap_or(""),
            "sheet": format!("/api/pets/file/{id}?v={v}"),
            "custom": true,
        }));
    }
    out.sort_by(|a, b| a["name"].as_str().unwrap_or("").to_lowercase().cmp(&b["name"].as_str().unwrap_or("").to_lowercase()));
    out
}

async fn pets_list(State(st): State<AppState>) -> Res {
    let root = pets_root(&st)?;
    Ok(Json(json!({ "pets": list_custom(&root), "disabled": disabled_ids(&root) })))
}

async fn pet_file(State(st): State<AppState>, UrlPath(id): UrlPath<String>) -> Response {
    let Ok(root) = pets_root(&st) else { return (StatusCode::NOT_FOUND, "Tidak ada.").into_response() };
    if safe_id(&id) != id || id.is_empty() {
        return (StatusCode::NOT_FOUND, "Tidak ada.").into_response();
    }
    match sheet_in(&root.join(&id)) {
        Some(p) => image_response(&p),
        None => (StatusCode::NOT_FOUND, "Tidak ada.").into_response(),
    }
}

async fn pets_commit(State(st): State<AppState>, body: Bytes) -> Res {
    let b = parse(&body);
    let token = b["token"].as_str().unwrap_or("");
    if !token_ok(token) {
        return Err(ApiError::bad("Token tidak valid."));
    }
    let (out_dir, ready, pet) = {
        let m = stages().lock().map_err(|_| ApiError::bad("Kesalahan internal."))?;
        let s = m.get(token).ok_or_else(|| ApiError::new(StatusCode::GONE, "Sesi penambahan sudah kedaluwarsa. Ulangi."))?;
        (s.dir.join("out"), s.state == "ready", s.pet.clone())
    };
    if !ready || pet.is_none() {
        return Err(ApiError::bad("Pet belum siap ditambahkan."));
    }
    let meta: Value = serde_json::from_str(&fs::read_to_string(out_dir.join("pet.json"))?)?;
    // nama / id boleh diubah sebelum ditambahkan
    let id = safe_id(b["id"].as_str().filter(|s| !s.trim().is_empty()).unwrap_or(meta["id"].as_str().unwrap_or("")));
    if id.is_empty() {
        return Err(ApiError::bad("id pet tidak valid."));
    }
    if builtin_ids().contains(&id) {
        return Err(ApiError::bad(format!("id \"{id}\" sudah dipakai pet bawaan. Ganti id-nya.")));
    }
    let name: String = b["name"].as_str().filter(|s| !s.trim().is_empty()).unwrap_or(meta["displayName"].as_str().unwrap_or(&id)).trim().chars().take(60).collect();
    let root = pets_root(&st)?;
    let dest = root.join(&id);
    let replaced = dest.exists();
    if replaced && b["replace"].as_bool() != Some(true) {
        return Err(ApiError::new(StatusCode::CONFLICT, format!("Pet \"{id}\" sudah ada. Timpa?")).with_code("PET_EXISTS"));
    }
    let sheet = sheet_in(&out_dir).ok_or_else(|| ApiError::bad("Spritesheet hilang."))?;
    let ext = sheet.extension().and_then(|e| e.to_str()).unwrap_or("webp").to_string();
    let tmp = root.join(format!(".baru-{id}"));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp)?;
    fs::copy(&sheet, tmp.join(format!("spritesheet.{ext}")))?;
    let meta2 = json!({ "id": id, "displayName": name, "description": meta["description"], "spritesheetPath": format!("spritesheet.{ext}") });
    atomic_write(&tmp.join("pet.json"), &serde_json::to_string_pretty(&meta2)?)?;
    if replaced {
        fs::remove_dir_all(&dest)?;
    }
    fs::rename(&tmp, &dest)?;
    // pet yang baru ditambahkan langsung aktif
    let mut dis = disabled_ids(&root);
    dis.retain(|x| x != &id);
    let _ = save_disabled(&root, &dis);
    drop_stage(token);
    let entry = list_custom(&root).into_iter().find(|p| p["id"] == id.as_str()).unwrap_or(Value::Null);
    Ok(Json(json!({ "ok": true, "pet": entry, "replaced": replaced })))
}

async fn pets_toggle(State(st): State<AppState>, body: Bytes) -> Res {
    let b = parse(&body);
    let id = b["id"].as_str().unwrap_or("");
    if safe_id(id) != id || id.is_empty() {
        return Err(ApiError::bad("id tidak valid."));
    }
    let root = pets_root(&st)?;
    fs::create_dir_all(&root)?;
    let mut dis = disabled_ids(&root);
    dis.retain(|x| x != id);
    if b["enabled"].as_bool() == Some(false) {
        dis.push(id.to_string());
    }
    save_disabled(&root, &dis).map_err(ApiError::bad)?;
    Ok(Json(json!({ "ok": true, "disabled": dis })))
}

async fn pets_remove(State(st): State<AppState>, body: Bytes) -> Res {
    let b = parse(&body);
    let id = b["id"].as_str().unwrap_or("");
    if safe_id(id) != id || id.is_empty() {
        return Err(ApiError::bad("id tidak valid."));
    }
    if builtin_ids().iter().any(|x| x == id) {
        return Err(ApiError::bad("Pet bawaan tidak bisa dihapus. Nonaktifkan saja."));
    }
    let root = pets_root(&st)?;
    let dir = root.join(id);
    if !dir.is_dir() {
        return Err(ApiError::new(StatusCode::NOT_FOUND, "Pet tidak ditemukan."));
    }
    fs::remove_dir_all(&dir)?;
    let mut dis = disabled_ids(&root);
    dis.retain(|x| x != id);
    let _ = save_disabled(&root, &dis);
    Ok(Json(json!({ "ok": true })))
}

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/pets", get(pets_list))
        .route("/api/pets/file/:id", get(pet_file))
        .route("/api/pets/stage", post(stage_zip))
        .route("/api/pets/stage-petdex", post(stage_petdex))
        .route("/api/pets/stage/:token", get(stage_status))
        .route("/api/pets/stage/:token/sheet", get(stage_sheet))
        .route("/api/pets/discard", post(stage_discard))
        .route("/api/pets/commit", post(pets_commit))
        .route("/api/pets/toggle", post(pets_toggle))
        .route("/api/pets/remove", post(pets_remove))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn webp_vp8l(w: u32, h: u32) -> Vec<u8> {
        let mut v = b"RIFF".to_vec();
        v.extend_from_slice(&[0, 0, 0, 0]);
        v.extend_from_slice(b"WEBPVP8L");
        v.extend_from_slice(&[0, 0, 0, 0]);
        v.push(0x2f);
        let bits = (w - 1) | ((h - 1) << 14);
        v.extend_from_slice(&bits.to_le_bytes());
        v.extend_from_slice(&[0; 8]);
        v
    }

    #[test]
    fn slug_dan_perintah() {
        assert_eq!(parse_slug("cubone-3d").unwrap(), "cubone-3d");
        assert_eq!(parse_slug("npx petdex@latest install cubone-3d").unwrap(), "cubone-3d");
        assert_eq!(parse_slug("npx -y petdex install cubone-3d").unwrap(), "cubone-3d");
        assert!(parse_slug("npx petdex@latest install cubone-3d && calc").is_err());
        assert!(parse_slug("cubone; rm -rf /").is_err());
        assert!(parse_slug("../x").is_err());
        assert!(parse_slug("").is_err());
        assert!(parse_slug("npx evil install x").is_err());
    }

    #[test]
    fn id_aman() {
        assert_eq!(safe_id("Cubone 3D!"), "cubone-3d");
        assert_eq!(safe_id("../../etc"), "etc");
        assert_eq!(safe_id("___"), "___");
    }

    #[test]
    fn ukuran_webp_png() {
        assert_eq!(image_dims(&webp_vp8l(1536, 1872)), Some((1536, 1872, "webp")));
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        png.extend_from_slice(&1536u32.to_be_bytes());
        png.extend_from_slice(&1872u32.to_be_bytes());
        png.extend_from_slice(&[8, 6, 0, 0, 0]);
        assert_eq!(image_dims(&png), Some((1536, 1872, "png")));
        assert_eq!(image_dims(b"not an image at all, definitely not"), None);
    }

    fn make_zip(entries: &[(&str, Vec<u8>)]) -> Vec<u8> {
        let mut buf = Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut buf);
            let o = zip::write::SimpleFileOptions::default();
            for (n, d) in entries {
                zw.start_file(*n, o).unwrap();
                zw.write_all(d).unwrap();
            }
            zw.finish().unwrap();
        }
        buf.into_inner()
    }

    #[test]
    fn zip_valid_dan_salah_ukuran() {
        let pj = br#"{"id":"cubone-3d","displayName":"Cubone","description":"d","spritesheetPath":"spritesheet.webp"}"#.to_vec();
        let ok = make_zip(&[("cubone-3d/pet.json", pj.clone()), ("cubone-3d/spritesheet.webp", webp_vp8l(1536, 1872))]);
        let (j, s) = read_zip("t", &ok, "x").unwrap();
        let (meta, _, ext) = validate("t", &j, s, "x").unwrap();
        assert_eq!(meta["id"], "cubone-3d");
        assert_eq!(ext, "webp");
        let bad = make_zip(&[("pet.json", pj.clone()), ("spritesheet.webp", webp_vp8l(100, 100))]);
        let (j, s) = read_zip("t", &bad, "x").unwrap();
        assert!(validate("t", &j, s, "x").unwrap_err().contains("1536x1872"));
        let none = make_zip(&[("readme.txt", b"hai".to_vec())]);
        assert!(read_zip("t", &none, "x").is_err());
        assert!(read_zip("t", b"bukan zip", "x").is_err());
    }
}
