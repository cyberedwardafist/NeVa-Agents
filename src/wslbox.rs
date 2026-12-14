//! Ruang kerja terisolasi "neva-box": satu distro WSL2 milik NeVa. Agen mengerjakan repo dan tool (nmap dan sejenisnya)
//! di dalamnya, bukan di Windows.
//!
//! Isolasi: `automount` dimatikan (drive C:/D: tidak terlihat), `interop` dimatikan (tidak bisa menjalankan program Windows),
//! jalur Windows tidak masuk PATH. Setelah dipasang, NeVa memeriksa sendiri ketiganya; bila gagal, ruang kerja tidak dianggap siap.
//! Catatan jujur: ini isolasi VM (kernel WSL2 bersama), kuat untuk berkas dan proses Windows, tetapi bukan jaminan mutlak.
//!
//! Untuk uji di Linux, variabel `NEVA_WSL` bisa menunjuk ke skrip pengganti `wsl.exe` (lihat tests/bagian5_box.rs).

use std::collections::HashMap;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, Command};
use tokio::sync::watch;

use crate::chatstream::wait_abort;
use crate::home::s;
use crate::tools::{ToolCtx, ToolDef, ToolOut};

pub const DISTRO: &str = "neva-box";
pub const VET_PY: &str = include_str!("box_assets/vet.py");
const MAX_OUT: usize = 20_000;
const MAX_TRANSFER: usize = 600 * 1024 * 1024;
pub const SKIP_IMPORT: [&str; 6] = ["node_modules", ".git", "target", "__pycache__", ".venv", "venv"];
const TOOL_NAMES: [&str; 4] = ["box_exec", "box_import", "box_export", "repo_list"];
const BASE_PACKAGES: &str = "git curl ca-certificates unzip zip build-essential python3 python3-pip python3-venv nodejs npm nmap netcat-openbsd dnsutils iputils-ping jq";

pub fn is_tool(name: &str) -> bool {
    TOOL_NAMES.contains(&name)
}

/// Kutip untuk shell (satu argumen).
pub fn q(sv: &str) -> String {
    format!("'{}'", sv.replace('\'', "'\\''"))
}

// ---------------------------------------------------------------- wsl.exe

fn wsl() -> Command {
    let mut c = Command::new(std::env::var("NEVA_WSL").unwrap_or_else(|_| "wsl.exe".into()));
    #[cfg(windows)]
    c.creation_flags(0x0800_0000);
    c.kill_on_drop(true);
    c
}

