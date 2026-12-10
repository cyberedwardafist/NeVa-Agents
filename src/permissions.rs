//! Izin agen: apa yang jalan sendiri, apa yang ditanyakan, apa yang tidak pernah boleh (port dari `agent/permissions.js`).

use std::path::{Path, PathBuf};

use regex::Regex;
use serde_json::Value;

use crate::home::Locations;
use crate::storage;
use crate::tools::{self, ToolDef};

pub struct Verdict {
    /// "allow" | "ask" | "deny"
    pub decision: &'static str,
    pub reason: Option<String>,
    pub danger: bool,
}

fn v(decision: &'static str, reason: Option<&str>, danger: bool) -> Verdict {
    Verdict { decision, reason: reason.map(String::from), danger }
}

/// Perintah yang hampir pasti bencana — ditolak di semua mode.
pub fn catastrophic(command: &str) -> bool {
    const PATTERNS: [&str; 13] = [
        r"(?i)\brm\s+(-[a-z]*\s+)*-[a-z]*[rf][a-z]*\s+(--no-preserve-root\s+)?(/|~|\$HOME|\*)(\s|$)",
        r"(?i)\brm\s+-rf\s+/(\s|$)",
        r"(?i)\bmkfs(\.\w+)?\b",
        r"(?i)\bdd\s+[^|;]*\bof=/dev/(sd|nvme|hd|disk)",
        r":\(\)\s*\{\s*:\s*\|\s*:\s*&\s*\}\s*;\s*:",
        r"(?i)\bformat(\.com)?\s+[a-z]:",
        r"(?i)\b(del|erase)\s+(/[a-z]\s+)*[a-z]:\\\s*$",
        r"(?i)\bRemove-Item\b[^|;]*\s-Recurse\b[^|;]*\s[a-z]:\\?(\s|$)",
        r"(?i)\brd\s+/s\s+/q\s+[a-z]:\\?(\s|$)",
        r"(?i)\bdiskpart\b",
        r"(?i)\bbcdedit\b[^|;]*/(delete|set)",
        r"(?i)\breg\s+delete\s+HK(LM|EY_LOCAL_MACHINE)",
        r"(?i)\bchmod\s+-R\s+(0?777|000)\s+/(\s|$)",
    ];
    PATTERNS.iter().any(|p| Regex::new(p).map(|r| r.is_match(command)).unwrap_or(false))
}

pub fn is_risky(command: &str) -> bool {
    let re = r"(?i)(\brm\b|\bdel\b|\berase\b|Remove-Item|\brmdir\b|\brd\s|\bformat\b|\bshutdown\b|\bchmod\b|\bchown\b|\bsudo\b|\bnpm\s+publish\b|\bgit\s+push\b|\bgit\s+reset\s+--hard\b|\bcurl\b[^|]*\|\s*(sh|bash)|\biwr\b[^|]*\|\s*iex|Invoke-Expression|\bkill(all)?\b|taskkill|Stop-Process|\breg\s+(add|delete)\b)";
    Regex::new(re).map(|r| r.is_match(command)).unwrap_or(true)
}

fn in_workspace(p: &Path, settings: &Value, extra: &[PathBuf]) -> bool {
    let mut roots: Vec<PathBuf> = settings["workspaces"].as_array().into_iter().flatten().filter_map(Value::as_str).map(PathBuf::from).collect();
    roots.extend(extra.iter().cloned());
    roots.iter().any(|r| storage::inside(p, r))
}

