//! Pilihan lokasi penyimpanan (port bagian pertama dari `server/storage.js`):
//! describe, setup pertama, info disk, pengecekan folder. Rencana/pemindahan data menyusul di fase berikutnya.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

use crate::home::{self, resolve, s, Kind, Locations, Meta, KINDS};

const CASE_INSENSITIVE: bool = cfg!(any(target_os = "windows", target_os = "macos"));

fn lower(p: &Path) -> PathBuf {
    if CASE_INSENSITIVE {
        PathBuf::from(s(p).to_lowercase())
    } else {
        p.to_path_buf()
    }
}

pub fn same(a: &Path, b: &Path) -> bool {
    lower(&resolve(a)) == lower(&resolve(b))
}

/// `child` berada di dalam (atau sama dengan) `parent`.
pub fn inside(child: &Path, parent: &Path) -> bool {
    lower(&resolve(child)).starts_with(lower(&resolve(parent)))
}

pub fn system_drive() -> Option<String> {
    if cfg!(windows) {
        Some(std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into()).to_uppercase())
    } else {
        None
    }
}

pub fn on_system_drive(p: &Path) -> bool {
    match system_drive() {
        Some(d) => s(&resolve(p)).chars().take(2).collect::<String>().to_uppercase() == d,
        None => false,
    }
}

/// Ruang kosong di volume yang menampung `p` (naik sampai folder yang ada).
pub fn disk_info(p: &Path) -> Value {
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
    let free = fs2::available_space(&cur).ok();
    let size = fs2::total_space(&cur).ok();
    json!({ "free": free, "size": size, "at": s(&cur) })
}

pub fn disk_free(dir: &Path) -> Option<u64> {
    let _ = fs::create_dir_all(dir);
    fs2::available_space(dir).ok()
}

pub fn dir_size(dir: &Path) -> u64 {
    let mut total = 0u64;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                stack.push(e.path());
            } else if ft.is_file() {
                if let Ok(m) = e.metadata() {
                    total += m.len();
                }
            }
        }
    }
    total
}

/// Pastikan folder bisa dibuat dan ditulis.
pub fn check_writable(dir: &Path) -> Result<PathBuf, String> {
    if dir.as_os_str().is_empty() || s(dir).trim().is_empty() {
        return Err("Folder belum dipilih.".into());
    }
    let abs = resolve(dir);
    if abs.parent().is_none() {
        return Err("Pilih sebuah folder, bukan akar drive. Buat folder baru, mis. NeVaData.".into());
    }
    fs::create_dir_all(&abs).map_err(|e| format!("Tidak bisa membuat folder {}: {e}", abs.display()))?;
    let probe = abs.join(format!(".neva-tes-{}", std::process::id()));
    fs::write(&probe, "ok").map_err(|e| format!("Folder {} tidak bisa ditulis: {e}", abs.display()))?;
    let _ = fs::remove_file(&probe);
    Ok(abs)
}

fn clean(v: Option<&Value>) -> Option<PathBuf> {
    let t = v?.as_str()?.trim();
    if t.is_empty() {
        None
    } else {
        Some(resolve(t))
    }
}

/// Normalisasi masukan {root, dirs} -> lokasi lengkap. dirs[k] kosong/null = ikut folder induk.
pub fn plan_locations(input: &Value, cur: &Locations) -> (PathBuf, BTreeMap<String, PathBuf>, Locations) {
    let root = clean(input.get("root"))
        .or_else(|| cur.root.clone())
        .unwrap_or_else(|| cur.suggested.clone());

    // sumber pilihan per jenis: input.dirs bila ada, selain itu pilihan khusus yang sedang aktif
    let src: Map<String, Value> = match input.get("dirs") {
        Some(Value::Object(o)) => o.clone(),
        Some(Value::Null) | None => {
            let mut m = Map::new();
            if cur.configured {
                for k in cur.custom.keys() {
                    if let Some(p) = cur.kinds.get(k) {
                        m.insert(k.clone(), Value::String(s(p)));
                    }
                }
            }
            m
        }
        Some(_) => Map::new(),
    };

    let mut dirs: BTreeMap<String, PathBuf> = BTreeMap::new();
    for k in KINDS.iter() {
        if let Some(v) = clean(src.get(k.key)) {
            dirs.insert(k.key.to_string(), v);
        }
    }
    // pilihan yang sama dengan bawaannya tidak perlu disimpan sebagai pilihan khusus
    for k in KINDS.iter() {
        if let Some(v) = dirs.get(k.key) {
            if same(v, &root.join(k.sub)) {
                dirs.remove(k.key);
            }
        }
    }
    let loc = home::build(
        &root,
        &dirs,
        Meta { source: "pointer", suggested: cur.suggested.clone(), ..Default::default() },
    );
    (root, dirs, loc)
}

pub fn describe(loc: &Locations) -> Value {
    let kinds: Vec<Value> = KINDS
        .iter()
        .map(|k: &Kind| {
            json!({
                "key": k.key, "sub": k.sub, "label": k.label, "desc": k.desc,
                "path": loc.kinds.get(k.key).map(|p| s(p)),
                "custom": loc.custom.get(k.key).copied().unwrap_or(false),
                "defaultPath": loc.root.as_ref().map(|r| s(&r.join(k.sub))),
            })
        })
        .collect();
    json!({
        "configured": loc.configured,
        "root": loc.root.as_ref().map(|r| s(r)),
        "source": loc.source,
        "locked": loc.locked,
        "legacy": loc.legacy.as_ref().map(|(f, t)| json!({ "from": s(f), "to": s(t) })),
        "suggested": s(&loc.suggested),
        "appRoot": s(&loc.app_root),
        "pointerFile": loc.pointer_file.as_ref().map(|p| s(p)),
        "systemDrive": system_drive(),
        "kinds": kinds,
    })
}

pub fn setup_info(loc: &Locations, roots: &[Value]) -> Value {
    let mut out = match describe(loc) {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    let drives: Vec<Value> = roots
        .iter()
        .filter(|r| r.get("kind").and_then(Value::as_str) == Some("drive"))
        .map(|r| {
            let path = r.get("path").and_then(Value::as_str).unwrap_or_default();
            let mut m = match disk_info(Path::new(path)) {
                Value::Object(m) => m,
                _ => Map::new(),
            };
            m.insert("name".into(), r.get("name").cloned().unwrap_or(Value::Null));
            m.insert("path".into(), Value::String(path.to_string()));
            let system = if cfg!(windows) { on_system_drive(Path::new(path)) } else { path == "/" };
            m.insert("system".into(), Value::Bool(system));
            Value::Object(m)
        })
        .collect();
    out.insert("drives".into(), Value::Array(drives));
    out.insert("suggestedFree".into(), disk_info(&loc.suggested));
    out.insert("home".into(), Value::String(dirs::home_dir().map(|h| s(&h)).unwrap_or_default()));
    Value::Object(out)
}

/// Pembukaan pertama: simpan pilihan. Pemanggil lalu mengaktifkannya (`Store::activate`).
pub fn first_setup(input: &Value, cur: &Locations) -> Result<Locations, String> {
    if cur.configured {
        return Err("Lokasi penyimpanan sudah dipilih. Ubah lewat Pengaturan → Memori & penyimpanan.".into());
    }
    let (root, dirs, mut loc) = plan_locations(input, cur);
    check_writable(&root)?;
    for d in dirs.values() {
        check_writable(d)?;
    }
    let pointer = home::write_pointer(&root, &dirs)?;
    loc.pointer_file = Some(pointer);
    Ok(loc)
}
