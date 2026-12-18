//! Alat dasar milik NeVa, dipasang ke folder "Mesin & alat" (`<engine>`), bukan ke drive C:
//! Node.js + npm/npx (`<engine>/node`), uv + uvx (`<engine>/uv`), dan Git portabel (`<engine>/git`).
//! Python ada di `pyportable.rs`. Semuanya diunduh dari sumber resmi, SHA-256 diperiksa bila tersedia.
//! Pemasangan otomatis hanya untuk Windows (NeVa memang dibuat untuk Windows); di OS lain pakai paket sistem.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use regex::Regex;
use serde_json::Value;

use crate::pyportable::{fetch_file, sha_hex};

pub fn node_dir(engine: &Path) -> PathBuf {
    engine.join("node")
}

pub fn uv_dir(engine: &Path) -> PathBuf {
    engine.join("uv")
}

pub fn git_dir(engine: &Path) -> PathBuf {
    engine.join("git")
}

fn node_exe(engine: &Path) -> PathBuf {
    if cfg!(windows) {
        node_dir(engine).join("node.exe")
    } else {
        node_dir(engine).join("bin").join("node")
    }
}

fn uv_exe(engine: &Path) -> PathBuf {
    uv_dir(engine).join(if cfg!(windows) { "uv.exe" } else { "uv" })
}

fn git_exe(engine: &Path) -> PathBuf {
    git_dir(engine).join("cmd").join(if cfg!(windows) { "git.exe" } else { "git" })
}

fn read_ver(dir: &Path) -> String {
    fs::read_to_string(dir.join(".versi")).unwrap_or_default().trim().to_string()
}

/// Versi Node.js NeVa (mis. "v22.12.0") bila Node + npm sudah terpasang.
pub fn node_installed(engine: &Path) -> Option<String> {
    let has_npm = node_dir(engine).join("npm.cmd").exists() || node_dir(engine).join("bin").join("npm").exists();
    (node_exe(engine).exists() && has_npm).then(|| read_ver(&node_dir(engine)))
}

pub fn uv_installed(engine: &Path) -> Option<String> {
    uv_exe(engine).exists().then(|| read_ver(&uv_dir(engine)))
}

pub fn git_installed(engine: &Path) -> Option<String> {
    git_exe(engine).exists().then(|| read_ver(&git_dir(engine)))
}

/// Folder yang harus ada di depan PATH supaya `node`, `npm`, `npx`, `uv`, `uvx`, dan `git` langsung ketemu.
pub fn path_dirs(engine: &Path) -> Vec<PathBuf> {
    let mut v = vec![node_dir(engine), node_dir(engine).join("bin"), uv_dir(engine), git_dir(engine).join("cmd")];
    v.retain(|p| p.is_dir());
    v
}

/// Taruh folder alat NeVa (yang sudah ada) di depan PATH proses ini. Aman dipanggil berulang.
pub fn add_to_path(engine: &Path) {
    let front = path_dirs(engine);
    if front.is_empty() {
        return;
    }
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

// ---------------------------------------------------------------- pemilihan berkas rilis

/// Versi Node.js LTS terbaru (mis. "v22.12.0") yang punya zip Windows untuk `arch` (x64 | arm64).
/// `index` = isi https://nodejs.org/dist/index.json (terbaru di depan).
pub fn pick_node(index: &[Value], arch: &str) -> Option<String> {
    let want = format!("win-{arch}-zip");
    index.iter().find_map(|e| {
        let lts = e["lts"].as_str().is_some(); // LTS berisi nama kode; non-LTS bernilai false
        let has = e["files"].as_array().is_some_and(|f| f.iter().any(|x| x.as_str() == Some(want.as_str())));
        (lts && has).then(|| e["version"].as_str().map(String::from)).flatten()
    })
}

/// Asset uv untuk Windows: `uv-x86_64-pc-windows-msvc.zip` / `uv-aarch64-pc-windows-msvc.zip`.
pub fn pick_uv(assets: &[Value], arch: &str) -> Option<Value> {
    let name = match arch {
        "x64" => "uv-x86_64-pc-windows-msvc.zip",
        "arm64" => "uv-aarch64-pc-windows-msvc.zip",
        _ => return None,
    };
    assets.iter().find(|a| a["name"].as_str() == Some(name)).cloned()
}

/// Asset MinGit (tanpa varian busybox): `MinGit-2.47.1-64-bit.zip` / `MinGit-2.47.1-arm64.zip`.
pub fn pick_mingit(assets: &[Value], arch: &str) -> Option<Value> {
    let re = match arch {
        "x64" => Regex::new(r"^MinGit-[0-9.]+-64-bit\.zip$").ok()?,
        "arm64" => Regex::new(r"^MinGit-[0-9.]+-arm64\.zip$").ok()?,
        _ => return None,
    };
    assets.iter().find(|a| a["name"].as_str().is_some_and(|n| re.is_match(n))).cloned()
}

/// SHA-256 dari bidang `digest` ("sha256:abcd…") yang disediakan GitHub, bila ada.
fn digest_of(asset: &Value) -> Option<String> {
    asset["digest"].as_str().and_then(|d| d.strip_prefix("sha256:")).map(|h| h.to_lowercase())
}

/// Cari hash `name` dalam teks `SHASUMS256.txt` ("<hash>  <nama>").
pub fn sha_from_sums(txt: &str, name: &str) -> Option<String> {
    txt.lines().find_map(|l| {
        let mut it = l.split_whitespace();
        let (h, n) = (it.next()?, it.next()?);
        (n.trim_start_matches('*') == name).then(|| h.to_lowercase())
    })
}

// ---------------------------------------------------------------- unduh & pasang

fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder().user_agent("NeVaAgents").build().map_err(|e| e.to_string())
}

