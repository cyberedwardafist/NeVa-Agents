//! Menentukan lokasi penyimpanan NeVa (port dari `server/home.cjs`).
//!
//! Urutan: NEVA_HOME (dikunci) > berkas penunjuk `neva-lokasi.json` (pilihan pengguna)
//! → folder `data/` di folder aplikasi > folder lama ~/NeVaAgents > BELUM DIPILIH.
//! Setiap jenis data punya folder sendiri; yang tidak dipilih ikut folder induk.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path, PathBuf};

use serde_json::{json, Value};

pub const POINTER: &str = "neva-lokasi.json";

pub struct Kind {
    pub key: &'static str,
    pub sub: &'static str,
    pub label: &'static str,
    pub desc: &'static str,
}

/// Urutan sama dengan `KINDS` di versi Node (UI bergantung pada urutan ini).
pub const KINDS: [Kind; 13] = [
    Kind { key: "models", sub: "models", label: "Model AI", desc: "Berkas .gguf yang diunduh atau disalin NeVa. Biasanya yang paling besar." },
    Kind { key: "engine", sub: "engine", label: "Mesin & alat", desc: "llama.cpp, Python venv graphify, dan alat lain yang dipasang NeVa." },
    Kind { key: "vault", sub: "vault", label: "Vault Obsidian", desc: "Percakapan, memori, sumber, berkas, dan pengetahuan sebagai catatan Markdown. Folder ini bisa dibuka langsung di Obsidian." },
    Kind { key: "chats", sub: "chats", label: "Data percakapan", desc: "Salinan kerja tiap percakapan (JSON) yang dipakai aplikasi. Catatan Markdown-nya ada di vault." },
    Kind { key: "skills", sub: "skills", label: "Skill", desc: "Skill yang dipasang dari GitHub." },
    Kind { key: "mcp", sub: "mcp", label: "Pengaturan MCP", desc: "Daftar server MCP." },
    Kind { key: "voice", sub: "suara", label: "Suara", desc: "Mesin F5-TTS + distil-whisper (Python venv), suara rekamanmu, model Whisper, dan suara Piper." },
    Kind { key: "ollamaGguf", sub: "ollama-gguf", label: "GGUF untuk Ollama", desc: "GGUF hasil unduhan untuk model Ollama. Bukan folder terkelola, tidak pernah dihapus otomatis." },
    Kind { key: "workspace", sub: "workspace", label: "Ruang kerja", desc: "Folder kerja bawaan agen dan berkas unggahan." },
    Kind { key: "shots", sub: "tangkapan", label: "Tangkapan layar", desc: "Gambar dari kamera/layar dan tangkapan layar agen." },
    Kind { key: "logs", sub: "log", label: "Log", desc: "Keluaran proses latar belakang." },
    Kind { key: "cache", sub: "cache", label: "Cache", desc: "Cache npm, pip, Hugging Face." },
    Kind { key: "tmp", sub: "tmp", label: "Berkas sementara", desc: "TEMP untuk semua proses yang dijalankan NeVa." },
];

#[derive(Clone, Debug, Default)]
pub struct Locations {
    pub configured: bool,
    pub root: Option<PathBuf>,
    /// key -> folder (termasuk "graph"). Kosong bila belum dikonfigurasi.
    pub kinds: BTreeMap<String, PathBuf>,
    /// key -> true bila dipilih khusus oleh pengguna.
    pub custom: BTreeMap<String, bool>,
    pub app_root: PathBuf,
    pub source: String,
    pub locked: bool,
    pub legacy: Option<(PathBuf, PathBuf)>,
    pub suggested: PathBuf,
    pub pointer_file: Option<PathBuf>,
}

#[derive(Default)]
pub struct Meta {
    pub source: &'static str,
    pub locked: bool,
    pub suggested: PathBuf,
    pub legacy: Option<(PathBuf, PathBuf)>,
    pub pointer_file: Option<PathBuf>,
}

impl Locations {
    /// Setara `DIRS[key]` di versi Node.
    pub fn dir(&self, key: &str) -> Option<PathBuf> {
        if !self.configured {
            return None;
        }
        let root = self.root.as_ref()?;
        match key {
            "home" => Some(root.clone()),
            "partial" => self.kinds.get("models").map(|m| m.join(".unduhan")),
            "memory" => self.kinds.get("vault").map(|v| v.join("Memori")),
            other => self.kinds.get(other).cloned(),
        }
    }

    /// Setara `Object.values(DIRS)`.
    pub fn all_dirs(&self) -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = Vec::new();
        if !self.configured {
            return out;
        }
        for k in ["home", "partial", "memory"] {
            if let Some(d) = self.dir(k) {
                out.push(d);
            }
        }
        out.extend(self.kinds.values().cloned());
        out
    }
}

/// `path.resolve` ala Node: absolut + buang `.` dan `..` secara leksikal.
pub fn resolve(p: impl AsRef<Path>) -> PathBuf {
    let p = p.as_ref();
    let abs = if p.is_absolute() {
        p.to_path_buf()
    } else {
        std::env::current_dir().unwrap_or_default().join(p)
    };
    let mut out = PathBuf::new();
    for c in abs.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

pub fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

pub fn app_root() -> PathBuf {
    if let Ok(v) = std::env::var("NEVA_APP_ROOT") {
        if !v.trim().is_empty() {
            return resolve(v);
        }
    }
    // Saat `cargo run` pakai folder kerja; terpasang: folder tempat .exe berada.
    if cfg!(debug_assertions) {
        return std::env::current_dir().unwrap_or_default();
    }
    std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|p| p.to_path_buf()))
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_default())
}

