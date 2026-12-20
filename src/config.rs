//! Pengaturan, token akses, dan lokasi aktif (port dari `server/config.js`).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, RwLock};

use rand::RngCore;
use serde_json::{json, Map, Value};

use crate::home::{self, Locations};

pub struct Store {
    loc: RwLock<Locations>,
    settings: Mutex<Option<Value>>,
    token: RwLock<String>,
}

pub fn new_token() -> String {
    let mut b = [0u8; 24];
    rand::thread_rng().fill_bytes(&mut b);
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Tulis berkas rahasia (izin 0600 di Linux/Mac).
pub fn write_secret(path: &Path, data: &str) -> io::Result<()> {
    if let Some(p) = path.parent() {
        fs::create_dir_all(p)?;
    }
    fs::write(path, data)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

/// Sidik jari isi terakhir yang NeVa tulis per berkas (di memori). Dipakai agar tulisan identik tidak diulang:
/// menulis ulang berkas yang isinya sama hanya menggerus umur SSD (kelas bug yang sama dengan `models_cache.json` di Codex).
fn last_written() -> &'static Mutex<std::collections::HashMap<PathBuf, (u64, usize)>> {
    static M: std::sync::OnceLock<Mutex<std::collections::HashMap<PathBuf, (u64, usize)>>> = std::sync::OnceLock::new();
    M.get_or_init(|| Mutex::new(std::collections::HashMap::new()))
}

fn fingerprint(data: &str) -> (u64, usize) {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    data.hash(&mut h);
    (h.finish(), data.len())
}

/// Tulis atomik (berkas sementara + rename). Dilewati bila isinya sama persis dengan tulisan terakhir
/// DAN berkas masih ada dengan ukuran yang sama (kalau dihapus/diubah pihak lain, tetap ditulis ulang).
pub fn atomic_write(file: &Path, data: &str) -> io::Result<()> {
    let fp = fingerprint(data);
    if last_written().lock().map(|m| m.get(file) == Some(&fp)).unwrap_or(false)
        && fs::metadata(file).map(|m| m.len() == data.len() as u64).unwrap_or(false)
    {
        return Ok(());
    }
    if let Some(p) = file.parent() {
        fs::create_dir_all(p)?;
    }
    let tmp = file.with_extension(format!("{}.tmp", std::process::id()));
    fs::write(&tmp, data)?;
    fs::rename(&tmp, file)?;
    if let Ok(mut m) = last_written().lock() {
        if m.len() > 1024 {
            m.clear(); // batasi memori; paling buruk satu tulisan identik terulang
        }
        m.insert(file.to_path_buf(), fp);
    }
    Ok(())
}

/// Gabung rekursif: objek digabung per kunci, selain itu nilai baru menimpa (sama dengan `merge` di config.js).
pub fn merge(base: &Value, over: &Value) -> Value {
    match base {
        Value::Object(b) => match over {
            Value::Object(o) => {
                let mut out: Map<String, Value> = b.clone();
                for (k, v) in o {
                    let nv = match b.get(k) {
                        Some(bv) => merge(bv, v),
                        None => v.clone(),
                    };
                    out.insert(k.clone(), nv);
                }
                Value::Object(out)
            }
            _ => base.clone(),
        },
        _ => over.clone(),
    }
}

pub fn default_settings(workspace: Option<&Path>) -> Value {
    let ws: Vec<Value> = workspace.map(|w| vec![Value::String(home::s(w))]).unwrap_or_default();
    json!({
        "theme": "auto",
        "language": "id",
        "permissionMode": "tanya",
        "skillMode": "otomatis",
        "promptMode": "otomatis",
        "workspaces": ws,
        "alwaysAllow": [],
        "activeModel": null,
        "memory": { "autoDistill": true },
        "engine": {
            "kind": "llama.cpp",
            "llamaServerPath": "",
            "ollamaUrl": "http://127.0.0.1:11435",
            "openaiUrl": "",
            "openaiKey": "",
            "extraArgs": "",
            "idleUnloadMinutes": 0
        },
        "voice": {
            "wakeWord": "neva",
            "stt": { "kind": "auto", "binary": "", "model": "", "url": "", "apiKey": "", "openaiModel": "whisper-1", "lang": "id", "hint": "",
                     "distil": { "model": "large-v3-turbo", "device": "auto", "compute": "auto" } },
            "tts": { "kind": "browser", "binary": "", "model": "", "url": "", "apiKey": "", "openaiModel": "tts-1", "voice": "", "rate": 1,
                     "f5": { "voiceId": "", "preset": "indof5", "ckpt": "", "vocab": "", "nfe": 32, "speed": 1, "device": "auto" } }
        },
        "resources": {
            "enabled": false,
            "ram": { "maxGb": 0, "reserveGb": 0 },
            "vram": { "maxGb": 0, "reserveGb": 0, "manualTotalGb": 0 },
            "gpus": {},
            "ssd": { "stream": true, "reserveGb": 0 },
            "shrinkCtx": true,
            "engines": {
                "llama": { "follow": true },
                "ollama": { "follow": true },
                "image": { "follow": true, "mode": "auto" },
                "comfy": { "follow": true, "mode": "auto" }
            },
            "external": { "allowStream": false, "copyToRam": true }
        },
        "pythonOwn": true,
        "lan": { "share": false, "port": 8899, "key": "", "helper": "", "exec": true, "media": true, "voice": true },
        "hfToken": "",
        "systemPrompt": "",
        "connectors": {
            "anythingllm": { "enabled": false, "url": "http://127.0.0.1:3001", "apiKey": "", "workspace": "" },
            "comfyui": { "enabled": false, "url": "http://127.0.0.1:8188", "workflowPath": "" },
            "upscayl": { "enabled": false, "binary": "", "models": "" },
            "buzz": { "enabled": false, "binary": "" }
        },
        "box": { "enabled": true, "exclusive": true, "confirm": false, "base": "Ubuntu-24.04", "rootfs": "", "limitRam": true, "ramGb": 8 },
        "vault": { "autoGraphify": false, "graphifyMode": "llm", "graphifyPath": "" }
    })
}

impl Store {
    pub fn new() -> Self {
        let loc = home::resolve_locations();
        let st = Store { loc: RwLock::new(loc), settings: Mutex::new(None), token: RwLock::new(String::new()) };
        if st.is_configured() {
            st.ensure_dirs();
            st.confine_env();
        }
        let t = st.read_or_create_token();
        *st.token.write().unwrap() = t;
        st
    }

    pub fn locations(&self) -> Locations {
        self.loc.read().unwrap().clone()
    }
    pub fn is_configured(&self) -> bool {
        self.loc.read().unwrap().configured
    }
    pub fn root(&self) -> Option<PathBuf> {
        self.loc.read().unwrap().root.clone()
    }
    pub fn dir(&self, key: &str) -> Option<PathBuf> {
        self.loc.read().unwrap().dir(key)
    }
    pub fn token(&self) -> String {
        self.token.read().unwrap().clone()
    }

    /// Ganti lokasi di proses yang sedang berjalan (pembukaan pertama, atau setelah data dipindah).
    pub fn activate(&self, loc: Locations) {
        let configured = loc.configured;
        *self.loc.write().unwrap() = loc;
        *self.settings.lock().unwrap() = None;
        if configured {
            self.ensure_dirs();
            self.confine_env();
        }
    }

    pub fn ensure_dirs(&self) {
        for d in self.loc.read().unwrap().all_dirs() {
            let _ = fs::create_dir_all(d);
        }
    }

    /// Semua proses anak mewarisi lingkungan ini, jadi TEMP dan cache ikut ke folder pilihan pengguna.
    pub fn confine_env(&self) {
        let loc = self.locations();
        let (Some(root), Some(cache), Some(tmp)) = (loc.root.clone(), loc.dir("cache"), loc.dir("tmp")) else { return };
        let _ = fs::create_dir_all(&cache);
        let _ = fs::create_dir_all(&tmp);
        std::env::set_var("NEVA_HOME", &root);
        for k in ["TMPDIR", "TMP", "TEMP"] {
            std::env::set_var(k, &tmp);
        }
        std::env::set_var("npm_config_cache", cache.join("npm"));
        std::env::set_var("HF_HOME", cache.join("huggingface"));
        std::env::set_var("XDG_CACHE_HOME", &cache);
        std::env::set_var("PIP_CACHE_DIR", cache.join("pip"));
        // Cache lain yang biasanya jatuh ke profil pengguna (drive C): PyTorch, matplotlib, uv, numba,
        // Playwright, cache kernel CUDA (%APPDATA%\\NVIDIA\\ComputeCache), dan cache llama.cpp.
        for (k, sub) in [
            ("TORCH_HOME", "torch"),
            ("MPLCONFIGDIR", "matplotlib"),
            ("UV_CACHE_DIR", "uv"),
            ("NUMBA_CACHE_DIR", "numba"),
            ("PLAYWRIGHT_BROWSERS_PATH", "playwright"),
            ("CUDA_CACHE_PATH", "cuda"),
            ("LLAMA_CACHE", "llama.cpp"),
        ] {
            let d = cache.join(sub);
            let _ = fs::create_dir_all(&d);
            std::env::set_var(k, &d);
        }
        self.confine_tools(&root, &cache);
    }

    /// Pemasangan GLOBAL yang dijalankan agen (`npm -g`, `pip --user`, `pipx`, `go install`, …) juga dikurung ke
    /// folder "Mesin & alat" (`<engine>/alat`). Hanya variabel lingkungan untuk proses anak; toolchain milikmu
    /// (rustup/cargo, Python, Node) tidak dipindah, jadi tidak rusak. Folder `bin` ditaruh di depan PATH.
    fn confine_tools(&self, root: &Path, cache: &Path) {
        let engine_dir = self.dir("engine").unwrap_or_else(|| root.join("engine"));
        // Node.js/npm, uv, dan Git milik NeVa (bila sudah terpasang) langsung ketemu oleh agen dan server MCP.
        crate::runtimes::add_to_path(&engine_dir);
        let tools = engine_dir.join("alat");
        let sub = |name: &str| -> PathBuf {
            let d = tools.join(name);
            let _ = fs::create_dir_all(&d);
            d
        };
        let npm_prefix = sub("npm-global");
        let pnpm_home = sub("pnpm");
        let pipx_bin = sub("pipx-bin");
        let go_path = sub("go");
        let deno = sub("deno");
        let bun = sub("bun");
        for (k, v) in [
            ("npm_config_prefix", npm_prefix.clone()),
            ("PNPM_HOME", pnpm_home.clone()),
            ("PYTHONUSERBASE", sub("python-user")),
            ("PIPX_HOME", sub("pipx")),
            ("PIPX_BIN_DIR", pipx_bin.clone()),
            ("UV_TOOL_DIR", sub("uv-tools")),
            ("UV_TOOL_BIN_DIR", sub("uv-bin")),
            ("UV_PYTHON_INSTALL_DIR", sub("uv-python")),
            ("GOPATH", go_path.clone()),
            ("GOCACHE", cache.join("go-build")),
            ("NUGET_PACKAGES", sub("nuget")),
            ("DOTNET_CLI_HOME", sub("dotnet")),
            ("YARN_CACHE_FOLDER", cache.join("yarn")),
            ("COREPACK_HOME", cache.join("corepack")),
            ("DENO_DIR", deno),
            ("BUN_INSTALL", bun.clone()),
            ("BUN_INSTALL_CACHE_DIR", cache.join("bun")),
            ("GRADLE_USER_HOME", sub("gradle")),
            ("POETRY_CACHE_DIR", cache.join("poetry")),
        ] {
            let _ = fs::create_dir_all(&v);
            std::env::set_var(k, &v);
        }
        // Perintah yang dipasang global harus bisa langsung dijalankan: bin-nya di depan PATH.
        let mut front: Vec<PathBuf> = vec![npm_prefix.clone(), npm_prefix.join("bin"), pnpm_home, pipx_bin, go_path.join("bin"), bun.join("bin")];
        front.retain(|p| !p.as_os_str().is_empty());
        let cur = std::env::var_os("PATH").unwrap_or_default();
        let mut all: Vec<PathBuf> = front;
        for p in std::env::split_paths(&cur) {
            if !all.contains(&p) {
                all.push(p);
            }
        }
        if let Ok(joined) = std::env::join_paths(all) {
            std::env::set_var("PATH", joined);
        }
    }

    fn read_or_create_token(&self) -> String {
        if let Some(root) = self.root() {
            let f = root.join(".token");
            if let Ok(t) = fs::read_to_string(&f) {
                let t = t.trim().to_string();
                if t.len() >= 32 {
                    return t;
                }
            }
            let t = new_token();
            let _ = write_secret(&f, &t);
            return t;
        }
        new_token()
    }

    /// Dipanggil setelah lokasi dipilih: token yang sama ditulis ke sana (sesi peramban tetap sah).
    pub fn persist_token(&self) {
        if let Some(root) = self.root() {
            let _ = write_secret(&root.join(".token"), &self.token());
        }
    }

    fn settings_file(&self) -> Option<PathBuf> {
        self.root().map(|r| r.join("pengaturan.json"))
    }

    pub fn load_settings(&self) -> Value {
        let mut guard = self.settings.lock().unwrap();
        if let Some(v) = guard.as_ref() {
            return v.clone();
        }
        let ws = self.dir("workspace");
        let base = default_settings(ws.as_deref());
        let saved = self
            .settings_file()
            .and_then(|f| fs::read_to_string(f).ok())
            .and_then(|t| serde_json::from_str::<Value>(t.trim_start_matches('\u{feff}')).ok())
            .unwrap_or_else(|| json!({}));
        let merged = merge(&base, &saved);
        *guard = Some(merged.clone());
        merged
    }

    pub fn save_settings(&self, patch: &Value) -> io::Result<Value> {
        let next = merge(&self.load_settings(), patch);
        *self.settings.lock().unwrap() = Some(next.clone());
        if let Some(f) = self.settings_file() {
            atomic_write(&f, &serde_json::to_string_pretty(&next).unwrap_or_default())?;
        }
        Ok(next)
    }
}