/// `sandbox` = folder staging bila giliran ini berjalan di ruang aman; None = ruang aman tidak aktif (mode "sandbox" jatuh ke "tanya").
pub fn decide(settings: &Value, loc: &Locations, tool: &ToolDef, args: &Value, cwd: &Path, sandbox: Option<&Path>) -> Verdict {
    let mut mode = settings["permissionMode"].as_str().unwrap_or("tanya");
    if mode == "sandbox" && sandbox.is_none() {
        mode = "tanya";
    }
    let command = args["command"].as_str().unwrap_or("");

    if tool.name == "run_command" && catastrophic(command) {
        return v("deny", Some("Perintah ini berpotensi menghancurkan sistem/data dan diblokir di semua mode."), false);
    }
    if tool.risk == "box" {
        let confirm = settings["box"]["confirm"].as_bool() == Some(true);
        return if confirm && mode != "penuh" { v("ask", Some("Menjalankan perintah di ruang kerja terisolasi (neva-box)"), false) } else { v("allow", None, false) };
    }
    if tool.risk == "box_io" {
        return if mode == "penuh" { v("allow", None, false) } else { v("ask", Some("Memindahkan berkas antara komputermu dan ruang kerja terisolasi"), false) };
    }
    if tool.risk == "meta" {
        return v("allow", None, false);
    }
    let always = settings["alwaysAllow"].as_array().map(|a| a.iter().any(|x| x.as_str() == Some(tool.name))).unwrap_or(false);
    // Di ruang aman, "selalu izinkan" tidak boleh melewati staging untuk tulis/perintah.
    let always_ok = always && (mode != "sandbox" || matches!(tool.risk, "mcp" | "ui" | "net"));
    if always_ok && !(tool.name == "run_command" && is_risky(command)) {
        return v("allow", None, false);
    }

    let read_roots: Vec<PathBuf> = ["skills", "vault", "shots"].iter().filter_map(|k| loc.dir(k)).collect();
    let extra: &[PathBuf] = if tool.risk == "read" { &read_roots } else { &[] };
    let outside: Vec<PathBuf> = tools::paths(tool.name, args, cwd).into_iter().filter(|p| !in_workspace(p, settings, extra)).collect();

    if mode == "penuh" {
        return v("allow", None, false);
    }
    if let (Some(stg), "sandbox") = (sandbox, mode) {
        return decide_sandbox(settings, tool, args, command, stg, &read_roots);
    }
    match tool.risk {
        "read" => match outside.first() {
            Some(p) => v("ask", Some(&format!("Membaca di luar folder kerja: {}", p.display())), false),
            None => v("allow", None, false),
        },
        "write" => {
            if let Some(p) = outside.first() {
                return v("ask", Some(&format!("Menulis di luar folder kerja: {}", p.display())), false);
            }
            if mode == "auto-edit" { v("allow", None, false) } else { v("ask", Some("Mengubah berkas"), false) }
        }
        "exec" => v("ask", Some("Menjalankan perintah di komputer"), is_risky(command)),
        "net" => {
            if tool.name == "web_search" || tool.name == "web_fetch" { v("allow", None, false) } else { v("ask", Some("Akses jaringan"), false) }
        }
        "ui" => v("ask", Some("Mengendalikan komputer / membuka aplikasi"), false),
        "mcp" => v("ask", Some("Alat dari server MCP"), false),
        _ => v("ask", None, false),
    }
}

/// Ruang aman: di dalam staging jalan sendiri; menulis di luar staging ditolak (diarahkan kembali ke staging);
/// perintah yang menyentuh luar staging / memakai jaringan / berisiko tetap ditanya.
fn decide_sandbox(settings: &Value, tool: &ToolDef, args: &Value, command: &str, stg: &Path, read_roots: &[PathBuf]) -> Verdict {
    let paths = tools::paths(tool.name, args, stg);
    match tool.risk {
        "read" => {
            let mut extra: Vec<PathBuf> = read_roots.to_vec();
            extra.push(stg.to_path_buf());
            match paths.iter().find(|p| !in_workspace(p, settings, &extra)) {
                Some(p) => v("ask", Some(&format!("Membaca di luar folder kerja: {}", p.display())), false),
                None => v("allow", None, false),
            }
        }
        "write" => match paths.iter().find(|p| !storage::inside(p, stg)) {
            Some(p) => v("deny", Some(&format!("Ruang aman: menulis hanya boleh di folder staging {} (diminta: {}). Hasil diterapkan ke folder tujuan setelah pengguna menyetujui laporan.", stg.display(), p.display())), false),
            None => v("allow", None, false),
        },
        "exec" => {
            let risky = crate::sandbox::risky_command(command);
            match crate::sandbox::exec_check(command, args["cwd"].as_str(), stg) {
                Ok(()) if !risky => v("allow", None, false),
                Ok(()) => v("ask", Some("Perintah berisiko"), true),
                Err(why) => v("ask", Some(&why), risky),
            }
        }
        "net" => {
            if tool.name == "web_search" || tool.name == "web_fetch" { v("allow", None, false) } else { v("ask", Some("Akses jaringan"), false) }
        }
        "ui" => v("ask", Some("Mengendalikan komputer / membuka aplikasi"), false),
        "mcp" => v("ask", Some("Alat dari server MCP"), false),
        _ => v("ask", None, false),
    }
}