fn b64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut o = String::with_capacity(data.len() / 3 * 4 + 4);
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        o.push(T[(n >> 18) as usize & 63] as char);
        o.push(T[(n >> 12) as usize & 63] as char);
        o.push(if c.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        o.push(if c.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    o
}

/// Perintah lebih panjang dari ini dikirim lewat stdin (batas panjang baris perintah Windows ~32 KB).
const ARG_MAX_CMD: usize = 3000;

/// Argumen untuk menjalankan `command` (skrip bash) di dalam distro TANPA melewati shell milik wsl.exe.
///
/// Tanpa `--exec`, wsl.exe menyerahkan baris perintah ke shell bawaan distro, yang memperluas `$VAR`, `$(...)`, tanda kutip
/// dan `\` SEBELUM bash kita melihatnya (mis. `echo isolasi=$bad` menjadi `isolasi=`). Karena itu skrip dikirim sebagai
/// teks base64 tanpa spasi/kutip (`bash${IFS}<(echo${IFS}<b64>|base64${IFS}-d)`, sehingga stdin tetap milik skrip dan baris baru tidak rusak) dan didekode di dalam distro. Skrip panjang
/// dikirim lewat stdin (`bash -l`). Mengembalikan (argumen setelah `--exec`, data stdin).
fn shell_args(command: &str, stdin_data: Option<Vec<u8>>) -> (Vec<String>, Option<Vec<u8>>) {
    if stdin_data.is_none() && command.len() > ARG_MAX_CMD {
        return (vec!["bash".into(), "-l".into()], Some(command.as_bytes().to_vec()));
    }
    (vec!["bash".into(), "-lc".into(), format!("bash${{IFS}}<(echo${{IFS}}{}|base64${{IFS}}-d)", b64(command.as_bytes()))], stdin_data)
}

pub fn supported() -> bool {
    cfg!(windows) || std::env::var("NEVA_WSL").is_ok()
}

fn decode(b: &[u8]) -> String {
    if b.contains(&0) {
        let u: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        String::from_utf16_lossy(&u).trim_start_matches('\u{feff}').to_string()
    } else {
        String::from_utf8_lossy(b).into_owned()
    }
}

/// Jalankan `wsl.exe <args>` di sisi Windows (bukan di dalam distro). Mengembalikan (kode keluar, teks).
async fn host(args: &[&str], secs: u64) -> Result<(i32, String), String> {
    let mut c = wsl();
    c.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let child = c.spawn().map_err(|e| format!("wsl.exe tidak bisa dijalankan: {e}"))?;
    let out = tokio::time::timeout(Duration::from_secs(secs), child.wait_with_output())
        .await
        .map_err(|_| format!("wsl {} melewati batas waktu {secs} dtk", args.join(" ")))?
        .map_err(|e| e.to_string())?;
    let mut t = decode(&out.stdout);
    let e = decode(&out.stderr);
    if !e.trim().is_empty() {
        t.push('\n');
        t.push_str(&e);
    }
    Ok((out.status.code().unwrap_or(-1), t.replace('\0', "").trim().to_string()))
}

pub async fn list_distros() -> Vec<String> {
    match host(&["-l", "-q"], 20).await {
        Ok((0, t)) => t.lines().map(|l| l.trim().trim_end_matches("(Default)").trim().to_string()).filter(|l| !l.is_empty()).collect(),
        _ => Vec::new(),
    }
}

pub async fn installed() -> bool {
    list_distros().await.iter().any(|d| d == DISTRO)
}

/// Pemeriksaan `ext4.vhdx` hanya untuk WSL asli. Dengan `NEVA_WSL` (skrip uji) tidak ada disk sungguhan, jadi dilewati
/// kecuali tes sengaja menyalakannya lewat `NEVA_BOX_VHDX_CHECK`.
fn vhdx_check_on() -> bool {
    std::env::var("NEVA_WSL").is_err() || std::env::var("NEVA_BOX_VHDX_CHECK").is_ok()
}

async fn orphan_in(dir: &Path) -> bool {
    if !supported() || !vhdx_check_on() || !installed().await {
        return false;
    }
    if dir.join("distro").join("ext4.vhdx").is_file() {
        return false;
    }
    // Disk tidak ada di lokasi sekarang. Bisa jadi distro sehat yang disknya di lokasi lama (penyimpanan dipindah): hanya
    // dianggap yatim bila distro memang tidak bisa dijalankan (WSL: ERROR_PATH_NOT_FOUND). Distro yang sehat tidak pernah dihapus.
    !matches!(host(&["-d", DISTRO, "-u", "root", "--exec", "true"], 60).await, Ok((0, _)))
}

/// Pendaftaran `neva-box` ada di WSL, tetapi disk `ext4.vhdx` di `<box>/distro` hilang dan distro tidak bisa dijalankan
/// (mis. folder data terhapus saat NeVa di-uninstall). Pemasangan ulang akan gagal "ERROR_PATH_NOT_FOUND" bila ini tidak dibersihkan.
pub async fn orphan(root: &Path) -> bool {
    orphan_in(&box_dir(root)).await
}

// ---------------------------------------------------------------- eksekusi di dalam box

pub struct ExecOut {
    pub text: String,
    pub code: Option<i32>,
    pub timed_out: bool,
    pub aborted: bool,
}

pub struct Live {
    pub run: std::sync::Arc<crate::runs::Run>,
    pub call_id: String,
}

fn tail(t: &str, n: usize) -> String {
    let c = t.chars().count();
    if c > n { t.chars().skip(c - n).collect() } else { t.to_string() }
}

/// Jalankan perintah bash di dalam neva-box (sebagai root; aman karena seluruhnya terkurung di VM).
pub async fn exec(command: &str, cwd: &str, timeout_s: u64, stdin_data: Option<Vec<u8>>, mut abort: Option<&mut watch::Receiver<bool>>, live: Option<Live>) -> Result<ExecOut, String> {
    let secs = timeout_s.to_string();
    let (sargs, stdin_data) = shell_args(command, stdin_data);
    let mut c = wsl();
    c.args(["-d", DISTRO, "-u", "root", "--cd", cwd, "--exec", "timeout", "-k", "3", secs.as_str()]).args(&sargs);
    c.stdin(if stdin_data.is_some() { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = c.spawn().map_err(|e| format!("wsl.exe tidak bisa dijalankan: {e}"))?;
    if let (Some(data), Some(mut si)) = (stdin_data, child.stdin.take()) {
        tokio::spawn(async move {
            let _ = si.write_all(&data).await;
            let _ = si.shutdown().await;
        });
    }
    let buf = std::sync::Arc::new(Mutex::new(String::new()));
    let mut pumps = Vec::new();
    if let Some(o) = child.stdout.take() {
        pumps.push(pump(o, buf.clone(), live.as_ref()));
    }
    if let Some(e) = child.stderr.take() {
        pumps.push(pump(e, buf.clone(), live.as_ref()));
    }
    enum End {
        Exit(Option<i32>),
        Timeout,
        Aborted,
    }
    let aborted = async {
        match abort.as_deref_mut() {
            Some(a) => wait_abort(a).await,
            None => std::future::pending::<()>().await,
        }
    };
    let end = tokio::select! {
        r = child.wait() => End::Exit(r.ok().and_then(|st| st.code())),
        _ = tokio::time::sleep(Duration::from_secs(timeout_s + 10)) => End::Timeout,
        _ = aborted => End::Aborted,
    };
    if !matches!(end, End::Exit(_)) {
        let _ = child.start_kill();
        let _ = tokio::time::timeout(Duration::from_secs(3), child.wait()).await;
    }
    for p in pumps {
        let _ = tokio::time::timeout(Duration::from_secs(2), p).await;
    }
    let text = buf.lock().unwrap().trim().to_string();
    let (code, timed_out, aborted) = match end {
        End::Exit(code) => (code, code == Some(124) || code == Some(137), false),
        End::Timeout => (None, true, false),
        End::Aborted => (None, false, true),
    };
    Ok(ExecOut { text, code, timed_out, aborted })
}

fn pump(mut r: impl tokio::io::AsyncRead + Unpin + Send + 'static, out: std::sync::Arc<Mutex<String>>, live: Option<&Live>) -> tokio::task::JoinHandle<()> {
    let live = live.map(|l| (l.run.clone(), l.call_id.clone()));
    tokio::spawn(async move {
        let mut b = vec![0u8; 8192];
        loop {
            let n = match r.read(&mut b).await {
                Ok(0) | Err(_) => break,
                Ok(n) => n,
            };
            let d = String::from_utf8_lossy(&b[..n]).into_owned();
            {
                let mut g = out.lock().unwrap();
                g.push_str(&d);
                let len = g.chars().count();
                if len > MAX_OUT * 3 {
                    let skip = len - MAX_OUT * 2;
                    *g = g.chars().skip(skip).collect();
                }
            }
            if let Some((run, id)) = &live {
                let last: String = d.chars().rev().take(2000).collect::<Vec<_>>().into_iter().rev().collect();
                run.push(json!({ "type": "tool_output", "callId": id, "delta": last }));
            }
        }
    })
}

/// Perintah singkat yang harus sukses; mengembalikan keluarannya.
pub async fn sh(command: &str, secs: u64) -> Result<String, String> {
    let o = exec(command, "/", secs, None, None, None).await?;
    if o.code == Some(0) { Ok(o.text) } else { Err(format!("{}\n[kode keluar {}]", tail(&o.text, 1500), o.code.map(|c| c.to_string()).unwrap_or_else(|| "?".into()))) }
}

static KEEP: OnceLock<Mutex<Option<Child>>> = OnceLock::new();

/// WSL mematikan VM saat tidak ada klien; proses latar (server dari repo) butuh satu klien tetap hidup.
async fn keepalive() {
    let m = KEEP.get_or_init(|| Mutex::new(None));
    let alive = { m.lock().unwrap().as_mut().map(|c| matches!(c.try_wait(), Ok(None))).unwrap_or(false) };
    if alive {
        return;
    }
    let mut c = wsl();
    c.args(["-d", DISTRO, "-u", "root", "--exec", "sleep", "infinity"]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    if let Ok(child) = c.spawn() {
        *m.lock().unwrap() = Some(child);
    }
}

pub async fn stop() -> Result<(), String> {
    if let Some(m) = KEEP.get() {
        if let Some(mut c) = m.lock().unwrap().take() {
            let _ = c.start_kill();
        }
    }
    host(&["--terminate", DISTRO], 30).await.map(|_| ())
}

pub async fn remove(dir: &Path) -> Result<(), String> {
    let _ = stop().await;
    let (code, t) = host(&["--unregister", DISTRO], 120).await?;
    if code != 0 && installed().await {
        return Err(t);
    }
    let _ = std::fs::remove_file(marker(dir));
    Ok(())
}

// ---------------------------------------------------------------- cadangan

/// Jumlah cadangan terbaru yang disimpan; yang lebih lama dibuang otomatis.
const KEEP_BACKUPS: usize = 3;

static BUSY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

struct BusyGuard;

impl BusyGuard {
    fn take() -> Result<Self, String> {
        if BUSY.swap(true, std::sync::atomic::Ordering::SeqCst) {
            Err("Cadangan atau pemulihan lain sedang berjalan.".into())
        } else {
            Ok(BusyGuard)
        }
    }
}

impl Drop for BusyGuard {
    fn drop(&mut self) {
        BUSY.store(false, std::sync::atomic::Ordering::SeqCst);
    }
}

pub fn backup_dir(dir: &Path) -> PathBuf {
    dir.join("backup")
}

pub fn backup_name_ok(n: &str) -> bool {
    n.starts_with("neva-box-") && n.ends_with(".tar") && !n.contains('/') && !n.contains('\\') && !n.contains("..")
}

/// Daftar cadangan (terbaru dulu): nama, ukuran (byte), waktu (ms).
pub fn list_backups(dir: &Path) -> Vec<Value> {
    let mut v: Vec<(u64, Value)> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(backup_dir(dir)) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if !backup_name_ok(&name) {
                continue;
            }
            let Ok(md) = e.metadata() else { continue };
            if !md.is_file() {
                continue;
            }
            let ms = md.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis() as u64).unwrap_or(0);
            v.push((ms, json!({ "name": name, "size": md.len(), "at": ms })));
        }
    }
    v.sort_by(|a, b| b.0.cmp(&a.0));
    v.into_iter().map(|x| x.1).collect()
}

/// Ekspor seluruh distro neva-box ke `<dir>/backup/neva-box-<waktu>.tar` (lewat `wsl --export`).
/// VM dimatikan dulu supaya berkas konsisten; proses latar di dalam box ikut berhenti.
pub async fn backup(dir: &Path) -> Result<Value, String> {
    let _g = BusyGuard::take()?;
    backup_inner(dir, None).await
}

/// Isi cadangan. `protect` = cadangan yang tidak boleh ikut dibuang saat rotasi (mis. yang sedang dipulihkan).
async fn backup_inner(dir: &Path, protect: Option<&str>) -> Result<Value, String> {
    if !installed().await {
        return Err("Ruang kerja belum terpasang, tidak ada yang dicadangkan.".into());
    }
    let bdir = backup_dir(dir);
    std::fs::create_dir_all(&bdir).map_err(|e| format!("Tidak bisa membuat folder cadangan {}: {e}", bdir.display()))?;
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S").to_string();
    let mut name = format!("neva-box-{stamp}.tar");
    let mut k = 2;
    while bdir.join(&name).exists() {
        name = format!("neva-box-{stamp}-{k}.tar");
        k += 1;
    }
    let fin = bdir.join(&name);
    let part = bdir.join(format!("{name}.part"));
    let _ = std::fs::remove_file(&part);
    let _ = stop().await;
    let (c, t) = host(&["--export", DISTRO, &s(&part)], 3600).await?;
    if c != 0 || !part.is_file() {
        let _ = std::fs::remove_file(&part);
        return Err(format!("wsl --export gagal: {t}"));
    }
    std::fs::rename(&part, &fin).map_err(|e| format!("Tidak bisa menyimpan cadangan: {e}"))?;
    // daftar repo ikut disimpan, supaya setelah pemulihan registri repo tidak kosong
    if let Some(root) = dir.parent() {
        let rj = root.join("repos.json");
        if rj.is_file() {
            let _ = std::fs::copy(&rj, bdir.join(format!("{name}.repos.json")));
        }
    }
    for old in list_backups(dir).into_iter().skip(KEEP_BACKUPS) {
        if let Some(n) = old["name"].as_str() {
            if Some(n) == protect {
                continue;
            }
            let _ = std::fs::remove_file(bdir.join(n));
            let _ = std::fs::remove_file(bdir.join(format!("{n}.repos.json")));
        }
    }
    let size = std::fs::metadata(&fin).map(|m| m.len()).unwrap_or(0);
    Ok(json!({ "name": name, "size": size }))
}

/// Pulihkan neva-box dari cadangan. Ruang kerja yang ada (bila ada) diganti seluruhnya.
/// Setelah diimpor, penguncian dan pemeriksaan isolasi diulang, jadi cadangan tidak bisa membawa pengaturan longgar.
pub async fn restore(dir: &Path, name: &str) -> Result<Value, String> {
    let _g = BusyGuard::take()?;
    if !supported() {
        return Err("Ruang kerja memakai WSL2, jadi hanya tersedia di Windows.".into());
    }
    if !backup_name_ok(name) {
        return Err("Nama cadangan tidak valid.".into());
    }
    let bdir = backup_dir(dir);
    let src = bdir.join(name);
    if !src.is_file() {
        return Err("Berkas cadangan tidak ditemukan.".into());
    }
    // Isi ruang kerja yang sekarang dicadangkan otomatis dulu. Bila gagal, pemulihan dibatalkan dan tidak ada yang berubah.
    let mut safety = Value::Null;
    if installed().await {
        safety = backup_inner(dir, Some(name)).await.map_err(|e| format!("Cadangan otomatis isi sekarang gagal, pemulihan dibatalkan (tidak ada yang berubah): {e}"))?;
    }
    let _ = stop().await;
    if installed().await {
        let (c, t) = host(&["--unregister", DISTRO], 120).await?;
        if c != 0 && installed().await {
            return Err(format!("Ruang kerja lama tidak bisa dihapus, pemulihan dibatalkan: {t}"));
        }
    }
    let _ = std::fs::remove_file(marker(dir));
    let target = dir.join("distro");
    std::fs::create_dir_all(&target).map_err(|e| format!("Tidak bisa membuat folder {}: {e}", target.display()))?;
    let (c, t) = host(&["--import", DISTRO, &s(&target), &s(&src), "--version", "2"], 1800).await?;
    if c != 0 {
        return Err(format!("wsl --import gagal: {t}. Berkas cadangan tetap utuh, coba pulihkan lagi."));
    }
    lock_and_verify().await?;
    if let Some(root) = dir.parent() {
        let rj = root.join("repos.json");
        let side = bdir.join(format!("{name}.repos.json"));
        // daftar repo harus cocok dengan isi ruang kerja yang dipulihkan; versi sebelumnya sudah ikut tercadang
        if side.is_file() {
            let _ = std::fs::copy(&side, &rj);
        }
    }
    std::fs::write(marker(dir), format!("{}\n", crate::store::now_ms())).map_err(|e| e.to_string())?;
    Ok(safety)
}

/// Ruang kerja `neva-box` ada di WSL tetapi NeVa tidak mengenalinya di lokasi penyimpanan ini (biasanya lokasi diganti
/// setelah pemasangan). Kunci dan periksa isolasinya lagi, lalu tandai siap.
/// Alat dasar (git, python, node, nmap, ...) sudah ada di dalam box? Mode uji (`NEVA_BOX_SKIP_APT`) dianggap lengkap.
pub async fn tools_ok() -> bool {
    if std::env::var("NEVA_BOX_SKIP_APT").is_ok() {
        return true;
    }
    sh("command -v git python3 node npm nmap curl >/dev/null && echo ok", 30).await.map(|t| t.trim() == "ok").unwrap_or(false)
}

pub async fn adopt(dir: &Path) -> Result<(), String> {
    if !installed().await {
        return Err("Tidak ada ruang kerja neva-box di WSL untuk dipakai.".into());
    }
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    lock_and_verify().await?;
    sh("mkdir -p /work/repos /work/_incoming /work/_logs", 30).await?;
    std::fs::write(marker(dir), format!("{}\n", crate::store::now_ms())).map_err(|e| e.to_string())?;
    Ok(())
}

// ---------------------------------------------------------------- pemasangan

pub fn box_dir(root: &Path) -> PathBuf {
    root.join("box")
}

fn marker(dir: &Path) -> PathBuf {
    dir.join("box.ok")
}

pub fn ready(root: Option<&Path>) -> bool {
    root.map(|r| marker(&box_dir(r)).is_file()).unwrap_or(false)
}

#[derive(Default, Clone)]
pub struct InstallState {
    pub running: bool,
    pub done: bool,
    pub step: String,
    pub log: Vec<String>,
    pub error: Option<String>,
}

static INSTALL: OnceLock<Mutex<InstallState>> = OnceLock::new();

fn ist() -> &'static Mutex<InstallState> {
    INSTALL.get_or_init(|| Mutex::new(InstallState::default()))
}

