//! Rombak saat naik versi: jalan SEKALI tiap versi baru, sebelum mesin apa pun dinyalakan.
//!
//! Aturan:
//! - Hanya menyentuh hal yang dibuat NeVa dan bisa dibuat ulang (mesin lama, sisa unduhan, cache, venv putus).
//! - Data pengguna (chat, vault, model, suara rekaman, skill, pengaturan) tidak pernah dihapus.
//! - Berkas data yang rusak (JSON tidak bisa dibaca) DIPINDAHKAN ke `<data>/rusak/<waktu>/`, bukan dibuang.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, SystemTime};

use serde_json::{json, Value};

use crate::config::{atomic_write, Store};
use crate::storage::{dir_size, inside};
use crate::store::now_ms;

const MARKER: &str = ".neva-versi";
/// Contoh suara F5 yang dibuat sebelum versi ini berisi desis (arsitektur model salah).
const VOICE_FIX: (u32, u32, u32) = (2, 5, 5);

static LOCK: OnceLock<fs::File> = OnceLock::new();
static REPORT: OnceLock<Value> = OnceLock::new();

/// Ringkasan rombak pada sesi ini (null bila tidak ada yang dikerjakan).
pub fn report() -> Value {
    REPORT.get().cloned().unwrap_or(Value::Null)
}

#[derive(Default)]
pub struct Dirs {
    pub root: PathBuf,
    pub engine: PathBuf,
    pub models: PathBuf,
    pub chats: PathBuf,
    pub voice: PathBuf,
    pub cache: PathBuf,
    /// Hanya diisi bila folder TEMP memakai lokasi bawaan (folder pilihan pengguna tidak disentuh).
    pub tmp: Option<PathBuf>,
    pub logs: PathBuf,
    /// llama-server yang diisi manual di Pengaturan: foldernya tidak boleh dihapus.
    pub manual_llama: String,
}

#[derive(Default)]
pub struct Report {
    pub freed: u64,
    pub done: Vec<String>,
    /// Komponen yang lingkungannya putus sehingga layar kelengkapan perlu muncul lagi.
    pub repair: Vec<String>,
}

fn dirs_of(st: &Store) -> Option<Dirs> {
    let loc = st.locations();
    let custom_tmp = loc.custom.get("tmp").copied().unwrap_or(false);
    Some(Dirs {
        root: st.root()?,
        engine: st.dir("engine")?,
        models: st.dir("models")?,
        chats: st.dir("chats")?,
        voice: st.dir("voice")?,
        cache: st.dir("cache")?,
        tmp: if custom_tmp { None } else { st.dir("tmp") },
        logs: st.dir("logs")?,
        manual_llama: String::new(),
    })
}

fn ver(v: &str) -> (u32, u32, u32) {
    let mut it = v.trim().trim_start_matches('v').split(['.', '-']).map(|x| x.parse().unwrap_or(0));
    (it.next().unwrap_or(0), it.next().unwrap_or(0), it.next().unwrap_or(0))
}

/// Pemasangan yang benar-benar baru tidak perlu dirombak: tandai langsung dengan versi sekarang.
pub fn mark_fresh(st: &Store, version: &str) {
    if let Some(root) = st.root() {
        if !root.join("pengaturan.json").exists() {
            let _ = atomic_write(&root.join(MARKER), version);
        }
    }
}

