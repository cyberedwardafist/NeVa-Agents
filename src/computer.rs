//! Akses komputer pengguna: buka berkas/URL/aplikasi, tangkapan layar, kirim tombol
//! (port dari `server/tools/computer.js`). Semua tool di sini berisiko `ui` (selalu ditanya kecuali mode "penuh").
//!
//! Pembentuk skrip/argumen dipisah sebagai fungsi murni (`ps_quote`, `open_script`, `screenshot_candidates`, dst.)
//! supaya bisa diuji tanpa benar-benar mengklik atau membuka apa pun.

use std::path::Path;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Command;

use crate::tools::{ToolCtx, ToolDef, ToolOut};

/// Hasil menjalankan proses. `code` = -1 bila gagal dimulai atau dihentikan paksa.
pub struct ProcOut {
    pub code: i32,
    pub out: String,
    pub timed_out: bool,
}

const MAX_OUT: usize = 20_000;

// ---------------------------------------------------------------- pembentuk skrip (murni)

/// Argumen PowerShell non-interaktif (sama dengan `ps()` di Node).
pub fn ps_args(script: &str) -> Vec<String> {
    ["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command"].iter().map(|s| s.to_string()).chain(std::iter::once(script.to_string())).collect()
}

/// Kutip string untuk PowerShell: '…' dengan ' digandakan.
pub fn ps_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

pub fn open_script(target: &str) -> String {
    format!("Start-Process -FilePath {}", ps_quote(target))
}

pub fn launch_script(app: &str, args: &[String]) -> String {
    let arg_list = if args.is_empty() { String::new() } else { format!(" -ArgumentList {}", args.iter().map(|a| ps_quote(a)).collect::<Vec<_>>().join(",")) };
    format!("Start-Process -FilePath {}{}", ps_quote(app), arg_list)
}

pub fn screenshot_script(file: &str) -> String {
    format!(
        "Add-Type -AssemblyName System.Windows.Forms,System.Drawing; $b=[System.Windows.Forms.SystemInformation]::VirtualScreen; $bmp=New-Object System.Drawing.Bitmap $b.Width,$b.Height; $g=[System.Drawing.Graphics]::FromImage($bmp); $g.CopyFromScreen($b.Left,$b.Top,0,0,$bmp.Size); $bmp.Save({},[System.Drawing.Imaging.ImageFormat]::Png); $g.Dispose(); $bmp.Dispose()",
        ps_quote(file)
    )
}

pub fn sendkeys_script(keys: &str) -> String {
    format!("Add-Type -AssemblyName System.Windows.Forms; [System.Windows.Forms.SendKeys]::SendWait({})", ps_quote(keys))
}

/// Skrip AppleScript untuk mengetik teks. Garis miring terbalik dan kutip di-escape supaya teks tidak merusak skrip.
pub fn osascript_keystroke(keys: &str) -> String {
    format!("tell application \"System Events\" to keystroke \"{}\"", keys.replace('\\', "\\\\").replace('"', "\\\""))
}

/// Alat tangkapan layar Linux berurutan menurut prioritas: (perintah, argumen).
pub fn screenshot_candidates(file: &str) -> Vec<(&'static str, Vec<String>)> {
    vec![
        ("gnome-screenshot", vec!["-f".into(), file.into()]),
        ("scrot", vec!["-o".into(), file.into()]),
        ("import", vec!["-window".into(), "root".into(), file.into()]),
        ("grim", vec![file.into()]),
    ]
}

/// Alat tangkapan layar Linux pertama yang tersedia (`has` = apakah perintah itu ada di PATH).
pub fn pick_screenshot_tool(file: &str, has: &dyn Fn(&str) -> bool) -> Option<(&'static str, Vec<String>)> {
    screenshot_candidates(file).into_iter().find(|(bin, _)| has(bin))
}

/// Nama berkas tangkapan layar: `layar-2026-12-06T12-00-00-123Z.png` (sama dengan Node: `:` dan `.` jadi `-`).
pub fn screenshot_name() -> String {
    format!("layar-{}.png", chrono::Utc::now().format("%Y-%m-%dT%H-%M-%S-%3fZ"))
}

