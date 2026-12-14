//! Python milik NeVa: diunduh ke `<engine>/python` supaya suara (F5-TTS) dan graphify tidak bergantung
//! pada Python sistem di drive C. Sumber: python-build-standalone (astral-sh), SHA256 diperiksa.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use regex::Regex;
use serde_json::Value;
use sha2::{Digest, Sha256};

const REPO: &str = "astral-sh/python-build-standalone";

pub fn dir(engine: &Path) -> PathBuf {
    engine.join("python")
}

pub fn exe(engine: &Path) -> PathBuf {
    if cfg!(windows) {
        dir(engine).join("python.exe")
    } else {
        dir(engine).join("bin").join("python3")
    }
}

/// (path python, versi "3.12") bila Python NeVa sudah terpasang.
pub fn installed(engine: Option<&Path>) -> Option<(String, String)> {
    let e = engine?;
    let p = exe(e);
    if !p.exists() {
        return None;
    }
    let v = fs::read_to_string(dir(e).join(".versi")).unwrap_or_default().trim().to_string();
    Some((p.to_string_lossy().into_owned(), if v.is_empty() { "3.12".into() } else { v }))
}

fn triple(platform: &str, arch: &str) -> Option<&'static str> {
    match (platform, arch) {
        ("win32", "x64") => Some("x86_64-pc-windows-msvc"),
        ("win32", "arm64") => Some("aarch64-pc-windows-msvc"),
        ("linux", "x64") => Some("x86_64-unknown-linux-gnu"),
        ("linux", "arm64") => Some("aarch64-unknown-linux-gnu"),
        ("darwin", "x64") => Some("x86_64-apple-darwin"),
        ("darwin", "arm64") => Some("aarch64-apple-darwin"),
        _ => None,
    }
}

/// Pilih berkas Python 3.12 (lalu 3.11, 3.13, 3.10) tipe `install_only` → (asset, "3.12").
pub fn pick_asset(assets: &[Value], platform: &str, arch: &str) -> Option<(Value, String)> {
    let t = triple(platform, arch)?;
    let re = Regex::new(&format!(r"^cpython-3\.(\d+)\.(\d+)\+\d+-{}-install_only(_stripped)?\.tar\.gz$", regex::escape(t))).ok()?;
    let rank = |minor: u32| match minor {
        12 => 0,
        11 => 1,
        13 => 2,
        10 => 3,
        _ => 9,
    };
    let mut best: Option<(u32, u32, bool, Value, u32)> = None; // (rank, -patch, stripped, asset, minor)
    for a in assets {
        let n = a["name"].as_str().unwrap_or("");
        let Some(c) = re.captures(n) else { continue };
        let minor: u32 = c[1].parse().unwrap_or(0);
        let patch: u32 = c[2].parse().unwrap_or(0);
        if rank(minor) == 9 {
            continue;
        }
        let stripped = c.get(3).is_some();
        let key = (rank(minor), u32::MAX - patch, stripped);
        let better = match &best {
            None => true,
            Some((r, p, s, _, _)) => key < (*r, *p, *s),
        };
        if better {
            best = Some((key.0, key.1, key.2, a.clone(), minor));
        }
    }
    best.map(|(_, _, _, a, m)| (a, format!("3.{m}")))
}