async fn get_text(c: &reqwest::Client, url: &str) -> Result<String, String> {
    let r = c.get(url).timeout(Duration::from_secs(60)).send().await.map_err(|e| format!("{url} tidak bisa dihubungi: {e}"))?;
    if !r.status().is_success() {
        return Err(format!("{url} dibalas {}.", r.status().as_u16()));
    }
    r.text().await.map_err(|e| e.to_string())
}

async fn github_latest(c: &reqwest::Client, repo: &str) -> Result<Value, String> {
    let r = c
        .get(format!("{}/repos/{repo}/releases/latest", crate::ollama::gh_api()))
        .header("Accept", "application/vnd.github+json")
        .timeout(Duration::from_secs(60))
        .send()
        .await
        .map_err(|e| format!("GitHub tidak bisa dihubungi: {e}"))?;
    if !r.status().is_success() {
        return Err(format!("GitHub membalas {}.", r.status().as_u16()));
    }
    r.json::<Value>().await.map_err(|e| e.to_string())
}

/// Bongkar zip ke `out` tanpa memblokir runtime async.
async fn unzip(arc: &Path, out: &Path) -> Result<(), String> {
    let (a, o) = (arc.to_path_buf(), out.to_path_buf());
    tokio::task::spawn_blocking(move || crate::ollama::extract(&a, &o)).await.map_err(|e| e.to_string())?
}

/// Bila isi `out` hanya satu folder, kembalikan folder itu (mis. `node-v22-win-x64/`); selain itu `out` sendiri.
fn content_root(out: &Path) -> PathBuf {
    let Ok(rd) = fs::read_dir(out) else { return out.to_path_buf() };
    let items: Vec<_> = rd.flatten().collect();
    if items.len() == 1 && items[0].path().is_dir() {
        items[0].path()
    } else {
        out.to_path_buf()
    }
}

fn verify(arc: &Path, want: Option<String>, what: &str, log: &(dyn Fn(String) + Sync)) -> Result<(), String> {
    match want {
        Some(w) => {
            if sha_hex(arc)? != w {
                return Err(format!("SHA256 {what} tidak cocok; unduhan dibuang."));
            }
            log("SHA256 cocok.".into());
        }
        None => log(format!("Rilis {what} tidak menyertakan hash; pemeriksaan SHA256 dilewati.")),
    }
    Ok(())
}

/// Letakkan hasil bongkar ke `dest` (menggantikan yang lama) dan catat versinya.
fn place(src: &Path, dest: &Path, ver: &str) -> Result<(), String> {
    let _ = fs::remove_dir_all(dest);
    fs::rename(src, dest).map_err(|e| format!("Tidak bisa memindahkan ke {}: {e}", dest.display()))?;
    let _ = fs::write(dest.join(".versi"), ver);
    Ok(())
}

