//! Sumber daya: batas RAM / VRAM / SSD dan perencana muat model.
//! Terinspirasi Magnitude (`memoryLimits`: batas `max` + `reserve` untuk RAM dan VRAM per-GPU, dan model MoE yang
//! expert-nya dialirkan dari RAM/SSD). Di sini hasilnya diterjemahkan ke argumen `llama-server`:
//! `-ngl`, `--n-cpu-moe`, `--no-mmap`, `--tensor-split`, ukuran konteks, dan `CUDA_VISIBLE_DEVICES`.
//!
//! Aturan emas (sama seperti Magnitude): kalau fitur mati atau semua batas kosong, perilaku lama TIDAK berubah.
//!
//! Batas yang sama juga diterjemahkan untuk mesin lain: Ollama (`ollama_env`), stable-diffusion.cpp (`sd_tune`) dan
//! ComfyUI (`comfy_args`). Lokasi berkas model dikenali (SSD internal, HDD, disk eksternal USB, drive jaringan) lewat
//! `locate`, supaya model GGUF di hard disk eksternal dimuat dengan aman dan tidak diam-diam mengalir dari disk lambat.

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::State;
use axum::Json;
use serde_json::{json, Map, Value};
use tokio::process::Command;

use crate::error::ApiError;
use crate::server::AppState;
use crate::{registry, storage};

type Res = Result<Json<Value>, ApiError>;

const MIB: u64 = 1 << 20;
const GIB: u64 = 1 << 30;
/// Cadangan RAM otomatis untuk Windows + aplikasi lain (dibatasi 25% dari RAM total).
const AUTO_RAM_RESERVE: u64 = 3 * GIB;
/// Cadangan VRAM otomatis untuk tampilan layar/desktop.
const AUTO_VRAM_RESERVE: u64 = 512 * MIB;
/// Buffer komputasi + overhead CUDA per GPU yang dipakai.
const GPU_OVERHEAD: u64 = 500 * MIB;
/// Bagian bobot model MoE yang berupa expert (perkiraan; sisanya attention/norm/embedding).
const MOE_EXPERT_FRACTION: f64 = 0.85;
/// Batas bawah konteks saat dikecilkan otomatis.
const MIN_CTX: u64 = 4096;

// ============================================================================================ perangkat keras

#[derive(Clone, Debug)]
pub struct Gpu {
    pub id: String,
    pub index: u32,
    pub name: String,
    pub total: u64,
    pub free: u64,
}

#[derive(Clone, Debug, Default)]
pub struct Hw {
    pub ram_total: u64,
    pub ram_free: u64,
    pub gpus: Vec<Gpu>,
    /// true bila GPU terdeteksi lewat nvidia-smi (indeksnya cocok dengan CUDA_VISIBLE_DEVICES).
    pub nvidia: bool,
    pub disk_free: Option<u64>,
    pub disk_total: Option<u64>,
    pub disk_at: String,
    /// Hal yang gagal diukur; ditampilkan ke pengguna (bukan diam-diam).
    pub problems: Vec<String>,
}

#[cfg(windows)]
fn ram() -> Option<(u64, u64)> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    unsafe {
        let mut m: MEMORYSTATUSEX = std::mem::zeroed();
        m.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        if GlobalMemoryStatusEx(&mut m) != 0 {
            Some((m.ullTotalPhys, m.ullAvailPhys))
        } else {
            None
        }
    }
}

#[cfg(target_os = "linux")]
fn ram() -> Option<(u64, u64)> {
    let t = std::fs::read_to_string("/proc/meminfo").ok()?;
    let kb = |key: &str| -> Option<u64> {
        t.lines().find(|l| l.starts_with(key))?.split_whitespace().nth(1)?.parse::<u64>().ok().map(|v| v * 1024)
    };
    let total = kb("MemTotal:")?;
    Some((total, kb("MemAvailable:").unwrap_or(total / 2)))
}

#[cfg(not(any(windows, target_os = "linux")))]
fn ram() -> Option<(u64, u64)> {
    None
}

async fn run_text(prog: &str, args: &[&str]) -> Option<String> {
    let mut cmd = Command::new(prog);
    cmd.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000);
    let out = tokio::time::timeout(Duration::from_secs(6), cmd.output()).await.ok()?.ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Parse keluaran `nvidia-smi --query-gpu=index,name,memory.total,memory.free --format=csv,noheader,nounits` (MiB).
pub fn parse_nvidia_smi(text: &str) -> Vec<Gpu> {
    text.lines()
        .filter_map(|l| {
            let p: Vec<&str> = l.split(',').map(str::trim).collect();
            if p.len() < 4 {
                return None;
            }
            let index = p[0].parse::<u32>().ok()?;
            let total = p[p.len() - 2].parse::<u64>().ok()? * MIB;
            let free = p[p.len() - 1].parse::<u64>().ok()? * MIB;
            let name = p[1..p.len() - 2].join(", ");
            Some(Gpu { id: format!("gpu{index}"), index, name, total, free })
        })
        .collect()
}

/// GPU di bawah ini dianggap terintegrasi (memakai RAM sistem), jadi tidak punya VRAM sendiri untuk dianggarkan.
const MIN_DEDICATED_VRAM: u64 = GIB;

/// Skrip PowerShell: VRAM khusus tiap adapter dari registri driver (`AdapterRAM` WMI terpotong di 4 GB, registri tidak).
#[cfg(windows)]
const WIN_GPU_SCRIPT: &str = r#"Get-ItemProperty 'HKLM:\SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11cd-be10-08002be10318}\0*' -ErrorAction SilentlyContinue | ForEach-Object { $v = $_.'HardwareInformation.qwMemorySize'; if ($v -is [byte[]]) { $v = [BitConverter]::ToUInt64($v, 0) }; if ($v -and $_.DriverDesc) { '{0}|{1}' -f $_.DriverDesc, $v } }"#;

/// Parse baris `nama|byte` (keluaran skrip di atas) menjadi GPU berdedikasi non-NVIDIA. Sisa VRAM tidak diketahui → dianggap kosong.
pub fn parse_name_bytes(text: &str) -> Vec<Gpu> {
    let mut out: Vec<Gpu> = vec![];
    for l in text.lines() {
        let Some((name, b)) = l.trim().rsplit_once('|') else { continue };
        let Ok(total) = b.trim().parse::<u64>() else { continue };
        let name = name.trim().to_string();
        let low = name.to_lowercase();
        if total < MIN_DEDICATED_VRAM || low.contains("nvidia") || out.iter().any(|g| g.name == name && g.total == total) {
            continue;
        }
        let index = out.len() as u32;
        out.push(Gpu { id: format!("gpu{index}"), index, name, total, free: total });
    }
    out
}

#[cfg(windows)]
async fn detect_other_gpus() -> Vec<Gpu> {
    match run_text("powershell", &["-NoProfile", "-NonInteractive", "-Command", WIN_GPU_SCRIPT]).await {
        Some(t) => parse_name_bytes(&t),
        None => vec![],
    }
}

/// Linux: amdgpu menyediakan total dan pemakaian VRAM di sysfs.
#[cfg(target_os = "linux")]
async fn detect_other_gpus() -> Vec<Gpu> {
    let mut out = vec![];
    let Ok(rd) = std::fs::read_dir("/sys/class/drm") else { return out };
    let mut cards: Vec<_> = rd.flatten().filter(|e| {
        let n = e.file_name().to_string_lossy().into_owned();
        n.starts_with("card") && n[4..].chars().all(|c| c.is_ascii_digit())
    }).collect();
    cards.sort_by_key(|e| e.file_name());
    for e in cards {
        let d = e.path().join("device");
        let rd_u64 = |f: &str| std::fs::read_to_string(d.join(f)).ok().and_then(|t| t.trim().parse::<u64>().ok());
        let Some(total) = rd_u64("mem_info_vram_total").filter(|t| *t >= MIN_DEDICATED_VRAM) else { continue };
        let used = rd_u64("mem_info_vram_used").unwrap_or(0);
        let index = out.len() as u32;
        out.push(Gpu { id: format!("gpu{index}"), index, name: format!("AMD GPU {}", e.file_name().to_string_lossy()), total, free: total.saturating_sub(used) });
    }
    out
}

#[cfg(not(any(windows, target_os = "linux")))]
async fn detect_other_gpus() -> Vec<Gpu> {
    vec![]
}

/// (daftar GPU, apakah dari nvidia-smi). NVIDIA lebih dulu; AMD/Intel hanya dicari bila tidak ada NVIDIA
/// (build CUDA llama.cpp tidak bisa memakai GPU lain, jadi anggarannya tidak boleh dijumlahkan).
async fn detect_gpus() -> (Vec<Gpu>, bool) {
    if let Some(t) = run_text("nvidia-smi", &["--query-gpu=index,name,memory.total,memory.free", "--format=csv,noheader,nounits"]).await {
        let g = parse_nvidia_smi(&t);
        if !g.is_empty() {
            return (g, true);
        }
    }
    (detect_other_gpus().await, false)
}

/// Foto perangkat keras sekarang. `manual_vram` (byte) dipakai bila tidak ada GPU NVIDIA terdeteksi (AMD/Intel via Vulkan).
pub async fn detect(models_dir: Option<&Path>, manual_vram: u64) -> Hw {
    let mut problems: Vec<String> = vec![];
    let (ram_total, ram_free) = match ram() {
        Some(r) => r,
        None => {
            if cfg!(any(windows, target_os = "linux")) {
                problems.push("Ukuran RAM tidak terbaca dari sistem, jadi batas RAM tidak bisa dihitung.".into());
            }
            (0, 0)
        }
    };
    let (mut gpus, nvidia) = detect_gpus().await;
    if gpus.is_empty() && manual_vram > 0 {
        gpus.push(Gpu { id: "manual".into(), index: 0, name: "GPU (ukuran diisi manual)".into(), total: manual_vram, free: manual_vram });
    }
    let (disk_free, disk_total, disk_at) = match models_dir {
        Some(d) => {
            let di = storage::disk_info(d);
            (di["free"].as_u64(), di["size"].as_u64(), di["at"].as_str().unwrap_or("").to_string())
        }
        None => (None, None, String::new()),
    };
    if disk_total.is_none() && models_dir.is_some() {
        problems.push("Ukuran disk tempat model disimpan tidak terbaca.".into());
    }
    Hw { ram_total, ram_free, gpus, nvidia, disk_free, disk_total, disk_at, problems }
}

// ============================================================================================ metadata GGUF

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Meta {
    pub arch: String,
    pub n_layer: u64,
    pub n_embd: u64,
    pub n_head: u64,
    pub n_head_kv: u64,
    pub key_len: u64,
    pub val_len: u64,
    pub n_ctx_train: u64,
    pub n_expert: u64,
    pub n_expert_used: u64,
}

impl Meta {
    /// Byte KV-cache per token (K dan V, f16), semua layer.
    pub fn kv_per_token(&self, weights: u64) -> u64 {
        let layers = self.n_layer.max(1);
        let heads_kv = if self.n_head_kv > 0 { self.n_head_kv } else { self.n_head.max(1) };
        let kl = if self.key_len > 0 { self.key_len } else if self.n_head > 0 { self.n_embd / self.n_head } else { 0 };
        let vl = if self.val_len > 0 { self.val_len } else { kl };
        if kl == 0 {
            // metadata tidak lengkap → tebakan kasar dari ukuran model
            return (weights / 50_000).max(32 * 1024);
        }
        layers * heads_kv * (kl + vl) * 2
    }

    pub fn moe(&self) -> Option<(u64, u64)> {
        (self.n_expert > 1).then(|| (self.n_expert, self.n_expert_used.max(1)))
    }
}

fn rd_u32(r: &mut impl Read) -> Option<u32> {
    let mut b = [0u8; 4];
    r.read_exact(&mut b).ok()?;
    Some(u32::from_le_bytes(b))
}

fn rd_u64(r: &mut impl Read) -> Option<u64> {
    let mut b = [0u8; 8];
    r.read_exact(&mut b).ok()?;
    Some(u64::from_le_bytes(b))
}