/// Dipanggil saat server mulai. Proses NeVa kedua (kunci sudah dipegang) tidak merombak apa pun.
pub fn run(st: &Store, version: &str) {
    let Some(mut d) = dirs_of(st) else { return };
    let Ok(f) = fs::OpenOptions::new().create(true).truncate(false).write(true).open(d.root.join(".neva-kunci")) else { return };
    if fs2::FileExt::try_lock_exclusive(&f).is_err() {
        return;
    }
    let _ = LOCK.set(f);
    let marker = d.root.join(MARKER);
    let prev = fs::read_to_string(&marker).unwrap_or_default().trim().to_string();
    if prev == version {
        return;
    }
    // berkas rusak dulu, baru pengaturan boleh dibaca
    let mut r = Report::default();
    quarantine_broken(&d, &mut r);
    let settings = st.load_settings();
    d.manual_llama = settings["engine"]["llamaServerPath"].as_str().unwrap_or("").to_string();
    let preset = settings["voice"]["tts"]["f5"]["preset"].as_str().unwrap_or("indof5").to_string();
    rebuild(&d, &prev, &preset, &mut r);

    if !r.repair.is_empty() {
        let _ = st.save_settings(&json!({ "provision": { "done": false } }));
    }
    let _ = atomic_write(&marker, version);
    if r.done.is_empty() {
        return;
    }
    let _ = fs::create_dir_all(&d.logs);
    let text = format!("NeVa {} -> {version}\nRuang dibebaskan: {} MB\n- {}\n", if prev.is_empty() { "versi lama" } else { &prev }, r.freed >> 20, r.done.join("\n- "));
    let _ = fs::write(d.logs.join("rombak-versi.log"), text);
    let _ = REPORT.set(json!({ "from": prev, "to": version, "freed": r.freed, "done": r.done, "repair": r.repair }));
}

fn rebuild(d: &Dirs, prev: &str, preset: &str, r: &mut Report) {
    old_llama(d, r);
    old_ollama(d, r);
    leftovers(d, r);
    broken_venvs(d, r);
    if preset == "indof5" && ver(prev) < VOICE_FIX {
        noisy_samples(d, r);
    }
}

// ---------------------------------------------------------------- data rusak

fn json_ok(p: &Path, valid: fn(&Value) -> bool) -> bool {
    match fs::read(p) {
        Ok(b) => {
            let b = b.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&b);
            serde_json::from_slice::<Value>(b).map(|v| valid(&v)).unwrap_or(false)
        }
        // tidak ada / tidak bisa dibuka (izin, antivirus) bukan berarti rusak
        Err(_) => true,
    }
}

fn quarantine_broken(d: &Dirs, r: &mut Report) {
    let obj: fn(&Value) -> bool = Value::is_object;
    let registry: fn(&Value) -> bool = |v| v["models"].is_array();
    let any: fn(&Value) -> bool = |v| v.is_object() || v.is_array();
    let mut list: Vec<(PathBuf, fn(&Value) -> bool)> = vec![
        (d.root.join("pengaturan.json"), obj),
        (d.models.join("registry.json"), registry),
        (d.models.join(".unduhan").join("jobs.json"), any),
        (d.models.join("ollama-data").join("neva-links.json"), obj),
        (d.engine.join("current.json"), obj),
        (d.engine.join("ollama.json"), obj),
    ];
    for e in fs::read_dir(&d.chats).into_iter().flatten().flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        if n.starts_with("c_") && n.ends_with(".json") {
            list.push((e.path(), obj));
        }
    }
    let box_dir = d.root.join("rusak").join(now_ms().to_string());
    for (p, valid) in list {
        if !p.is_file() || json_ok(&p, valid) {
            continue;
        }
        let Some(name) = p.file_name() else { continue };
        let _ = fs::create_dir_all(&box_dir);
        let to = box_dir.join(name);
        if fs::rename(&p, &to).is_ok() || (fs::copy(&p, &to).is_ok() && fs::remove_file(&p).is_ok()) {
            r.done.push(format!("Berkas rusak {} dipindah ke {}", name.to_string_lossy(), box_dir.display()));
        }
    }
}

// ---------------------------------------------------------------- mesin lama

fn subdirs(p: &Path) -> Vec<(String, PathBuf)> {
    fs::read_dir(p)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
        .map(|e| (e.file_name().to_string_lossy().into_owned(), e.path()))
        .collect()
}

/// Binary yang ditunjuk berkas info mesin, hanya bila benar-benar ada.
fn current_bin(info: &Path) -> Option<PathBuf> {
    let v: Value = serde_json::from_str(fs::read_to_string(info).ok()?.trim_start_matches('\u{feff}')).ok()?;
    v["bin"].as_str().map(PathBuf::from).filter(|p| p.exists())
}

fn remove_tree(p: &Path, what: String, r: &mut Report) {
    if !p.exists() {
        return;
    }
    let before = dir_size(p);
    let ok = fs::remove_dir_all(p).is_ok();
    let freed = before.saturating_sub(if ok { 0 } else { dir_size(p) });
    r.freed += freed;
    if ok {
        r.done.push(format!("{what} ({} MB)", freed >> 20));
    }
}