fn is_url(t: &str) -> bool {
    let b = t.as_bytes();
    let n = b.iter().take_while(|c| c.is_ascii_alphabetic()).count();
    n > 0 && t[n..].starts_with("://")
}

/// Target `open_path`: URL apa adanya, selain itu jalur relatif terhadap folder kerja.
pub fn resolve_open_target(cwd: &Path, target: &str) -> String {
    if is_url(target) {
        target.to_string()
    } else {
        crate::home::s(&crate::home::resolve(cwd.join(target)))
    }
}

// ---------------------------------------------------------------- menjalankan proses

async fn pump_into(mut r: impl AsyncRead + Unpin, out: Arc<Mutex<String>>) {
    let mut buf = vec![0u8; 8192];
    loop {
        let n = match r.read(&mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        let mut g = out.lock().unwrap();
        g.push_str(&String::from_utf8_lossy(&buf[..n]));
        if g.chars().count() > MAX_OUT * 3 {
            let keep: String = g.chars().rev().take(MAX_OUT * 2).collect::<Vec<_>>().into_iter().rev().collect();
            *g = keep;
        }
    }
}

async fn kill_tree(pid: Option<u32>) {
    let Some(pid) = pid else { return };
    #[cfg(windows)]
    {
        let pid_s = pid.to_string();
        let _ = Command::new("taskkill").args(["/pid", pid_s.as_str(), "/T", "/F"]).creation_flags(0x0800_0000).status().await;
    }
    #[cfg(not(windows))]
    {
        let _ = Command::new("sh").arg("-c").arg(format!("kill -KILL -- -{pid} 2>/dev/null")).status().await;
    }
}

/// Jalankan program sampai selesai (atau waktu habis). Tidak memunculkan jendela konsol di Windows.
pub async fn run_process(bin: &str, args: &[String], timeout: Duration) -> ProcOut {
    let mut cmd = Command::new(bin);
    cmd.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000);
    #[cfg(unix)]
    cmd.process_group(0);
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return ProcOut { code: -1, out: e.to_string(), timed_out: false },
    };
    let pid = child.id();
    let out = Arc::new(Mutex::new(String::new()));
    let mut pumps = Vec::new();
    if let Some(o) = child.stdout.take() {
        pumps.push(tokio::spawn(pump_into(o, out.clone())));
    }
    if let Some(e) = child.stderr.take() {
        pumps.push(tokio::spawn(pump_into(e, out.clone())));
    }
    let (code, timed_out) = match tokio::time::timeout(timeout, child.wait()).await {
        Ok(Ok(st)) => (st.code().unwrap_or(-1), false),
        Ok(Err(_)) => (-1, false),
        Err(_) => {
            kill_tree(pid).await;
            let _ = child.start_kill();
            let _ = tokio::time::timeout(Duration::from_secs(3), child.wait()).await;
            (-1, true)
        }
    };
    for p in pumps {
        let _ = tokio::time::timeout(Duration::from_secs(2), p).await;
    }
    let text = out.lock().unwrap().clone();
    ProcOut { code, out: text, timed_out }
}

/// Buka berkas/folder/URL dengan aplikasi bawaan sistem (dipakai juga oleh `open-dir`, `open-home`, `open-models-dir`, dst.).
pub async fn open_target(target: &str) -> ProcOut {
    let t = Duration::from_secs(15);
    if cfg!(windows) {
        run_process("powershell.exe", &ps_args(&open_script(target)), t).await
    } else if cfg!(target_os = "macos") {
        run_process("open", &[target.to_string()], t).await
    } else {
        run_process("xdg-open", &[target.to_string()], t).await
    }
}

/// Seperti Node: hasil pembukaan tidak dijadikan galat bagi pemanggil HTTP (hanya `open_path` yang melaporkan kode keluar).
pub async fn open_target_ok(target: &str) -> Result<(), String> {
    let r = open_target(target).await;
    let _ = r; // Node `await openTarget(...)` mengabaikan kode keluar
    Ok(())
}

