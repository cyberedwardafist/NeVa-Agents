//! Ruang kerja WSL (`neva-box`) di laptop 2 (v2.5.0, Bagian 2).
//!
//! Sisi LAPTOP 2: rute `/lan/box/*` (di belakang `guard` milik `lan.rs`) menjalankan tool `box_*`, memindah berkas (zip) dan
//! mengerjakan bagian "di dalam box" dari operasi repo. Sisi LAPTOP UTAMA: `offload` (dipanggil `lan::offload`) dan fungsi
//! proxy yang dipakai `box_api.rs`. Registri repo (`repos.json`) dan cadangan metadata TETAP di laptop utama.
//!
//! Prinsip: sebelum ada efek samping, gagal = kerjakan di laptop ini seperti biasa (`None`). Setelah permintaan terkirim,
//! perintah mungkin sudah berjalan di laptop 2, jadi galat dikembalikan dan perintah TIDAK diulang otomatis.

use std::collections::HashMap;
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::extract::{Query, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use serde_json::{json, Value};

use crate::error::json_error;
use crate::home::s;
use crate::lan::{self, Helper, Job};
use crate::server::AppState;
use crate::tools::{ToolCtx, ToolOut};
use crate::{repos, safety, wslbox};

/// Batas zip impor/ekspor box: 300 MB isi (setelah dibongkar) dan 20.000 berkas.
const MAX_ZIP_BYTES: u64 = 300 * 1024 * 1024;
const MAX_ZIP_FILES: usize = 20_000;
/// Area transit yang belum difinalkan dibuang otomatis setelah ini (sisi laptop 2).
const STAGE_TTL: Duration = Duration::from_secs(900);
/// Hasil pemeriksaan repo di laptop utama disimpan selama ini.
const PENDING_TTL: Duration = Duration::from_secs(1200);

type E = (StatusCode, String);

fn e400(m: impl Into<String>) -> E {
    (StatusCode::BAD_REQUEST, m.into())
}

// ================================================================ umum (kedua sisi)

/// Nama berkas di dalam zip: relatif, tanpa `..`, `\`, `:`, NUL; komponen kosong ditolak (tanda `/` di akhir untuk folder boleh).
fn safe_entry(name: &str) -> bool {
    !name.is_empty() && !name.contains(['\\', ':', '\0']) && !name.starts_with('/') && name.trim_end_matches('/').split('/').all(|p| !p.is_empty() && p != "." && p != "..")
}

/// Jalur DI DALAM box dari jaringan: mutlak, tanpa `..`, tanpa karakter kendali.
fn valid_box_path(p: &str) -> bool {
    p.starts_with('/') && p.len() > 1 && p.len() <= 1024 && !p.contains(['\\', '\0', '\n', '\r']) && p.split('/').all(|c| c != "..")
}

/// Jalur box dari argumen tool: yang relatif dianggap di bawah /work.
fn norm_box_path(p: &str) -> String {
    let p = p.trim();
    if p.starts_with('/') { p.to_string() } else { format!("/work/{p}") }
}

/// Percent-encoding untuk nilai query (huruf, angka, `-._~/` apa adanya).
fn pct(sv: &str) -> String {
    let mut o = String::with_capacity(sv.len() + 8);
    for b in sv.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~' | b'/') {
            o.push(b as char);
        } else {
            o.push_str(&format!("%{b:02X}"));
        }
    }
    o
}

/// Bongkar zip ke `dest` dengan batas ukuran/jumlah. Tautan simbolik dilewati; jalur berbahaya = galat. Mengembalikan jumlah berkas.
fn unzip_lim(data: &[u8], dest: &Path, max_bytes: u64, max_files: usize) -> Result<usize, String> {
    let mut z = zip::ZipArchive::new(Cursor::new(data)).map_err(|e| format!("Zip tidak valid: {e}"))?;
    if z.len() > max_files {
        return Err(format!("Zip berisi terlalu banyak berkas (maks {max_files})."));
    }
    std::fs::create_dir_all(dest).map_err(|e| e.to_string())?;
    let (mut total, mut files) = (0u64, 0usize);
    for i in 0..z.len() {
        let mut f = z.by_index(i).map_err(|e| format!("Zip rusak: {e}"))?;
        let name = f.name().to_string();
        if !safe_entry(&name) {
            return Err(format!("Jalur tidak aman di dalam zip: {}", name.chars().take(80).collect::<String>()));
        }
        if f.unix_mode().is_some_and(|m| m & 0o170000 == 0o120000) {
            continue;
        }
        let out = dest.join(name.trim_end_matches('/'));
        if f.is_dir() {
            std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
            continue;
        }
        let left = max_bytes.saturating_sub(total);
        if f.size() > left {
            return Err(format!("Zip terlalu besar (maks {} MB).", max_bytes / 1024 / 1024));
        }
        if let Some(d) = out.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        let mut w = std::fs::File::create(&out).map_err(|e| e.to_string())?;
        let n = std::io::copy(&mut (&mut f).take(left + 1), &mut w).map_err(|e| e.to_string())?;
        total += n;
        if total > max_bytes {
            return Err(format!("Zip terlalu besar (maks {} MB).", max_bytes / 1024 / 1024));
        }
        files += 1;
    }
    Ok(files)
}