fn rd_str(r: &mut (impl Read + Seek), keep: bool) -> Option<String> {
    let n = rd_u64(r)?;
    if n > 1 << 24 {
        return None;
    }
    if keep {
        let mut b = vec![0u8; n as usize];
        r.read_exact(&mut b).ok()?;
        Some(String::from_utf8_lossy(&b).into_owned())
    } else {
        r.seek(SeekFrom::Current(n as i64)).ok()?;
        Some(String::new())
    }
}

fn scalar_size(t: u32) -> Option<i64> {
    Some(match t {
        0 | 1 | 7 => 1,
        2 | 3 => 2,
        4..=6 => 4,
        10..=12 => 8,
        _ => return None,
    })
}

/// Baca satu nilai bertipe `t`. Angka dikembalikan sebagai u64 (array angka → nilai terbesar); string/array lain dilewati.
fn rd_value(r: &mut (impl Read + Seek), t: u32) -> Option<Option<u64>> {
    if let Some(sz) = scalar_size(t) {
        let mut b = [0u8; 8];
        r.read_exact(&mut b[..sz as usize]).ok()?;
        return Some(match t {
            0 | 2 | 4 | 10 | 7 => Some(u64::from_le_bytes(b)),
            1 | 3 | 5 | 11 => {
                let v = match sz {
                    1 => b[0] as i8 as i64,
                    2 => i16::from_le_bytes([b[0], b[1]]) as i64,
                    4 => i32::from_le_bytes([b[0], b[1], b[2], b[3]]) as i64,
                    _ => i64::from_le_bytes(b),
                };
                (v >= 0).then_some(v as u64)
            }
            _ => None, // float
        });
    }
    match t {
        8 => {
            rd_str(r, false)?;
            Some(None)
        }
        9 => {
            let et = rd_u32(r)?;
            let n = rd_u64(r)?;
            if let Some(sz) = scalar_size(et) {
                if n > 1 << 20 {
                    r.seek(SeekFrom::Current(sz * n as i64)).ok()?;
                    return Some(None);
                }
                let mut best: Option<u64> = None;
                for _ in 0..n {
                    if let Some(v) = rd_value(r, et)? {
                        best = Some(best.map_or(v, |b| b.max(v)));
                    }
                }
                Some(best)
            } else {
                for _ in 0..n {
                    rd_value(r, et)?;
                }
                Some(None)
            }
        }
        _ => None,
    }
}

/// Baca metadata arsitektur dari kepala berkas GGUF (berhenti di kunci `tokenizer.*`, yang besar dan tidak diperlukan).
pub fn read_meta_from(r: &mut (impl Read + Seek)) -> Option<Meta> {
    let mut magic = [0u8; 4];
    r.read_exact(&mut magic).ok()?;
    if &magic != b"GGUF" {
        return None;
    }
    let version = rd_u32(r)?;
    if !(2..=3).contains(&version) {
        return None;
    }
    let _tensors = rd_u64(r)?;
    let kvs = rd_u64(r)?;
    let mut arch = String::new();
    let mut nums: HashMap<String, u64> = HashMap::new();
    for _ in 0..kvs.min(4096) {
        let key = rd_str(r, true)?;
        if key.starts_with("tokenizer.") {
            break;
        }
        let t = rd_u32(r)?;
        if key == "general.architecture" && t == 8 {
            arch = rd_str(r, true)?;
            continue;
        }
        if let Some(v) = rd_value(r, t)? {
            nums.insert(key, v);
        }
    }
    if arch.is_empty() {
        return None;
    }
    let g = |s: &str| nums.get(&format!("{arch}.{s}")).copied().unwrap_or(0);
    Some(Meta {
        n_layer: g("block_count"),
        n_embd: g("embedding_length"),
        n_head: g("attention.head_count"),
        n_head_kv: g("attention.head_count_kv"),
        key_len: g("attention.key_length"),
        val_len: g("attention.value_length"),
        n_ctx_train: g("context_length"),
        n_expert: g("expert_count"),
        n_expert_used: g("expert_used_count"),
        arch,
    })
}

pub fn read_meta(path: &Path) -> Option<Meta> {
    let f = File::open(path).ok()?;
    read_meta_from(&mut BufReader::new(f))
}

// ============================================================================================ konfigurasi

#[derive(Clone, Debug, Default)]
pub struct GpuCfg {
    pub enabled: bool,
    pub max: u64,
    pub reserve: u64,
}

#[derive(Clone, Debug)]
pub struct Cfg {
    pub enabled: bool,
    pub ram_max: u64,
    pub ram_reserve: u64,
    pub vram_max: u64,
    pub vram_reserve: u64,
    pub vram_manual: u64,
    pub gpu: HashMap<String, GpuCfg>,
    /// true → bobot yang tidak muat di RAM boleh dibaca dari SSD lewat mmap (lambat tapi jalan).
    pub ssd_stream: bool,
    /// Sisa ruang SSD minimum yang dijaga saat mengunduh model.
    pub ssd_reserve: u64,
    pub shrink_ctx: bool,
    /// Tiap mesin boleh memilih ikut batas di atas atau jalan sendiri (perilaku lama).
    pub llama_follow: bool,
    pub ollama_follow: bool,
    pub image_follow: bool,
    /// "auto" | "hemat" | "cepat"
    pub image_mode: String,
    pub comfy_follow: bool,
    /// "auto" | "normal" | "low" | "none" | "cpu"
    pub comfy_mode: String,
    /// Video & animasi (stable-diffusion.cpp) diatur terpisah dari gambar: video jauh lebih boros memori.
    pub video_follow: bool,
    pub video_mode: String,
    /// Suara (F5-TTS + Whisper di sidecar Python, whisper.cpp). "auto" | "cpu"
    pub voice_follow: bool,
    pub voice_mode: String,
    /// true → model di HDD / disk eksternal / drive jaringan boleh dialirkan dari disk itu (sangat lambat).
    pub ext_stream: bool,
    /// true → model di disk eksternal dibaca penuh ke RAM/VRAM saat dimuat (`--no-mmap`), jadi disk aman dicabut.
    pub ext_copy_ram: bool,
}

const IMAGE_MODES: [&str; 3] = ["auto", "hemat", "cepat"];
const COMFY_MODES: [&str; 5] = ["auto", "normal", "low", "none", "cpu"];
const VOICE_MODES: [&str; 2] = ["auto", "cpu"];

impl Default for Cfg {
    fn default() -> Self {
        Cfg {
            enabled: false,
            ram_max: 0,
            ram_reserve: 0,
            vram_max: 0,
            vram_reserve: 0,
            vram_manual: 0,
            gpu: HashMap::new(),
            ssd_stream: true,
            ssd_reserve: 0,
            shrink_ctx: true,
            llama_follow: true,
            ollama_follow: true,
            image_follow: true,
            image_mode: "auto".into(),
            comfy_follow: true,
            comfy_mode: "auto".into(),
            video_follow: true,
            video_mode: "auto".into(),
            voice_follow: true,
            voice_mode: "auto".into(),
            ext_stream: false,
            ext_copy_ram: true,
        }
    }
}

fn gb(v: &Value) -> u64 {
    let f = v.as_f64().unwrap_or(0.0);
    if f.is_finite() && f > 0.0 {
        (f * GIB as f64) as u64
    } else {
        0
    }
}

fn to_gb(b: u64) -> f64 {
    ((b as f64 / GIB as f64) * 100.0).round() / 100.0
}

impl Cfg {
    pub fn from_settings(settings: &Value) -> Cfg {
        Cfg::from_value(&settings["resources"])
    }

    pub fn from_value(r: &Value) -> Cfg {
        let d = Cfg::default();
        let mut gpu = HashMap::new();
        if let Some(o) = r["gpus"].as_object() {
            for (k, v) in o {
                gpu.insert(k.clone(), GpuCfg { enabled: v["enabled"].as_bool().unwrap_or(true), max: gb(&v["maxGb"]), reserve: gb(&v["reserveGb"]) });
            }
        }
        Cfg {
            enabled: r["enabled"].as_bool().unwrap_or(d.enabled),
            ram_max: gb(&r["ram"]["maxGb"]),
            ram_reserve: gb(&r["ram"]["reserveGb"]),
            vram_max: gb(&r["vram"]["maxGb"]),
            vram_reserve: gb(&r["vram"]["reserveGb"]),
            vram_manual: gb(&r["vram"]["manualTotalGb"]),
            gpu,
            ssd_stream: r["ssd"]["stream"].as_bool().unwrap_or(d.ssd_stream),
            ssd_reserve: gb(&r["ssd"]["reserveGb"]),
            shrink_ctx: r["shrinkCtx"].as_bool().unwrap_or(d.shrink_ctx),
            llama_follow: r["engines"]["llama"]["follow"].as_bool().unwrap_or(d.llama_follow),
            ollama_follow: r["engines"]["ollama"]["follow"].as_bool().unwrap_or(d.ollama_follow),
            image_follow: r["engines"]["image"]["follow"].as_bool().unwrap_or(d.image_follow),
            image_mode: r["engines"]["image"]["mode"].as_str().filter(|m| IMAGE_MODES.contains(m)).unwrap_or("auto").to_string(),
            comfy_follow: r["engines"]["comfy"]["follow"].as_bool().unwrap_or(d.comfy_follow),
            comfy_mode: r["engines"]["comfy"]["mode"].as_str().filter(|m| COMFY_MODES.contains(m)).unwrap_or("auto").to_string(),
            video_follow: r["engines"]["video"]["follow"].as_bool().unwrap_or(d.video_follow),
            video_mode: r["engines"]["video"]["mode"].as_str().filter(|m| IMAGE_MODES.contains(m)).unwrap_or("auto").to_string(),
            voice_follow: r["engines"]["voice"]["follow"].as_bool().unwrap_or(d.voice_follow),
            voice_mode: r["engines"]["voice"]["mode"].as_str().filter(|m| VOICE_MODES.contains(m)).unwrap_or("auto").to_string(),
            ext_stream: r["external"]["allowStream"].as_bool().unwrap_or(d.ext_stream),
            ext_copy_ram: r["external"]["copyToRam"].as_bool().unwrap_or(d.ext_copy_ram),
        }
    }

    /// Bentuk JSON baku (angka 0 = otomatis).
    pub fn to_value(&self) -> Value {
        let mut gpus = Map::new();
        for (k, g) in &self.gpu {
            gpus.insert(k.clone(), json!({ "enabled": g.enabled, "maxGb": to_gb(g.max), "reserveGb": to_gb(g.reserve) }));
        }
        json!({
            "enabled": self.enabled,
            "ram": { "maxGb": to_gb(self.ram_max), "reserveGb": to_gb(self.ram_reserve) },
            "vram": { "maxGb": to_gb(self.vram_max), "reserveGb": to_gb(self.vram_reserve), "manualTotalGb": to_gb(self.vram_manual) },
            "gpus": gpus,
            "ssd": { "stream": self.ssd_stream, "reserveGb": to_gb(self.ssd_reserve) },
            "shrinkCtx": self.shrink_ctx,
            "engines": {
                "llama": { "follow": self.llama_follow },
                "ollama": { "follow": self.ollama_follow },
                "image": { "follow": self.image_follow, "mode": self.image_mode },
                "comfy": { "follow": self.comfy_follow, "mode": self.comfy_mode },
                "video": { "follow": self.video_follow, "mode": self.video_mode },
                "voice": { "follow": self.voice_follow, "mode": self.voice_mode },
            },
            "external": { "allowStream": self.ext_stream, "copyToRam": self.ext_copy_ram },
        })
    }

    pub fn auto_ram_reserve(total: u64) -> u64 {
        AUTO_RAM_RESERVE.min(total / 4)
    }
}