/// Ambil tangkapan layar penuh ke `file` (PNG).
pub async fn take_screenshot(file: &Path) -> ProcOut {
    if let Some(p) = file.parent() {
        let _ = std::fs::create_dir_all(p);
    }
    let f = crate::home::s(file);
    let t = Duration::from_secs(20);
    if cfg!(windows) {
        return run_process("powershell.exe", &ps_args(&screenshot_script(&f)), t).await;
    }
    if cfg!(target_os = "macos") {
        return run_process("screencapture", &["-x".to_string(), f], t).await;
    }
    if let Some((bin, args)) = pick_screenshot_tool(&f, &|b| crate::engine::which_on_path(b).is_some()) {
        return run_process(bin, &args, t).await;
    }
    ProcOut { code: 1, out: "Tidak ada alat tangkapan layar (pasang gnome-screenshot/scrot/grim).".into(), timed_out: false }
}

// ---------------------------------------------------------------- definisi tool

/// Empat tool komputer (risiko `ui`). Dipanggil dari `tools::definitions()`.
pub fn tools() -> Vec<ToolDef> {
    vec![
        ToolDef {
            name: "open_path",
            risk: "ui",
            description: "Buka berkas, folder, atau URL dengan aplikasi bawaan sistem.".into(),
            schema: json!({ "type": "object", "properties": { "target": { "type": "string", "description": "path atau URL" } }, "required": ["target"] }),
        },
        ToolDef {
            name: "launch_app",
            risk: "ui",
            description: "Jalankan aplikasi berdasarkan nama/path (mis. \"notepad\", \"code\", \"chrome\"), dengan argumen opsional.".into(),
            schema: json!({ "type": "object", "properties": { "app": { "type": "string" }, "args": { "type": "array", "items": { "type": "string" } } }, "required": ["app"] }),
        },
        ToolDef {
            name: "screenshot",
            risk: "ui",
            description: "Ambil tangkapan layar seluruh layar dan simpan sebagai PNG. Hasil ditampilkan ke pengguna.".into(),
            schema: json!({ "type": "object", "properties": {} }),
        },
        ToolDef {
            name: "send_keys",
            risk: "ui",
            description: "Ketik teks / kirim tombol ke jendela yang sedang aktif (Windows: format SendKeys, mis. \"^s\" = Ctrl+S, \"{ENTER}\"; macOS: teks biasa).".into(),
            schema: json!({ "type": "object", "properties": { "keys": { "type": "string" } }, "required": ["keys"] }),
        },
    ]
}

pub fn is_computer_tool(name: &str) -> bool {
    matches!(name, "open_path" | "launch_app" | "screenshot" | "send_keys")
}

/// Keterangan singkat untuk dialog persetujuan (`describe` di Node).
pub fn describe(name: &str, a: &Value) -> Option<String> {
    let s = |k: &str| a[k].as_str().unwrap_or("").to_string();
    match name {
        "open_path" => Some(format!("Buka {}", s("target"))),
        "launch_app" => Some(format!("Jalankan {} {}", s("app"), a["args"].as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join(" "))),
        "send_keys" => Some(format!("Kirim tombol: {}", s("keys"))),
        _ => None,
    }
}

fn out(text: impl Into<String>, is_error: bool) -> Result<ToolOut, String> {
    Ok(ToolOut { text: text.into(), is_error, tasks: None })
}

pub async fn run(name: &str, a: &Value, ctx: &mut ToolCtx) -> Result<ToolOut, String> {
    match name {
        "open_path" => {
            let t = resolve_open_target(&ctx.cwd, a["target"].as_str().unwrap_or(""));
            let r = open_target(&t).await;
            if r.code == 0 {
                out(format!("Dibuka: {t}"), false)
            } else {
                out(format!("Gagal: {}", r.out), true)
            }
        }
        "launch_app" => launch_app(a).await,
        "screenshot" => {
            let dir = ctx.shots_dir.clone().ok_or("Folder tangkapan layar belum siap.")?;
            let file = dir.join(screenshot_name());
            let r = take_screenshot(&file).await;
            if !file.exists() {
                return out(format!("Gagal mengambil tangkapan layar. {}", r.out), true);
            }
            let path = crate::home::s(&file);
            ctx.images.push(path.clone());
            out(format!("Tangkapan layar disimpan: {path}"), false)
        }
        "send_keys" => send_keys(a["keys"].as_str().unwrap_or("")).await,
        other => Err(format!("Tool \"{other}\" tidak ada.")),
    }
}

