//! Rapikan penyimpanan model.
//!
//! Penyebab utama penyimpanan terus membesar:
//! 1. `ollama create` MENYALIN seluruh GGUF ke `ollama-data/blobs`. Model "di lokasi asli" / hasil unduhan
//!    jadi tersimpan dua kali (mis. 19,7 GB + 19,7 GB). Sekarang blob dibuat sebagai hard link ke berkas asli
//!    (0 byte tambahan bila satu drive), dan salinan lama bisa diganti hard link lewat "Rapikan".
//! 2. Menghapus model di NeVa tidak pernah menghapus model `neva-<id>` (dan varian `neva-ctx<N>-…`) dari Ollama,
//!    jadi blob puluhan GB tertinggal.
//! 3. GGUF unduhan untuk Ollama (`ollama-gguf/`) tidak ikut terhapus saat model dihapus.
//! 4. Sisa lain: folder `_dilepas`, sisa unduhan `.unduhan`, TEMP lama, blob yatim.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use axum::body::Bytes;
use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::config::atomic_write;
use crate::error::ApiError;
use crate::home::{resolve, s};
use crate::registry;
use crate::server::AppState;
use crate::storage;

type Res = Result<Json<Value>, ApiError>;

const LINKS: &str = "neva-links.json";
const MODEL_LAYER: &str = "application/vnd.ollama.image.model";
const DAY: Duration = Duration::from_secs(24 * 3600);
const HOUR: Duration = Duration::from_secs(3600);

// ---------------------------------------------------------------- dasar

pub fn sha256_file(p: &Path) -> std::io::Result<String> {
    let mut f = fs::File::open(p)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 8 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(format!("{:x}", h.finalize()))
}

fn low(p: &Path) -> String {
    s(&resolve(p)).to_lowercase()
}

fn size_of(p: &Path) -> u64 {
    fs::metadata(p).map(|m| m.len()).unwrap_or(0)
}

fn blob_path(data: &Path, hex: &str) -> PathBuf {
    data.join("blobs").join(format!("sha256-{hex}"))
}

/// Peta blob yang berupa hard link: digest → berkas asli.
fn read_links(data: &Path) -> HashMap<String, String> {
    fs::read_to_string(data.join(LINKS)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

fn write_links(data: &Path, m: &HashMap<String, String>) {
    let _ = atomic_write(&data.join(LINKS), &serde_json::to_string_pretty(m).unwrap_or_default());
}

/// Blob ini hard link ke berkas asli yang masih ada → menghapus/menghitungnya tidak mengubah ruang disk.
fn shared(links: &HashMap<String, String>, data: &Path, hex: &str) -> bool {
    links.get(hex).map(|o| Path::new(o).exists() && blob_path(data, hex).exists()).unwrap_or(false)
}

/// Byte blob yang sebenarnya berbagi data dengan berkas asli (dikurangi dari hitungan "Model AI").
pub fn linked_bytes(data: &Path) -> u64 {
    let mut links = read_links(data);
    let before = links.len();
    links.retain(|hex, _| blob_path(data, hex).exists());
    if links.len() != before {
        write_links(data, &links);
    }
    links.iter().filter(|(_, o)| Path::new(o).exists()).map(|(hex, _)| size_of(&blob_path(data, hex))).sum()
}

/// Sebelum `ollama create`: taruh GGUF di folder blob Ollama sebagai hard link, supaya Ollama melihat blob sudah
/// ada dan tidak menyalin ulang. `Ok(true)` = tertaut (atau blob sudah ada), `Ok(false)` = beda drive, Ollama menyalin.
pub fn prelink(data: &Path, gguf: &Path) -> Result<bool, String> {
    let hex = sha256_file(gguf).map_err(|e| e.to_string())?;
    let blob = blob_path(data, &hex);
    if blob.exists() {
        return Ok(true);
    }
    fs::create_dir_all(blob.parent().unwrap_or(data)).map_err(|e| e.to_string())?;
    if relink(gguf, &blob).is_err() {
        return Ok(false);
    }
    let mut l = read_links(data);
    l.insert(hex, s(&resolve(gguf)));
    write_links(data, &l);
    Ok(true)
}

/// Jadikan `blob` hard link ke `orig` (lewat berkas sementara lalu rename, jadi blob lama tidak hilang bila gagal).
fn relink(orig: &Path, blob: &Path) -> Result<(), String> {
    let tmp = PathBuf::from(format!("{}.neva-link", s(blob)));
    let _ = fs::remove_file(&tmp);
    fs::hard_link(orig, &tmp).map_err(|e| format!("hard link gagal ({e}); biasanya karena berkas asli ada di drive lain"))?;
    if let Err(e) = fs::rename(&tmp, blob) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("blob sedang dipakai Ollama ({e})"));
    }
    Ok(())
}