/// Tolak nilai tak masuk akal sebelum disimpan. Angka 0 / kosong = otomatis.
pub fn validate(r: &Value) -> Result<(), String> {
    let chk = |v: &Value, name: &str| -> Result<(), String> {
        if v.is_null() {
            return Ok(());
        }
        match v.as_f64() {
            Some(f) if f.is_finite() && (0.0..=4096.0).contains(&f) => Ok(()),
            _ => Err(format!("{name} harus berupa angka 0–4096 (GB); 0 berarti otomatis.")),
        }
    };
    chk(&r["ram"]["maxGb"], "Batas RAM")?;
    chk(&r["ram"]["reserveGb"], "Cadangan RAM")?;
    chk(&r["vram"]["maxGb"], "Batas VRAM")?;
    chk(&r["vram"]["reserveGb"], "Cadangan VRAM")?;
    chk(&r["vram"]["manualTotalGb"], "Ukuran VRAM manual")?;
    chk(&r["ssd"]["reserveGb"], "Cadangan SSD")?;
    let mode = |v: &Value, allowed: &[&str], name: &str| -> Result<(), String> {
        match v {
            Value::Null => Ok(()),
            Value::String(m) if allowed.contains(&m.as_str()) => Ok(()),
            _ => Err(format!("Mode {name} tidak dikenal.")),
        }
    };
    mode(&r["engines"]["image"]["mode"], &IMAGE_MODES, "mesin gambar")?;
    mode(&r["engines"]["comfy"]["mode"], &COMFY_MODES, "ComfyUI")?;
    mode(&r["engines"]["video"]["mode"], &IMAGE_MODES, "video")?;
    mode(&r["engines"]["voice"]["mode"], &VOICE_MODES, "suara")?;
    if let Some(o) = r["gpus"].as_object() {
        for (k, v) in o {
            chk(&v["maxGb"], &format!("Batas VRAM {k}"))?;
            chk(&v["reserveGb"], &format!("Cadangan VRAM {k}"))?;
        }
    }
    Ok(())
}

// ============================================================================================ lokasi berkas model

/// Disk tempat sebuah berkas berada. Dipakai supaya model di hard disk eksternal diperlakukan beda:
/// dibaca penuh ke memori saat dimuat (disk boleh dicabut) dan tidak diam-diam dialirkan dari disk lambat.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Source {
    /// Akar volume: `E:\`, `\\server\share`, atau titik mount di Linux. Kosong bila tidak diketahui.
    pub root: String,
    /// "ssd" | "hdd" | "usb" | "network" | "unknown"
    pub kind: String,
    /// "ssd" | "hdd" | "" (jenis media di balik disk USB, bila terbaca)
    pub media: String,
    pub label: String,
    pub connected: bool,
    pub free: Option<u64>,
    pub total: Option<u64>,
}

impl Source {
    /// Disk yang bisa dicabut atau berada di jaringan.
    pub fn external(&self) -> bool {
        matches!(self.kind.as_str(), "usb" | "network")
    }
    /// Disk yang terlalu lambat untuk mengalirkan bobot model saat berjalan (HDD, USB non-SSD, jaringan).
    pub fn slow(&self) -> bool {
        match self.kind.as_str() {
            "hdd" | "network" => true,
            "usb" => self.media != "ssd",
            _ => false,
        }
    }
    /// Nama yang enak dibaca, mis. "HDD eksternal (E:\)".
    pub fn title(&self) -> String {
        let base = match (self.kind.as_str(), self.media.as_str()) {
            ("usb", "ssd") => "SSD eksternal",
            ("usb", "hdd") => "HDD eksternal",
            ("usb", _) => "Disk eksternal",
            ("network", _) => "Drive jaringan",
            ("hdd", _) => "HDD internal",
            ("ssd", _) => "SSD internal",
            _ => "Disk",
        };
        if self.root.is_empty() { base.to_string() } else { format!("{base} ({})", self.root) }
    }
    pub fn to_json(&self) -> Value {
        json!({
            "root": self.root, "kind": self.kind, "media": self.media, "label": self.label, "title": self.title(),
            "connected": self.connected, "external": self.external(), "slow": self.slow(), "free": self.free, "total": self.total,
        })
    }
}

/// Akar volume gaya Windows: `D:\...` → `D:\`, `\\server\share\x` → `\\server\share`, awalan `\\?\` dibuang.
pub fn win_root(path: &str) -> Option<String> {
    let p = path.strip_prefix(r"\\?\").unwrap_or(path);
    let mut ch = p.chars();
    if let (Some(a), Some(':')) = (ch.next(), ch.next()) {
        if a.is_ascii_alphabetic() {
            return Some(format!("{}:\\", a.to_ascii_uppercase()));
        }
    }
    let rest = p.strip_prefix(r"\\")?;
    let mut it = rest.split('\\').filter(|x| !x.is_empty());
    let (server, share) = (it.next()?, it.next()?);
    Some(format!(r"\\{server}\{share}"))
}

/// Jenis disk dari `DriveType`, `BusType` dan `MediaType` Windows.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn classify(drive_type: &str, bus: &str, media: &str) -> &'static str {
    let (d, b, m) = (drive_type.trim().to_lowercase(), bus.trim().to_lowercase(), media.trim().to_lowercase());
    if d == "remote" || d == "network" {
        "network"
    } else if b == "usb" || b == "1394" || d == "removable" {
        "usb"
    } else if m == "hdd" {
        "hdd"
    } else if m == "ssd" || b == "nvme" {
        "ssd"
    } else {
        "unknown"
    }
}

/// Satu baris `DriveType|BusType|MediaType|Label` (keluaran skrip PowerShell) → (jenis, media, label).
#[cfg_attr(not(windows), allow(dead_code))]
pub fn parse_vol(text: &str) -> Option<(&'static str, String, String)> {
    let line = text.lines().map(str::trim).find(|l| l.matches('|').count() >= 3)?;
    let mut it = line.splitn(4, '|');
    let (d, b, m) = (it.next()?, it.next()?, it.next()?);
    let label = it.next().unwrap_or("").trim().to_string();
    let media = match m.trim().to_lowercase().as_str() {
        "ssd" => "ssd",
        "hdd" => "hdd",
        _ => "",
    };
    let kind = classify(d, b, m);
    // NVMe tanpa MediaType jelas tetap SSD.
    let media = if media.is_empty() && b.trim().eq_ignore_ascii_case("nvme") { "ssd" } else { media };
    Some((kind, media.to_string(), label))
}

/// Keluaran `lsblk -s -n -o ROTA,RM,TRAN <perangkat>` (Linux) → (jenis, media).
pub fn parse_lsblk(text: &str) -> Option<(&'static str, String)> {
    let mut rows: Vec<(bool, bool, String)> = vec![];
    for l in text.lines() {
        let mut it = l.split_whitespace();
        let (Some(rota), Some(rm)) = (it.next(), it.next()) else { continue };
        if !matches!(rota, "0" | "1") || !matches!(rm, "0" | "1") {
            continue;
        }
        rows.push((rota == "1", rm == "1", it.next().unwrap_or("").to_lowercase()));
    }
    if rows.is_empty() {
        return None;
    }
    let usb = rows.iter().any(|(_, rm, t)| *rm || t == "usb");
    let rot = rows.iter().any(|(r, _, _)| *r);
    let media = if rot { "hdd" } else { "ssd" };
    let kind = if usb { "usb" } else { media };
    Some((kind, media.to_string()))
}

#[cfg(windows)]
async fn probe_kind(path: &str) -> (String, &'static str, String, String) {
    let Some(root) = win_root(path) else { return (String::new(), "unknown", String::new(), String::new()) };
    if root.starts_with(r"\\") {
        return (root, "network", String::new(), String::new());
    }
    let letter = root.chars().next().unwrap_or('C');
    let script = format!(
        "$l='{letter}'; $v=Get-Volume -DriveLetter $l -ErrorAction SilentlyContinue; $p=Get-Partition -DriveLetter $l -ErrorAction SilentlyContinue; $bus=''; $med=''; \
         if($p){{ $d=Get-Disk -Number $p.DiskNumber -ErrorAction SilentlyContinue; if($d){{ $bus=[string]$d.BusType; \
         $pd=Get-PhysicalDisk -ErrorAction SilentlyContinue | Where-Object {{ $_.DeviceId -eq [string]$d.Number }} | Select-Object -First 1; \
         if($pd){{ $med=[string]$pd.MediaType }} }} }}; '{{0}}|{{1}}|{{2}}|{{3}}' -f $v.DriveType,$bus,$med,$v.FileSystemLabel"
    );
    match run_text("powershell", &["-NoProfile", "-NonInteractive", "-Command", &script]).await.as_deref().and_then(parse_vol) {
        Some((kind, media, label)) => (root, kind, media, label),
        None => (root, "unknown", String::new(), String::new()),
    }
}

#[cfg(target_os = "linux")]
async fn probe_kind(path: &str) -> (String, &'static str, String, String) {
    let Some(line) = run_text("findmnt", &["-n", "-o", "TARGET,SOURCE,FSTYPE", "--target", path]).await else {
        return (String::new(), "unknown", String::new(), String::new());
    };
    let toks: Vec<&str> = line.split_whitespace().collect();
    if toks.len() < 3 {
        return (String::new(), "unknown", String::new(), String::new());
    }
    let (fstype, source) = (toks[toks.len() - 1], toks[toks.len() - 2]);
    let root = toks[..toks.len() - 2].join(" ");
    if matches!(fstype, "nfs" | "nfs4" | "cifs" | "smbfs" | "smb3" | "fuse.sshfs") {
        return (root, "network", String::new(), String::new());
    }
    if source.starts_with("/dev/") {
        if let Some((kind, media)) = run_text("lsblk", &["-s", "-n", "-o", "ROTA,RM,TRAN", source]).await.as_deref().and_then(parse_lsblk) {
            return (root, kind, media, String::new());
        }
    }
    (root, "unknown", String::new(), String::new())
}

#[cfg(not(any(windows, target_os = "linux")))]
async fn probe_kind(_path: &str) -> (String, &'static str, String, String) {
    (String::new(), "unknown", String::new(), String::new())
}