fn llama_bin_in(dir: &Path) -> Option<PathBuf> {
    crate::engine::walk_find(dir, crate::engine::BIN, 0)
}

/// `<engine>/b1234` menumpuk tiap kali llama.cpp diperbarui.
fn old_llama(d: &Dirs, r: &mut Report) {
    let mut builds: Vec<(u64, PathBuf)> = subdirs(&d.engine)
        .into_iter()
        .filter_map(|(n, p)| {
            let num = n.strip_prefix('b').filter(|x| x.len() >= 3 && x.bytes().all(|c| c.is_ascii_digit()))?;
            // hanya folder yang memang berisi llama.cpp
            let ours = fs::read_dir(&p).ok()?.flatten().any(|e| {
                let f = e.file_name().to_string_lossy().to_lowercase();
                f.starts_with("llama") || f.starts_with("ggml") || f == "build"
            });
            ours.then(|| (num.parse().unwrap_or(0), p))
        })
        .collect();
    if builds.is_empty() {
        return;
    }
    builds.sort_by_key(|b| std::cmp::Reverse(b.0));
    let info = d.engine.join("current.json");
    let keep = match current_bin(&info) {
        Some(b) => Some(b),
        None => {
            // penunjuk putus (mis. folder dipindah): arahkan ke build terbaru yang utuh
            let found = builds.iter().find_map(|(n, p)| llama_bin_in(p).map(|b| (*n, b)));
            if let Some((n, b)) = &found {
                let v = json!({ "tag": format!("b{n}"), "bin": crate::home::s(b), "installedAt": now_ms() });
                let _ = atomic_write(&info, &v.to_string());
                r.done.push(format!("Penunjuk llama.cpp diperbaiki ke b{n}"));
            }
            found.map(|x| x.1)
        }
    };
    // tidak ada satu pun yang utuh: jangan hapus apa-apa
    let Some(keep) = keep else { return };
    for (n, p) in builds {
        let manual = !d.manual_llama.is_empty() && inside(Path::new(&d.manual_llama), &p);
        if inside(&keep, &p) || manual {
            continue;
        }
        remove_tree(&p, format!("llama.cpp lama b{n} dihapus"), r);
    }
}

/// `<engine>/ollama/v0.x.y` menumpuk tiap kali Ollama diperbarui (beberapa GB per versi).
fn old_ollama(d: &Dirs, r: &mut Report) {
    let mut vers: Vec<(String, PathBuf)> = subdirs(&d.engine.join("ollama"))
        .into_iter()
        .filter(|(n, _)| n.strip_prefix('v').is_some_and(|x| x.starts_with(|c: char| c.is_ascii_digit())))
        .collect();
    if vers.is_empty() {
        return;
    }
    vers.sort_by_key(|v| std::cmp::Reverse(ver(&v.0)));
    let keep = current_bin(&d.engine.join("ollama.json")).or_else(|| {
        vers.iter().find_map(|(tag, p)| {
            let info = crate::ollama::finish_install(&d.engine, tag, p).ok()?;
            r.done.push(format!("Penunjuk Ollama diperbaiki ke {tag}"));
            info["bin"].as_str().map(PathBuf::from)
        })
    });
    let Some(keep) = keep else { return };
    for (tag, p) in vers {
        if !inside(&keep, &p) {
            remove_tree(&p, format!("Ollama lama {tag} dihapus"), r);
        }
    }
}

// ---------------------------------------------------------------- sisa & cache

fn leftovers(d: &Dirs, r: &mut Report) {
    for n in ["_unduh", ".unduhan-python", ".unduhan-node", ".unduhan-uv", ".unduhan-git"] {
        remove_tree(&d.engine.join(n), format!("Sisa unduhan {n} dibersihkan"), r);
    }
    remove_tree(&d.engine.join("comfyui").join(".unduhan"), "Sisa unduhan ComfyUI dibersihkan".into(), r);
    remove_tree(&d.cache.join("pip"), "Cache pip dibersihkan".into(), r);
    hf_junk(&d.cache.join("huggingface"), 0, r);
    if let Some(tmp) = &d.tmp {
        let n = old_tmp(tmp, r);
        if n > 0 {
            r.done.push(format!("{n} berkas sementara lama dihapus"));
        }
    }
}