// ---------------------------------------------------------------- manifest Ollama

struct Man {
    path: PathBuf,
    /// "nama:tag" huruf kecil
    name: String,
    /// (digest hex, ukuran, mediaType)
    layers: Vec<(String, u64, String)>,
}

fn read_manifests(data: &Path) -> Vec<Man> {
    let root = data.join("manifests");
    let mut out = Vec::new();
    let mut stack = vec![root.clone()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                stack.push(p);
                continue;
            }
            let Ok(t) = fs::read_to_string(&p) else { continue };
            let Ok(v) = serde_json::from_str::<Value>(&t) else { continue };
            let mut layers = Vec::new();
            for l in v["layers"].as_array().into_iter().flatten().chain(std::iter::once(&v["config"])) {
                if let Some(dg) = l["digest"].as_str() {
                    let hex = dg.trim_start_matches("sha256:").trim_start_matches("sha256-").to_string();
                    layers.push((hex, l["size"].as_u64().unwrap_or(0), l["mediaType"].as_str().unwrap_or("").to_string()));
                }
            }
            let comps: Vec<String> = match p.strip_prefix(&root) {
                Ok(r) => r.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect(),
                Err(_) => continue,
            };
            if comps.len() < 2 {
                continue;
            }
            let n = comps.len();
            let name = format!("{}:{}", comps[n - 2], comps[n - 1]).to_lowercase();
            out.push(Man { path: p, name, layers });
        }
    }
    out
}

/// Nama model buatan NeVa → (konteks varian bila `neva-ctx<N>-…`, nama dasar `neva-<id>`). Model lain → None.
fn parse_neva(name: &str) -> Option<(Option<u64>, String)> {
    let n = name.rsplit_once(':').map(|(a, _)| a).unwrap_or(name).to_lowercase();
    if let Some(rest) = n.strip_prefix("neva-ctx") {
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if !digits.is_empty() {
            if let Some(base) = rest[digits.len()..].strip_prefix('-') {
                if base.starts_with("neva-") {
                    return Some((digits.parse().ok(), base.to_string()));
                }
            }
        }
    }
    if n.starts_with("neva-") {
        return Some((None, n));
    }
    None
}

fn base_for(id: &str) -> String {
    crate::ollama::safe_name(&format!("neva-{id}")).to_lowercase()
}