/// Pengukuran jenis disk memanggil PowerShell/lsblk, jadi hasilnya dipakai ulang sebentar per volume.
fn volume_cache() -> &'static std::sync::Mutex<HashMap<String, (std::time::Instant, (String, &'static str, String, String))>> {
    static C: std::sync::OnceLock<std::sync::Mutex<HashMap<String, (std::time::Instant, (String, &'static str, String, String))>>> = std::sync::OnceLock::new();
    C.get_or_init(|| std::sync::Mutex::new(HashMap::new()))
}

/// Cari tahu disk tempat `path` berada (jenis, label, terhubung atau tidak, ruang bebas).
pub async fn locate(path: &Path) -> Source {
    let p = crate::home::s(path);
    // Kunci cache: akar Windows kalau ada, kalau tidak jalur itu sendiri.
    let key = win_root(&p).unwrap_or_else(|| p.clone());
    let cached = volume_cache().lock().unwrap().get(&key).filter(|(t, _)| t.elapsed() < Duration::from_secs(20)).map(|(_, v)| v.clone());
    let (root, kind, media, label) = match cached {
        Some(v) => v,
        None => {
            let v = probe_kind(&p).await;
            volume_cache().lock().unwrap().insert(key, (std::time::Instant::now(), v.clone()));
            v
        }
    };
    let probe = if root.is_empty() { path.to_path_buf() } else { std::path::PathBuf::from(&root) };
    let connected = tokio::time::timeout(Duration::from_secs(3), tokio::task::spawn_blocking({
        let probe = probe.clone();
        move || probe.exists()
    }))
    .await
    .ok()
    .and_then(|r| r.ok())
    .unwrap_or(false);
    let (free, total) = if connected {
        let di = storage::disk_info(&probe);
        (di["free"].as_u64(), di["size"].as_u64())
    } else {
        (None, None)
    };
    Source { root, kind: kind.to_string(), media, label, connected, free, total }
}

/// Pesan galat bila berkas model tidak ada. Kalau penyebabnya disk eksternal yang belum dicolok, katakan itu.
pub fn missing_message(path: &str) -> String {
    #[cfg(windows)]
    {
        if let Some(root) = win_root(path) {
            if !Path::new(&root).exists() {
                let what = if root.starts_with(r"\\") { "Drive jaringan" } else { "Disk" };
                return format!("{what} {root} tidak terhubung, jadi berkas model tidak bisa dibaca: {path}. Colokkan disk itu lalu muat modelnya lagi.");
            }
        }
    }
    let ext_hint = ["/media/", "/mnt/", "/run/media/", "/Volumes/"].iter().any(|d| path.starts_with(d));
    if ext_hint {
        format!("Berkas model hilang: {path}. Kalau berkasnya ada di disk eksternal, pastikan disknya sudah terhubung.")
    } else {
        format!("Berkas model hilang: {path}")
    }
}

// ============================================================================================ perencana

#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub fits: bool,
    /// "gpu" | "gpu+ram" | "gpu+ram+ssd" | "ram" | "ram+ssd" | "tidak-muat"
    pub mode: &'static str,
    pub speed: &'static str,
    pub ctx: u64,
    pub ngl: Option<i64>,
    pub n_cpu_moe: Option<u64>,
    pub no_mmap: bool,
    pub tensor_split: Vec<f64>,
    pub cuda_devices: Option<String>,
    pub vram_use: u64,
    pub ram_use: u64,
    pub ssd_use: u64,
    pub vram_budget: u64,
    pub ram_budget: u64,
    pub kv_bytes: u64,
    pub notes: Vec<String>,
}

pub fn fmt_b(b: u64) -> String {
    if b >= GIB {
        format!("{:.1} GB", b as f64 / GIB as f64)
    } else {
        format!("{} MB", b / MIB)
    }
}

/// Anggaran VRAM tiap GPU yang aktif: min(batas, total − cadangan), dan bila `use_free` juga ≤ sisa saat ini.
pub fn gpu_budgets(hw: &Hw, c: &Cfg, use_free: bool) -> Vec<(Gpu, u64)> {
    hw.gpus
        .iter()
        .filter_map(|g| {
            let gc = c.gpu.get(&g.id).cloned().unwrap_or(GpuCfg { enabled: true, max: 0, reserve: 0 });
            if !gc.enabled {
                return None;
            }
            let max = if gc.max > 0 { gc.max } else if c.vram_max > 0 { c.vram_max } else { g.total };
            let reserve = if gc.reserve > 0 { gc.reserve } else if c.vram_reserve > 0 { c.vram_reserve } else { AUTO_VRAM_RESERVE };
            let mut b = max.min(g.total).min(g.total.saturating_sub(reserve));
            if use_free {
                b = b.min(g.free.saturating_sub(128 * MIB));
            }
            Some((g.clone(), b))
        })
        .collect()
}

/// `use_free`: batasi juga dengan RAM yang benar-benar kosong sekarang. RAM terlalu penuh membuat Windows/Linux memakai
/// pagefile/swap di SSD (menulis terus-menerus = menggerus SSD dan membuat semuanya macet), jadi dihindari sejak perencanaan.
pub fn ram_budget_now(hw: &Hw, c: &Cfg, use_free: bool) -> u64 {
    let b = ram_budget(hw, c);
    if use_free && hw.ram_free > 0 {
        b.min(hw.ram_free.saturating_sub(512 * MIB))
    } else {
        b
    }
}

pub fn ram_budget(hw: &Hw, c: &Cfg) -> u64 {
    if hw.ram_total == 0 {
        return if c.ram_max > 0 { c.ram_max } else { u64::MAX / 4 };
    }
    let reserve = if c.ram_reserve > 0 { c.ram_reserve } else { Cfg::auto_ram_reserve(hw.ram_total) };
    let max = if c.ram_max > 0 { c.ram_max.min(hw.ram_total) } else { hw.ram_total };
    max.min(hw.ram_total.saturating_sub(reserve))
}

struct Place {
    mode: &'static str,
    ngl: i64,
    moe: Option<u64>,
    vram: u64,
    ram: u64,
    ssd: u64,
}

#[allow(clippy::too_many_arguments)]
fn place(meta: &Meta, weights: u64, mm: u64, kv: u64, vram_b: u64, ram_b: u64, ssd_ok: bool, gpu_n: u64) -> Option<Place> {
    let w = weights as f64;
    let l = meta.n_layer.max(1) as f64;
    let kv_l = kv as f64 / l;
    let oh = GPU_OVERHEAD * gpu_n.max(1);
    let host_base = 300 * MIB; // overhead proses di RAM
    let cpu_only = vram_b <= oh;

    // Tempatkan sisa (cpu_need) di RAM, atau alirkan dari SSD.
    let host = |cpu_need: u64, vram: u64, ngl: i64, moe: Option<u64>, mode_ram: &'static str, mode_ssd: &'static str| -> Option<Place> {
        let need = cpu_need + host_base + if cpu_only { mm } else { 0 };
        if need <= ram_b {
            return Some(Place { mode: mode_ram, ngl, moe, vram, ram: need, ssd: 0 });
        }
        if !ssd_ok {
            return None;
        }
        // Bobot dibaca lewat mmap: RAM cukup untuk himpunan kerja saja.
        let frac = match meta.moe() {
            Some((ne, nu)) => (nu as f64 / ne as f64 + 0.1).min(1.0),
            None => 0.25,
        };
        let min_ram = (cpu_need as f64 * frac) as u64 + host_base;
        if min_ram > ram_b {
            return None;
        }
        Some(Place { mode: mode_ssd, ngl, moe, vram, ram: ram_b.min(need), ssd: need.saturating_sub(ram_b) })
    };

    if cpu_only {
        return host(weights + kv, 0, 0, None, "ram", "ram+ssd");
    }

    let full = weights + mm + kv + oh;
    if full <= vram_b {
        return Some(Place { mode: "gpu", ngl: 99, moe: None, vram: full, ram: host_base, ssd: 0 });
    }

    if let Some(_) = meta.moe() {
        let e = w * MOE_EXPERT_FRACTION / l; // expert per layer
        let a = w * (1.0 - MOE_EXPERT_FRACTION) / l; // attention/norm per layer
        let base_gpu = oh as f64 + mm as f64 + (a + kv_l) * l;
        if base_gpu <= vram_b as f64 {
            // Semua attention + KV di GPU; sebagian expert dipindah ke RAM/SSD (--n-cpu-moe).
            let over = full as f64 - vram_b as f64;
            let n = ((over / e).ceil().max(1.0) as u64).min(meta.n_layer.max(1));
            let cpu_need = (n as f64 * e) as u64;
            return host(cpu_need, full.saturating_sub(cpu_need), 99, Some(n), "gpu+ram", "gpu+ram+ssd");
        }
        // Bahkan attention + KV tidak muat: sebagian layer ke CPU, semua expert di CPU.
        let per = a + kv_l;
        let gl = (((vram_b as f64 - oh as f64 - mm as f64) / per).floor().max(0.0) as u64).min(meta.n_layer.max(1));
        let cpu_need = (w * MOE_EXPERT_FRACTION + (l - gl as f64) * per) as u64;
        let vram = oh + mm + (gl as f64 * per) as u64;
        return host(cpu_need, vram, gl as i64, Some(meta.n_layer.max(1)), "gpu+ram", "gpu+ram+ssd");
    }

    // Model padat: pindahkan layer ke GPU sebanyak yang muat (KV tiap layer ikut layernya).
    let per = w / l + kv_l;
    let gl = (((vram_b as f64 - oh as f64 - mm as f64) / per).floor().max(0.0) as u64).min(meta.n_layer.max(1));
    if gl as f64 >= l {
        return Some(Place { mode: "gpu", ngl: 99, moe: None, vram: full, ram: host_base, ssd: 0 });
    }
    let cpu_need = ((l - gl as f64) * per) as u64;
    let vram = oh + mm + (gl as f64 * per) as u64;
    host(cpu_need, vram, gl as i64, None, if gl == 0 { "ram" } else { "gpu+ram" }, if gl == 0 { "ram+ssd" } else { "gpu+ram+ssd" })
}

fn speed_of(mode: &str) -> &'static str {
    match mode {
        "gpu" => "cepat",
        "gpu+ram" => "sedang",
        _ => "lambat",
    }
}

/// Rencana muat satu model. Murni (tanpa I/O) supaya mudah diuji.
pub fn plan(meta: &Meta, weights: u64, mmproj: u64, ctx_want: u64, hw: &Hw, c: &Cfg, use_free: bool) -> Plan {
    let budgets = gpu_budgets(hw, c, use_free);
    let vram_b: u64 = budgets.iter().map(|(_, b)| *b).sum();
    let ram_b = ram_budget_now(hw, c, use_free);
    let kv_tok = meta.kv_per_token(weights);
    let floor = if c.shrink_ctx { MIN_CTX.min(ctx_want) } else { ctx_want };

    let mut notes: Vec<String> = vec![];
    let mut ctx = ctx_want.max(256);
    let found = loop {
        let kv = kv_tok.saturating_mul(ctx);
        if let Some(p) = place(meta, weights, mmproj, kv, vram_b, ram_b, c.ssd_stream, budgets.len() as u64) {
            break Some((p, kv));
        }
        if ctx <= floor {
            break None;
        }
        ctx = (ctx / 2).max(floor);
    };

    let cuda_devices = if hw.nvidia && !hw.gpus.is_empty() && budgets.len() < hw.gpus.len() {
        Some(if budgets.is_empty() { "-1".to_string() } else { budgets.iter().map(|(g, _)| g.index.to_string()).collect::<Vec<_>>().join(",") })
    } else {
        None
    };
    let tensor_split = if budgets.len() > 1 {
        let tot: f64 = budgets.iter().map(|(_, b)| *b as f64).sum::<f64>().max(1.0);
        budgets.iter().map(|(_, b)| ((*b as f64 / tot) * 1000.0).round() / 1000.0).collect()
    } else {
        vec![]
    };

    match found {
        Some((p, kv)) => {
            if ctx < ctx_want {
                notes.push(format!("Konteks diturunkan dari {ctx_want} ke {ctx} token supaya muat dalam batas memori."));
            }
            if p.ssd > 0 {
                notes.push(format!("± {} dibaca dari SSD saat berjalan. Jalan, tapi jauh lebih lambat.", fmt_b(p.ssd)));
            }
            if let Some(n) = p.moe {
                notes.push(format!("Expert MoE di {n} layer ditaruh di RAM/SSD, attention + KV tetap di GPU."));
            }
            if meta.n_layer == 0 {
                notes.push("Metadata GGUF tidak terbaca penuh; angka di sini tebakan kasar.".into());
            }
            Plan {
                fits: true,
                mode: p.mode,
                speed: speed_of(p.mode),
                ctx,
                ngl: Some(p.ngl),
                n_cpu_moe: p.moe.filter(|n| *n > 0),
                no_mmap: !c.ssd_stream,
                tensor_split,
                cuda_devices,
                vram_use: p.vram,
                ram_use: p.ram,
                ssd_use: p.ssd,
                vram_budget: vram_b,
                ram_budget: ram_b,
                kv_bytes: kv,
                notes,
            }
        }
        None => {
            notes.push(format!(
                "Tidak muat: model {} + konteks {} token melebihi batas (VRAM {}, RAM {}{}).",
                fmt_b(weights),
                floor,
                fmt_b(vram_b),
                fmt_b(ram_b),
                if c.ssd_stream { ", SSD sudah diizinkan" } else { "; izinkan SSD atau longgarkan batas" }
            ));
            notes.push("Pilih kuantisasi lebih kecil (mis. Q4), longgarkan batas, atau aktifkan aliran SSD.".into());
            Plan {
                fits: false,
                mode: "tidak-muat",
                speed: "-",
                ctx: ctx_want,
                ngl: None,
                n_cpu_moe: None,
                no_mmap: false,
                tensor_split,
                cuda_devices,
                vram_use: 0,
                ram_use: 0,
                ssd_use: 0,
                vram_budget: vram_b,
                ram_budget: ram_b,
                kv_bytes: kv_tok.saturating_mul(ctx_want),
                notes,
            }
        }
    }
}