fn need_windows(what: &str) -> Result<(), String> {
    if cfg!(windows) {
        Ok(())
    } else {
        Err(format!("Pemasangan otomatis {what} hanya untuk Windows. Pasang lewat pengelola paket sistemmu."))
    }
}

fn work_dir(engine: &Path, name: &str) -> Result<PathBuf, String> {
    let w = engine.join(name);
    let _ = fs::remove_dir_all(&w);
    fs::create_dir_all(&w).map_err(|e| e.to_string())?;
    Ok(w)
}

/// Node.js LTS + npm + npx di `<engine>/node`.
pub async fn ensure_node(engine: &Path, log: &(dyn Fn(String) + Sync)) -> Result<String, String> {
    if let Some(v) = node_installed(engine) {
        return Ok(v);
    }
    need_windows("Node.js")?;
    let arch = crate::ollama::host_arch();
    let c = client()?;
    log("Mencari Node.js LTS terbaru…".into());
    let idx: Vec<Value> = serde_json::from_str(&get_text(&c, "https://nodejs.org/dist/index.json").await?).map_err(|e| format!("Daftar rilis Node.js tidak terbaca: {e}"))?;
    let ver = pick_node(&idx, arch).ok_or("Tidak ada Node.js LTS untuk sistem ini.")?;
    let name = format!("node-{ver}-win-{arch}.zip");
    let base = format!("https://nodejs.org/dist/{ver}");
    let work = work_dir(engine, ".unduhan-node")?;
    let arc = work.join(&name);
    log(format!("Mengunduh {name}"));
    fetch_file(&c, &format!("{base}/{name}"), &arc, log).await?;
    let sums = get_text(&c, &format!("{base}/SHASUMS256.txt")).await.ok();
    if let Err(e) = verify(&arc, sums.as_deref().and_then(|t| sha_from_sums(t, &name)), "Node.js", log) {
        let _ = fs::remove_dir_all(&work);
        return Err(e);
    }
    log("Membongkar Node.js…".into());
    let out = work.join("out");
    unzip(&arc, &out).await?;
    place(&content_root(&out), &node_dir(engine), &ver)?;
    let _ = fs::remove_dir_all(&work);
    node_installed(engine).ok_or_else(|| "Node.js terpasang tetapi npm tidak ditemukan.".to_string())
}

/// uv + uvx di `<engine>/uv`.
pub async fn ensure_uv(engine: &Path, log: &(dyn Fn(String) + Sync)) -> Result<String, String> {
    if let Some(v) = uv_installed(engine) {
        return Ok(v);
    }
    need_windows("uv")?;
    let c = client()?;
    log("Mencari uv terbaru…".into());
    let rel = github_latest(&c, "astral-sh/uv").await?;
    let assets = rel["assets"].as_array().cloned().unwrap_or_default();
    let asset = pick_uv(&assets, crate::ollama::host_arch()).ok_or("Tidak ada uv untuk sistem ini.")?;
    let tag = rel["tag_name"].as_str().unwrap_or("").to_string();
    let name = asset["name"].as_str().unwrap_or("uv.zip").to_string();
    let url = asset["browser_download_url"].as_str().ok_or("Rilis uv tanpa alamat unduhan.")?.to_string();
    let work = work_dir(engine, ".unduhan-uv")?;
    let arc = work.join(&name);
    log(format!("Mengunduh {name}"));
    fetch_file(&c, &url, &arc, log).await?;
    let mut want = digest_of(&asset);
    if want.is_none() {
        if let Some(u) = assets.iter().find(|a| a["name"].as_str() == Some(format!("{name}.sha256").as_str())).and_then(|a| a["browser_download_url"].as_str()) {
            want = get_text(&c, u).await.ok().and_then(|t| t.split_whitespace().next().map(|h| h.to_lowercase()));
        }
    }
    if let Err(e) = verify(&arc, want, "uv", log) {
        let _ = fs::remove_dir_all(&work);
        return Err(e);
    }
    log("Membongkar uv…".into());
    let out = work.join("out");
    unzip(&arc, &out).await?;
    place(&content_root(&out), &uv_dir(engine), &tag)?;
    let _ = fs::remove_dir_all(&work);
    uv_installed(engine).ok_or_else(|| "uv terpasang tetapi uv.exe tidak ditemukan.".to_string())
}

