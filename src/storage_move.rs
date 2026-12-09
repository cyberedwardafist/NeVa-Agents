//! Rencana dan pemindahan lokasi data (port `plan`, `apply`, `currentJob`, `resetKinds` dari `server/storage.js`).
//!
//! Beda dengan versi Node: pemindahan bersifat transaksional. Semua langkah menyalin/mengganti nama dulu;
//! sumber lama baru dihapus SETELAH penunjuk lokasi ditulis dan lokasi baru aktif. Bila ada yang gagal di tengah jalan,
//! semua langkah yang sudah jalan dibatalkan sehingga lokasi lama tetap utuh (tidak pernah setengah-pindah).

use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{json, Value};

use crate::config::atomic_write;
use crate::error::ApiError;
use crate::home::{self, resolve, s, Locations, KINDS};
use crate::server::AppState;
use crate::storage::{self, inside, same};
use crate::store::now_ms;

type Res = Result<Json<Value>, ApiError>;

const ROOT_FILES: [&str; 3] = ["pengaturan.json", ".token", crate::usage::FILE];
const ROOT_KEY: &str = "_root";

fn parse(b: &Bytes) -> Value {
    serde_json::from_slice(b).unwrap_or_else(|_| json!({}))
}

fn fmt(n: u64) -> String {
    let n = n as f64;
    if n >= 1e9 {
        format!("{:.1} GB", n / 1e9)
    } else if n >= 1e6 {
        format!("{:.0} MB", n / 1e6)
    } else {
        format!("{} KB", (n / 1e3).round().max(0.0) as u64)
    }
}