/// Hapus manifest terpilih lalu blob yang tidak lagi dipakai manifest mana pun. Hasil: (byte bebas, galat).
fn remove_manifests(data: &Path, mans: &[Man], pick: &[usize]) -> (u64, Vec<String>) {
    let mut errs = Vec::new();
    let mut gone: HashSet<usize> = HashSet::new();
    let root = data.join("manifests");
    for &i in pick {
        let m = &mans[i];
        match fs::remove_file(&m.path) {
            Ok(()) => {
                gone.insert(i);
                let mut d = m.path.parent().map(Path::to_path_buf);
                while let Some(dir) = d {
                    if dir == root || fs::remove_dir(&dir).is_err() {
                        break;
                    }
                    d = dir.parent().map(Path::to_path_buf);
                }
            }
            Err(e) => errs.push(format!("{}: {e}", m.name)),
        }
    }
    let keep: HashSet<&str> = mans.iter().enumerate().filter(|(i, _)| !gone.contains(i)).flat_map(|(_, m)| m.layers.iter().map(|l| l.0.as_str())).collect();
    let mut links = read_links(data);
    let mut freed = 0u64;
    let mut seen: HashSet<&str> = HashSet::new();
    for &i in &gone {
        for (hex, _, _) in &mans[i].layers {
            if keep.contains(hex.as_str()) || !seen.insert(hex.as_str()) {
                continue;
            }
            let b = blob_path(data, hex);
            if !b.exists() {
                continue;
            }
            let was_shared = shared(&links, data, hex);
            let sz = size_of(&b);
            match fs::remove_file(&b) {
                Ok(()) => {
                    if !was_shared {
                        freed += sz;
                    }
                    links.remove(hex);
                }
                Err(e) => errs.push(format!("blob {}: {e}", &hex[..hex.len().min(12)])),
            }
        }
    }
    write_links(data, &links);
    (freed, errs)
}

/// Dipanggil saat model dihapus: buang `neva-<id>` dan semua varian konteksnya dari Ollama NeVa.
pub async fn drop_model(app: &AppState, id: &str) -> u64 {
    let settings = app.store.load_settings();
    if app.ollama.loaded_id().as_deref() == Some(id) {
        app.ollama.release(&settings).await;
        tokio::time::sleep(Duration::from_millis(1500)).await;
    }
    let Ok(data) = crate::ollama::data_dir(app) else { return 0 };
    let base = base_for(id);
    tokio::task::spawn_blocking(move || {
        let mans = read_manifests(&data);
        let pick: Vec<usize> = mans.iter().enumerate().filter(|(_, m)| matches!(parse_neva(&m.name), Some((_, b)) if b == base)).map(|(i, _)| i).collect();
        if pick.is_empty() {
            return 0;
        }
        remove_manifests(&data, &mans, &pick).0
    })
    .await
    .unwrap_or(0)
}

/// Berkas GGUF (lapisan model di `ollama-data/blobs`) milik model Ollama NeVa ini: (lokasi, ukuran).
/// Dipakai tombol "Ekstrak" dan pilihan "simpan GGUF" saat menghapus. `None` bila modelnya tidak ada di Ollama NeVa.
pub fn model_blob(app: &AppState, m: &Value) -> Option<(PathBuf, u64)> {
    let data = crate::ollama::data_dir(app).ok()?;
    let id = m["id"].as_str().unwrap_or("");
    let from_ollama = m["source"].as_str() == Some("ollama");
    let want: String = if from_ollama {
        let a = m["apiName"].as_str().unwrap_or("").to_lowercase();
        if a.contains(':') { a } else { format!("{a}:latest") }
    } else {
        format!("{}:latest", base_for(id))
    };
    let base = base_for(id);
    let mans = read_manifests(&data);
    let man = mans
        .iter()
        .find(|x| x.name == want || want.ends_with(&format!("/{}", x.name)))
        .or_else(|| {
            if from_ollama {
                None
            } else {
                mans.iter().find(|x| matches!(parse_neva(&x.name), Some((_, b)) if b == base))
            }
        })?;
    let (hex, size, _) = man.layers.iter().find(|l| l.2 == MODEL_LAYER)?;
    let p = blob_path(&data, hex);
    if !p.exists() {
        return None;
    }
    let on_disk = size_of(&p);
    Some((p, if on_disk > 0 { on_disk } else { *size }))
}

// ---------------------------------------------------------------- pindai

struct Env {
    mdir: PathBuf,
    data: Option<PathBuf>,
    gguf_dir: Option<PathBuf>,
    tmp_dirs: Vec<PathBuf>,
    models: Vec<Value>,
    jobs_busy: bool,
}