fn note(msg: &str) {
    let mut g = ist().lock().unwrap();
    g.step = msg.to_string();
    g.log.push(msg.to_string());
    if g.log.len() > 400 {
        g.log.remove(0);
    }
}

fn detail(msg: &str) {
    let mut g = ist().lock().unwrap();
    for l in msg.lines().rev().take(12).collect::<Vec<_>>().into_iter().rev() {
        g.log.push(format!("   {}", l.trim_end()));
    }
}

pub fn install_state() -> Value {
    let g = ist().lock().unwrap().clone();
    json!({ "running": g.running, "done": g.done, "step": g.step, "log": g.log, "error": g.error })
}

pub struct InstallOpts {
    pub dir: PathBuf,
    pub base: String,
    pub rootfs: String,
    pub limit_ram: bool,
    pub ram_gb: u32,
}

pub fn start_install(o: InstallOpts) -> Result<(), String> {
    {
        let mut g = ist().lock().unwrap();
        if g.running {
            return Err("Pemasangan ruang kerja sedang berjalan.".into());
        }
        *g = InstallState { running: true, ..Default::default() };
    }
    tokio::spawn(async move {
        let r = install(&o).await;
        let mut g = ist().lock().unwrap();
        g.running = false;
        match r {
            Ok(()) => {
                g.done = true;
                g.step = "Ruang kerja siap".into();
                g.log.push("Selesai. Ruang kerja siap dipakai.".into());
            }
            Err(e) => {
                g.error = Some(e.clone());
                g.log.push(format!("GAGAL: {e}"));
            }
        }
    });
    Ok(())
}