/// Unduhan Hugging Face yang tidak selesai dan folder karantina. `.neva-part` dibiarkan (bisa dilanjutkan).
fn hf_junk(dir: &Path, depth: u8, r: &mut Report) {
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        let Ok(t) = e.file_type() else { continue };
        if t.is_dir() {
            if n.contains(".rusak-") {
                remove_tree(&e.path(), format!("Model cache rusak {n} dihapus"), r);
            } else if depth < 4 {
                hf_junk(&e.path(), depth + 1, r);
            }
        } else if n.ends_with(".incomplete") {
            let size = e.metadata().map(|m| m.len()).unwrap_or(0);
            if fs::remove_file(e.path()).is_ok() {
                r.freed += size;
                r.done.push(format!("Unduhan model setengah jadi dihapus ({} MB)", size >> 20));
            }
        }
    }
}

fn old_tmp(dir: &Path, r: &mut Report) -> usize {
    let mut n = 0;
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let Ok(t) = e.file_type() else { continue };
        if t.is_dir() {
            n += old_tmp(&e.path(), r);
            let _ = fs::remove_dir(e.path()); // hanya berhasil bila sudah kosong
        } else if let Ok(m) = e.metadata() {
            let old = m.modified().ok().and_then(|x| SystemTime::now().duration_since(x).ok()).is_some_and(|a| a > Duration::from_secs(86_400));
            if old && fs::remove_file(e.path()).is_ok() {
                r.freed += m.len();
                n += 1;
            }
        }
    }
    n
}

// ---------------------------------------------------------------- lingkungan Python

/// venv yang tidak mungkin jalan lagi: Python-nya hilang (folder dipindah, Python dicopot, pembuatan terputus).
/// Diperiksa dari berkas saja, tanpa menjalankan proses, supaya antivirus yang lambat tidak membuat salah vonis.
pub fn venv_broken(venv: &Path) -> bool {
    if !venv.is_dir() {
        return false;
    }
    let exe = if cfg!(windows) { venv.join("Scripts").join("python.exe") } else { venv.join("bin").join("python") };
    if !exe.exists() {
        return true;
    }
    let Ok(cfg) = fs::read_to_string(venv.join("pyvenv.cfg")) else { return !venv.join("pyvenv.cfg").exists() };
    let home = cfg.lines().find_map(|l| l.split_once('=').filter(|(k, _)| k.trim() == "home").map(|(_, v)| v.trim().to_string()));
    match home {
        Some(h) => {
            let names: &[&str] = if cfg!(windows) { &["python.exe"] } else { &["python3", "python"] };
            !names.iter().any(|n| Path::new(&h).join(n).exists())
        }
        None => false,
    }
}

fn broken_venvs(d: &Dirs, r: &mut Report) {
    let comfy = d.engine.join("comfyui");
    let list = [
        ("suara", "Suara", d.voice.join("venv"), Some(d.voice.join(".f5-ok"))),
        ("comfyui", "ComfyUI", comfy.join("venv"), Some(comfy.join(".siap"))),
        ("graphify", "graphify", d.engine.join("graphify-venv"), None),
    ];
    for (id, label, venv, mark) in list {
        if !venv_broken(&venv) {
            continue;
        }
        remove_tree(&venv, format!("Lingkungan Python {label} yang putus dihapus, akan dibuat ulang"), r);
        if let Some(m) = mark {
            let _ = fs::remove_file(m);
            r.repair.push(id.into());
        }
    }
}