pub(crate) fn sha_hex(p: &Path) -> Result<String, String> {
    let mut f = fs::File::open(p).map_err(|e| e.to_string())?;
    let mut h = Sha256::new();
    std::io::copy(&mut f, &mut h).map_err(|e| e.to_string())?;
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

pub(crate) async fn fetch_file(c: &reqwest::Client, url: &str, dest: &Path, log: &(dyn Fn(String) + Sync)) -> Result<(), String> {
    let mut r = c.get(url).send().await.map_err(|e| format!("Unduhan gagal: {e}"))?;
    if !r.status().is_success() {
        return Err(format!("Unduhan dibalas {}.", r.status().as_u16()));
    }
    let total = r.content_length().unwrap_or(0);
    let mut f = fs::File::create(dest).map_err(|e| e.to_string())?;
    let (mut got, mut last) = (0u64, 0u64);
    while let Some(chunk) = r.chunk().await.map_err(|e| format!("Unduhan terputus: {e}"))? {
        f.write_all(&chunk).map_err(|e| e.to_string())?;
        got += chunk.len() as u64;
        if total > 0 && got - last > 8 * 1024 * 1024 {
            last = got;
            log(format!("Mengunduh Python… {} / {} MB", got / 1_048_576, total / 1_048_576));
        }
    }
    Ok(())
}

/// Pastikan Python NeVa ada di `<engine>/python`; unduh bila belum. Mengembalikan (path python, versi).
pub async fn ensure(engine: &Path, log: &(dyn Fn(String) + Sync)) -> Result<(String, String), String> {
    if let Some(x) = installed(Some(engine)) {
        return Ok(x);
    }
    let platform = crate::ollama::host_platform();
    let arch = crate::ollama::host_arch();
    let c = reqwest::Client::builder().user_agent("NeVaAgents").build().map_err(|e| e.to_string())?;
    log("Mencari Python terbaru untuk NeVa (python-build-standalone)…".into());
    let r = c
        .get(format!("{}/repos/{REPO}/releases/latest", crate::ollama::gh_api()))
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| format!("GitHub tidak bisa dihubungi: {e}"))?;
    if !r.status().is_success() {
        return Err(format!("GitHub membalas {}.", r.status().as_u16()));
    }
    let j: Value = r.json().await.map_err(|e| e.to_string())?;
    let assets: Vec<Value> = j["assets"].as_array().cloned().unwrap_or_default();
    let (asset, ver) = pick_asset(&assets, platform, arch).ok_or("Tidak ada build Python portabel untuk sistem ini.")?;
    let name = asset["name"].as_str().unwrap_or("python.tar.gz").to_string();
    let url = asset["browser_download_url"].as_str().ok_or("Berkas rilis tanpa alamat unduhan.")?.to_string();

    let work = engine.join(".unduhan-python");
    let _ = fs::remove_dir_all(&work);
    fs::create_dir_all(&work).map_err(|e| e.to_string())?;
    let arc = work.join(&name);
    log(format!("Mengunduh {name} ke {}", work.display()));
    fetch_file(&c, &url, &arc, log).await?;

    // Cocokkan SHA256 bila rilis menyediakan SHA256SUMS.
    if let Some(sums) = assets.iter().find(|a| a["name"].as_str() == Some("SHA256SUMS")).and_then(|a| a["browser_download_url"].as_str()) {
        let sp = work.join("SHA256SUMS");
        fetch_file(&c, sums, &sp, log).await?;
        let txt = fs::read_to_string(&sp).unwrap_or_default();
        let want = txt.lines().find_map(|l| {
            let mut it = l.split_whitespace();
            let (h, n) = (it.next()?, it.next()?);
            (n.trim_start_matches('*') == name).then(|| h.to_lowercase())
        });
        if let Some(w) = want {
            if sha_hex(&arc)? != w {
                let _ = fs::remove_dir_all(&work);
                return Err("SHA256 Python tidak cocok; unduhan dibuang.".into());
            }
            log("SHA256 cocok.".into());
        }
    }

    log("Membongkar Python ke folder NeVa…".into());
    let out = work.join("out");
    crate::ollama::extract(&arc, &out)?;
    let src = out.join("python");
    if !src.is_dir() {
        let _ = fs::remove_dir_all(&work);
        return Err("Arsip Python tidak berisi folder python.".into());
    }
    let dest = dir(engine);
    let _ = fs::remove_dir_all(&dest);
    fs::rename(&src, &dest).map_err(|e| format!("Tidak bisa memindahkan Python: {e}"))?;
    let _ = fs::write(dest.join(".versi"), &ver);
    let _ = fs::remove_dir_all(&work);
    installed(Some(engine)).ok_or_else(|| "Python terpasang tetapi tidak ditemukan.".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn memilih_312_install_only() {
        let a = vec![
            json!({"name":"cpython-3.13.1+20250101-x86_64-pc-windows-msvc-install_only.tar.gz"}),
            json!({"name":"cpython-3.12.8+20250101-x86_64-pc-windows-msvc-install_only_stripped.tar.gz"}),
            json!({"name":"cpython-3.12.8+20250101-x86_64-pc-windows-msvc-install_only.tar.gz"}),
            json!({"name":"cpython-3.12.8+20250101-x86_64-pc-windows-msvc-pgo-full.tar.zst"}),
        ];
        let (x, v) = pick_asset(&a, "win32", "x64").unwrap();
        assert_eq!(v, "3.12");
        assert!(x["name"].as_str().unwrap().ends_with("install_only.tar.gz"));
        assert!(pick_asset(&a, "linux", "x64").is_none());
    }
}