/// Seperti `plan`, tapi memperhitungkan di disk mana berkas modelnya berada (`src`).
/// Model di HDD / disk eksternal: bobot tidak dialirkan dari disk itu kecuali diizinkan, dan model yang muat penuh
/// di RAM/VRAM dibaca sekali ke memori (`--no-mmap`) supaya disk boleh dicabut dan tidak ada akses lambat saat berjalan.
#[allow(clippy::too_many_arguments)]
pub fn plan_src(meta: &Meta, weights: u64, mmproj: u64, ctx_want: u64, hw: &Hw, c: &Cfg, use_free: bool, src: Option<&Source>) -> Plan {
    let slow = src.is_some_and(|s| s.slow());
    let external = src.is_some_and(|s| s.external());
    let mut eff = c.clone();
    let blocked = slow && c.ssd_stream && !c.ext_stream;
    if blocked {
        eff.ssd_stream = false;
    }
    let mut p = plan(meta, weights, mmproj, ctx_want, hw, &eff, use_free);
    let Some(s) = src else { return p };
    if !slow && !external {
        return p;
    }
    let name = s.title();
    if !p.fits {
        if blocked {
            p.notes.insert(0, format!(
                "Model ini ada di {name}. Mengalirkan bobot dari disk seperti itu sangat lambat, jadi dimatikan. \
                 Salin model ke SSD internal, atau izinkan aliran dari disk eksternal/HDD di bagian Lokasi model."
            ));
        }
        return p;
    }
    if blocked {
        // `no_mmap` dari perencana dasar hanya karena aliran dimatikan di sini, bukan pilihan pengguna.
        p.no_mmap = !c.ssd_stream;
    }
    if slow {
        // Perkiraan kasar: HDD atau USB non-SSD membaca sekitar 100 MB/s.
        let secs = weights / (100 * MIB);
        if secs >= 20 {
            let t = if secs >= 90 { format!("± {} menit", (secs + 30) / 60) } else { format!("± {secs} detik") };
            p.notes.push(format!("Model dibaca dari {name}: memuat pertama kali butuh {t}."));
        }
    }
    if p.ssd_use > 0 {
        p.notes.push(format!("Bobot sebanyak ± {} mengalir dari {name} saat berjalan, jauh lebih lambat daripada SSD internal.", fmt_b(p.ssd_use)));
    } else if external && c.ext_copy_ram {
        p.no_mmap = true;
        p.notes.push(format!("Bobot dibaca penuh ke RAM/VRAM saat dimuat (--no-mmap), jadi {name} boleh dicabut setelah model siap."));
    }
    p
}

pub fn plan_json(p: &Plan) -> Value {
    json!({
        "fits": p.fits, "mode": p.mode, "speed": p.speed, "ctx": p.ctx, "ngl": p.ngl, "nCpuMoe": p.n_cpu_moe,
        "noMmap": p.no_mmap, "tensorSplit": p.tensor_split, "cudaDevices": p.cuda_devices,
        "vramUse": p.vram_use, "ramUse": p.ram_use, "ssdUse": p.ssd_use,
        "vramBudget": p.vram_budget, "ramBudget": p.ram_budget, "kvBytes": p.kv_bytes, "notes": p.notes,
    })
}

// ============================================================================================ model → rencana

/// Ukuran bobot (semua shard) dan mmproj dari entri registri model lokal. `None` untuk model API/Ollama tanpa berkas.
fn model_files(m: &Value) -> Option<(std::path::PathBuf, u64, u64)> {
    let paths: Vec<&str> = m["paths"].as_array()?.iter().filter_map(Value::as_str).collect();
    let first = std::path::PathBuf::from(paths.first()?);
    let weights: u64 = paths.iter().filter_map(|p| std::fs::metadata(p).ok()).map(|x| x.len()).sum();
    if weights == 0 {
        return None;
    }
    let mm = m["mmprojPath"].as_str().and_then(|p| std::fs::metadata(p).ok()).map(|x| x.len()).unwrap_or(0);
    Some((first, weights, mm))
}

/// Hasil yang dipakai `engine.rs` saat membangun argumen llama-server.
#[derive(Clone, Debug, Default)]
pub struct Applied {
    pub ctx: u64,
    pub ngl: Option<i64>,
    pub n_cpu_moe: Option<u64>,
    pub no_mmap: bool,
    pub tensor_split: Vec<f64>,
    pub env: Vec<(String, String)>,
    pub summary: String,
    /// Pemberitahuan untuk pengguna: (level "info"|"warn"|"err", pesan). Dikirim ke layar lewat kanal peristiwa.
    pub notices: Vec<(String, String)>,
}

/// Rencana untuk dipakai saat memuat model. `None` = fitur mati / bukan model berkas → perilaku lama.
pub async fn for_engine(model: &Value, settings: &Value, models_dir: Option<&Path>) -> Option<Applied> {
    let cfg = Cfg::from_settings(settings);
    if !cfg.enabled || !cfg.llama_follow {
        return None;
    }
    let (first, weights, mm) = model_files(model)?;
    let meta = tokio::task::spawn_blocking({
        let first = first.clone();
        move || read_meta(&first)
    })
    .await
    .ok()
    .flatten()
    .unwrap_or_default();
    let hw = detect(models_dir, cfg.vram_manual).await;
    let src = locate(&first).await;
    let ctx = model["ctx"].as_u64().unwrap_or(8192);
    let p = plan_src(&meta, weights, mm, ctx, &hw, &cfg, true, Some(&src));
    let mut notices: Vec<(String, String)> = hw.problems.iter().map(|m| ("warn".to_string(), m.clone())).collect();
    if meta.n_layer == 0 {
        notices.push(("warn".into(), "Metadata model tidak terbaca penuh, jadi rencana sumber daya hanya perkiraan kasar.".into()));
    }
    let mut env = vec![];
    if let Some(d) = &p.cuda_devices {
        env.push(("CUDA_VISIBLE_DEVICES".to_string(), d.clone()));
    }
    if !p.fits {
        let why = p.notes.first().cloned().unwrap_or_default();
        notices.push(("warn".into(), format!("{why} NeVa tetap mencoba memuat dengan pengaturan bawaan llama.cpp; bila gagal, longgarkan batas di Pengaturan → Sumber daya.")));
        return Some(Applied { ctx, env, summary: format!("Batas sumber daya: {why}"), notices, ..Default::default() });
    }
    for n in &p.notes {
        let level = if p.ssd_use > 0 && n.contains("SSD") { "warn" } else { "info" };
        notices.push((level.into(), n.clone()));
    }
    let summary = format!(
        "Rencana: {} · {} · konteks {} · VRAM ±{} · RAM ±{}{}",
        p.mode,
        p.speed,
        p.ctx,
        fmt_b(p.vram_use),
        fmt_b(p.ram_use),
        if p.ssd_use > 0 { format!(" · SSD ±{}", fmt_b(p.ssd_use)) } else { String::new() }
    );
    Some(Applied { ctx: p.ctx, ngl: p.ngl, n_cpu_moe: p.n_cpu_moe, no_mmap: p.no_mmap, tensor_split: p.tensor_split, env, summary, notices })
}

/// Cadangan SSD yang harus tersisa setelah unduhan (0 bila tidak diatur).
pub fn ssd_reserve(settings: &Value) -> u64 {
    Cfg::from_settings(settings).ssd_reserve
}

// ============================================================================================ mesin lain

/// Variabel lingkungan untuk `ollama serve` supaya Ollama ikut batas GPU/VRAM yang diatur di sini.
/// Kosong bila fitur mati atau Ollama diatur tidak ikut. Ollama hanya membacanya saat dijalankan.
pub async fn ollama_env(settings: &Value) -> Vec<(String, String)> {
    let c = Cfg::from_settings(settings);
    if !c.enabled || !c.ollama_follow {
        return vec![];
    }
    let hw = detect(None, c.vram_manual).await;
    ollama_env_for(&hw, &c)
}

pub fn ollama_env_for(hw: &Hw, c: &Cfg) -> Vec<(String, String)> {
    // NeVa memang hanya memakai satu model sekaligus; ini mencegah Ollama menahan beberapa model di RAM/VRAM.
    let mut env = vec![("OLLAMA_MAX_LOADED_MODELS".to_string(), "1".to_string())];
    if hw.gpus.is_empty() {
        return env;
    }
    let budgets = gpu_budgets(hw, c, false);
    if hw.nvidia && budgets.len() < hw.gpus.len() {
        let v = if budgets.is_empty() { "-1".to_string() } else { budgets.iter().map(|(g, _)| g.index.to_string()).collect::<Vec<_>>().join(",") };
        env.push(("CUDA_VISIBLE_DEVICES".to_string(), v));
    }
    // Ollama hanya punya "overhead" per GPU (byte yang disisakan): pakai yang terbesar dari (total − anggaran).
    let overhead = budgets.iter().map(|(g, b)| g.total.saturating_sub(*b)).max().unwrap_or(0);
    if overhead > 0 {
        env.push(("OLLAMA_GPU_OVERHEAD".to_string(), overhead.to_string()));
    }
    env
}

/// Penyetelan stable-diffusion.cpp (`sd-cli`) menurut VRAM yang tersedia.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SdTune {
    /// Simpan bobot di RAM dan kirim ke GPU seperlunya (`--offload-to-cpu`): hemat VRAM, lebih lambat.
    pub offload: bool,
    pub vae_tiling: bool,
    pub clip_cpu: bool,
    pub env: Vec<(String, String)>,
}

impl SdTune {
    /// Sesuaikan argumen bawaan (`--offload-to-cpu` selalu ada di `sdcpp::build_args`).
    pub fn apply(&self, args: &mut Vec<String>) {
        if !self.offload {
            if let Some(i) = args.iter().position(|a| a == "--offload-to-cpu") {
                args.remove(i);
            }
        }
        for (on, flag) in [(self.vae_tiling, "--vae-tiling"), (self.clip_cpu, "--clip-on-cpu")] {
            if on && !args.iter().any(|a| a == flag) {
                // Sebelum pasangan terakhir `-o <berkas keluaran>`.
                let at = args.len().saturating_sub(2);
                args.insert(at, flag.to_string());
            }
        }
    }
}

pub fn sd_tune_for(hw: &Hw, c: &Cfg, model_bytes: u64, video: bool) -> Option<SdTune> {
    let (follow, mode) = if video { (c.video_follow, c.video_mode.as_str()) } else { (c.image_follow, c.image_mode.as_str()) };
    if !c.enabled || !follow || hw.gpus.is_empty() || model_bytes == 0 {
        return None;
    }
    let budgets = gpu_budgets(hw, c, true);
    let mut env = vec![];
    if hw.nvidia && budgets.len() < hw.gpus.len() {
        let v = if budgets.is_empty() { "-1".to_string() } else { budgets.iter().map(|(g, _)| g.index.to_string()).collect::<Vec<_>>().join(",") };
        env.push(("CUDA_VISIBLE_DEVICES".to_string(), v));
    }
    let best = budgets.iter().map(|(_, b)| *b).max().unwrap_or(0);
    // Gambar: bobot + ± 25% untuk aktivasi + 1 GB untuk VAE dan latent. Video menyimpan banyak frame sekaligus,
    // jadi aktivasinya ± 50% dan VAE + latent 2 GB, dan VAE selalu diproses per potongan.
    let need = if video { model_bytes + model_bytes / 2 + 2 * GIB } else { model_bytes + model_bytes / 4 + GIB };
    let (offload, vae_tiling, clip_cpu) = match mode {
        "hemat" => (true, true, true),
        "cepat" => (false, false, false),
        _ => (best < need, video || best < need + 2 * GIB, best < model_bytes / 2),
    };
    Some(SdTune { offload, vae_tiling, clip_cpu, env })
}