const WSL_CONF: &str = "[automount]\nenabled=false\n[interop]\nenabled=false\nappendWindowsPath=false\n[user]\ndefault=root\n";

/// Tulis /etc/wsl.conf terkunci lalu periksa isolasi. Dipakai saat pemasangan dan setelah memulihkan cadangan.
async fn lock_and_verify() -> Result<(), String> {
    note("Mengunci ruang kerja (tanpa drive Windows, tanpa interop)");
    let conf_path = std::env::var("NEVA_BOX_CONF").unwrap_or_else(|_| "/etc/wsl.conf".into()); // NEVA_BOX_CONF hanya untuk uji
    sh(&format!("printf %s {} > {}", q(WSL_CONF), q(&conf_path)), 60).await?;
    let _ = host(&["--terminate", DISTRO], 30).await;
    note("Memeriksa penerusan perintah ke WSL");
    let probe = sh("x=ok; echo \"v=$x\" 'q' | cat; echo $((1+2))", 30).await?;
    if probe.split_whitespace().collect::<Vec<_>>() != ["v=ok", "q", "3"] {
        return Err(format!("WSL meneruskan perintah dengan tidak benar (keluaran uji: {:?}). Jalankan `wsl --update` di PowerShell lalu pasang lagi.", probe.trim()));
    }
    note("Memeriksa isolasi");
    let check = "bad=0; if [ -d /mnt/c ] && [ -n \"$(ls -A /mnt/c 2>/dev/null)\" ]; then bad=1; fi; if echo \"$PATH\" | grep -q '/mnt/'; then bad=2; fi; if command -v cmd.exe >/dev/null 2>&1; then bad=3; fi; echo isolasi=$bad";
    let out = sh(check, 60).await?;
    if !out.contains("isolasi=0") {
        let why = match out.trim() {
            "isolasi=1" => "drive Windows masih terlihat di /mnt/c",
            "isolasi=2" => "PATH masih memuat jalur Windows",
            "isolasi=3" => "program Windows (cmd.exe) masih bisa dipanggil",
            _ => "keluaran pemeriksaan tidak dikenali",
        };
        return Err(format!("Pemeriksaan isolasi gagal ({}; keluaran: {:?}). Ruang kerja tidak dipakai demi keamanan. Hapus neva-box dan pasang ulang.", why, out.trim()));
    }
    detail("isolasi: drive Windows tidak terlihat, interop mati, PATH bersih");
    Ok(())
}