fn unzip_to(data: &[u8], dest: &Path) -> Result<usize, String> {
    unzip_lim(data, dest, MAX_ZIP_BYTES, MAX_ZIP_FILES)
}

/// Zip isi folder. `skip` = lewati node_modules/.git/dst. seperti `wslbox::import_path`. Tautan simbolik tidak ikut.
fn zip_lim(dir: &Path, skip: bool, max_bytes: u64, max_files: usize) -> Result<(Vec<u8>, usize), String> {
    let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opt = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let (mut total, mut n) = (0u64, 0usize);
    let mut stack = vec![dir.to_path_buf()];
    while let Some(cur) = stack.pop() {
        for e in std::fs::read_dir(&cur).map_err(|e| e.to_string())?.flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().into_owned();
            let Ok(md) = std::fs::symlink_metadata(&p) else { continue };
            if md.file_type().is_symlink() {
                continue;
            }
            if md.is_dir() {
                if !(skip && wslbox::SKIP_IMPORT.contains(&name.as_str())) {
                    stack.push(p);
                }
            } else if md.is_file() {
                n += 1;
                total += md.len();
                if n > max_files || total > max_bytes {
                    return Err(format!("Terlalu besar untuk dipindahkan (maks {} MB / {max_files} berkas).", max_bytes / 1024 / 1024));
                }
                let rel = p.strip_prefix(dir).unwrap_or(&p).to_string_lossy().replace('\\', "/");
                z.start_file(rel, opt).map_err(|e| e.to_string())?;
                z.write_all(&std::fs::read(&p).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
            }
        }
    }
    Ok((z.finish().map_err(|e| e.to_string())?.into_inner(), n))
}

fn zip_dir(dir: &Path, skip: bool) -> Result<(Vec<u8>, usize), String> {
    zip_lim(dir, skip, MAX_ZIP_BYTES, MAX_ZIP_FILES)
}

/// Folder sementara yang selalu dihapus.
struct Tmp(PathBuf);

impl Tmp {
    fn new(base: &Path) -> Result<Tmp, String> {
        let d = base.join(crate::store::uid("b"));
        std::fs::create_dir_all(&d).map_err(|e| format!("Tidak bisa membuat folder sementara: {e}"))?;
        Ok(Tmp(d))
    }
}

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

// ================================================================ LAPTOP 2 (pembantu)

/// Rute sisi laptop 2 (`/lan/box/*`). Masuk ke router mode pembantu di belakang `guard`.
pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/lan/box/status", post(h_status))
        .route("/lan/box/install", post(h_install))
        .route("/lan/box/install-state", post(h_install_state))
        .route("/lan/box/tool", post(h_tool))
        .route("/lan/box/import", post(h_import))
        .route("/lan/box/export", post(h_export))
        .route("/lan/box/repo/stage", post(h_stage))
        .route("/lan/box/repo/finalize", post(h_finalize))
        .route("/lan/box/repo/remove", post(h_remove))
        .route("/lan/box/repo/strip", post(h_strip))
        .route("/lan/box/repo/rescan", post(h_rescan))
        .route("/lan/box/repo/discard", post(h_discard))
}

/// Laptop ini (sebagai laptop 2) punya ruang kerja `neva-box` yang siap dipakai laptop utama.
pub fn available(root: Option<&Path>) -> bool {
    wslbox::ready(root)
}

fn parse(b: &Bytes) -> Value {
    serde_json::from_slice(b).unwrap_or_else(|_| json!({}))
}

fn root_of(st: &AppState) -> Result<PathBuf, E> {
    st.store.root().ok_or_else(|| e400("Laptop 2 belum memilih lokasi penyimpanan."))
}

fn work_base(st: &AppState) -> Result<PathBuf, E> {
    Ok(root_of(st)?.join("lan-work").join("box"))
}

/// Ruang kerja harus siap untuk semua operasi selain status/pemasangan.
fn need_ready(st: &AppState) -> Result<PathBuf, E> {
    let r = root_of(st)?;
    if !wslbox::ready(Some(&r)) {
        return Err(e400("Ruang kerja di laptop 2 belum dipasang."));
    }
    Ok(r)
}