fn env(app: &AppState) -> Result<Env, ApiError> {
    let mdir = app.store.dir("models").ok_or_else(|| ApiError::bad("Pilih lokasi penyimpanan dulu."))?;
    let data = crate::ollama::data_dir(app).ok();
    let mut tmp_dirs: Vec<PathBuf> = app.store.dir("tmp").into_iter().collect();
    if let Some(home) = data.as_ref().and_then(|d| d.parent()).map(|p| p.join("ollama-home").join("tmp")) {
        tmp_dirs.push(home);
    }
    let jobs_busy = app.jobs.list().iter().any(|j| !matches!(j["state"].as_str(), Some("ready" | "canceled")));
    Ok(Env { models: registry::list(&mdir), mdir, data, gguf_dir: app.store.dir("ollamaGguf"), tmp_dirs, jobs_busy })
}

fn old_files(dir: &Path, age: Duration) -> Vec<(PathBuf, u64)> {
    let now = SystemTime::now();
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                stack.push(e.path());
            } else if let Ok(m) = e.metadata() {
                let old = age.is_zero() || m.modified().ok().and_then(|t| now.duration_since(t).ok()).map(|a| a >= age).unwrap_or(false);
                if old {
                    out.push((e.path(), m.len()));
                }
            }
        }
    }
    out
}

fn item(key: String, group: &str, title: String, detail: String, bytes: u64, checked: bool) -> Value {
    json!({ "key": key, "group": group, "title": title, "detail": detail, "bytes": bytes, "checked": checked })
}