async fn launch_app(a: &Value) -> Result<ToolOut, String> {
    let app = a["app"].as_str().unwrap_or("").to_string();
    let args: Vec<String> = a["args"].as_array().into_iter().flatten().map(|x| x.as_str().map(String::from).unwrap_or_else(|| x.to_string())).collect();
    let t = Duration::from_secs(15);
    if cfg!(windows) {
        let r = run_process("powershell.exe", &ps_args(&launch_script(&app, &args)), t).await;
        return if r.code == 0 || r.timed_out { out(format!("Dijalankan: {app}"), false) } else { out(format!("Gagal: {}", r.out), true) };
    }
    if cfg!(target_os = "macos") {
        let mut v = vec!["-a".to_string(), app.clone()];
        if !args.is_empty() {
            v.push("--args".into());
            v.extend(args);
        }
        let r = run_process("open", &v, t).await;
        return if r.code == 0 || r.timed_out { out(format!("Dijalankan: {app}"), false) } else { out(format!("Gagal: {}", r.out), true) };
    }
    // Linux: aplikasi grafis tidak selesai sendiri. Di Node proses dimatikan setelah 3 dtk; di sini dibiarkan hidup
    // (lepas dari NeVa) dan hanya dipastikan tidak langsung gagal.
    let mut cmd = std::process::Command::new(&app);
    cmd.args(&args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return out(format!("Gagal: {e}"), true),
    };
    tokio::time::sleep(Duration::from_millis(700)).await;
    match child.try_wait() {
        Ok(Some(st)) if !st.success() => out(format!("Gagal: {app} berhenti dengan kode {}", st.code().map(|c| c.to_string()).unwrap_or_else(|| "?".into())), true),
        _ => {
            std::thread::spawn(move || {
                let _ = child.wait(); // cegah proses zombie bila nanti selesai
            });
            out(format!("Dijalankan: {app}"), false)
        }
    }
}