/// Bungkus operasi: tampil sebagai kegiatan di layar laptop 2, hasil Err → `json_error`.
async fn job<F: std::future::Future<Output = Result<Value, E>>>(f: F) -> Response {
    let mut j = Job::begin("box");
    match f.await {
        Ok(v) => {
            j.ok = true;
            Json(v).into_response()
        }
        Err((code, m)) => {
            j.note = Some(m.clone());
            json_error(code, &m)
        }
    }
}

async fn h_status(State(st): State<AppState>) -> Response {
    // Dipoll berkala oleh UI laptop utama: tidak dicatat sebagai kegiatan.
    let root = st.store.root();
    let logs = st.store.dir("logs");
    let mut v = wslbox::status(root.as_deref(), logs.as_deref()).await;
    v["ok"] = json!(true);
    Json(v).into_response()
}

async fn h_install(State(st): State<AppState>, body: Bytes) -> Response {
    let run = || -> Result<Value, E> {
        let root = root_of(&st)?;
        let b = parse(&body);
        let opts = wslbox::InstallOpts {
            dir: wslbox::box_dir(&root),
            base: b["base"].as_str().filter(|x| !x.trim().is_empty()).unwrap_or("Ubuntu-24.04").trim().chars().take(100).collect(),
            rootfs: b["rootfs"].as_str().unwrap_or("").trim().chars().take(1000).collect(),
            limit_ram: b["limitRam"].as_bool() != Some(false),
            ram_gb: b["ramGb"].as_u64().unwrap_or(8).clamp(2, 64) as u32,
        };
        wslbox::start_install(opts).map_err(e400)?;
        lan::log_note("info", "Memasang ruang kerja neva-box atas permintaan laptop utama");
        Ok(json!({ "ok": true }))
    };
    match run() {
        Ok(v) => Json(v).into_response(),
        Err((c, m)) => json_error(c, &m),
    }
}

async fn h_install_state() -> Response {
    let mut v = wslbox::install_state();
    v["ok"] = json!(true);
    Json(v).into_response()
}

async fn h_tool(State(st): State<AppState>, body: Bytes) -> Response {
    job(async move {
        let root = need_ready(&st)?;
        let b = parse(&body);
        let name = b["name"].as_str().unwrap_or("").to_string();
        if !wslbox::is_tool(&name) {
            return Err(e400(format!("Tool \"{}\" tidak dikenal.", name.chars().take(40).collect::<String>())));
        }
        // Hanya perintah murni yang dijalankan di sini. Salin berkas lewat /lan/box/import|export; daftar repo ada di laptop utama.
        if name != "box_exec" {
            return Err(e400(format!("Tool \"{name}\" tidak dijalankan lewat rute ini.")));
        }
        let mut args = if b["args"].is_object() { b["args"].clone() } else { json!({}) };
        if args["timeout_s"].is_null() && b["timeout_s"].is_u64() {
            args["timeout_s"] = b["timeout_s"].clone();
        }
        // Permintaan HTTP terputus (laptop utama membatalkan / kabel dicabut) = future ini di-drop = proses anak ikut dimatikan (kill_on_drop).
        let (_keep, mut abort) = tokio::sync::watch::channel(false);
        let logs = st.store.dir("logs");
        let ws = st.store.dir("workspace");
        let out = wslbox::run_core(Some(&root), ws.as_deref(), &name, &args, &root, logs.as_deref(), &mut abort, None).await.map_err(e400)?;
        Ok(json!({ "ok": true, "text": out.text, "is_error": out.is_error }))
    })
    .await
}

async fn h_import(State(st): State<AppState>, Query(q): Query<HashMap<String, String>>, body: Bytes) -> Response {
    job(async move {
        need_ready(&st)?;
        let dest = q.get("dest").cloned().unwrap_or_default();
        if !valid_box_path(&dest) {
            return Err(e400("Tujuan di dalam box tidak valid (harus jalur mutlak tanpa \"..\")."));
        }
        if body.len() as u64 > MAX_ZIP_BYTES {
            return Err((StatusCode::PAYLOAD_TOO_LARGE, "Zip terlalu besar (maks 300 MB).".into()));
        }
        let tmp = Tmp::new(&work_base(&st)?).map_err(e400)?;
        let dir = tmp.0.clone();
        let data = body.to_vec();
        let n = tokio::task::spawn_blocking(move || unzip_to(&data, &dir)).await.map_err(|e| e400(e.to_string()))?.map_err(e400)?;
        wslbox::import_path(&tmp.0, &dest).await.map_err(e400)?;
        Ok(json!({ "ok": true, "files": n }))
    })
    .await
}