/// Pengenal volume yang menampung `p` (naik sampai folder yang ada). Dipakai untuk "satu disk atau bukan".
fn volume_of(p: &Path) -> Option<String> {
    let mut cur = resolve(p);
    for _ in 0..40 {
        if cur.exists() {
            break;
        }
        match cur.parent() {
            Some(up) => cur = up.to_path_buf(),
            None => break,
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        fs::metadata(&cur).ok().map(|m| m.dev().to_string())
    }
    #[cfg(not(unix))]
    {
        cur.components().next().map(|c| c.as_os_str().to_string_lossy().to_lowercase())
    }
}

fn dir_not_empty(p: &Path) -> bool {
    fs::read_dir(p).map(|mut r| r.next().is_some()).unwrap_or(false)
}

/// Rencana pemindahan (setara `plan` di Node). Murni terhadap `cur`, tidak mengubah apa pun di disk
/// selain memeriksa ukuran dan ruang kosong.
pub fn plan(input: &Value, cur: &Locations) -> Result<Value, String> {
    if !cur.configured {
        return Err("Pilih lokasi penyimpanan dulu.".into());
    }
    let (root, dirs, loc) = storage::plan_locations(input, cur);
    let cur_root = cur.root.clone().unwrap_or_default();
    let mut steps: Vec<Value> = Vec::new();
    let mut warn: Vec<String> = Vec::new();
    // (key tujuan, bytes, apakah satu volume) — dipakai menghitung kebutuhan ruang
    let mut need_rows: Vec<(PathBuf, u64, bool)> = Vec::new();
    let mut total = 0u64;
    let mut copy_bytes = 0u64;

    for k in KINDS.iter() {
        let (Some(from), Some(to)) = (cur.kinds.get(k.key), loc.kinds.get(k.key)) else { continue };
        if same(from, to) {
            continue;
        }
        let bytes = storage::dir_size(from);
        let same_vol = volume_of(from) == volume_of(to);
        let to_exists = to.is_dir() && dir_not_empty(to);
        steps.push(json!({
            "key": k.key, "label": k.label, "from": s(from), "to": s(to), "bytes": bytes,
            "toExists": to_exists, "sameVolume": same_vol,
        }));
        if inside(to, from) || inside(from, to) {
            warn.push(format!("“{}”: folder baru tidak boleh berada di dalam folder lamanya (atau sebaliknya).", k.label));
        }
        total += bytes;
        if !same_vol {
            copy_bytes += bytes;
        }
        need_rows.push((to.clone(), bytes, same_vol));
    }
    if !same(&cur_root, &root) {
        let same_vol = volume_of(&cur_root) == volume_of(&root);
        steps.push(json!({
            "key": ROOT_KEY, "label": "Pengaturan & token", "from": s(&cur_root), "to": s(&root), "bytes": 0,
            "toExists": false, "sameVolume": same_vol, "files": ROOT_FILES,
        }));
        need_rows.push((root.clone(), 0, same_vol));
    }

    // ruang kosong per volume tujuan
    let mut targets: BTreeMap<String, (Option<u64>, u64)> = BTreeMap::new();
    for (to, bytes, same_vol) in &need_rows {
        let di = storage::disk_info(to);
        let at = di["at"].as_str().unwrap_or("").to_string();
        let free = di["free"].as_u64();
        let e = targets.entry(at).or_insert((free, 0));
        if !same_vol {
            e.1 += bytes;
        }
    }
    for (at, (free, need)) in &targets {
        if let Some(f) = free {
            if (*need as f64) > (*f as f64) * 0.98 {
                warn.push(format!("Ruang di {at} tidak cukup: butuh {}, tersedia {}.", fmt(*need), fmt(*f)));
            }
        }
    }
    for st in &steps {
        let to = PathBuf::from(st["to"].as_str().unwrap_or(""));
        let bytes = st["bytes"].as_u64().unwrap_or(0);
        if storage::on_system_drive(&to) && bytes > 2_000_000_000 {
            warn.push(format!(
                "“{}” ({}) akan berada di drive sistem {}.",
                st["label"].as_str().unwrap_or(""),
                fmt(bytes),
                storage::system_drive().unwrap_or_default()
            ));
        }
    }

    let cur_custom: BTreeMap<String, PathBuf> = cur
        .custom
        .keys()
        .filter_map(|k| cur.kinds.get(k).map(|p| (k.clone(), p.clone())))
        .collect();
    let changed = !steps.is_empty() || dirs != cur_custom;
    let dirs_json: serde_json::Map<String, Value> = dirs.iter().map(|(k, v)| (k.clone(), json!(s(v)))).collect();
    Ok(json!({
        "root": s(&root), "dirs": Value::Object(dirs_json), "steps": steps, "warn": warn,
        "totalBytes": total, "copyBytes": copy_bytes, "changed": changed, "locked": cur.locked,
    }))
}

/// Setara `resetKinds`: semua jenis kembali ke bawaan (di dalam folder induk), folder induk tidak berubah.
#[allow(dead_code)]
pub fn reset_kinds(cur: &Locations) -> Value {
    json!({ "root": cur.root.as_ref().map(|r| s(r)), "dirs": {} })
}

// ---------------------------------------------------------------- pekerjaan latar

#[derive(Default)]
pub struct StorageMove {
    job: Mutex<Option<Value>>,
    log: Mutex<Vec<String>>,
    last_emit: Mutex<Option<Instant>>,
}

impl StorageMove {
    /// Pekerjaan sekarang tanpa `log` (untuk `/api/state`, SSE).
    pub fn current(&self) -> Option<Value> {
        self.job.lock().unwrap().clone()
    }

    /// Pekerjaan sekarang beserta `log` (untuk `GET /api/storage/job`, seperti Node).
    pub fn current_with_log(&self) -> Option<Value> {
        let mut j = self.job.lock().unwrap().clone()?;
        j["log"] = json!(self.log.lock().unwrap().clone());
        Some(j)
    }

    pub fn running(&self) -> bool {
        self.job.lock().unwrap().as_ref().map(|j| j["state"].as_str() == Some("running")).unwrap_or(false)
    }

    fn set(&self, f: impl FnOnce(&mut Value)) {
        if let Some(j) = self.job.lock().unwrap().as_mut() {
            f(j);
        }
    }

    fn note(&self, t: &str) {
        let now = chrono::Local::now().format("%H.%M.%S");
        let mut l = self.log.lock().unwrap();
        l.push(format!("{now}  {t}"));
        if l.len() > 200 {
            l.remove(0);
        }
    }

    fn emit(&self, app: &AppState) {
        if let Some(j) = self.current() {
            let _ = app.bus.send(("storage".into(), j));
        }
        *self.last_emit.lock().unwrap() = Some(Instant::now());
    }

    fn tick(&self, app: &AppState, n: u64) {
        self.set(|j| j["done"] = json!(j["done"].as_u64().unwrap_or(0) + n));
        let due = self.last_emit.lock().unwrap().map(|t| t.elapsed() > Duration::from_millis(250)).unwrap_or(true);
        if due {
            self.emit(app);
        }
    }
}

// ---------------------------------------------------------------- operasi berkas (sinkron, dijalankan di thread blocking)

/// Cara membatalkan satu langkah bila langkah berikutnya gagal.
enum Undo {
    /// Folder dipindah dengan ganti nama: kembalikan.
    Rename { from: PathBuf, to: PathBuf },
    /// Berkas/folder yang dibuat oleh salinan (dibatalkan dari yang terakhir dibuat).
    Created(Vec<PathBuf>),
}

/// Yang dihapus setelah semuanya berhasil.
enum Finish {
    Tree(PathBuf),
    File(PathBuf),
}

fn rollback(undo: Vec<Undo>) {
    for u in undo.into_iter().rev() {
        match u {
            Undo::Rename { from, to } => {
                if let Some(p) = from.parent() {
                    let _ = fs::create_dir_all(p);
                }
                let _ = fs::rename(&to, &from);
            }
            Undo::Created(list) => {
                for p in list.into_iter().rev() {
                    if p.is_file() {
                        let _ = fs::remove_file(&p);
                    } else {
                        let _ = fs::remove_dir(&p); // hanya bila kosong
                    }
                }
            }
        }
    }
}

fn copy_file_prog(src: &Path, dst: &Path, tick: &mut dyn FnMut(u64)) -> std::io::Result<()> {
    let want = fs::metadata(src)?.len();
    let mut r = fs::File::open(src)?;
    let mut w = fs::File::create(dst)?;
    let mut buf = vec![0u8; 4 * 1024 * 1024];
    loop {
        let n = r.read(&mut buf)?;
        if n == 0 {
            break;
        }
        w.write_all(&buf[..n])?;
        tick(n as u64);
    }
    w.flush()?;
    drop(w);
    let got = fs::metadata(dst)?.len();
    if got != want {
        return Err(std::io::Error::other(
            format!("Salinan {} tidak utuh ({got} ≠ {want}).", src.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()),
        ));
    }
    if let Ok(t) = fs::metadata(src).and_then(|m| m.modified()) {
        if let Ok(f) = fs::OpenOptions::new().write(true).open(dst) {
            let _ = f.set_modified(t);
        }
    }
    Ok(())
}

/// Salin pohon folder; berkas yang sudah ada di tujuan tidak ditimpa. `created` mencatat apa yang dibuat.
fn copy_merge(src: &Path, dst: &Path, created: &mut Vec<PathBuf>, tick: &mut dyn FnMut(u64)) -> std::io::Result<()> {
    let md = fs::metadata(src)?;
    if md.is_dir() {
        if !dst.exists() {
            fs::create_dir_all(dst)?;
            created.push(dst.to_path_buf());
        }
        for e in fs::read_dir(src)? {
            let e = e?;
            copy_merge(&e.path(), &dst.join(e.file_name()), created, tick)?;
        }
    } else if dst.exists() {
        tick(md.len());
    } else {
        created.push(dst.to_path_buf());
        copy_file_prog(src, dst, tick)?;
    }
    Ok(())
}

/// Pindahkan satu folder: ganti nama bila bisa, selain itu salin + verifikasi. Sumber TIDAK dihapus di sini.
fn move_tree(src: &Path, dst: &Path, undo: &mut Vec<Undo>, finish: &mut Vec<Finish>, tick: &mut dyn FnMut(u64)) -> Result<(), String> {
    if !src.exists() {
        if !dst.exists() {
            fs::create_dir_all(dst).map_err(|e| format!("Tidak bisa membuat folder {}: {e}", dst.display()))?;
            undo.push(Undo::Created(vec![dst.to_path_buf()]));
        }
        return Ok(());
    }
    if let Some(p) = dst.parent() {
        fs::create_dir_all(p).map_err(|e| format!("Tidak bisa membuat folder {}: {e}", p.display()))?;
    }
    if dst.is_dir() && !dir_not_empty(dst) {
        let _ = fs::remove_dir(dst);
    }
    if !dst.exists() {
        let b = storage::dir_size(src);
        if fs::rename(src, dst).is_ok() {
            tick(b);
            undo.push(Undo::Rename { from: src.to_path_buf(), to: dst.to_path_buf() });
            return Ok(());
        }
    }
    let mut created: Vec<PathBuf> = Vec::new();
    if let Err(e) = copy_merge(src, dst, &mut created, tick) {
        rollback(vec![Undo::Created(created)]);
        return Err(e.to_string());
    }
    undo.push(Undo::Created(created));
    finish.push(Finish::Tree(src.to_path_buf()));
    Ok(())
}

fn run_steps(app: &AppState, steps: &[Value], mode: &str, undo: &mut Vec<Undo>, finish: &mut Vec<Finish>) -> Result<(), String> {
    let sm = &app.storage_move;
    let mut tick = |n: u64| sm.tick(app, n);
    for st in steps {
        let key = st["key"].as_str().unwrap_or("").to_string();
        let label = st["label"].as_str().unwrap_or("").to_string();
        let from = PathBuf::from(st["from"].as_str().unwrap_or(""));
        let to = PathBuf::from(st["to"].as_str().unwrap_or(""));
        let set_state = |state: &str| {
            sm.set(|j| {
                if let Some(arr) = j["steps"].as_array_mut() {
                    if let Some(x) = arr.iter_mut().find(|x| x["key"].as_str() == Some(key.as_str())) {
                        x["state"] = json!(state);
                    }
                }
            })
        };
        if mode == "move" {
            set_state("running");
            sm.set(|j| j["current"] = json!(label));
            sm.emit(app);
            sm.note(&format!("Memindahkan {label}: {} → {}", from.display(), to.display()));
            if key == ROOT_KEY {
                if !to.exists() {
                    fs::create_dir_all(&to).map_err(|e| format!("Tidak bisa membuat folder {}: {e}", to.display()))?;
                    undo.push(Undo::Created(vec![to.clone()]));
                }
                for f in ROOT_FILES {
                    let a = from.join(f);
                    if a.is_file() {
                        let b = to.join(f);
                        let existed = b.exists();
                        fs::copy(&a, &b).map_err(|e| format!("Tidak bisa menyalin {f}: {e}"))?;
                        if !existed {
                            undo.push(Undo::Created(vec![b]));
                        }
                        finish.push(Finish::File(a));
                    }
                }
            } else {
                move_tree(&from, &to, undo, finish, &mut tick)?;
            }
            set_state("done");
            sm.emit(app);
        } else {
            if !to.exists() {
                fs::create_dir_all(&to).map_err(|e| format!("Tidak bisa membuat folder {}: {e}", to.display()))?;
            }
            set_state("done");
        }
    }
    if mode != "move" {
        sm.note("Mode “pakai saja”: tidak ada berkas yang dipindah.");
    }
    Ok(())
}

fn remap(p: &str, old: &Path, new: &Path) -> String {
    let rp = resolve(p);
    if inside(&rp, old) {
        if let Ok(rel) = rp.strip_prefix(resolve(old)) {
            return s(&new.join(rel));
        }
    }
    p.to_string()
}

/// Setelah pindah: perbaiki jalur mutlak di pengaturan dan percakapan yang menunjuk folder kerja lama.
fn fix_paths(app: &AppState, old: &Locations, now: &Locations) {
    let (Some(ow), Some(nw)) = (old.kinds.get("workspace"), now.kinds.get("workspace")) else { return };
    let settings = app.store.load_settings();
    if let Some(ws) = settings["workspaces"].as_array() {
        let v: Vec<Value> = ws.iter().filter_map(Value::as_str).map(|w| json!(remap(w, ow, nw))).collect();
        let _ = app.store.save_settings(&json!({ "workspaces": v }));
    }
    if !same(ow, nw) {
        let Some(chats) = now.kinds.get("chats") else { return };
        let Ok(rd) = fs::read_dir(chats) else { return };
        for e in rd.flatten() {
            let f = e.path();
            if f.extension().and_then(|x| x.to_str()) != Some("json") {
                continue;
            }
            let Ok(t) = fs::read_to_string(&f) else { continue };
            let Ok(mut c) = serde_json::from_str::<Value>(t.trim_start_matches('\u{feff}')) else { continue };
            if let Some(cwd) = c["cwd"].as_str() {
                let next = remap(cwd, ow, nw);
                if next != cwd {
                    c["cwd"] = json!(next);
                    let _ = atomic_write(&f, &serde_json::to_string(&c).unwrap_or_default());
                }
            }
        }
    }
}

/// Pesan bila ada pekerjaan yang harus selesai dulu (setara `storageHooks.busy`).
fn busy(app: &AppState) -> Option<&'static str> {
    if !app.runs.active().is_empty() {
        return Some("Ada percakapan yang sedang dijawab. Tunggu selesai atau hentikan dulu.");
    }
    let active = ["queued", "downloading", "verifying", "preparing", "loading"];
    if app.jobs.list().iter().any(|j| j["state"].as_str().map(|st| active.contains(&st)).unwrap_or(false)) {
        return Some("Ada unduhan/pemasangan model yang berjalan. Jeda atau tunggu selesai dulu.");
    }
    if app.graphify.working() {
        return Some("graphify sedang bekerja.");
    }
    if app.voice.installing() {
        return Some("Model suara sedang diunduh.");
    }
    None
}