async fn send_keys(keys: &str) -> Result<ToolOut, String> {
    let t = Duration::from_secs(10);
    let r = if cfg!(windows) {
        run_process("powershell.exe", &ps_args(&sendkeys_script(keys)), t).await
    } else if cfg!(target_os = "macos") {
        run_process("osascript", &["-e".to_string(), osascript_keystroke(keys)], t).await
    } else if crate::engine::which_on_path("xdotool").is_some() {
        run_process("xdotool", &["type".to_string(), "--delay".to_string(), "20".to_string(), keys.to_string()], t).await
    } else {
        return out("Butuh xdotool di Linux.", true);
    };
    if r.code == 0 {
        out("Terkirim.", false)
    } else {
        out(format!("Gagal: {}", r.out), true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kutip_powershell() {
        assert_eq!(ps_quote("a b"), "'a b'");
        assert_eq!(ps_quote("it's"), "'it''s'");
        assert_eq!(ps_quote("'; calc; '"), "'''; calc; '''", "kutip tunggal tidak bisa lolos dari string");
    }

    #[test]
    fn skrip_buka_dan_jalankan() {
        assert_eq!(open_script("C:\\Users\\Ani\\Doc s.txt"), "Start-Process -FilePath 'C:\\Users\\Ani\\Doc s.txt'");
        assert_eq!(launch_script("notepad", &[]), "Start-Process -FilePath 'notepad'");
        assert_eq!(launch_script("code", &["a b".into(), "x'y".into()]), "Start-Process -FilePath 'code' -ArgumentList 'a b','x''y'");
    }

    #[test]
    fn argumen_powershell_sama_dengan_node() {
        let a = ps_args("Get-Date");
        assert_eq!(a, vec!["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", "Get-Date"]);
    }

    #[test]
    fn skrip_tangkapan_dan_tombol() {
        let s = screenshot_script("C:\\x\\a.png");
        assert!(s.contains("CopyFromScreen") && s.contains("$bmp.Save('C:\\x\\a.png',"));
        assert_eq!(sendkeys_script("^s"), "Add-Type -AssemblyName System.Windows.Forms; [System.Windows.Forms.SendKeys]::SendWait('^s')");
        assert_eq!(osascript_keystroke("a\"b\\c"), "tell application \"System Events\" to keystroke \"a\\\"b\\\\c\"");
    }

    #[test]
    fn urutan_alat_tangkapan_linux() {
        let c = screenshot_candidates("/t/a.png");
        let names: Vec<&str> = c.iter().map(|x| x.0).collect();
        assert_eq!(names, vec!["gnome-screenshot", "scrot", "import", "grim"]);
        assert_eq!(c[0].1, vec!["-f", "/t/a.png"]);
        assert_eq!(c[2].1, vec!["-window", "root", "/t/a.png"]);
    }

    #[test]
    fn nama_tangkapan_tanpa_titik_dua() {
        let n = screenshot_name();
        assert!(n.starts_with("layar-") && n.ends_with("Z.png"), "{n}");
        assert!(!n.contains(':') && n.matches('.').count() == 1, "{n}");
    }

    #[test]
    fn target_url_atau_jalur() {
        assert_eq!(resolve_open_target(Path::new("/kerja"), "https://contoh.com/a"), "https://contoh.com/a");
        assert_eq!(resolve_open_target(Path::new("/kerja"), "obsidian://open?path=x"), "obsidian://open?path=x");
        assert!(!is_url("C:\\x"), "huruf drive bukan skema");
        #[cfg(unix)]
        {
            assert_eq!(resolve_open_target(Path::new("/kerja"), "a/b.txt"), "/kerja/a/b.txt");
            assert_eq!(resolve_open_target(Path::new("/kerja/x"), "../b.txt"), "/kerja/b.txt");
        }
    }

    #[test]
    fn deskripsi_dialog() {
        assert_eq!(describe("open_path", &json!({ "target": "C:\\a" })).as_deref(), Some("Buka C:\\a"));
        assert_eq!(describe("launch_app", &json!({ "app": "code", "args": ["a", "b"] })).as_deref(), Some("Jalankan code a b"));
        assert_eq!(describe("send_keys", &json!({ "keys": "^s" })).as_deref(), Some("Kirim tombol: ^s"));
        assert!(describe("screenshot", &json!({})).is_none());
    }

    #[test]
    fn empat_tool_berisiko_ui() {
        let t = tools();
        assert_eq!(t.iter().map(|x| x.name).collect::<Vec<_>>(), vec!["open_path", "launch_app", "screenshot", "send_keys"]);
        assert!(t.iter().all(|x| x.risk == "ui" && is_computer_tool(x.name)));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn proses_selesai_dan_timeout_dan_tidak_ada() {
        let ok = run_process("sh", &["-c".into(), "echo halo; echo galat 1>&2".into()], Duration::from_secs(5)).await;
        assert_eq!(ok.code, 0);
        assert!(ok.out.contains("halo") && ok.out.contains("galat"));
        let t0 = std::time::Instant::now();
        let slow = run_process("sh", &["-c".into(), "sleep 30".into()], Duration::from_millis(300)).await;
        assert!(slow.timed_out && slow.code == -1);
        assert!(t0.elapsed() < Duration::from_secs(10), "proses harus dimatikan saat waktu habis");
        let none = run_process("neva-tidak-ada-xyz", &[], Duration::from_secs(2)).await;
        assert_eq!(none.code, -1);
        assert!(!none.out.is_empty());
    }

    #[test]
    fn tanpa_alat_tangkapan_layar_dilaporkan() {
        assert!(pick_screenshot_tool("/t/a.png", &|_| false).is_none());
        let (bin, args) = pick_screenshot_tool("/t/a.png", &|b| b == "scrot" || b == "grim").unwrap();
        assert_eq!((bin, args), ("scrot", vec!["-o".to_string(), "/t/a.png".to_string()]));
    }
}