async fn h_export(State(st): State<AppState>, body: Bytes) -> Response {
    let mut j = Job::begin("box");
    let r: Result<Vec<u8>, E> = async {
        need_ready(&st)?;
        let path = parse(&body)["path"].as_str().unwrap_or("").to_string();
        if !valid_box_path(&path) {
            return Err(e400("Jalur di dalam box tidak valid (harus mutlak tanpa \"..\")."));
        }
        let tmp = Tmp::new(&work_base(&st)?).map_err(e400)?;
        let out = tmp.0.join("out");
        wslbox::export_path(&path, &out).await.map_err(e400)?;
        let (z, _) = tokio::task::spawn_blocking(move || zip_dir(&out, false)).await.map_err(|e| e400(e.to_string()))?.map_err(|m| (StatusCode::PAYLOAD_TOO_LARGE, m))?;
        Ok(z)
    }
    .await;
    match r {
        Ok(z) => {
            j.ok = true;
            ([(header::CONTENT_TYPE, "application/zip")], z).into_response()
        }
        Err((c, m)) => {
            j.note = Some(m.clone());
            json_error(c, &m)
        }
    }
}

async fn h_stage(State(st): State<AppState>, body: Bytes) -> Response {
    job(async move {
        need_ready(&st)?;
        let b = parse(&body);
        let source = b["source"].as_str().unwrap_or("").trim().to_string();
        let staged = (if let Some(dir) = source.strip_prefix("box:") {
            // folder yang baru dikirim laptop utama lewat /lan/box/import
            let name = b["name"].as_str().filter(|x| !x.trim().is_empty()).unwrap_or("repo");
            let label = b["label"].as_str().filter(|x| !x.trim().is_empty()).unwrap_or(dir);
            repos::stage_in_box(dir, name, label).await
        } else if repos::looks_like_url(&source) && !source.contains('\\') {
            repos::stage(&source).await
        } else {
            // jalur di disk laptop 2 TIDAK PERNAH dibaca atas permintaan jaringan
            return Err(e400("Sumber harus alamat https atau folder yang sudah dikirim ke box."));
        })
        .map_err(e400)?;
        let report = safety::make_report("repo", &staged.source, vec![(staged.name.clone(), staged.findings.clone())]);
        let tk = staged.token.clone();
        tokio::spawn(async move {
            tokio::time::sleep(STAGE_TTL).await;
            repos::discard(&tk).await;
        });
        Ok(json!({ "ok": true, "token": staged.token, "name": staged.name, "report": report }))
    })
    .await
}

async fn h_finalize(State(st): State<AppState>, body: Bytes) -> Response {
    job(async move {
        need_ready(&st)?;
        let token = parse(&body)["token"].as_str().unwrap_or("").to_string();
        let repo = repos::finalize_in_box(&token, &[]).await.map_err(e400)?;
        Ok(json!({ "ok": true, "repo": repo }))
    })
    .await
}

fn id_of(body: &Bytes) -> Result<String, E> {
    let id = parse(body)["id"].as_str().unwrap_or("").to_string();
    if !repos::valid_id(&id) {
        return Err(e400("Id repo tidak valid."));
    }
    Ok(id)
}

async fn h_remove(State(st): State<AppState>, body: Bytes) -> Response {
    job(async move {
        need_ready(&st)?;
        repos::remove_in_box(&id_of(&body)?).await.map_err(e400)?;
        Ok(json!({ "ok": true }))
    })
    .await
}

async fn h_strip(State(st): State<AppState>, body: Bytes) -> Response {
    job(async move {
        need_ready(&st)?;
        let n = repos::strip_in_box(&id_of(&body)?).await.map_err(e400)?;
        Ok(json!({ "ok": true, "removed": n }))
    })
    .await
}

async fn h_rescan(State(st): State<AppState>, body: Bytes) -> Response {
    job(async move {
        need_ready(&st)?;
        let repo = repos::rescan_in_box(&id_of(&body)?).await.map_err(e400)?;
        Ok(json!({ "ok": true, "repo": repo }))
    })
    .await
}

/// Tambahan di luar rancangan: buang area transit lebih awal (tanpa ini tetap dibuang otomatis setelah 15 menit).
async fn h_discard(body: Bytes) -> Response {
    let token = parse(&body)["token"].as_str().unwrap_or("").to_string();
    repos::discard(&token).await;
    Json(json!({ "ok": true })).into_response()
}

// ================================================================ LAPTOP UTAMA

static LAST_OK: Mutex<Option<Instant>> = Mutex::new(None);