pub async fn sd_tune(settings: &Value, model_bytes: u64, video: bool) -> Option<SdTune> {
    let c = Cfg::from_settings(settings);
    if !c.enabled || !(if video { c.video_follow } else { c.image_follow }) {
        return None;
    }
    let hw = detect(None, c.vram_manual).await;
    sd_tune_for(&hw, &c, model_bytes, video)
}

/// Suara (F5-TTS, Whisper): GPU yang boleh dipakai, dan batas VRAM sebagai pecahan dari VRAM GPU (`NEVA_VRAM_FRACTION`,
/// dibaca sidecar Python). Mode "cpu" atau semua GPU dimatikan → `CUDA_VISIBLE_DEVICES=-1`.
pub fn voice_env_for(hw: &Hw, c: &Cfg) -> Vec<(String, String)> {
    let mut env = vec![];
    if !c.enabled || !c.voice_follow || !hw.nvidia || hw.gpus.is_empty() {
        return env;
    }
    let budgets = gpu_budgets(hw, c, false);
    if c.voice_mode == "cpu" || budgets.is_empty() {
        env.push(("CUDA_VISIBLE_DEVICES".to_string(), "-1".to_string()));
        return env;
    }
    if budgets.len() < hw.gpus.len() {
        env.push(("CUDA_VISIBLE_DEVICES".to_string(), budgets.iter().map(|(g, _)| g.index.to_string()).collect::<Vec<_>>().join(",")));
    }
    // Pecahan memakai GPU pertama yang aktif (sidecar memakai satu GPU).
    let (g, b) = &budgets[0];
    let frac = *b as f64 / (g.total.max(1)) as f64;
    if frac < 0.99 {
        env.push(("NEVA_VRAM_FRACTION".to_string(), format!("{frac:.2}")));
    }
    env
}

/// false → whisper.cpp harus jalan di CPU (`-ng`): mode CPU, atau semua GPU dimatikan di pengaturan.
pub fn voice_gpu_allowed_for(hw: &Hw, c: &Cfg) -> bool {
    if !c.enabled || !c.voice_follow {
        return true;
    }
    c.voice_mode != "cpu" && (hw.gpus.is_empty() || !gpu_budgets(hw, c, false).is_empty())
}

pub async fn voice_env(settings: &Value) -> Vec<(String, String)> {
    let c = Cfg::from_settings(settings);
    if !c.enabled || !c.voice_follow {
        return vec![];
    }
    voice_env_for(&detect(None, c.vram_manual).await, &c)
}

pub async fn voice_gpu_allowed(settings: &Value) -> bool {
    let c = Cfg::from_settings(settings);
    if !c.enabled || !c.voice_follow {
        return true;
    }
    voice_gpu_allowed_for(&detect(None, c.vram_manual).await, &c)
}

/// Argumen peluncuran ComfyUI menurut anggaran VRAM. `None` = pakai logika lama (fitur mati atau ComfyUI tidak ikut).
pub fn comfy_args_for(hw: &Hw, c: &Cfg) -> Option<Vec<String>> {
    if !c.enabled || !c.comfy_follow {
        return None;
    }
    if c.comfy_mode == "cpu" {
        return Some(vec!["--cpu".to_string()]);
    }
    if hw.gpus.is_empty() {
        return None;
    }
    let budgets = gpu_budgets(hw, c, false);
    let Some((gpu, best)) = budgets.iter().max_by_key(|(_, b)| *b).map(|(g, b)| (g.clone(), *b)) else {
        // Semua GPU dimatikan di pengaturan.
        return Some(vec!["--cpu".to_string()]);
    };
    let mut a: Vec<String> = vec![];
    match c.comfy_mode.as_str() {
        "normal" => a.push("--normalvram".into()),
        "low" => a.push("--lowvram".into()),
        "none" => a.push("--novram".into()),
        _ => {
            if best <= 3 * GIB {
                a.push("--novram".into());
            } else if best <= 6 * GIB + 200 * MIB {
                a.push("--lowvram".into());
            }
        }
    }
    let reserve = gpu.total.saturating_sub(best);
    if reserve > 0 {
        a.push("--reserve-vram".into());
        a.push(format!("{:.2}", reserve as f64 / GIB as f64));
    }
    if hw.nvidia && hw.gpus.len() > 1 {
        a.push("--cuda-device".into());
        a.push(gpu.index.to_string());
    }
    Some(a)
}

pub async fn comfy_args(settings: &Value) -> Option<Vec<String>> {
    let c = Cfg::from_settings(settings);
    if !c.enabled || !c.comfy_follow {
        return None;
    }
    let hw = detect(None, c.vram_manual).await;
    comfy_args_for(&hw, &c)
}

// ============================================================================================ API

fn parse(b: &Bytes) -> Value {
    serde_json::from_slice(b).unwrap_or_else(|_| json!({}))
}

fn hw_json(hw: &Hw, c: &Cfg) -> Value {
    let budgets: HashMap<String, u64> = gpu_budgets(hw, c, false).into_iter().map(|(g, b)| (g.id, b)).collect();
    json!({
        "ramTotal": hw.ram_total, "ramFree": hw.ram_free, "ramBudget": ram_budget(hw, c),
        "ramAutoReserve": Cfg::auto_ram_reserve(hw.ram_total), "vramAutoReserve": AUTO_VRAM_RESERVE,
        "nvidia": hw.nvidia,
        "gpus": hw.gpus.iter().map(|g| json!({
            "id": g.id, "index": g.index, "name": g.name, "total": g.total, "free": g.free,
            "budget": budgets.get(&g.id), "enabled": budgets.contains_key(&g.id),
        })).collect::<Vec<_>>(),
        "diskFree": hw.disk_free, "diskTotal": hw.disk_total, "diskAt": hw.disk_at,
        "problems": hw.problems,
    })
}

/// Hasil `detect` yang dipakai ulang 5 detik: pratinjau tab memanggilnya tiap ketikan, dan tiap panggilan memulai
/// proses nvidia-smi/PowerShell. Pemuatan model dan tombol “Periksa ulang” selalu mengukur baru.
async fn detect_cached(dir: Option<&Path>, manual_vram: u64) -> Hw {
    static C: std::sync::Mutex<Option<(std::time::Instant, u64, Hw)>> = std::sync::Mutex::new(None);
    if let Some((t, m, hw)) = C.lock().unwrap().as_ref() {
        if *m == manual_vram && t.elapsed() < Duration::from_secs(5) {
            return hw.clone();
        }
    }
    let hw = detect(dir, manual_vram).await;
    *C.lock().unwrap() = Some((std::time::Instant::now(), manual_vram, hw.clone()));
    hw
}

fn model_dir(st: &AppState) -> Option<std::path::PathBuf> {
    st.store.dir("models")
}

/// Disk-disk tempat model tersimpan (SSD internal, HDD, disk eksternal, jaringan) dan lokasi tiap model.
async fn locations(dir: Option<&Path>, settings: &Value) -> Value {
    // (disk, total bobot model, jumlah model, apakah folder model NeVa)
    let mut vols: Vec<(Source, u64, usize, bool)> = vec![];
    let mut per_model = Map::new();
    if let Some(d) = dir {
        vols.push((locate(d).await, 0, 0, true));
        for m in registry::list(d) {
            let Some(paths) = m["paths"].as_array() else { continue };
            let files: Vec<&str> = paths.iter().filter_map(Value::as_str).collect();
            let Some(first) = files.first() else { continue };
            let bytes: u64 = files.iter().filter_map(|f| std::fs::metadata(f).ok()).map(|x| x.len()).sum();
            let src = locate(Path::new(first)).await;
            if let Some(id) = m["id"].as_str() {
                let mut j = src.to_json();
                j["present"] = json!(bytes > 0);
                per_model.insert(id.to_string(), j);
            }
            match vols.iter_mut().find(|e| !src.root.is_empty() && e.0.root == src.root) {
                Some(e) => {
                    e.1 += bytes;
                    e.2 += 1;
                }
                None => vols.push((src, bytes, 1, false)),
            }
        }
    }
    // Model gambar & video (stable-diffusion.cpp) juga bisa berada di disk eksternal: hitung ke disk tempatnya.
    for m in crate::sdcpp::models(settings) {
        let files: Vec<String> = m["files"].as_object().into_iter().flatten().filter_map(|(_, v)| v.as_str().map(String::from)).collect();
        let Some(first) = files.first() else { continue };
        let bytes: u64 = files.iter().filter_map(|f| std::fs::metadata(f).ok()).map(|x| x.len()).sum();
        let src = locate(Path::new(first)).await;
        match vols.iter_mut().find(|e| !src.root.is_empty() && e.0.root == src.root) {
            Some(e) => {
                e.1 += bytes;
                e.2 += 1;
            }
            None => vols.push((src, bytes, 1, false)),
        }
    }
    let list: Vec<Value> = vols
        .into_iter()
        .map(|(s, bytes, n, is_dir)| {
            let mut j = s.to_json();
            j["bytes"] = json!(bytes);
            j["models"] = json!(n);
            j["modelsDir"] = json!(is_dir);
            j
        })
        .collect();
    json!({ "volumes": list, "modelLocations": per_model })
}

async fn overview(st: &AppState, cfg: &Cfg) -> Value {
    let dir = model_dir(st);
    let hw = detect(dir.as_deref(), cfg.vram_manual).await;
    let loc = locations(dir.as_deref(), &st.store.load_settings()).await;
    json!({ "config": cfg.to_value(), "hw": hw_json(&hw, cfg), "volumes": loc["volumes"], "modelLocations": loc["modelLocations"] })
}

pub async fn get_resources(State(st): State<AppState>) -> Res {
    let cfg = Cfg::from_settings(&st.store.load_settings());
    Ok(Json(overview(&st, &cfg).await))
}

pub async fn put_resources(State(st): State<AppState>, body: Bytes) -> Res {
    let b = parse(&body);
    validate(&b).map_err(ApiError::bad)?;
    let cur = st.store.load_settings();
    // Gabung ke konfigurasi lama supaya bidang yang tidak dikirim tidak berubah, lalu simpan bentuk bakunya.
    let merged = crate::config::merge(&cur["resources"], &b);
    let cfg = Cfg::from_value(&merged);
    st.store.save_settings(&json!({ "resources": cfg.to_value() }))?;
    Ok(Json(overview(&st, &cfg).await))
}

/// Pratinjau rencana untuk satu model dengan konfigurasi (yang belum disimpan pun) — dipakai tombol “Hitung ulang”.
pub async fn post_plan(State(st): State<AppState>, body: Bytes) -> Res {
    let b = parse(&body);
    let settings = st.store.load_settings();
    let cfg = if b["config"].is_object() {
        validate(&b["config"]).map_err(ApiError::bad)?;
        Cfg::from_value(&crate::config::merge(&settings["resources"], &b["config"]))
    } else {
        Cfg::from_settings(&settings)
    };
    let dir = model_dir(&st).ok_or_else(|| ApiError::bad("Pilih lokasi penyimpanan dulu."))?;
    let id = b["modelId"].as_str().map(String::from).or_else(|| settings["activeModel"].as_str().map(String::from));
    let id = id.ok_or_else(|| ApiError::bad("Belum ada model yang dipilih."))?;
    let m = registry::get(&dir, &id).ok_or_else(|| ApiError::bad("Model tidak ada."))?;
    let (first, weights, mm) = model_files(&m).ok_or_else(|| ApiError::bad("Model ini bukan berkas GGUF lokal (model API/Ollama dihitung oleh penyedianya)."))?;
    let src = locate(&first).await;
    let meta = tokio::task::spawn_blocking(move || read_meta(&first)).await?.unwrap_or_default();
    let hw = detect_cached(Some(&dir), cfg.vram_manual).await;
    let ctx = b["ctx"].as_u64().filter(|c| *c >= 256).or(m["ctx"].as_u64()).unwrap_or(8192);
    let p = plan_src(&meta, weights, mm, ctx, &hw, &cfg, false, Some(&src));
    Ok(Json(json!({
        "model": { "id": id, "name": m["name"], "bytes": weights, "mmprojBytes": mm, "ctx": ctx,
                   "layers": meta.n_layer, "moe": meta.moe().map(|(e, u)| json!({ "experts": e, "used": u })), "arch": meta.arch },
        "plan": plan_json(&p),
        "source": src.to_json(),
    })))
}