/// Git portabel (MinGit) di `<engine>/git`.
pub async fn ensure_git(engine: &Path, log: &(dyn Fn(String) + Sync)) -> Result<String, String> {
    if let Some(v) = git_installed(engine) {
        return Ok(v);
    }
    need_windows("Git")?;
    let c = client()?;
    log("Mencari Git (MinGit) terbaru…".into());
    let rel = github_latest(&c, "git-for-windows/git").await?;
    let assets = rel["assets"].as_array().cloned().unwrap_or_default();
    let asset = pick_mingit(&assets, crate::ollama::host_arch()).ok_or("Tidak ada MinGit untuk sistem ini.")?;
    let tag = rel["tag_name"].as_str().unwrap_or("").to_string();
    let name = asset["name"].as_str().unwrap_or("mingit.zip").to_string();
    let url = asset["browser_download_url"].as_str().ok_or("Rilis Git tanpa alamat unduhan.")?.to_string();
    let work = work_dir(engine, ".unduhan-git")?;
    let arc = work.join(&name);
    log(format!("Mengunduh {name}"));
    fetch_file(&c, &url, &arc, log).await?;
    if let Err(e) = verify(&arc, digest_of(&asset), "Git", log) {
        let _ = fs::remove_dir_all(&work);
        return Err(e);
    }
    log("Membongkar Git…".into());
    let out = work.join("out");
    unzip(&arc, &out).await?;
    place(&content_root(&out), &git_dir(engine), &tag)?;
    let _ = fs::remove_dir_all(&work);
    git_installed(engine).ok_or_else(|| "Git terpasang tetapi git.exe tidak ditemukan.".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn memilih_node_lts_dengan_zip_windows() {
        let idx = vec![
            json!({"version":"v25.1.0","lts":false,"files":["win-x64-zip"]}),
            json!({"version":"v24.11.0","lts":"Krypton","files":["win-x64-7z"]}),
            json!({"version":"v22.12.0","lts":"Jod","files":["win-x64-zip","win-arm64-zip"]}),
        ];
        assert_eq!(pick_node(&idx, "x64").as_deref(), Some("v22.12.0"));
        assert_eq!(pick_node(&idx, "arm64").as_deref(), Some("v22.12.0"));
        assert!(pick_node(&idx, "ia32").is_none());
    }

    #[test]
    fn memilih_uv_dan_mingit() {
        let a = vec![
            json!({"name":"uv-x86_64-pc-windows-msvc.zip"}),
            json!({"name":"uv-aarch64-pc-windows-msvc.zip"}),
            json!({"name":"MinGit-2.47.1-busybox-64-bit.zip"}),
            json!({"name":"MinGit-2.47.1-64-bit.zip"}),
            json!({"name":"MinGit-2.47.1-arm64.zip"}),
        ];
        assert_eq!(pick_uv(&a, "arm64").unwrap()["name"], "uv-aarch64-pc-windows-msvc.zip");
        assert_eq!(pick_mingit(&a, "x64").unwrap()["name"], "MinGit-2.47.1-64-bit.zip");
        assert_eq!(pick_mingit(&a, "arm64").unwrap()["name"], "MinGit-2.47.1-arm64.zip");
    }

    #[test]
    fn hash_dari_daftar_dan_digest() {
        let t = "aaa111  node-v22-win-x64.zip\nbbb222 *node-v22-win-arm64.zip\n";
        assert_eq!(sha_from_sums(t, "node-v22-win-arm64.zip").as_deref(), Some("bbb222"));
        assert!(sha_from_sums(t, "tidak-ada.zip").is_none());
        assert_eq!(digest_of(&json!({"digest":"sha256:ABCD"})).as_deref(), Some("abcd"));
        assert!(digest_of(&json!({})).is_none());
    }
}

// ---------------------------------------------------------------- stable-diffusion.cpp (mesin gambar & video)

pub fn sdcpp_dir(engine: &Path) -> PathBuf {
    engine.join("sdcpp")
}

fn find_in(dir: &Path, names: &[&str], depth: u32) -> Option<PathBuf> {
    for e in fs::read_dir(dir).ok()?.flatten() {
        let p = e.path();
        if p.is_dir() {
            if depth < 3 {
                if let Some(f) = find_in(&p, names, depth + 1) {
                    return Some(f);
                }
            }
        } else if p.file_name().and_then(|n| n.to_str()).is_some_and(|n| names.iter().any(|x| n.eq_ignore_ascii_case(x))) {
            return Some(p);
        }
    }
    None
}

/// `sd-cli` (rilis baru) atau `sd` (rilis lama).
pub fn sdcpp_exe(engine: &Path) -> Option<PathBuf> {
    find_in(&sdcpp_dir(engine), &["sd-cli.exe", "sd.exe", "sd-cli", "sd"], 0)
}

pub fn sdcpp_installed(engine: &Path) -> Option<String> {
    sdcpp_exe(engine).map(|_| read_ver(&sdcpp_dir(engine)))
}

/// Varian Windows x64: Vulkan bila ada pemuatnya (jalan di GPU NVIDIA/AMD/Intel), selain itu CPU (AVX2 → AVX → tanpa AVX).
pub fn pick_sdcpp(assets: &[Value], vulkan: bool) -> Option<Value> {
    let usable = |a: &&Value| {
        a["name"].as_str().is_some_and(|n| {
            let n = n.to_lowercase();
            n.ends_with(".zip") && n.contains("win") && n.contains("x64") && !n.contains("cuda") && !n.contains("rocm")
        })
    };
    let order: &[&str] = if vulkan { &["vulkan", "avx2", "avx", "noavx"] } else { &["avx2", "avx", "noavx"] };
    order.iter().find_map(|k| {
        assets.iter().filter(usable).find(|a| a["name"].as_str().unwrap_or("").to_lowercase().split(['-', '_', '.']).any(|t| t == *k)).cloned()
    })
}

pub async fn ensure_sdcpp(engine: &Path, log: &(dyn Fn(String) + Sync)) -> Result<String, String> {
    if let Some(v) = sdcpp_installed(engine) {
        return Ok(v);
    }
    need_windows("stable-diffusion.cpp")?;
    let c = client()?;
    log("Mencari stable-diffusion.cpp terbaru…".into());
    let rel = github_latest(&c, "leejet/stable-diffusion.cpp").await?;
    let assets = rel["assets"].as_array().cloned().unwrap_or_default();
    let asset = pick_sdcpp(&assets, crate::engine::vulkan_available()).ok_or("Rilis stable-diffusion.cpp tidak punya paket Windows yang cocok.")?;
    let tag = rel["tag_name"].as_str().unwrap_or("").to_string();
    let name = asset["name"].as_str().unwrap_or("sd.zip").to_string();
    let url = asset["browser_download_url"].as_str().ok_or("Rilis tanpa alamat unduhan.")?.to_string();
    let work = work_dir(engine, ".unduhan-sdcpp")?;
    let arc = work.join(&name);
    log(format!("Mengunduh {name}"));
    fetch_file(&c, &url, &arc, log).await?;
    if let Err(e) = verify(&arc, digest_of(&asset), "stable-diffusion.cpp", log) {
        let _ = fs::remove_dir_all(&work);
        return Err(e);
    }
    log("Membongkar…".into());
    let out = work.join("out");
    unzip(&arc, &out).await?;
    place(&content_root(&out), &sdcpp_dir(engine), &tag)?;
    let _ = fs::remove_dir_all(&work);
    sdcpp_installed(engine).ok_or_else(|| "Terpasang, tetapi sd-cli.exe tidak ditemukan di paketnya.".to_string())
}

#[cfg(test)]
mod sdcpp_tests {
    use super::*;
    use serde_json::json;

    fn assets() -> Vec<Value> {
        ["sd-master-abc-bin-win-avx2-x64.zip", "sd-master-abc-bin-win-avx-x64.zip", "sd-master-abc-bin-win-noavx-x64.zip", "sd-master-abc-bin-win-vulkan-x64.zip", "sd-master-abc-bin-win-cuda12-x64.zip", "cudart-sd-bin-win-cu12-x64.zip", "sd-master-abc-bin-Linux-Ubuntu-24.04-x86_64.zip"]
            .iter().map(|n| json!({ "name": n })).collect()
    }

    #[test]
    fn memilih_vulkan_lalu_cpu() {
        assert!(pick_sdcpp(&assets(), true).unwrap()["name"].as_str().unwrap().contains("vulkan"));
        assert!(pick_sdcpp(&assets(), false).unwrap()["name"].as_str().unwrap().contains("avx2"));
        assert!(pick_sdcpp(&[json!({ "name": "x-win-noavx-x64.zip" })], false).unwrap()["name"].as_str().unwrap().contains("noavx"));
    }
}