fn setting_on(st: &AppState) -> bool {
    st.store.load_settings()["lan"]["box"].as_bool() == Some(true)
}

/// Laptop 2 yang akan mengerjakan ruang kerja: `lan.box == true` DAN laptop 2 terdeteksi DAN `caps.box == true`.
/// `None` = kerjakan di laptop ini. (Jangan pakai `lan::enabled`: bawaannya aktif, box harus `== true`.)
pub(crate) async fn box_target(st: &AppState) -> Option<Helper> {
    let found = if setting_on(st) {
        match lan::helper(st).await {
            Some(h) if h.caps["box"].as_bool() == Some(true) => Some(h),
            _ => None,
        }
    } else {
        None
    };
    *LAST_OK.lock().unwrap() = found.as_ref().map(|_| Instant::now());
    found
}

/// Versi sinkron dari `box_target`: pengaturan menyala dan pemeriksaan terakhir (maks 15 dtk lalu) menemukan laptop 2 yang siap.
/// Pemanggil yang butuh kepastian memakai `box_target(...).await`.
#[allow(dead_code)] // dipakai tes dan pemanggil sinkron di masa depan; kode utama memakai `box_target`
pub fn box_on(st: &AppState) -> bool {
    setting_on(st) && LAST_OK.lock().unwrap().is_some_and(|t| t.elapsed() < Duration::from_secs(15))
}

async fn rpc(h: &Helper, path: &str, body: Value, secs: u64) -> Result<Value, String> {
    let raw = lan::call(h.addr, &h.key, reqwest::Method::POST, path, serde_json::to_vec(&body).map_err(|e| e.to_string())?, Duration::from_secs(secs)).await?;
    serde_json::from_slice(&raw).map_err(|_| "Balasan laptop 2 tidak terbaca.".to_string())
}

/// Dipanggil `lan::offload` untuk tool box_* (lihat `wslbox::is_tool`). `None` = kerjakan di laptop ini seperti biasa.
pub async fn offload(st: &AppState, name: &str, a: &Value, ctx: &mut ToolCtx) -> Option<Result<ToolOut, String>> {
    if !wslbox::is_tool(name) {
        return None;
    }
    // Sebelum ada yang terkirim: pengaturan mati / laptop 2 tidak ada / box di sana belum siap → laptop ini.
    let h = box_target(st).await?;
    let mut abort = ctx.abort.clone();
    let work = async {
        match name {
            "box_exec" => Some(offload_exec(&h, a, ctx.logs_dir.as_deref()).await),
            "box_import" => Some(offload_import(&h, a, ctx).await),
            "box_export" => Some(offload_export(st, &h, a, ctx.logs_dir.as_deref()).await),
            // repo_list: registri ada di laptop utama
            _ => None,
        }
    };
    // Pembatalan: future `call` di-drop → sambungan putus → laptop 2 mematikan prosesnya (kill_on_drop).
    tokio::select! {
        r = work => r,
        _ = crate::chatstream::wait_abort(&mut abort) => Some(Err("Dibatalkan".into())),
    }
}

const SENT_NOTE: &str = "Perintah mungkin sudah berjalan sebagian di laptop 2; periksa dulu sebelum mengulang.";

async fn offload_exec(h: &Helper, a: &Value, logs: Option<&Path>) -> Result<ToolOut, String> {
    let command = a["command"].as_str().unwrap_or("");
    if command.trim().is_empty() {
        return Err("command kosong.".into());
    }
    let cwd = a["cwd"].as_str().filter(|c| !c.trim().is_empty()).unwrap_or("/work");
    wslbox::log_action(logs, &format!("[laptop 2] {cwd} $ {command}"));
    let timeout_s = if a["background"].as_bool() == Some(true) { 60 } else { a["timeout_s"].as_u64().unwrap_or(120).clamp(1, 3600) };
    // Sejak di sini perintah mungkin sudah jalan: JANGAN diulang otomatis di laptop ini.
    let v = rpc(h, "/lan/box/tool", json!({ "name": "box_exec", "args": a, "timeout_s": timeout_s }), timeout_s + 120).await.map_err(|e| format!("{e} {SENT_NOTE}"))?;
    Ok(ToolOut { text: v["text"].as_str().unwrap_or("").to_string(), is_error: v["is_error"].as_bool() == Some(true), tasks: None })
}