/// Folder rumah pengguna. Di Windows `dirs::home_dir()` memakai API sistem dan mengabaikan `USERPROFILE`;
/// env itu didahulukan supaya bisa dialihkan (tes, sandbox) dan tidak menulis ke profil sungguhan.
fn user_home() -> Option<PathBuf> {
    if cfg!(windows) {
        if let Some(v) = std::env::var_os("USERPROFILE").filter(|v| !v.is_empty()) {
            return Some(PathBuf::from(v));
        }
    }
    dirs::home_dir()
}

fn pointer_candidates() -> Vec<PathBuf> {
    let mut v = vec![app_root().join(POINTER)];
    if let Some(h) = user_home() {
        v.push(h.join(format!(".{POINTER}")));
    }
    v
}

pub fn read_pointer() -> Option<(PathBuf, Value)> {
    for f in pointer_candidates() {
        if let Ok(txt) = fs::read_to_string(&f) {
            let txt = txt.trim_start_matches('\u{feff}');
            if let Ok(v) = serde_json::from_str::<Value>(txt) {
                let ok = v
                    .get("root")
                    .and_then(Value::as_str)
                    .map(|r| !r.trim().is_empty())
                    .unwrap_or(false);
                if ok {
                    return Some((f, v));
                }
            }
        }
    }
    None
}

/// Tulis penunjuk. Folder aplikasi dicoba dulu; bila tidak bisa ditulis pakai folder rumah pengguna.
pub fn write_pointer(root: &Path, dirs: &BTreeMap<String, PathBuf>) -> Result<PathBuf, String> {
    let mut d = serde_json::Map::new();
    for (k, v) in dirs {
        d.insert(k.clone(), Value::String(s(v)));
    }
    let body = serde_json::to_string_pretty(&json!({ "version": 1, "root": s(root), "dirs": Value::Object(d) }))
        .map_err(|e| e.to_string())?;
    let mut last = String::new();
    for f in pointer_candidates() {
        match fs::write(&f, &body) {
            Ok(()) => return Ok(f),
            Err(e) => last = e.to_string(),
        }
    }
    Err(format!("Tidak bisa menyimpan lokasi penyimpanan: {last}"))
}

#[allow(dead_code)] // dicadangkan: kembali ke lokasi bawaan
pub fn remove_pointers() {
    for f in pointer_candidates() {
        let _ = fs::remove_file(f);
    }
}

/// root + pilihan per jenis -> semua folder. `dirs` hanya berisi yang dipilih pengguna.
pub fn build_kinds(root: &Path, dirs: &BTreeMap<String, PathBuf>) -> (BTreeMap<String, PathBuf>, BTreeMap<String, bool>) {
    let mut out = BTreeMap::new();
    let mut custom = BTreeMap::new();
    for k in KINDS.iter() {
        match dirs.get(k.key) {
            Some(own) => {
                custom.insert(k.key.to_string(), true);
                out.insert(k.key.to_string(), resolve(own));
            }
            None => {
                out.insert(k.key.to_string(), root.join(k.sub));
            }
        }
    }
    let graph = out["vault"].join(".neva").join("graphify");
    out.insert("graph".to_string(), graph);
    (out, custom)
}

pub fn build(root: &Path, dirs: &BTreeMap<String, PathBuf>, meta: Meta) -> Locations {
    let r = resolve(root);
    let (kinds, custom) = build_kinds(&r, dirs);
    Locations {
        configured: true,
        root: Some(r),
        kinds,
        custom,
        app_root: app_root(),
        source: meta.source.to_string(),
        locked: meta.locked,
        legacy: meta.legacy,
        suggested: meta.suggested,
        pointer_file: meta.pointer_file,
    }
}

pub fn resolve_locations() -> Locations {
    let ar = app_root();
    let suggested = ar.join("data");

    if let Ok(h) = std::env::var("NEVA_HOME") {
        if !h.trim().is_empty() {
            return build(
                Path::new(&h),
                &BTreeMap::new(),
                Meta { source: "env", locked: true, suggested, ..Default::default() },
            );
        }
    }

    if let Some((file, data)) = read_pointer() {
        let root = data.get("root").and_then(Value::as_str).unwrap_or_default().to_string();
        let mut dirs = BTreeMap::new();
        if let Some(o) = data.get("dirs").and_then(Value::as_object) {
            for (k, v) in o {
                if let Some(p) = v.as_str() {
                    if !p.trim().is_empty() {
                        dirs.insert(k.clone(), PathBuf::from(p));
                    }
                }
            }
        }
        return build(
            Path::new(&root),
            &dirs,
            Meta { source: "pointer", suggested, pointer_file: Some(file), ..Default::default() },
        );
    }

    // Bawaan: folder `data` di samping aplikasi (portabel — tidak ada yang keluar dari folder instalasi).
    // Folder lama ~/NeVaAgents (versi Node) sengaja TIDAK dipakai otomatis supaya data tidak bocor ke drive C.
    if can_write(&suggested) {
        let sg = suggested.clone();
        return build(&suggested, &BTreeMap::new(), Meta { source: "install", suggested: sg, ..Default::default() });
    }

    // Folder aplikasi tidak bisa ditulis (mis. dipasang di Program Files): minta pengguna memilih lokasi.
    Locations {
        configured: false,
        root: None,
        kinds: BTreeMap::new(),
        custom: BTreeMap::new(),
        app_root: ar,
        source: "none".to_string(),
        locked: false,
        legacy: None,
        suggested,
        pointer_file: None,
    }
}

/// Bisa membuat folder dan menulis di dalamnya?
fn can_write(dir: &Path) -> bool {
    if fs::create_dir_all(dir).is_err() {
        return false;
    }
    let probe = dir.join(format!(".neva-tes-{}", std::process::id()));
    let ok = fs::write(&probe, b"ok").is_ok();
    let _ = fs::remove_file(probe);
    ok
}