/// Hentikan semua yang memegang berkas (setara `storageHooks.before`).
async fn before(app: &AppState) {
    app.graphify.cancel();
    app.ollama.stop();
    app.llama.stop().await;
    app.mcp.shutdown().await;
    app.voice.stop_all().await;
}

/// Aktifkan ulang di lokasi baru tanpa memulai ulang aplikasi (setara `storageHooks.after`).
async fn after(app: &AppState) {
    crate::server::vault_init(app);
    crate::jobs::restore(app);
    if let Some(dir) = app.store.dir("mcp") {
        let a = app.clone();
        tokio::spawn(async move { a.mcp.connect_all(&dir).await });
    }
}

/// Terapkan lokasi baru. `mode`: "move" = pindahkan data lama, "use" = hanya tunjuk lokasi baru.
pub async fn apply(app: &AppState, input: &Value, mode: &str) -> Result<Value, ApiError> {
    let cur = app.store.locations();
    if !cur.configured {
        return Err(ApiError::bad("Pilih lokasi penyimpanan dulu."));
    }
    if cur.locked {
        return Err(ApiError::bad("Lokasi dikunci oleh variabel lingkungan NEVA_HOME. Hapus variabel itu untuk bisa mengubahnya dari sini."));
    }
    if app.storage_move.running() {
        return Err(ApiError::bad("Pemindahan lain sedang berjalan."));
    }
    if let Some(b) = busy(app) {
        return Err(ApiError::bad(b));
    }
    let (input2, cur2) = (input.clone(), cur.clone());
    let p = tokio::task::spawn_blocking(move || plan(&input2, &cur2)).await?.map_err(ApiError::bad)?;
    let warns: Vec<&str> = p["warn"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    if let Some(w) = warns.iter().find(|w| w.contains("tidak boleh berada di dalam") || w.contains("tidak cukup")) {
        return Err(ApiError::bad(*w));
    }
    let root = PathBuf::from(p["root"].as_str().unwrap_or(""));
    storage::check_writable(&root).map_err(ApiError::bad)?;
    let mut dirs: BTreeMap<String, PathBuf> = BTreeMap::new();
    for (k, v) in p["dirs"].as_object().into_iter().flatten() {
        if let Some(d) = v.as_str() {
            storage::check_writable(Path::new(d)).map_err(ApiError::bad)?;
            dirs.insert(k.clone(), PathBuf::from(d));
        }
    }
    let dirs_json: serde_json::Map<String, Value> = dirs.iter().map(|(k, v)| (k.clone(), json!(s(v)))).collect();
    let (_, _, mut loc) = storage::plan_locations(&json!({ "root": s(&root), "dirs": Value::Object(dirs_json) }), &cur);

    let steps: Vec<Value> = p["steps"].as_array().cloned().unwrap_or_default();
    let mode = if mode == "use" { "use" } else { "move" };
    let job = json!({
        "id": format!("s_{:x}", now_ms()), "state": "running", "mode": mode,
        "steps": steps.iter().map(|x| json!({ "key": x["key"], "label": x["label"], "state": "queued", "bytes": x["bytes"] })).collect::<Vec<_>>(),
        "total": if mode == "move" { p["totalBytes"].clone() } else { json!(0) },
        "done": 0, "current": null, "error": null, "warnings": [], "started": now_ms(),
    });
    *app.storage_move.job.lock().unwrap() = Some(job);
    app.storage_move.log.lock().unwrap().clear();
    app.storage_move.emit(app);
    let out = app.storage_move.current().unwrap_or(Value::Null);

    let app2 = app.clone();
    let mode_s = mode.to_string();
    tokio::spawn(async move {
        let sm = &app2.storage_move;
        sm.note("Menghentikan model dan server MCP…");
        before(&app2).await;

        let a3 = app2.clone();
        let steps2 = steps.clone();
        let mode2 = mode_s.clone();
        // Fase 1: salin / ganti nama (sumber belum dihapus).
        let phase = tokio::task::spawn_blocking(move || {
            let mut undo: Vec<Undo> = Vec::new();
            let mut finish: Vec<Finish> = Vec::new();
            match run_steps(&a3, &steps2, &mode2, &mut undo, &mut finish) {
                Ok(()) => Ok((undo, finish)),
                Err(e) => {
                    rollback(undo);
                    Err(e)
                }
            }
        })
        .await;
        let (undo, finish) = match phase {
            Ok(Ok(x)) => x,
            Ok(Err(e)) => return fail(&app2, e).await,
            Err(e) => return fail(&app2, e.to_string()).await,
        };

        // Fase 2: tulis penunjuk, aktifkan. Bila gagal, batalkan semua.
        let dirs_for_ptr = dirs.clone();
        let pointer = match home::write_pointer(&root, &dirs_for_ptr) {
            Ok(f) => f,
            Err(e) => {
                tokio::task::spawn_blocking(move || rollback(undo)).await.ok();
                return fail(&app2, e).await;
            }
        };
        loc.pointer_file = Some(pointer);
        let old = cur.clone();
        app2.store.activate(loc.clone());
        app2.store.persist_token();

        // Fase 3: hapus sumber lama (kegagalan hanya jadi peringatan).
        let warns = tokio::task::spawn_blocking(move || {
            let mut w: Vec<String> = Vec::new();
            for f in finish {
                match f {
                    Finish::Tree(p) => {
                        if let Err(e) = fs::remove_dir_all(&p) {
                            w.push(format!("Salinan selesai, tetapi folder lama {} belum bisa dihapus ({e}). Hapus manual bila perlu.", p.display()));
                        }
                    }
                    Finish::File(p) => {
                        let _ = fs::remove_file(p);
                    }
                }
            }
            w
        })
        .await
        .unwrap_or_default();
        if let (Some(or), Some(nr)) = (old.root.as_ref(), loc.root.as_ref()) {
            if !same(or, nr) {
                let _ = fs::remove_dir(or); // folder induk lama dihapus bila sudah kosong
            }
        }
        for w in &warns {
            sm.note(w);
        }
        sm.set(|j| j["warnings"] = json!(warns));

        fix_paths(&app2, &old, &loc);
        after(&app2).await;
        sm.set(|j| {
            j["state"] = json!("done");
            j["current"] = Value::Null;
            j["finished"] = json!(now_ms());
        });
        sm.note("Selesai.");
        sm.emit(&app2);
    });
    Ok(out)
}

async fn fail(app: &AppState, msg: String) {
    let sm = &app.storage_move;
    sm.set(|j| {
        j["state"] = json!("error");
        j["error"] = json!(msg);
    });
    sm.note(&format!("Gagal: {msg}"));
    sm.emit(app);
    // Lokasi lama tetap dipakai (penunjuk belum ditulis); model/MCP dinyalakan lagi.
    after(app).await;
}

// ---------------------------------------------------------------- rute

async fn plan_h(State(st): State<AppState>, body: Bytes) -> Res {
    let input = parse(&body);
    let cur = st.store.locations();
    let p = tokio::task::spawn_blocking(move || plan(&input, &cur)).await?.map_err(ApiError::bad)?;
    Ok(Json(p))
}

async fn apply_h(State(st): State<AppState>, body: Bytes) -> Result<(StatusCode, Json<Value>), ApiError> {
    let b = parse(&body);
    let mode = if b["mode"].as_str() == Some("use") { "use" } else { "move" };
    let job = apply(&st, &b, mode).await?;
    Ok((StatusCode::ACCEPTED, Json(job)))
}

async fn job_h(State(st): State<AppState>) -> Res {
    Ok(Json(st.storage_move.current_with_log().unwrap_or(Value::Null)))
}

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/storage/plan", post(plan_h))
        .route("/api/storage/apply", post(apply_h))
        .route("/api/storage/job", get(job_h))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("neva-sm-{tag}-{}-{}", std::process::id(), now_ms()));
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn base_loc(root: &Path) -> Locations {
        home::build(root, &BTreeMap::new(), home::Meta { source: "pointer", suggested: root.join("sg"), ..Default::default() })
    }

    #[test]
    fn plan_menolak_folder_di_dalam_folder_lama() {
        let root = tmp("a");
        let cur = base_loc(&root);
        let bad = root.join("vault").join("dalam");
        let p = plan(&json!({ "dirs": { "vault": s(&bad) } }), &cur).unwrap();
        let w = p["warn"].as_array().unwrap();
        assert!(w.iter().any(|x| x.as_str().unwrap().contains("tidak boleh berada di dalam")), "{w:?}");
        assert_eq!(p["steps"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn plan_menghitung_langkah_dan_ukuran() {
        let root = tmp("b");
        let cur = base_loc(&root);
        fs::create_dir_all(root.join("vault")).unwrap();
        fs::write(root.join("vault").join("x.md"), "halo dunia").unwrap();
        let target = tmp("bt").join("VaultBaru");
        let p = plan(&json!({ "dirs": { "vault": s(&target) } }), &cur).unwrap();
        let keys: Vec<&str> = p["steps"].as_array().unwrap().iter().map(|x| x["key"].as_str().unwrap()).collect();
        assert_eq!(keys, vec!["vault"]);
        assert_eq!(p["steps"][0]["bytes"].as_u64().unwrap(), 10);
        assert_eq!(p["changed"], json!(true));
        // lokasi sama dengan sekarang: tidak ada perubahan
        let same_p = plan(&json!({}), &cur).unwrap();
        assert_eq!(same_p["changed"], json!(false));
    }

    #[test]
    fn plan_ditolak_bila_belum_dikonfigurasi() {
        let cur = Locations { configured: false, ..Default::default() };
        assert_eq!(plan(&json!({}), &cur).unwrap_err(), "Pilih lokasi penyimpanan dulu.");
    }

    #[test]
    fn move_tree_gagal_membatalkan_salinan() {
        let src = tmp("c");
        fs::write(src.join("a.txt"), "aaa").unwrap();
        fs::create_dir_all(src.join("sub")).unwrap();
        fs::write(src.join("sub").join("b.txt"), "bbb").unwrap();
        let dst = tmp("cd");
        // tujuan sudah berisi sesuatu → jalur salin; a.txt dibuat di tujuan
        fs::write(dst.join("ada.txt"), "x").unwrap();
        let mut created = Vec::new();
        let mut n = 0u64;
        copy_merge(&src, &dst, &mut created, &mut |x| n += x).unwrap();
        assert_eq!(n, 6);
        assert!(dst.join("sub").join("b.txt").exists());
        rollback(vec![Undo::Created(created)]);
        assert!(!dst.join("a.txt").exists() && !dst.join("sub").exists());
        assert!(dst.join("ada.txt").exists(), "berkas milik pengguna tidak boleh ikut terhapus");
        assert!(src.join("a.txt").exists());
    }

    #[test]
    fn remap_memindahkan_jalur_kerja() {
        let old = PathBuf::from("/data/lama/workspace");
        let new = PathBuf::from("/data/baru/workspace");
        // bandingkan sebagai jalur (pemisah `/` vs `\` berbeda per OS)
        assert_eq!(PathBuf::from(remap("/data/lama/workspace/proyek", &old, &new)), new.join("proyek"));
        assert_eq!(remap("/lain/proyek", &old, &new), "/lain/proyek");
    }
}