/// Zip dari jalur di laptop utama: folder, berkas tunggal, atau .zip (satu folder tunggal di dalamnya dianggap akar), sama seperti
/// `wslbox::import_path`.
fn zip_host_source(p: &Path) -> Result<(Vec<u8>, usize), String> {
    if p.is_file() && p.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip")) {
        if p.metadata().map(|m| m.len()).unwrap_or(0) > MAX_ZIP_BYTES {
            return Err("Zip terlalu besar untuk dipindahkan (maks 300 MB).".into());
        }
        let data = std::fs::read(p).map_err(|e| e.to_string())?;
        let tmp = Tmp::new(&std::env::temp_dir().join("neva-zip"))?;
        unzip_to(&data, &tmp.0)?;
        let entries: Vec<_> = std::fs::read_dir(&tmp.0).map_err(|e| e.to_string())?.flatten().collect();
        let src = if entries.len() == 1 && entries[0].path().is_dir() { entries[0].path() } else { tmp.0.clone() };
        return zip_dir(&src, true);
    }
    if p.is_file() {
        let name = p.file_name().map(|x| x.to_string_lossy().into_owned()).unwrap_or_else(|| "berkas".into());
        if p.metadata().map(|m| m.len()).unwrap_or(0) > MAX_ZIP_BYTES {
            return Err("Terlalu besar untuk dipindahkan (maks 300 MB).".into());
        }
        let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
        z.start_file(name, zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated)).map_err(|e| e.to_string())?;
        z.write_all(&std::fs::read(p).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        return Ok((z.finish().map_err(|e| e.to_string())?.into_inner(), 1));
    }
    if p.is_dir() {
        return zip_dir(p, true);
    }
    Err(format!("Tidak ditemukan: {}", p.display()))
}

/// Kirim isi jalur laptop utama ke `dest` di box laptop 2. Dipakai `box_import` dan tambah-repo dari folder/zip.
async fn push_to_box(h: &Helper, host_path: &Path, dest: &str) -> Result<usize, String> {
    let p = host_path.to_path_buf();
    let (z, _) = tokio::task::spawn_blocking(move || zip_host_source(&p)).await.map_err(|e| e.to_string())??;
    let path = format!("/lan/box/import?dest={}", pct(dest));
    let raw = lan::call(h.addr, &h.key, reqwest::Method::POST, &path, z, Duration::from_secs(900)).await?;
    let v: Value = serde_json::from_slice(&raw).map_err(|_| "Balasan laptop 2 tidak terbaca.".to_string())?;
    Ok(v["files"].as_u64().unwrap_or(0) as usize)
}

async fn offload_import(h: &Helper, a: &Value, ctx: &ToolCtx) -> Result<ToolOut, String> {
    // jalur host selalu jalur LAPTOP UTAMA
    let hp = crate::tools::resolve_in(&ctx.cwd, a["host_path"].as_str().unwrap_or(""));
    let stem = hp.file_stem().map(|x| x.to_string_lossy().into_owned()).unwrap_or_else(|| "berkas".into());
    let dir = a["box_dir"].as_str().filter(|d| !d.trim().is_empty()).map(norm_box_path).unwrap_or_else(|| format!("/work/import/{}", repos::safe_name(&stem)));
    if !valid_box_path(&dir) {
        return Err("box_dir tidak valid (tanpa \"..\").".into());
    }
    wslbox::log_action(ctx.logs_dir.as_deref(), &format!("[laptop 2] salin ke box: {} -> {dir}", hp.display()));
    let n = push_to_box(h, &hp, &dir).await?;
    Ok(ToolOut { text: format!("{n} berkas disalin ke {dir} di dalam box (laptop 2)."), is_error: false, tasks: None })
}

async fn offload_export(st: &AppState, h: &Helper, a: &Value, logs: Option<&Path>) -> Result<ToolOut, String> {
    let ws = st.store.dir("workspace").ok_or("Folder kerja NeVa belum ada.")?;
    let bp = a["box_path"].as_str().unwrap_or("").trim().to_string();
    if bp.is_empty() {
        return Err("box_path kosong.".into());
    }
    let bp = norm_box_path(&bp);
    if !valid_box_path(&bp) {
        return Err("box_path tidak valid (tanpa \"..\").".into());
    }
    let base = bp.trim_end_matches('/').rsplit('/').next().unwrap_or("hasil").to_string();
    let nm = repos::safe_name(a["name"].as_str().filter(|x| !x.trim().is_empty()).unwrap_or(&base));
    let dest = ws.join("hasil-box").join(&nm);
    wslbox::log_action(logs, &format!("[laptop 2] salin dari box: {bp} -> {}", dest.display()));
    let z = lan::call(h.addr, &h.key, reqwest::Method::POST, "/lan/box/export", serde_json::to_vec(&json!({ "path": bp })).map_err(|e| e.to_string())?, Duration::from_secs(1800)).await?;
    let d2 = dest.clone();
    // tujuan dijaga `safe_entry`: berkas tidak bisa keluar dari folder hasil-box/<nama>
    let n = tokio::task::spawn_blocking(move || unzip_to(&z, &d2)).await.map_err(|e| e.to_string())??;
    Ok(ToolOut { text: format!("{n} berkas disalin ke {}", s(&dest)), is_error: false, tasks: None })
}