fn scan(e: &Env) -> Vec<Value> {
    let mut items = Vec::new();
    let ids: HashMap<String, &Value> = e.models.iter().filter(|m| m["source"].as_str() == Some("local")).filter_map(|m| Some((base_for(m["id"].as_str()?), m))).collect();

    if let Some(data) = &e.data {
        let links = read_links(data);
        let mans = read_manifests(data);

        // 1. salinan ganda: blob Ollama = salinan penuh GGUF yang masih ada di tempat lain
        for (base, m) in &ids {
            let Some(man) = mans.iter().find(|x| x.name == format!("{base}:latest")) else { continue };
            let Some((hex, size, _)) = man.layers.iter().find(|l| l.2 == MODEL_LAYER) else { continue };
            let Some(orig) = m["paths"].as_array().and_then(|a| a.first()).and_then(Value::as_str) else { continue };
            let orig = Path::new(orig);
            let blob = blob_path(data, hex);
            if links.contains_key(hex) || !blob.exists() || !orig.exists() || size_of(orig) != *size || low(orig) == low(&blob) {
                continue;
            }
            items.push(item(
                format!("dup:{}", m["id"].as_str().unwrap_or("")),
                "dup",
                format!("{} — salinan ganda di Ollama", m["name"].as_str().unwrap_or(base)),
                format!("Blob Ollama diganti hard link ke {} (isi diperiksa dulu, model tetap jalan).", s(orig)),
                *size,
                true,
            ));
        }

        // 2. model/varian Ollama buatan NeVa yang sudah tidak dipakai
        let mut cand: Vec<(usize, String, String)> = Vec::new();
        for (i, man) in mans.iter().enumerate() {
            let Some((ctx, base)) = parse_neva(&man.name) else { continue };
            match (ids.get(&base), ctx) {
                (None, _) => cand.push((i, man.name.clone(), "model sudah dihapus dari NeVa".into())),
                (Some(m), Some(c)) if Some(c) != m["ctx"].as_u64() => cand.push((i, man.name.clone(), format!("varian konteks {c} lama (sekarang {})", m["ctx"].as_u64().unwrap_or(0)))),
                _ => {}
            }
        }
        let cand_set: HashSet<usize> = cand.iter().map(|c| c.0).collect();
        let keep: HashSet<&str> = mans.iter().enumerate().filter(|(i, _)| !cand_set.contains(i)).flat_map(|(_, m)| m.layers.iter().map(|l| l.0.as_str())).collect();
        let mut seen: HashSet<&str> = HashSet::new();
        for (i, name, why) in &cand {
            let bytes: u64 = mans[*i]
                .layers
                .iter()
                .filter(|l| !keep.contains(l.0.as_str()) && !shared(&links, data, &l.0) && blob_path(data, &l.0).exists())
                .filter(|l| seen.insert(l.0.as_str()))
                .map(|l| l.1)
                .sum();
            items.push(item(format!("om:{name}"), "ollama", format!("Ollama: {name}"), why.clone(), bytes, true));
        }

        // 3. blob yatim (tidak dirujuk manifest mana pun; sisa create yang terputus/hapus yang gagal)
        if !e.jobs_busy {
            let all: HashSet<&str> = mans.iter().flat_map(|m| m.layers.iter().map(|l| l.0.as_str())).collect();
            let mut orphan = 0u64;
            for (p, sz) in old_files(&data.join("blobs"), HOUR) {
                let n = p.file_name().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default();
                let hex = n.trim_start_matches("sha256-").trim_end_matches("-partial");
                if n.starts_with("sha256-") && !all.contains(hex) {
                    orphan += if shared(&links, data, hex) { 0 } else { sz };
                }
            }
            if orphan > 0 {
                items.push(item("orphan-blobs".into(), "ollama", "Blob Ollama yatim".into(), "Potongan model yang tidak dipakai model mana pun.".into(), orphan, true));
            }
        }
    }

    // 4. GGUF unduhan untuk Ollama yang tidak dipakai model mana pun
    if let Some(gdir) = &e.gguf_dir {
        let used: HashSet<String> = e
            .models
            .iter()
            .flat_map(|m| m["paths"].as_array().cloned().unwrap_or_default().into_iter().chain(std::iter::once(m["mmprojPath"].clone())))
            .filter_map(|v| v.as_str().map(|p| low(Path::new(p))))
            .collect();
        let links = e.data.as_ref().map(|d| read_links(d)).unwrap_or_default();
        for (p, sz) in old_files(gdir, Duration::ZERO) {
            let is_gguf = p.extension().map(|x| x.eq_ignore_ascii_case("gguf")).unwrap_or(false);
            if !is_gguf || used.contains(&low(&p)) {
                continue;
            }
            // masih jadi data blob Ollama lewat hard link → menghapusnya tidak membebaskan ruang
            let lp = low(&p);
            if links.values().any(|o| low(Path::new(o)) == lp) {
                continue;
            }
            items.push(item(format!("gguf:{}", s(&p)), "gguf", p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), format!("GGUF untuk Ollama tanpa model: {}", s(&p)), sz, true));
        }
    }

    // 5. folder _dilepas (GGUF yang "dihapus tapi disimpan")
    let rel = e.mdir.join(crate::jobs::RELEASED_DIR);
    let rb = storage::dir_size(&rel);
    if rb > 0 {
        items.push(item("released".into(), "misc", "Folder _dilepas".into(), format!("GGUF dari model yang dilepas dengan pilihan simpan berkas: {}", s(&rel)), rb, false));
    }

    // 6. sisa unduhan (hanya bila tidak ada job yang bisa dilanjutkan)
    if !e.jobs_busy {
        let part = e.mdir.join(".unduhan");
        let pb: u64 = old_files(&part, Duration::ZERO).into_iter().filter(|(p, _)| p.file_name().map(|n| n != "jobs.json").unwrap_or(true)).map(|x| x.1).sum();
        if pb > 0 {
            items.push(item("partial".into(), "misc", "Sisa unduhan".into(), "Berkas setengah jadi dari unduhan yang sudah selesai/dibatalkan.".into(), pb, true));
        }
    }

    // 7. TEMP lebih dari sehari
    let tb: u64 = e.tmp_dirs.iter().flat_map(|d| old_files(d, DAY)).map(|x| x.1).sum();
    if tb > 0 {
        items.push(item("tmp".into(), "misc", "Berkas sementara lama".into(), "Isi TEMP NeVa/Ollama yang lebih dari sehari.".into(), tb, true));
    }
    items
}

// ---------------------------------------------------------------- terapkan