/// Contoh suara lama (desis). Rekaman asli `ref.wav` tidak disentuh; contoh bisa dibuat ulang.
fn noisy_samples(d: &Dirs, r: &mut Report) {
    let n = subdirs(&d.voice.join("referensi")).iter().filter(|(_, p)| fs::remove_file(p.join("contoh.wav")).is_ok()).count();
    if n > 0 {
        r.done.push(format!("{n} contoh suara lama yang berdesis dihapus (rekaman aslimu tetap ada)"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(p: &Path, t: &str) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, t).unwrap();
    }

    fn layout(name: &str) -> (PathBuf, Dirs) {
        let root = std::env::temp_dir().join(format!("neva-rombak-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let d = Dirs {
            root: root.clone(),
            engine: root.join("engine"),
            models: root.join("models"),
            chats: root.join("chats"),
            voice: root.join("suara"),
            cache: root.join("cache"),
            tmp: None,
            logs: root.join("log"),
            manual_llama: String::new(),
        };
        (root, d)
    }

    #[test]
    fn mesin_lama_dihapus_yang_dipakai_tetap() {
        let (root, d) = layout("mesin");
        let bin = crate::engine::BIN;
        for b in ["b100", "b200", "b300"] {
            put(&d.engine.join(b).join(bin), "x");
        }
        put(&d.engine.join("current.json"), &json!({ "bin": crate::home::s(&d.engine.join("b200").join(bin)) }).to_string());
        put(&d.engine.join("b999").join("catatan.txt"), "bukan llama");
        put(&d.engine.join("node").join("node.exe"), "x");
        put(&d.engine.join("_unduh").join("a.zip"), "x");
        let mut r = Report::default();
        rebuild(&d, "2.5.4", "indof5", &mut r);
        assert!(d.engine.join("b200").exists());
        assert!(!d.engine.join("b100").exists() && !d.engine.join("b300").exists() && !d.engine.join("_unduh").exists());
        assert!(d.engine.join("b999").exists() && d.engine.join("node").exists());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn penunjuk_putus_diarahkan_ke_build_terbaru() {
        let (root, d) = layout("putus");
        for b in ["b100", "b200"] {
            put(&d.engine.join(b).join(crate::engine::BIN), "x");
        }
        put(&d.engine.join("current.json"), r#"{"bin":"/tidak/ada"}"#);
        rebuild(&d, "2.5.4", "indof5", &mut Report::default());
        assert!(d.engine.join("b200").exists() && !d.engine.join("b100").exists());
        assert!(current_bin(&d.engine.join("current.json")).is_some());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn hanya_data_rusak_yang_dipindah() {
        let (root, d) = layout("rusak");
        put(&d.chats.join("c_baik.json"), r#"{"id":"c_baik","messages":[]}"#);
        put(&d.chats.join("c_rusak.json"), "{\"id\":");
        put(&d.models.join("registry.json"), "\0\0\0");
        put(&d.root.join("pengaturan.json"), "\u{feff}{\"a\":1}");
        let mut r = Report::default();
        quarantine_broken(&d, &mut r);
        assert!(d.chats.join("c_baik.json").exists() && d.root.join("pengaturan.json").exists());
        assert!(!d.chats.join("c_rusak.json").exists() && !d.models.join("registry.json").exists());
        assert_eq!(subdirs(&d.root.join("rusak")).iter().map(|(_, p)| fs::read_dir(p).unwrap().count()).sum::<usize>(), 2);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn venv_putus_dan_contoh_suara() {
        let (root, d) = layout("venv");
        put(&d.voice.join("venv").join("pyvenv.cfg"), "home = /tidak/ada\n");
        put(&d.voice.join(".f5-ok"), "x");
        put(&d.voice.join("referensi").join("v1").join("ref.wav"), "asli");
        put(&d.voice.join("referensi").join("v1").join("contoh.wav"), "desis");
        let mut r = Report::default();
        rebuild(&d, "", "indof5", &mut r);
        assert_eq!(r.repair, vec!["suara".to_string()]);
        assert!(!d.voice.join("venv").exists() && !d.voice.join(".f5-ok").exists());
        assert!(d.voice.join("referensi/v1/ref.wav").exists() && !d.voice.join("referensi/v1/contoh.wav").exists());
        // sudah 2.5.5: contoh baru tidak dihapus lagi
        put(&d.voice.join("referensi").join("v1").join("contoh.wav"), "baru");
        rebuild(&d, "2.5.5", "indof5", &mut Report::default());
        assert!(d.voice.join("referensi/v1/contoh.wav").exists());
        let _ = fs::remove_dir_all(root);
    }
}