// ---------------------------------------------------------------- proxy untuk box_api.rs (status, pemasangan, repo)

pub(crate) async fn proxy_status(h: &Helper) -> Result<Value, String> {
    rpc(h, "/lan/box/status", json!({}), 30).await
}

pub(crate) async fn proxy_install(h: &Helper, cfg: &Value) -> Result<(), String> {
    let body = json!({ "base": cfg["base"], "rootfs": cfg["rootfs"], "limitRam": cfg["limitRam"], "ramGb": cfg["ramGb"] });
    rpc(h, "/lan/box/install", body, 30).await.map(|_| ())
}

fn pending() -> &'static Mutex<HashMap<String, (Value, Instant)>> {
    static P: OnceLock<Mutex<HashMap<String, (Value, Instant)>>> = OnceLock::new();
    P.get_or_init(Default::default)
}

/// Laporan pemeriksaan repo yang menunggu keputusan pengguna (token dari laptop 2).
pub(crate) fn pending_report(token: &str) -> Option<Value> {
    let mut g = pending().lock().unwrap();
    g.retain(|_, v| v.1.elapsed() < PENDING_TTL);
    g.get(token).map(|v| v.0.clone())
}

/// Ambil repo di laptop 2 dan pindai. `source`: alamat https, atau jalur folder/zip di LAPTOP UTAMA (dikirim dulu ke box).
/// Mengembalikan (token, laporan).
pub(crate) async fn repo_stage(h: &Helper, source: &str) -> Result<(String, Value), String> {
    let source = source.trim();
    let body = if repos::looks_like_url(source) {
        json!({ "source": source })
    } else {
        let p = PathBuf::from(source);
        if !p.exists() {
            return Err(format!("Tidak ditemukan: {source}"));
        }
        let stem = p.file_stem().map(|x| x.to_string_lossy().into_owned()).unwrap_or_else(|| "repo".into());
        let up = format!("/work/_incoming/up{}", crate::store::uid(""));
        push_to_box(h, &p, &up).await?;
        json!({ "source": format!("box:{up}"), "name": repos::safe_name(&stem), "label": source.chars().take(300).collect::<String>() })
    };
    let v = rpc(h, "/lan/box/repo/stage", body, 1200).await?;
    let token = v["token"].as_str().filter(|t| !t.is_empty()).ok_or("Balasan laptop 2 tidak memuat token.")?.to_string();
    let report = v["report"].clone();
    let mut g = pending().lock().unwrap();
    g.retain(|_, x| x.1.elapsed() < PENDING_TTL);
    g.insert(token.clone(), (report.clone(), Instant::now()));
    Ok((token, report))
}

/// Pindahkan ke /work/repos di laptop 2, lalu catat di registri (laptop utama).
pub(crate) async fn repo_finalize(root: &Path, h: &Helper, token: &str) -> Result<Value, String> {
    let v = rpc(h, "/lan/box/repo/finalize", json!({ "token": token }), 300).await?;
    pending().lock().unwrap().remove(token);
    repos::register(root, v["repo"].clone(), false)
}

pub(crate) async fn repo_discard(h: &Helper, token: &str) {
    pending().lock().unwrap().remove(token);
    let _ = rpc(h, "/lan/box/repo/discard", json!({ "token": token }), 30).await;
}

pub(crate) async fn repo_remove(root: &Path, h: &Helper, id: &str) -> Result<(), String> {
    if !repos::load(root).iter().any(|r| r["id"].as_str() == Some(id)) {
        return Err("Repo tidak ada.".into());
    }
    rpc(h, "/lan/box/repo/remove", json!({ "id": id }), 300).await?;
    repos::unregister(root, id)
}

pub(crate) async fn repo_rescan(root: &Path, h: &Helper, id: &str) -> Result<Value, String> {
    if !repos::load(root).iter().any(|r| r["id"].as_str() == Some(id)) {
        return Err("Repo tidak ada.".into());
    }
    let v = rpc(h, "/lan/box/repo/rescan", json!({ "id": id }), 330).await?;
    repos::register(root, v["repo"].clone(), true)
}