// ============================================================================================ tes

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn gpu(total_gb: u64, free_gb: u64) -> Gpu {
        Gpu { id: "gpu0".into(), index: 0, name: "Tes".into(), total: total_gb * GIB, free: free_gb * GIB }
    }

    fn hw(ram_gb: u64, vram_gb: u64) -> Hw {
        Hw { ram_total: ram_gb * GIB, ram_free: ram_gb * GIB, gpus: vec![gpu(vram_gb, vram_gb)], nvidia: true, ..Default::default() }
    }

    fn dense(layers: u64) -> Meta {
        Meta { arch: "llama".into(), n_layer: layers, n_embd: 4096, n_head: 32, n_head_kv: 8, n_ctx_train: 32768, ..Default::default() }
    }

    fn moe(layers: u64) -> Meta {
        Meta { n_expert: 128, n_expert_used: 8, ..dense(layers) }
    }

    fn cfg() -> Cfg {
        Cfg { enabled: true, ..Cfg::default() }
    }

    #[test]
    fn nvidia_smi_terbaca() {
        let g = parse_nvidia_smi("0, NVIDIA GeForce GTX 1660 Ti, 6144, 5400\n1, NVIDIA RTX, A4000, 16376, 16000\n");
        assert_eq!(g.len(), 2);
        assert_eq!((g[0].id.as_str(), g[0].total, g[0].free), ("gpu0", 6144 * MIB, 5400 * MIB));
        assert_eq!(g[1].name, "NVIDIA RTX, A4000");
    }

    #[test]
    fn gpu_non_nvidia_terbaca_dari_registri() {
        let g = parse_name_bytes("AMD Radeon RX 6700 XT|12868124672\nIntel(R) UHD Graphics 630|134217728\nNVIDIA GeForce GTX 1660|6442450944\nAMD Radeon RX 6700 XT|12868124672\nrusak\n");
        assert_eq!(g.len(), 1, "{g:?}"); // iGPU, NVIDIA, duplikat, dan baris rusak dibuang
        assert_eq!((g[0].id.as_str(), g[0].total), ("gpu0", 12868124672));
    }

    #[test]
    fn model_kecil_muat_penuh_di_gpu() {
        let p = plan(&dense(32), 4 * GIB, 0, 8192, &hw(32, 12), &cfg(), false);
        assert!(p.fits);
        assert_eq!((p.mode, p.ngl, p.n_cpu_moe), ("gpu", Some(99), None));
        assert_eq!(p.ctx, 8192);
    }

    #[test]
    fn model_padat_besar_sebagian_ke_ram() {
        let p = plan(&dense(40), 16 * GIB, 0, 8192, &hw(32, 8), &cfg(), false);
        assert!(p.fits);
        assert_eq!(p.mode, "gpu+ram");
        let n = p.ngl.unwrap();
        assert!(n > 0 && n < 40, "ngl={n}");
        assert!(p.vram_use <= p.vram_budget);
    }

    #[test]
    fn moe_besar_memindahkan_expert() {
        let p = plan(&moe(48), 20 * GIB, 0, 8192, &hw(32, 8), &cfg(), false);
        assert!(p.fits);
        assert_eq!(p.mode, "gpu+ram");
        assert_eq!(p.ngl, Some(99));
        let n = p.n_cpu_moe.expect("harus ada --n-cpu-moe");
        assert!(n > 0 && n <= 48);
        assert!(p.vram_use <= p.vram_budget);
    }

    #[test]
    fn batas_vram_dipatuhi() {
        let mut c = cfg();
        c.vram_max = 4 * GIB;
        let p = plan(&dense(32), 4 * GIB, 0, 8192, &hw(32, 24), &c, false);
        assert!(p.vram_budget <= 4 * GIB);
        assert_ne!(p.mode, "gpu"); // 4 GB model + KV tidak muat di batas 4 GB
        assert!(p.vram_use <= p.vram_budget);
    }

    #[test]
    fn cadangan_ram_menurunkan_anggaran() {
        let mut c = cfg();
        c.ram_reserve = 20 * GIB;
        assert_eq!(ram_budget(&hw(32, 8), &c), 12 * GIB);
        c.ram_max = 8 * GIB;
        assert_eq!(ram_budget(&hw(32, 8), &c), 8 * GIB);
    }

    #[test]
    fn tanpa_ssd_model_raksasa_tidak_muat() {
        let mut c = cfg();
        c.ssd_stream = false;
        let p = plan(&moe(60), 120 * GIB, 0, 8192, &hw(32, 8), &c, false);
        assert!(!p.fits);
        assert_eq!(p.mode, "tidak-muat");
    }

    #[test]
    fn dengan_ssd_moe_raksasa_jalan_tapi_lambat() {
        let p = plan(&moe(60), 120 * GIB, 0, 8192, &hw(32, 8), &cfg(), false);
        assert!(p.fits, "{:?}", p.notes);
        assert_eq!(p.mode, "gpu+ram+ssd");
        assert_eq!(p.speed, "lambat");
        assert!(p.ssd_use > 0);
        assert!(!p.no_mmap);
    }

    #[test]
    fn konteks_dikecilkan_bila_perlu() {
        // 12 GB VRAM, bobot 10 GB, RAM nyaris tak ada: konteks 131K tidak muat, harus mengecil.
        let mut c = cfg();
        c.ram_max = 1 * GIB;
        c.ssd_stream = false;
        let p = plan(&dense(32), 10 * GIB, 0, 131072, &hw(32, 12), &c, false);
        assert!(p.fits, "{:?}", p.notes);
        assert!(p.ctx < 131072);
        assert!(p.notes.iter().any(|n| n.contains("Konteks diturunkan")));
    }

    #[test]
    fn gpu_dimatikan_jadi_cpu_dan_menyembunyikan_cuda() {
        let mut c = cfg();
        c.gpu.insert("gpu0".into(), GpuCfg { enabled: false, max: 0, reserve: 0 });
        let p = plan(&dense(32), 4 * GIB, 0, 8192, &hw(32, 12), &c, false);
        assert_eq!(p.mode, "ram");
        assert_eq!(p.ngl, Some(0));
        assert_eq!(p.cuda_devices.as_deref(), Some("-1"));
    }

    #[test]
    fn dua_gpu_dapat_tensor_split() {
        let mut h = hw(64, 12);
        h.gpus.push(Gpu { id: "gpu1".into(), index: 1, name: "B".into(), total: 6 * GIB, free: 6 * GIB });
        let p = plan(&dense(40), 16 * GIB, 0, 8192, &h, &cfg(), false);
        assert_eq!(p.tensor_split.len(), 2);
        assert!(p.tensor_split[0] > p.tensor_split[1]);
    }

    #[test]
    fn ram_hampir_penuh_tidak_dianggarkan_agar_tidak_memicu_pagefile() {
        let mut h = hw(32, 8);
        h.ram_free = 6 * GIB; // aplikasi lain memakai 26 GB
        assert!(ram_budget_now(&h, &cfg(), true) <= 6 * GIB - 512 * MIB);
        assert!(ram_budget_now(&h, &cfg(), false) > 20 * GIB);
        let mut c = cfg();
        c.ssd_stream = false;
        // model 30 GB tidak boleh dipaksa masuk RAM yang hanya kosong 6 GB
        let p = plan(&moe(48), 30 * GIB, 0, 8192, &h, &c, true);
        assert!(!p.fits, "{:?}", p.mode);
    }

    #[test]
    fn sisa_vram_saat_ini_membatasi() {
        let mut h = hw(32, 12);
        h.gpus[0].free = 3 * GIB; // aplikasi lain memakai 9 GB
        let a = plan(&dense(32), 4 * GIB, 0, 8192, &h, &cfg(), true);
        let b = plan(&dense(32), 4 * GIB, 0, 8192, &h, &cfg(), false);
        assert!(a.vram_budget < b.vram_budget);
    }

    #[test]
    fn validasi_menolak_angka_aneh() {
        assert!(validate(&json!({ "ram": { "maxGb": -1 } })).is_err());
        assert!(validate(&json!({ "vram": { "reserveGb": "abc" } })).is_err());
        assert!(validate(&json!({ "ram": { "maxGb": 16 }, "ssd": { "reserveGb": 50 } })).is_ok());
    }

    #[test]
    fn config_bolak_balik() {
        let v = json!({ "enabled": true, "ram": { "maxGb": 24, "reserveGb": 4 }, "vram": { "maxGb": 0, "reserveGb": 1.5 },
                        "gpus": { "gpu0": { "enabled": false, "maxGb": 6, "reserveGb": 0 } }, "ssd": { "stream": false, "reserveGb": 40 } });
        let c = Cfg::from_value(&v);
        assert!(c.enabled && !c.ssd_stream);
        assert_eq!((c.ram_max, c.ram_reserve, c.ssd_reserve), (24 * GIB, 4 * GIB, 40 * GIB));
        let c2 = Cfg::from_value(&c.to_value());
        assert_eq!((c2.ram_max, c2.vram_reserve, c2.gpu["gpu0"].max), (24 * GIB, (1.5 * GIB as f64) as u64, 6 * GIB));
        assert!(!c2.gpu["gpu0"].enabled);
    }

    fn gguf_bytes() -> Vec<u8> {
        fn s(v: &mut Vec<u8>, t: &str) {
            v.extend((t.len() as u64).to_le_bytes());
            v.extend(t.as_bytes());
        }
        let mut v = b"GGUF".to_vec();
        v.extend(3u32.to_le_bytes());
        v.extend(0u64.to_le_bytes());
        v.extend(8u64.to_le_bytes());
        s(&mut v, "general.architecture");
        v.extend(8u32.to_le_bytes());
        s(&mut v, "qwen3moe");
        for (k, n) in [("block_count", 48u32), ("embedding_length", 2048), ("context_length", 40960), ("expert_count", 128), ("expert_used_count", 8)] {
            s(&mut v, &format!("qwen3moe.{k}"));
            v.extend(4u32.to_le_bytes());
            v.extend(n.to_le_bytes());
        }
        // head_count sebagai array uint32 (beberapa arsitektur) → ambil nilai terbesar
        s(&mut v, "qwen3moe.attention.head_count");
        v.extend(9u32.to_le_bytes());
        v.extend(4u32.to_le_bytes());
        v.extend(2u64.to_le_bytes());
        v.extend(32u32.to_le_bytes());
        v.extend(16u32.to_le_bytes());
        s(&mut v, "tokenizer.ggml.tokens"); // berhenti di sini
        v
    }

    #[test]
    fn gguf_header_terbaca() {
        let m = read_meta_from(&mut Cursor::new(gguf_bytes())).expect("meta");
        assert_eq!(m.arch, "qwen3moe");
        assert_eq!((m.n_layer, m.n_embd, m.n_ctx_train), (48, 2048, 40960));
        assert_eq!(m.moe(), Some((128, 8)));
        assert_eq!(m.n_head, 32);
    }

    #[test]
    fn bukan_gguf_ditolak() {
        assert!(read_meta_from(&mut Cursor::new(b"NOPE0000000000000000".to_vec())).is_none());
    }

    // ------------------------------------------------------------------ lokasi disk & mesin lain

    fn vol(kind: &str, media: &str) -> Source {
        Source { root: r"E:\".into(), kind: kind.into(), media: media.into(), connected: true, ..Default::default() }
    }

    #[test]
    fn akar_volume_windows_dikenali() {
        assert_eq!(win_root(r"e:\models\a.gguf"), Some(r"E:\".to_string()));
        assert_eq!(win_root(r"\\?\D:\x"), Some(r"D:\".to_string()));
        assert_eq!(win_root(r"\\nas\share\dir\a.gguf"), Some(r"\\nas\share".to_string()));
        assert_eq!(win_root("/media/x"), None);
        assert_eq!(win_root(r"\\nas"), None);
    }

    #[test]
    fn jenis_disk_dari_windows() {
        assert_eq!(classify("Removable", "USB", "Unspecified"), "usb");
        assert_eq!(classify("Fixed", "SATA", "HDD"), "hdd");
        assert_eq!(classify("Fixed", "NVMe", "SSD"), "ssd");
        assert_eq!(classify("Remote", "", ""), "network");
        assert_eq!(classify("Fixed", "", ""), "unknown");
        // HDD di casing USB tetap "usb" (eksternal), medianya HDD.
        assert_eq!(parse_vol("Fixed|USB|HDD|Cadangan\n"), Some(("usb", "hdd".to_string(), "Cadangan".to_string())));
        assert_eq!(parse_vol("Fixed|NVMe||\n"), Some(("ssd", "ssd".to_string(), String::new())));
        assert_eq!(parse_vol("bukan keluaran yang benar"), None);
    }

    #[test]
    fn jenis_disk_dari_lsblk() {
        assert_eq!(parse_lsblk("1 0 sata\n"), Some(("hdd", "hdd".to_string())));
        assert_eq!(parse_lsblk("0 0 nvme\n"), Some(("ssd", "ssd".to_string())));
        assert_eq!(parse_lsblk("0 1 usb\n0 0\n"), Some(("usb", "ssd".to_string())));
        assert_eq!(parse_lsblk("1 1 usb\n"), Some(("usb", "hdd".to_string())));
        assert_eq!(parse_lsblk("tidak jelas\n"), None);
    }

    #[test]
    fn sumber_lambat_dan_eksternal() {
        assert!(vol("usb", "hdd").slow() && vol("usb", "hdd").external());
        assert!(!vol("usb", "ssd").slow() && vol("usb", "ssd").external());
        assert!(vol("hdd", "hdd").slow() && !vol("hdd", "hdd").external());
        assert!(!vol("ssd", "ssd").slow() && !vol("ssd", "ssd").external());
        assert_eq!(vol("usb", "hdd").title(), r"HDD eksternal (E:\)");
    }

    #[test]
    fn model_raksasa_di_hdd_eksternal_tidak_dialirkan_diam_diam() {
        let src = vol("usb", "hdd");
        let p = plan_src(&moe(60), 120 * GIB, 0, 8192, &hw(32, 8), &cfg(), false, Some(&src));
        assert!(!p.fits);
        assert!(p.notes[0].contains("Model ini ada di"), "{:?}", p.notes);
        let mut c = cfg();
        c.ext_stream = true;
        let p = plan_src(&moe(60), 120 * GIB, 0, 8192, &hw(32, 8), &c, false, Some(&src));
        assert!(p.fits, "{:?}", p.notes);
        assert!(p.ssd_use > 0);
        assert!(p.notes.iter().any(|n| n.contains("mengalir dari")), "{:?}", p.notes);
        // SSD internal: perilaku lama.
        let p = plan_src(&moe(60), 120 * GIB, 0, 8192, &hw(32, 8), &cfg(), false, Some(&vol("ssd", "ssd")));
        assert!(p.fits && p.ssd_use > 0);
    }

    #[test]
    fn model_muat_di_disk_eksternal_dibaca_penuh_ke_memori() {
        let m = dense(32);
        let p = plan_src(&m, 6 * GIB, 0, 8192, &hw(32, 12), &cfg(), false, Some(&vol("usb", "hdd")));
        assert!(p.fits, "{:?}", p.notes);
        assert_eq!((p.mode, p.ssd_use), ("gpu", 0));
        assert!(p.no_mmap);
        assert!(p.notes.iter().any(|n| n.contains("--no-mmap")), "{:?}", p.notes);
        // Internal: sama persis dengan `plan` biasa.
        let internal = plan_src(&m, 6 * GIB, 0, 8192, &hw(32, 12), &cfg(), false, Some(&vol("ssd", "ssd")));
        assert_eq!(internal, plan(&m, 6 * GIB, 0, 8192, &hw(32, 12), &cfg(), false));
        // Dimatikan pengguna.
        let mut c = cfg();
        c.ext_copy_ram = false;
        assert!(!plan_src(&m, 6 * GIB, 0, 8192, &hw(32, 12), &c, false, Some(&vol("usb", "hdd"))).no_mmap);
    }

    #[test]
    fn pesan_berkas_hilang_menyebut_disk_eksternal() {
        assert!(missing_message("/media/rudi/disk/a.gguf").contains("disk eksternal"));
        assert_eq!(missing_message("/tmp/a.gguf"), "Berkas model hilang: /tmp/a.gguf");
    }

    #[test]
    fn konfigurasi_mesin_dan_eksternal_bolak_balik() {
        let v = json!({ "enabled": true, "engines": { "image": { "mode": "hemat" }, "comfy": { "follow": false, "mode": "low" } },
                        "external": { "allowStream": true, "copyToRam": false } });
        let c = Cfg::from_value(&v);
        assert!(c.llama_follow && c.ollama_follow && c.image_follow && !c.comfy_follow);
        assert_eq!((c.image_mode.as_str(), c.comfy_mode.as_str()), ("hemat", "low"));
        let v = Cfg::from_value(&json!({ "engines": { "video": { "follow": false, "mode": "cepat" }, "voice": { "mode": "cpu" } } }));
        assert!(!v.video_follow && v.voice_follow);
        assert_eq!((v.video_mode.as_str(), v.voice_mode.as_str()), ("cepat", "cpu"));
        assert!(validate(&json!({ "engines": { "voice": { "mode": "gpu" } } })).is_err());
        assert!(c.ext_stream && !c.ext_copy_ram);
        let again = Cfg::from_value(&c.to_value());
        assert_eq!((again.image_mode, again.comfy_mode, again.comfy_follow, again.ext_stream, again.ext_copy_ram),
                   ("hemat".to_string(), "low".to_string(), false, true, false));
        // Mode asing jatuh ke otomatis, dan ditolak saat disimpan.
        assert_eq!(Cfg::from_value(&json!({ "engines": { "image": { "mode": "ngawur" } } })).image_mode, "auto");
        assert!(validate(&json!({ "engines": { "image": { "mode": "ngawur" } } })).is_err());
        assert!(validate(&json!({ "engines": { "comfy": { "mode": "low" } } })).is_ok());
    }

    #[test]
    fn ollama_mengikuti_anggaran_vram() {
        let env = ollama_env_for(&hw(16, 4), &cfg());
        let get = |k: &str| env.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
        assert_eq!(get("OLLAMA_MAX_LOADED_MODELS").as_deref(), Some("1"));
        assert_eq!(get("OLLAMA_GPU_OVERHEAD"), Some(AUTO_VRAM_RESERVE.to_string()));
        assert_eq!(get("CUDA_VISIBLE_DEVICES"), None);
        // GPU dimatikan → Ollama dipaksa CPU.
        let mut c = cfg();
        c.gpu.insert("gpu0".into(), GpuCfg { enabled: false, max: 0, reserve: 0 });
        let env = ollama_env_for(&hw(16, 4), &c);
        assert!(env.contains(&("CUDA_VISIBLE_DEVICES".to_string(), "-1".to_string())));
        assert!(!env.iter().any(|(k, _)| k == "OLLAMA_GPU_OVERHEAD"));
    }

    #[test]
    fn gambar_hemat_vram_hanya_bila_perlu() {
        // Fitur mati atau mesin tidak ikut → tidak mengubah apa pun.
        assert_eq!(sd_tune_for(&hw(16, 4), &Cfg::default(), GIB, false), None);
        let mut off = cfg();
        off.image_follow = false;
        assert_eq!(sd_tune_for(&hw(16, 4), &off, GIB, false), None);
        // 3,5 GB anggaran: model 1 GB muat penuh (tanpa offload), model 4 GB tidak.
        let small = sd_tune_for(&hw(16, 4), &cfg(), GIB, false).unwrap();
        assert!(!small.offload && small.vae_tiling && !small.clip_cpu);
        let big = sd_tune_for(&hw(16, 4), &cfg(), 4 * GIB, false).unwrap();
        assert!(big.offload && big.vae_tiling);
        let mut c = cfg();
        c.image_mode = "hemat".into();
        assert!(sd_tune_for(&hw(16, 24), &c, GIB, false).unwrap().offload);
        // Video: model yang sama lebih boros, VAE selalu per potongan, dan diatur terpisah dari gambar.
        let v = sd_tune_for(&hw(16, 24), &cfg(), GIB, true).unwrap();
        assert!(!v.offload && v.vae_tiling);
        assert!(sd_tune_for(&hw(16, 4), &cfg(), 2 * GIB, true).unwrap().offload);
        assert!(!sd_tune_for(&hw(16, 4), &cfg(), 2 * GIB, false).unwrap().offload);
        let mut vo = cfg();
        vo.video_follow = false;
        assert_eq!(sd_tune_for(&hw(16, 4), &vo, GIB, true), None);
        assert!(sd_tune_for(&hw(16, 4), &vo, GIB, false).is_some());
        let mut args: Vec<String> = ["-M", "img_gen", "--diffusion-fa", "--offload-to-cpu", "-o", "x.png"].iter().map(|s| s.to_string()).collect();
        small.apply(&mut args);
        assert_eq!(args, ["-M", "img_gen", "--diffusion-fa", "--vae-tiling", "-o", "x.png"]);
    }

    #[test]
    fn suara_mengikuti_gpu_dan_batas_vram() {
        let get = |env: &[(String, String)], k: &str| env.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
        // Fitur mati → tidak mengubah apa pun.
        assert!(voice_env_for(&hw(16, 4), &Cfg::default()).is_empty());
        assert!(voice_gpu_allowed_for(&hw(16, 4), &Cfg::default()));
        // 3,5 dari 4 GB → pecahan 0,88.
        let env = voice_env_for(&hw(16, 4), &cfg());
        assert_eq!(get(&env, "NEVA_VRAM_FRACTION").as_deref(), Some("0.88"));
        assert_eq!(get(&env, "CUDA_VISIBLE_DEVICES"), None);
        // Mode CPU dan GPU dimatikan.
        let mut c = cfg();
        c.voice_mode = "cpu".into();
        assert_eq!(get(&voice_env_for(&hw(16, 4), &c), "CUDA_VISIBLE_DEVICES").as_deref(), Some("-1"));
        assert!(!voice_gpu_allowed_for(&hw(16, 4), &c));
        let mut c = cfg();
        c.gpu.insert("gpu0".into(), GpuCfg { enabled: false, max: 0, reserve: 0 });
        assert_eq!(get(&voice_env_for(&hw(16, 4), &c), "CUDA_VISIBLE_DEVICES").as_deref(), Some("-1"));
        assert!(!voice_gpu_allowed_for(&hw(16, 4), &c));
        // Tanpa GPU terdeteksi, whisper.cpp tidak dipaksa CPU.
        assert!(voice_gpu_allowed_for(&Hw::default(), &cfg()));
        let mut off = cfg();
        off.voice_follow = false;
        assert!(voice_env_for(&hw(16, 4), &off).is_empty());
    }

    #[test]
    fn comfyui_mode_vram_dari_anggaran() {
        assert_eq!(comfy_args_for(&hw(16, 4), &Cfg::default()), None);
        let a = comfy_args_for(&hw(16, 4), &cfg()).unwrap();
        assert_eq!(a, ["--lowvram", "--reserve-vram", "0.50"]);
        let a = comfy_args_for(&hw(16, 24), &cfg()).unwrap();
        assert_eq!(a, ["--reserve-vram", "0.50"]);
        let mut c = cfg();
        c.comfy_mode = "cpu".into();
        assert_eq!(comfy_args_for(&hw(16, 24), &c).unwrap(), ["--cpu"]);
        let mut c = cfg();
        c.gpu.insert("gpu0".into(), GpuCfg { enabled: false, max: 0, reserve: 0 });
        assert_eq!(comfy_args_for(&hw(16, 24), &c).unwrap(), ["--cpu"]);
    }
}
