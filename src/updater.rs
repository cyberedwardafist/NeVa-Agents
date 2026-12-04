//! Pembaruan dari GitHub Releases. Repo diisi saat build rilis lewat env NEVA_REPO (otomatis oleh release.yml).
//! Alur: cek rilis terbaru -> unduh NeVa-Agents-Setup-X.exe -> cocokkan SHA256 dengan SHA256SUMS.txt -> jalankan installer senyap.

use std::cmp::Ordering;

use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

use crate::server::VERSION;

pub const REPO: Option<&str> = option_env!("NEVA_REPO");

fn e2s(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .user_agent(format!("NeVaAgents/{VERSION}"))
        .build()
        .map_err(e2s)
}

fn parse(v: &str) -> ([u64; 3], Option<String>) {
    let v = v.trim().trim_start_matches('v');
    let (core, pre) = match v.split_once('-') {
        Some((c, p)) => (c, Some(p.to_string())),
        None => (v, None),
    };
    let mut n = [0u64; 3];
    for (i, p) in core.split('.').take(3).enumerate() {
        n[i] = p.parse().unwrap_or(0);
    }
    (n, pre)
}

fn seg_cmp(a: &str, b: &str) -> Ordering {
    match (a.parse::<u64>(), b.parse::<u64>()) {
        (Ok(x), Ok(y)) => x.cmp(&y),
        (Ok(_), Err(_)) => Ordering::Less,
        (Err(_), Ok(_)) => Ordering::Greater,
        _ => a.cmp(b),
    }
}

/// `candidate` lebih baru dari `current`? (semver sederhana; rilis penuh > pra-rilis dengan angka sama)
pub fn is_newer(candidate: &str, current: &str) -> bool {
    let (cn, cp) = parse(candidate);
    let (un, up) = parse(current);
    match cn.cmp(&un) {
        Ordering::Greater => true,
        Ordering::Less => false,
        Ordering::Equal => match (cp, up) {
            (None, None) => false,
            (None, Some(_)) => true,
            (Some(_), None) => false,
            (Some(a), Some(b)) => {
                for (x, y) in a.split('.').zip(b.split('.')) {
                    match seg_cmp(x, y) {
                        Ordering::Equal => continue,
                        o => return o == Ordering::Greater,
                    }
                }
                a.split('.').count() > b.split('.').count()
            }
        },
    }
}

struct Found {
    tag: String,
    notes: String,
    page: String,
    asset_name: String,
    asset_url: String,
    sums_url: Option<String>,
    size: u64,
}

async fn latest() -> Result<Option<Found>, String> {
    let repo = REPO.ok_or("Pembaruan otomatis hanya aktif pada build rilis dari GitHub.")?;
    let url = format!("https://api.github.com/repos/{repo}/releases?per_page=15");
    let rels: Value = client()?
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(e2s)?
        .error_for_status()
        .map_err(|e| format!("GitHub tidak bisa dihubungi atau repo tidak publik: {e}"))?
        .json()
        .await
        .map_err(e2s)?;
    let allow_pre = VERSION.contains('-');
    let mut best: Option<&Value> = None;
    for r in rels.as_array().into_iter().flatten() {
        if r["draft"].as_bool() == Some(true) {
            continue;
        }
        if r["prerelease"].as_bool() == Some(true) && !allow_pre {
            continue;
        }
        let tag = r["tag_name"].as_str().unwrap_or("");
        if !is_newer(tag, VERSION) {
            continue;
        }
        let better = best.map(|b| is_newer(tag, b["tag_name"].as_str().unwrap_or(""))).unwrap_or(true);
        if better {
            best = Some(r);
        }
    }
    let Some(r) = best else { return Ok(None) };
    let assets = r["assets"].as_array().cloned().unwrap_or_default();
    let setup = assets.iter().find(|a| {
        let n = a["name"].as_str().unwrap_or("");
        n.starts_with("NeVa-Agents-Setup-") && n.ends_with(".exe")
    });
    let Some(setup) = setup else { return Ok(None) };
    let sums = assets.iter().find(|a| a["name"].as_str() == Some("SHA256SUMS.txt"));
    Ok(Some(Found {
        tag: r["tag_name"].as_str().unwrap_or("").to_string(),
        notes: r["body"].as_str().unwrap_or("").to_string(),
        page: r["html_url"].as_str().unwrap_or("").to_string(),
        asset_name: setup["name"].as_str().unwrap_or("").to_string(),
        asset_url: setup["browser_download_url"].as_str().unwrap_or("").to_string(),
        sums_url: sums.and_then(|a| a["browser_download_url"].as_str()).map(String::from),
        size: setup["size"].as_u64().unwrap_or(0),
    }))
}

pub async fn check() -> Result<Value, String> {
    Ok(match latest().await? {
        Some(f) => json!({
            "available": true, "current": VERSION, "latest": f.tag.trim_start_matches('v'),
            "notes": f.notes, "page": f.page, "size": f.size,
        }),
        None => json!({ "available": false, "current": VERSION }),
    })
}

/// Unduh + verifikasi + jalankan installer senyap. Pemanggil lalu menutup aplikasi.
pub async fn apply() -> Result<(), String> {
    if !cfg!(windows) {
        return Err("Pembaruan otomatis saat ini hanya untuk Windows.".into());
    }
    let f = latest().await?.ok_or("Sudah versi terbaru.")?;
    if !f.asset_url.starts_with("https://github.com/") {
        return Err("Alamat unduhan tidak dipercaya.".into());
    }
    let sums_url = f.sums_url.ok_or("Rilis ini tidak punya SHA256SUMS.txt; pembaruan dibatalkan.")?;
    let c = client()?;
    let sums = c.get(&sums_url).send().await.map_err(e2s)?.error_for_status().map_err(e2s)?.text().await.map_err(e2s)?;
    let expected = sums
        .lines()
        .find(|l| l.trim_end().ends_with(&f.asset_name))
        .and_then(|l| l.split_whitespace().next())
        .ok_or("Checksum installer tidak ditemukan.")?
        .to_lowercase();

    let path = std::env::temp_dir().join(&f.asset_name);
    let mut resp = c.get(&f.asset_url).send().await.map_err(e2s)?.error_for_status().map_err(e2s)?;
    let mut file = tokio::fs::File::create(&path).await.map_err(e2s)?;
    let mut hasher = Sha256::new();
    while let Some(chunk) = resp.chunk().await.map_err(e2s)? {
        hasher.update(&chunk);
        file.write_all(&chunk).await.map_err(e2s)?;
    }
    file.flush().await.map_err(e2s)?;
    drop(file);
    let got: String = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if got != expected {
        let _ = std::fs::remove_file(&path);
        return Err("Checksum installer tidak cocok; pembaruan dibatalkan.".into());
    }
    std::process::Command::new(&path)
        .args(["/SILENT", "/CLOSEAPPLICATIONS", "/SP-"])
        .spawn()
        .map_err(|e| format!("Tidak bisa menjalankan installer: {e}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::is_newer;

    #[test]
    fn urutan_versi() {
        assert!(is_newer("v2.0.1", "2.0.0"));
        assert!(is_newer("2.1.0", "2.0.9"));
        assert!(is_newer("2.0.0", "2.0.0-alpha.3"));
        assert!(is_newer("2.0.0-alpha.2", "2.0.0-alpha.1"));
        assert!(is_newer("2.0.0-alpha.10", "2.0.0-alpha.9"));
        assert!(!is_newer("2.0.0-alpha.1", "2.0.0"));
        assert!(!is_newer("2.0.0", "2.0.0"));
    }
}