/// Buang berkas berisiko di laptop 2, pindai ulang, lalu perbarui registri. Mengembalikan jumlah berkas yang dibuang.
pub(crate) async fn repo_strip(root: &Path, h: &Helper, id: &str) -> Result<usize, String> {
    if !repos::load(root).iter().any(|r| r["id"].as_str() == Some(id)) {
        return Err("Repo tidak ada.".into());
    }
    let v = rpc(h, "/lan/box/repo/strip", json!({ "id": id }), 450).await?;
    let removed = v["removed"].as_u64().unwrap_or(0) as usize;
    if removed > 0 {
        let r = rpc(h, "/lan/box/repo/rescan", json!({ "id": id }), 330).await?;
        let mut e = r["repo"].clone();
        e["note"] = json!("Berkas berisiko tinggi dibuang oleh pengguna.");
        repos::register(root, e, true)?;
    }
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmpdir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("neva-lanbox-{tag}-{}", crate::store::uid("t")));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn zip_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (n, d) in entries {
            z.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(d).unwrap();
        }
        z.finish().unwrap().into_inner()
    }

    #[test]
    fn jalur_dari_jaringan() {
        for ok in ["a.txt", "a/b.txt", "a/b/", "x/y/z.rs"] {
            assert!(safe_entry(ok), "{ok}");
        }
        for bad in ["", "/etc/passwd", "../a", "a/../b", "a\\b", "C:/x", "a//b", "a/./b", "a\0b"] {
            assert!(!safe_entry(bad), "{bad}");
        }
        assert!(valid_box_path("/work/import/x"));
        for bad in ["", "/", "work/x", "/work/../etc", "/a\\b", "/a\nb"] {
            assert!(!valid_box_path(bad), "{bad:?}");
        }
        assert_eq!(norm_box_path("repos/x"), "/work/repos/x");
        assert_eq!(norm_box_path("/tmp/x"), "/tmp/x");
        assert_eq!(pct("/work/a b&c"), "/work/a%20b%26c");
        assert_eq!(pct("/work/ü"), "/work/%C3%BC");
    }

    #[test]
    fn zip_bolak_balik_dan_batas() {
        let src = tmpdir("src");
        std::fs::create_dir_all(src.join("sub")).unwrap();
        std::fs::create_dir_all(src.join("node_modules/x")).unwrap();
        std::fs::write(src.join("a.txt"), "isi a").unwrap();
        std::fs::write(src.join("sub/b.txt"), "isi b").unwrap();
        std::fs::write(src.join("node_modules/x/n.js"), "x").unwrap();
        let (z, n) = zip_dir(&src, true).unwrap();
        assert_eq!(n, 2);
        let dst = tmpdir("dst");
        assert_eq!(unzip_to(&z, &dst).unwrap(), 2);
        assert_eq!(std::fs::read_to_string(dst.join("sub/b.txt")).unwrap(), "isi b");
        assert!(!dst.join("node_modules").exists());
        // tanpa skip: node_modules ikut
        assert_eq!(zip_dir(&src, false).unwrap().1, 3);
        // batas jumlah berkas dan ukuran
        assert!(zip_lim(&src, true, 1 << 20, 1).is_err());
        assert!(zip_lim(&src, true, 3, 100).is_err());
        assert!(unzip_lim(&z, &tmpdir("lim1"), 1 << 20, 1).is_err());
        assert!(unzip_lim(&z, &tmpdir("lim2"), 6, 100).is_err());
        for d in [src, dst] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    #[test]
    fn zip_jahat_ditolak() {
        let d = tmpdir("jahat");
        for bad in ["../keluar.txt", "/mutlak.txt", "a/../../b.txt", "a\\b.txt"] {
            let z = zip_of(&[(bad, b"x")]);
            assert!(unzip_to(&z, &d.join("t")).is_err(), "{bad}");
        }
        assert!(!d.join("keluar.txt").exists() && !d.parent().unwrap().join("keluar.txt").exists());
        // bom: satu berkas yang isinya melebihi batas
        let z = zip_of(&[("besar.bin", &vec![0u8; 4096])]);
        assert!(unzip_lim(&z, &d.join("b"), 1024, 10).is_err());
        assert!(unzip_to(b"bukan zip", &d.join("c")).is_err());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn host_source_zip_satu_folder_dianggap_akar() {
        let d = tmpdir("hz");
        let z = zip_of(&[("proyek-main/README.md", b"hai"), ("proyek-main/src/m.rs", b"fn main(){}")]);
        let f = d.join("proyek.zip");
        std::fs::write(&f, z).unwrap();
        let (out, n) = zip_host_source(&f).unwrap();
        assert_eq!(n, 2);
        let dst = d.join("hasil");
        unzip_to(&out, &dst).unwrap();
        assert!(dst.join("README.md").is_file() && dst.join("src/m.rs").is_file());
        assert!(zip_host_source(&d.join("tidak-ada")).is_err());
        let _ = std::fs::remove_dir_all(d);
    }
}