async fn install(o: &InstallOpts) -> Result<(), String> {
    if !supported() {
        return Err("Ruang kerja memakai WSL2, jadi hanya tersedia di Windows.".into());
    }
    note("Memeriksa WSL");
    match host(&["--status"], 30).await {
        Ok((0, _)) => {}
        Ok((_, t)) => return Err(format!("WSL belum siap: {t}\nBuka PowerShell sebagai Administrator, jalankan: wsl --install --no-distribution, restart komputer, lalu pasang lagi di sini.")),
        Err(e) => return Err(format!("{e}\nBuka PowerShell sebagai Administrator, jalankan: wsl --install --no-distribution, restart komputer, lalu pasang lagi di sini.")),
    }
    std::fs::create_dir_all(&o.dir).map_err(|e| format!("Tidak bisa membuat folder {}: {e}", o.dir.display()))?;
    if o.limit_ram && std::env::var("NEVA_WSL").is_err() {
        limit_ram(o.ram_gb);
    }

    if orphan_in(&o.dir).await {
        note("Membersihkan pendaftaran lama (neva-box terdaftar di WSL tetapi disknya hilang)");
        let (c, t) = host(&["--unregister", DISTRO], 120).await?;
        detail(&t);
        if c != 0 && installed().await {
            return Err(format!("Pendaftaran lama neva-box tidak bisa dibersihkan: {t}\nJalankan `wsl --unregister neva-box` di PowerShell lalu pasang lagi."));
        }
    }

    let distros = list_distros().await;
    if distros.iter().any(|d| d == DISTRO) {
        note("Distro neva-box sudah ada, melanjutkan ke penguncian dan pemeriksaan");
    } else {
        let tar = o.dir.join("rootfs.tar");
        let tar_s = s(&tar);
        if !o.rootfs.trim().is_empty() {
            if !Path::new(o.rootfs.trim()).is_file() {
                return Err(format!("Berkas rootfs tidak ditemukan: {}", o.rootfs));
            }
            note("Memakai rootfs lokal");
        } else {
            if distros.iter().any(|d| d.eq_ignore_ascii_case(&o.base)) {
                return Err(format!("Distro \"{}\" sudah ada di komputermu. NeVa tidak menyentuhnya. Isi path rootfs (.tar/.tar.gz/.wsl) di pengaturan ruang kerja, atau pilih basis lain.", o.base));
            }
            note(&format!("Mengunduh basis {} lewat WSL (beberapa menit)", o.base));
            let (c, t) = host(&["--install", "-d", &o.base, "--no-launch", "--web-download"], 3600).await?;
            detail(&t);
            if c != 0 {
                return Err(format!("wsl --install gagal: {t}"));
            }
            let _ = host(&["-d", &o.base, "-u", "root", "--exec", "true"], 300).await;
            note("Mengekspor basis");
            let (c, t) = host(&["--export", &o.base, &tar_s], 1800).await?;
            detail(&t);
            if c != 0 {
                // basis ini baru saja dipasang di langkah ini (sebelumnya dipastikan belum ada), jadi aman dibersihkan
                let _ = host(&["--unregister", &o.base], 120).await;
                return Err(format!("wsl --export gagal: {t}"));
            }
            // hanya basis yang baru dipasang di langkah ini yang dihapus
            let _ = host(&["--unregister", &o.base], 120).await;
        }
        let source = if o.rootfs.trim().is_empty() { tar_s.clone() } else { o.rootfs.trim().to_string() };
        note("Mengimpor sebagai neva-box");
        let target = o.dir.join("distro");
        std::fs::create_dir_all(&target).map_err(|e| e.to_string())?;
        let (c, t) = host(&["--import", DISTRO, &s(&target), &source, "--version", "2"], 1800).await?;
        detail(&t);
        if c != 0 {
            return Err(format!("wsl --import gagal: {t}"));
        }
        if o.rootfs.trim().is_empty() {
            let _ = std::fs::remove_file(&tar);
        }
    }

    lock_and_verify().await?;

    if std::env::var("NEVA_BOX_SKIP_APT").is_ok() {
        note("Pemasangan alat dilewati (mode uji)");
    } else if tools_ok().await {
        note("Alat dasar sudah lengkap");
    } else {
    note("Memasang alat dasar (git, python, node, nmap, ...)");
    let apt = format!("export DEBIAN_FRONTEND=noninteractive; if command -v apt-get >/dev/null; then apt-get update -qq && apt-get install -y -qq --no-install-recommends {BASE_PACKAGES}; else echo 'apt-get tidak ada'; exit 3; fi 2>&1 | tail -n 15");
    let r = exec(&apt, "/", 3000, None, None, None).await?;
    detail(&r.text);
    if r.code != Some(0) {
        return Err("Alat dasar gagal dipasang (lihat log). Jalankan pasang ulang; langkah yang sudah selesai dilewati.".into());
    }
    }
    sh("mkdir -p /work/repos /work/_incoming /work/_logs", 30).await?;
    std::fs::write(marker(&o.dir), format!("{}\n", crate::store::now_ms())).map_err(|e| e.to_string())?;
    Ok(())
}

/// Tulis ~/.wslconfig hanya bila belum ada (berlaku untuk semua distro WSL, jadi file milik pengguna tidak disentuh).
fn limit_ram(gb: u32) {
    let Some(home) = dirs::home_dir() else { return };
    let f = home.join(".wslconfig");
    if f.exists() {
        note("~/.wslconfig sudah ada, tidak diubah (atur memori di sana bila perlu)");
        return;
    }
    let gb = gb.clamp(2, 64);
    let body = format!("[wsl2]\nmemory={gb}GB\nswap=2GB\n[experimental]\nautoMemoryReclaim=gradual\n");
    match std::fs::write(&f, body) {
        Ok(()) => note(&format!("Batas RAM WSL {gb} GB ditulis ke ~/.wslconfig (berlaku saat WSL dimulai ulang)")),
        Err(e) => note(&format!("Tidak bisa menulis ~/.wslconfig: {e}")),
    }
}

// ---------------------------------------------------------------- pindah berkas

/// Salin folder/berkas/zip dari Windows ke dalam box. Tautan simbolik dan node_modules/.git dilewati.
pub async fn import_path(host_path: &Path, box_dir: &str) -> Result<usize, String> {
    let host_path = host_path.to_path_buf();
    let tmp_extract: Option<PathBuf>;
    let src: PathBuf;
    if host_path.is_file() && host_path.extension().map(|e| e.eq_ignore_ascii_case("zip")).unwrap_or(false) {
        let tmp = std::env::temp_dir().join(format!("neva-zip-{}", crate::store::uid("z")));
        std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
        let f = std::fs::File::open(&host_path).map_err(|e| e.to_string())?;
        let mut z = zip::ZipArchive::new(f).map_err(|e| format!("Zip tidak valid: {e}"))?;
        z.extract(&tmp).map_err(|e| format!("Zip gagal diekstrak: {e}"))?;
        // satu folder tunggal di dalam zip (pola GitHub) dianggap akar repo
        let entries: Vec<_> = std::fs::read_dir(&tmp).map_err(|e| e.to_string())?.flatten().collect();
        src = if entries.len() == 1 && entries[0].path().is_dir() { entries[0].path() } else { tmp.clone() };
        tmp_extract = Some(tmp);
    } else if host_path.exists() {
        src = host_path.clone();
        tmp_extract = None;
    } else {
        return Err(format!("Tidak ditemukan: {}", host_path.display()));
    }
    let src2 = src.clone();
    let built = tokio::task::spawn_blocking(move || -> Result<(Vec<u8>, usize), String> {
        let mut b = tar::Builder::new(Vec::new());
        b.follow_symlinks(false);
        let mut n = 0usize;
        if src2.is_file() {
            let name = src2.file_name().map(|x| x.to_string_lossy().into_owned()).unwrap_or_else(|| "berkas".into());
            b.append_path_with_name(&src2, name).map_err(|e| e.to_string())?;
            n = 1;
        } else {
            add_tree(&mut b, &src2, &src2, &mut n)?;
        }
        let data = b.into_inner().map_err(|e| e.to_string())?;
        if data.len() > MAX_TRANSFER {
            return Err("Terlalu besar untuk dipindahkan (maks 600 MB).".into());
        }
        Ok((data, n))
    })
    .await
    .map_err(|e| e.to_string())??;
    if let Some(t) = tmp_extract {
        let _ = std::fs::remove_dir_all(t);
    }
    let (data, n) = built;
    let cmd = format!("mkdir -p {d} && tar --no-same-owner -xf - -C {d}", d = q(box_dir));
    let o = exec(&cmd, "/", 900, Some(data), None, None).await?;
    if o.code != Some(0) {
        return Err(format!("Gagal menyalin ke box: {}", tail(&o.text, 800)));
    }
    Ok(n)
}