fn apply(e: &Env, keys: &HashSet<String>) -> Value {
    let mut freed = 0u64;
    let mut done: Vec<String> = Vec::new();
    let mut errs: Vec<String> = Vec::new();

    if let Some(data) = &e.data {
        // 1. salinan ganda → hard link
        for m in e.models.iter().filter(|m| keys.contains(&format!("dup:{}", m["id"].as_str().unwrap_or("")))) {
            let name = m["name"].as_str().unwrap_or("model").to_string();
            let base = base_for(m["id"].as_str().unwrap_or(""));
            let mans = read_manifests(data);
            let Some(man) = mans.iter().find(|x| x.name == format!("{base}:latest")) else { continue };
            let Some((hex, size, _)) = man.layers.iter().find(|l| l.2 == MODEL_LAYER).cloned() else { continue };
            let Some(orig) = m["paths"].as_array().and_then(|a| a.first()).and_then(Value::as_str).map(PathBuf::from) else { continue };
            match sha256_file(&orig) {
                Ok(h) if h == hex => match relink(&orig, &blob_path(data, &hex)) {
                    Ok(()) => {
                        let mut l = read_links(data);
                        l.insert(hex.clone(), s(&resolve(&orig)));
                        write_links(data, &l);
                        freed += size;
                        done.push(format!("{name}: salinan Ollama diganti hard link"));
                    }
                    Err(er) => errs.push(format!("{name}: {er}")),
                },
                Ok(_) => errs.push(format!("{name}: isi berkas asli sudah berbeda dari salinan Ollama, dibiarkan")),
                Err(er) => errs.push(format!("{name}: {er}")),
            }
        }

        // 2. model/varian Ollama tak terpakai
        let mans = read_manifests(data);
        let pick: Vec<usize> = mans.iter().enumerate().filter(|(_, m)| keys.contains(&format!("om:{}", m.name))).map(|(i, _)| i).collect();
        if !pick.is_empty() {
            let (f, er) = remove_manifests(data, &mans, &pick);
            freed += f;
            done.push(format!("{} model/varian Ollama dihapus", pick.len() - er.iter().filter(|x| !x.starts_with("blob")).count()));
            errs.extend(er);
        }

        // 3. blob yatim
        if keys.contains("orphan-blobs") && !e.jobs_busy {
            let mans = read_manifests(data);
            let all: HashSet<&str> = mans.iter().flat_map(|m| m.layers.iter().map(|l| l.0.as_str())).collect();
            let mut links = read_links(data);
            let mut n = 0;
            for (p, sz) in old_files(&data.join("blobs"), HOUR) {
                let fname = p.file_name().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default();
                let hex = fname.trim_start_matches("sha256-").trim_end_matches("-partial").to_string();
                if !fname.starts_with("sha256-") || all.contains(hex.as_str()) {
                    continue;
                }
                let sh = shared(&links, data, &hex);
                if fs::remove_file(&p).is_ok() {
                    n += 1;
                    if !sh {
                        freed += sz;
                    }
                    links.remove(&hex);
                }
            }
            write_links(data, &links);
            if n > 0 {
                done.push(format!("{n} blob yatim dihapus"));
            }
        }
    }

    // 4. GGUF tak terpakai
    for k in keys.iter().filter_map(|k| k.strip_prefix("gguf:")) {
        let p = PathBuf::from(k);
        let ok_place = e.gguf_dir.as_ref().map(|g| storage::inside(&p, g)).unwrap_or(false);
        if !ok_place {
            continue;
        }
        let sz = size_of(&p);
        match fs::remove_file(&p) {
            Ok(()) => {
                freed += sz;
                done.push(format!("{} dihapus", p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()));
                if let Some(parent) = p.parent() {
                    if e.gguf_dir.as_deref() != Some(parent) {
                        let _ = fs::remove_dir(parent);
                    }
                }
            }
            Err(er) => errs.push(format!("{}: {er}", s(&p))),
        }
    }

    // 5. _dilepas
    if keys.contains("released") {
        let rel = e.mdir.join(crate::jobs::RELEASED_DIR);
        let sz = storage::dir_size(&rel);
        match fs::remove_dir_all(&rel) {
            Ok(()) => {
                freed += sz;
                done.push("Folder _dilepas dikosongkan".into());
            }
            Err(er) => errs.push(format!("_dilepas: {er}")),
        }
    }

    // 6. sisa unduhan
    if keys.contains("partial") && !e.jobs_busy {
        for (p, sz) in old_files(&e.mdir.join(".unduhan"), Duration::ZERO) {
            if p.file_name().map(|n| n == "jobs.json").unwrap_or(false) {
                continue;
            }
            if fs::remove_file(&p).is_ok() {
                freed += sz;
            }
        }
        done.push("Sisa unduhan dibersihkan".into());
    }

    // 7. TEMP lama (berkas yang sedang dipakai dilewati diam-diam)
    if keys.contains("tmp") {
        for d in &e.tmp_dirs {
            for (p, sz) in old_files(d, DAY) {
                if fs::remove_file(&p).is_ok() {
                    freed += sz;
                }
            }
        }
        done.push("Berkas sementara lama dibersihkan".into());
    }

    json!({ "freed": freed, "done": done, "errors": errs })
}

// ---------------------------------------------------------------- rute

async fn scan_h(State(st): State<AppState>) -> Res {
    let e = env(&st)?;
    let items = tokio::task::spawn_blocking(move || scan(&e)).await?;
    let total: u64 = items.iter().map(|i| i["bytes"].as_u64().unwrap_or(0)).sum();
    Ok(Json(json!({ "items": items, "total": total })))
}

async fn apply_h(State(st): State<AppState>, body: Bytes) -> Res {
    let b: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let keys: HashSet<String> = b["keys"].as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect();
    if keys.is_empty() {
        return Err(ApiError::bad("Tidak ada yang dipilih."));
    }
    let touches_ollama = keys.iter().any(|k| k.starts_with("dup:") || k.starts_with("om:") || k == "orphan-blobs");
    if touches_ollama {
        if !st.runs.active().is_empty() || st.ollama.local_in_use() {
            return Err(ApiError::bad("Model sedang dipakai menjawab. Tunggu jawabannya selesai, lalu coba lagi."));
        }
        // lepas model & hentikan Ollama NeVa supaya blob tidak terkunci (dijalankan lagi otomatis saat dibutuhkan)
        let settings = st.store.load_settings();
        st.ollama.release(&settings).await;
        st.ollama.stop();
        tokio::time::sleep(Duration::from_millis(1500)).await;
    }
    let e = env(&st)?;
    let out = tokio::task::spawn_blocking(move || apply(&e, &keys)).await?;
    Ok(Json(out))
}

pub fn routes() -> Router<AppState> {
    Router::new().route("/api/storage/tidy", get(scan_h).post(apply_h))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nama_neva_dikenali() {
        assert_eq!(parse_neva("neva-qwen3:latest"), Some((None, "neva-qwen3".into())));
        assert_eq!(parse_neva("neva-ctx16384-neva-qwen3:latest"), Some((Some(16384), "neva-qwen3".into())));
        assert_eq!(parse_neva("neva-ctx-model:latest"), Some((None, "neva-ctx-model".into())));
        assert_eq!(parse_neva("llama3:8b"), None);
    }

    #[test]
    fn prelink_menautkan_tanpa_salin() {
        let d = std::env::temp_dir().join(format!("neva-tidy-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        let g = d.join("m.gguf");
        fs::write(&g, b"GGUF-test").unwrap();
        let data = d.join("ollama-data");
        assert!(prelink(&data, &g).unwrap());
        let hex = sha256_file(&g).unwrap();
        assert_eq!(fs::read(blob_path(&data, &hex)).unwrap(), b"GGUF-test");
        assert_eq!(linked_bytes(&data), 9);
        let _ = fs::remove_dir_all(&d);
    }
}