fn add_tree(b: &mut tar::Builder<Vec<u8>>, base: &Path, cur: &Path, n: &mut usize) -> Result<(), String> {
    for e in std::fs::read_dir(cur).map_err(|e| e.to_string())?.flatten() {
        let p = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        let Ok(md) = std::fs::symlink_metadata(&p) else { continue };
        if md.file_type().is_symlink() {
            continue;
        }
        let rel = p.strip_prefix(base).unwrap_or(&p).to_path_buf();
        if md.is_dir() {
            if SKIP_IMPORT.contains(&name.as_str()) {
                continue;
            }
            b.append_dir(&rel, &p).map_err(|e| e.to_string())?;
            add_tree(b, base, &p, n)?;
        } else if md.is_file() {
            b.append_path_with_name(&p, &rel).map_err(|e| e.to_string())?;
            *n += 1;
        }
    }
    Ok(())
}

/// Salin dari box ke folder Windows. Hanya berkas biasa dan folder (tautan simbolik tidak ikut); jalur berbahaya di arsip diabaikan.
pub async fn export_path(box_path: &str, dest: &Path) -> Result<usize, String> {
    let script = format!(
        "p={p}; if [ -f \"$p\" ]; then cd \"$(dirname \"$p\")\" && tar -cf - \"$(basename \"$p\")\"; elif [ -d \"$p\" ]; then cd \"$p\" && find . \\( -type f -o -type d \\) -print0 | tar --null --no-recursion -T - -cf -; else echo \"tidak ada: $p\" >&2; exit 2; fi",
        p = q(box_path)
    );
    let mut c = wsl();
    let (sargs, _) = shell_args(&script, Some(Vec::new()));
    c.args(["-d", DISTRO, "-u", "root", "--exec"]).args(&sargs).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let child = c.spawn().map_err(|e| format!("wsl.exe tidak bisa dijalankan: {e}"))?;
    let out = tokio::time::timeout(Duration::from_secs(1800), child.wait_with_output()).await.map_err(|_| "Batas waktu salin habis".to_string())?.map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(format!("Gagal membaca dari box: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    if out.stdout.len() > MAX_TRANSFER {
        return Err("Terlalu besar untuk disalin (maks 600 MB).".into());
    }
    let dest = dest.to_path_buf();
    let data = out.stdout;
    tokio::task::spawn_blocking(move || -> Result<usize, String> {
        std::fs::create_dir_all(&dest).map_err(|e| e.to_string())?;
        let mut ar = tar::Archive::new(Cursor::new(data));
        let mut n = 0usize;
        for e in ar.entries().map_err(|e| e.to_string())? {
            let mut e = e.map_err(|e| e.to_string())?;
            let t = e.header().entry_type();
            if !(t.is_file() || t.is_dir()) {
                continue;
            }
            if e.unpack_in(&dest).map_err(|e| e.to_string())? && t.is_file() {
                n += 1;
            }
        }
        Ok(n)
    })
    .await
    .map_err(|e| e.to_string())?
}

// ---------------------------------------------------------------- tool untuk agen

pub fn tools(settings: &Value, root: Option<&Path>) -> Vec<ToolDef> {
    // Ruang kerja di laptop 2 (`lan.box`): tool tetap ditawarkan walau laptop ini tidak punya ruang kerja; `lan_box::offload`
    // mengirimnya ke laptop 2, dan bila laptop 2 tidak siap `run_core` menjawab dengan galat yang jelas.
    let remote = settings["lan"]["box"].as_bool() == Some(true);
    if settings["box"]["enabled"].as_bool() == Some(false) || !(ready(root) || remote) {
        return Vec::new();
    }
    vec![
        ToolDef {
            name: "box_exec",
            risk: "box",
            description: "Jalankan perintah bash di RUANG KERJA TERISOLASI (neva-box, Linux). Semua instalasi dan eksekusi repo/tool (git clone, pip, npm, nmap, ...) dikerjakan di sini, bukan di Windows pengguna. Folder kerja bawaan /work; repo ada di /work/repos/<nama>. timeout_s untuk perintah lama (maks 3600). background=true untuk server/proses yang tidak selesai (mengembalikan PID + berkas log).".into(),
            schema: json!({ "type": "object", "properties": { "command": { "type": "string" }, "cwd": { "type": "string", "description": "folder di dalam box, mis. /work/repos/nama" }, "timeout_s": { "type": "integer" }, "background": { "type": "boolean" } }, "required": ["command"] }),
        },
        ToolDef {
            name: "repo_list",
            risk: "meta",
            description: "Daftar repo yang sudah dimasukkan pengguna ke neva-box: lokasi, bahasa, hasil pemeriksaan keamanan (temuan), dan ringkasan README. Beri `name` untuk satu repo.".into(),
            schema: json!({ "type": "object", "properties": { "name": { "type": "string" } } }),
        },
        ToolDef {
            name: "box_import",
            risk: "box_io",
            description: "Salin folder, berkas, atau .zip dari komputer pengguna ke dalam box (pengguna diminta menyetujui). Folder tujuan di box bawaan /work/import/<nama>.".into(),
            schema: json!({ "type": "object", "properties": { "host_path": { "type": "string" }, "box_dir": { "type": "string" } }, "required": ["host_path"] }),
        },
        ToolDef {
            name: "box_export",
            risk: "box_io",
            description: "Salin hasil kerja dari box ke komputer pengguna: folder `hasil-box/<nama>` di folder kerja NeVa (pengguna diminta menyetujui). Hanya berkas biasa yang ikut.".into(),
            schema: json!({ "type": "object", "properties": { "box_path": { "type": "string" }, "name": { "type": "string" } }, "required": ["box_path"] }),
        },
    ]
}

pub fn describe(name: &str, a: &Value) -> Option<String> {
    match name {
        "box_exec" => Some(format!("[neva-box] {}", a["command"].as_str().unwrap_or(""))),
        "box_import" => Some(format!("Salin ke box: {}", a["host_path"].as_str().unwrap_or(""))),
        "box_export" => Some(format!("Salin dari box: {}", a["box_path"].as_str().unwrap_or(""))),
        _ => None,
    }
}

pub fn prompt_section(settings: &Value, root: Option<&Path>) -> String {
    let repos = root.map(crate::repos::summary_text).unwrap_or_default();
    format!(
        "## Ruang kerja terisolasi (neva-box)\n\
         - Kamu bekerja di Linux terisolasi (WSL2) yang terpisah dari Windows pengguna. Semua pemasangan dan eksekusi repo/tool memakai `box_exec` (folder kerja /work). Jangan mencoba menyentuh Windows.\n\
         - Repo pengguna ada di /work/repos/<nama>; lihat `repo_list` untuk lokasi, bahasa, dan temuan pemeriksaan keamanan. Baca README dulu (`cat`), pasang dependensi di dalam folder repo (python: venv; node: npm install), lalu jalankan sesuai README.\n\
         - Repo bertanda danger/warn: sebutkan temuannya ke pengguna sebelum menjalankan bagian yang bersangkutan; jangan menjalankan berkas yang ditandai tanpa persetujuan pengguna.\n\
         - Server yang dijalankan di box (background=true) bisa dibuka pengguna di http://localhost:<port> pada komputernya. Sebutkan alamat itu.\n\
         - Hasil yang mau diberikan ke pengguna dipindahkan dengan `box_export` (pengguna menyetujui). Berkas pengguna dimasukkan dengan `box_import`. Jangan menyalin rahasia pengguna (kunci API, kata sandi) ke box.\n\
         - Alat jaringan seperti nmap boleh dipakai hanya untuk target milik pengguna atau yang jelas diizinkan (lab, mesin sendiri). Bila targetnya tidak jelas milik siapa, tanyakan dulu.\n\
         - Setiap perintahmu tercatat dan terlihat oleh pengguna.{}{}",
        if settings["box"]["exclusive"].as_bool() == Some(false) { "" } else { "\n- `run_command` (shell Windows) dimatikan selama ruang kerja aktif." },
        if repos.is_empty() { String::new() } else { format!("\n\nRepo terdaftar:\n{repos}") }
    )
}

pub(crate) fn log_action(logs_dir: Option<&Path>, line: &str) {
    if let Some(d) = logs_dir {
        let _ = std::fs::create_dir_all(d);
        let f = d.join("box-aksi.log");
        if let Ok(mut fh) = std::fs::OpenOptions::new().create(true).append(true).open(f) {
            use std::io::Write;
            let _ = writeln!(fh, "{}\t{}", crate::store::now_ms(), line.replace('\n', " ⏎ "));
        }
    }
}

pub fn read_log(logs: &Path, n: usize) -> Vec<Value> {
    let t = std::fs::read_to_string(logs.join("box-aksi.log")).unwrap_or_default();
    let lines: Vec<&str> = t.lines().collect();
    lines
        .iter()
        .skip(lines.len().saturating_sub(n))
        .filter_map(|l| l.split_once('\t'))
        .map(|(ts, rest)| json!({ "t": ts.parse::<i64>().unwrap_or(0), "text": rest }))
        .collect()
}

fn ok(text: impl Into<String>) -> Result<ToolOut, String> {
    Ok(ToolOut { text: text.into(), is_error: false, tasks: None })
}

pub async fn run(root: Option<&Path>, workspace: Option<&Path>, name: &str, a: &Value, ctx: &mut ToolCtx) -> Result<ToolOut, String> {
    let live = Live { run: ctx.run.clone(), call_id: ctx.call_id.clone() };
    run_core(root, workspace, name, a, &ctx.cwd, ctx.logs_dir.as_deref(), &mut ctx.abort, Some(live)).await
}

/// Inti `run` tanpa `ToolCtx` (yang butuh `Run` milik server). Dipakai juga oleh laptop 2 (`lan_box`) untuk tool dari laptop utama.
#[allow(clippy::too_many_arguments)]
pub async fn run_core(root: Option<&Path>, workspace: Option<&Path>, name: &str, a: &Value, cwd_host: &Path, logs: Option<&Path>, abort: &mut watch::Receiver<bool>, live: Option<Live>) -> Result<ToolOut, String> {
    if matches!(name, "box_exec" | "box_import" | "box_export") && !ready(root) {
        return Err("Ruang kerja belum tersedia: laptop ini belum punya ruang kerja dan laptop 2 tidak terhubung (atau ruang kerja di sana belum siap). Periksa di Ekstensi → Repo.".into());
    }
    match name {
        "repo_list" => {
            let root = root.ok_or("Penyimpanan belum dipilih.")?;
            ok(crate::repos::detail_text(root, a["name"].as_str()))
        }
        "box_exec" => {
            let command = a["command"].as_str().unwrap_or("").to_string();
            if command.trim().is_empty() {
                return Err("command kosong.".into());
            }
            let cwd = a["cwd"].as_str().filter(|c| !c.trim().is_empty()).unwrap_or("/work").to_string();
            log_action(logs, &format!("{cwd} $ {command}"));
            if a["background"].as_bool() == Some(true) {
                let id = crate::store::now_ms();
                let wrapped = format!("mkdir -p /work/_logs; nohup bash -lc {} > /work/_logs/bg-{id}.log 2>&1 < /dev/null & echo $!", q(&command));
                let o = exec(&wrapped, &cwd, 60, None, None, None).await?;
                keepalive().await;
                return ok(format!("Proses latar belakang dimulai di box. PID {}\nLog di box: /work/_logs/bg-{id}.log (baca dengan box_exec: tail -n 50 /work/_logs/bg-{id}.log)", o.text.trim()));
            }
            let timeout_s = a["timeout_s"].as_u64().unwrap_or(120).clamp(1, 3600);
            let o = exec(&command, &cwd, timeout_s, None, Some(abort), live).await?;
            let (status, is_error) = if o.aborted {
                ("DIBATALKAN".to_string(), true)
            } else if o.timed_out {
                (format!("TIMEOUT ({timeout_s} dtk)"), true)
            } else {
                (format!("kode keluar {}", o.code.map(|c| c.to_string()).unwrap_or_else(|| "?".into())), o.code != Some(0))
            };
            let body = if o.text.is_empty() { "(tanpa keluaran)".to_string() } else { tail(&o.text, MAX_OUT) };
            Ok(ToolOut { text: format!("{body}\n[{status}]"), is_error, tasks: None })
        }
        "box_import" => {
            let hp = crate::tools::resolve_in(cwd_host, a["host_path"].as_str().unwrap_or(""));
            let stem = hp.file_stem().map(|x| x.to_string_lossy().into_owned()).unwrap_or_else(|| "berkas".into());
            let dir = a["box_dir"].as_str().filter(|d| !d.trim().is_empty()).map(String::from).unwrap_or_else(|| format!("/work/import/{}", crate::repos::safe_name(&stem)));
            log_action(logs, &format!("salin ke box: {} -> {dir}", hp.display()));
            let n = import_path(&hp, &dir).await?;
            ok(format!("{n} berkas disalin ke {dir} di dalam box."))
        }
        "box_export" => {
            let ws = workspace.ok_or("Folder kerja NeVa belum ada.")?;
            let bp = a["box_path"].as_str().unwrap_or("").trim().to_string();
            if bp.is_empty() {
                return Err("box_path kosong.".into());
            }
            let base = bp.trim_end_matches('/').rsplit('/').next().unwrap_or("hasil").to_string();
            let nm = crate::repos::safe_name(a["name"].as_str().filter(|x| !x.trim().is_empty()).unwrap_or(&base));
            let dest = ws.join("hasil-box").join(&nm);
            log_action(logs, &format!("salin dari box: {bp} -> {}", dest.display()));
            let n = export_path(&bp, &dest).await?;
            ok(format!("{n} berkas disalin ke {}", s(&dest)))
        }
        other => Err(format!("Tool \"{other}\" tidak ada.")),
    }
}

/// Peta kecil dipakai UI/pengujian: status ringkas.
pub async fn status(root: Option<&Path>, logs: Option<&Path>) -> Value {
    let mut m: HashMap<&str, Value> = HashMap::new();
    m.insert("supported", json!(supported()));
    let ins = if supported() { installed().await } else { false };
    m.insert("installed", json!(ins));
    m.insert("ready", json!(ready(root) && ins));
    // `stale`: terdaftar di WSL tetapi disknya hilang (yatim; harus dibersihkan, tidak bisa dipakai lagi).
    // `orphan`: distro sehat ada di WSL tetapi penanda di lokasi penyimpanan sekarang tidak ada (bisa dipakai lagi lewat adopt).
    let stale = match root {
        Some(r) => orphan(r).await,
        None => false,
    };
    m.insert("stale", json!(stale));
    m.insert("orphan", json!(!stale && ins && !ready(root) && { let g = ist().lock().unwrap(); !g.running && g.error.is_none() }));
    if let Some(r) = root {
        let b = box_dir(r);
        m.insert("paths", json!({ "box": s(&b), "distro": s(&b.join("distro")), "backup": s(&backup_dir(&b)), "registry": s(&r.join("repos.json")), "log": logs.map(|l| s(&l.join("box-aksi.log"))) }));
    }
    m.insert("install", install_state());
    m.insert("backups", json!(root.map(|r| list_backups(&box_dir(r))).unwrap_or_default()));
    json!(m)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kutip_shell_dan_decode() {
        assert_eq!(q("a'b"), "'a'\\''b'");
        let u16: Vec<u8> = "neva-box\r\n".encode_utf16().flat_map(|c| c.to_le_bytes()).collect();
        assert_eq!(decode(&u16).trim(), "neva-box");
        assert_eq!(decode(b"halo"), "halo");
    }

    #[test]
    fn base64_standar() {
        assert_eq!(b64(b""), "");
        assert_eq!(b64(b"f"), "Zg==");
        assert_eq!(b64(b"fo"), "Zm8=");
        assert_eq!(b64(b"foo"), "Zm9v");
        assert_eq!(b64(b"foobar"), "Zm9vYmFy");
        let (a, d) = shell_args("echo $HOME 'x' \"y\"", None);
        assert!(d.is_none() && !a[2].contains(' ') && !a[2].contains('\'') && !a[2].contains('"'));
        let (a, d) = shell_args(&"x".repeat(ARG_MAX_CMD + 1), None);
        assert_eq!(a, ["bash", "-l"]);
        assert!(d.is_some());
    }

    fn shim(dir: &Path) -> PathBuf {
        let f = dir.join("wsl-palsu.sh");
        std::fs::write(&f, "#!/usr/bin/env bash\nS=\"$NEVA_SHIM_STATE\"\ncase \"$1\" in\n --status) exit 0;;\n -l) [ -f \"$S/neva-box\" ] && echo neva-box; exit 0;;\n --import) touch \"$S/$2\"; exit 0;;\n --terminate) exit 0;;\n --unregister) rm -f \"$S/$2\"; exit 0;;\n -d) shift 2; cd=/; while [ \"$1\" != \"--exec\" ]; do [ $# -gt 0 ] || exit 1; case \"$1\" in -u) shift 2;; --cd) cd=\"$2\"; shift 2;; --) echo 'wsl: bentuk -- salah (uji)' >&2; exit 9;; *) shift;; esac; done; shift; cd \"$cd\" 2>/dev/null || { echo 'cd gagal' >&2; exit 1; }; exec \"$@\";;\nesac\nexit 1\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        f
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn salin_masuk_keluar_dan_eksekusi() {
        let d = std::env::temp_dir().join(format!("neva-box-ut-{}", crate::store::uid("t")));
        std::fs::create_dir_all(d.join("state")).unwrap();
        std::env::set_var("NEVA_WSL", shim(&d));
        std::env::set_var("NEVA_SHIM_STATE", d.join("state"));
        // sumber: berkas biasa, subfolder, tautan simbolik keluar, node_modules
        let src = d.join("src");
        std::fs::create_dir_all(src.join("sub")).unwrap();
        std::fs::create_dir_all(src.join("node_modules/x")).unwrap();
        std::fs::write(src.join("a.txt"), "isi a").unwrap();
        std::fs::write(src.join("sub/b.txt"), "isi b").unwrap();
        std::fs::write(src.join("node_modules/x/n.js"), "x").unwrap();
        std::os::unix::fs::symlink("/etc/passwd", src.join("tautan")).unwrap();
        let box_dir = d.join("di-box");
        let n = import_path(&src, &s(&box_dir)).await.unwrap();
        assert_eq!(n, 2);
        assert!(box_dir.join("sub/b.txt").is_file());
        assert!(!box_dir.join("node_modules").exists());
        assert!(!box_dir.join("tautan").exists());
        // eksekusi: cwd, kode keluar, timeout
        let o = exec("pwd; echo galat >&2; exit 3", &s(&box_dir), 20, None, None, None).await.unwrap();
        assert_eq!(o.code, Some(3));
        assert!(o.text.contains(&s(&box_dir)) && o.text.contains("galat"));
        // regresi: $, kutip, pipa, substitusi harus sampai utuh ke bash (bug "isolasi=" kosong di WSL asli)
        let o = exec("x=ok; echo \"v=$x\" 'q' | cat; echo $((1+2)); echo `echo bt`", "/", 20, None, None, None).await.unwrap();
        assert_eq!(o.text.split_whitespace().collect::<Vec<_>>(), ["v=ok", "q", "3", "bt"], "{}", o.text);
        // skrip panjang lewat stdin
        let besar = format!("{}echo besar-ok", "# isi\n".repeat(1000));
        let o = exec(&besar, "/", 20, None, None, None).await.unwrap();
        assert!(o.text.contains("besar-ok"), "{}", o.text);
        let t = exec("sleep 5", "/", 1, None, None, None).await.unwrap();
        assert!(t.timed_out, "{:?}", t.code);
        // ekspor: berkas + folder; tautan simbolik di dalam box tidak ikut
        std::os::unix::fs::symlink("/etc/passwd", box_dir.join("tautan2")).unwrap();
        let out = d.join("hasil");
        let n = export_path(&s(&box_dir), &out).await.unwrap();
        assert_eq!(n, 2);
        assert_eq!(std::fs::read_to_string(out.join("sub/b.txt")).unwrap(), "isi b");
        assert!(!out.join("tautan2").exists());
        // ekspor satu berkas
        let one = d.join("satu");
        assert_eq!(export_path(&s(&box_dir.join("a.txt")), &one).await.unwrap(), 1);
        assert_eq!(std::fs::read_to_string(one.join("a.txt")).unwrap(), "isi a");
        assert!(export_path("/tidak/ada/sama/sekali", &d.join("x")).await.is_err());
        let _ = std::fs::remove_dir_all(&d);
    }
}
