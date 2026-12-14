//! Repo orang lain di dalam neva-box: ambil (git clone di dalam box, atau salin folder/zip), pindai statis SEBELUM dijalankan,
//! daftarkan, dan sediakan ringkasannya untuk agen. Tidak ada kode repo yang dijalankan pada tahap ini.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use regex::Regex;
use serde_json::{json, Value};

use crate::wslbox::{exec, import_path, q, sh, VET_PY};

const INCOMING: &str = "/work/_incoming";
const REPOS: &str = "/work/repos";

#[derive(Clone)]
pub struct Staged {
    pub token: String,
    pub name: String,
    pub source: String,
    pub findings: Vec<Value>,
    pub info: Value,
}

static STAGED: OnceLock<Mutex<HashMap<String, Staged>>> = OnceLock::new();

fn staged() -> &'static Mutex<HashMap<String, Staged>> {
    STAGED.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn safe_name(n: &str) -> String {
    let t: String = n.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') { c } else { '-' }).collect();
    let t = t.trim_matches(|c| c == '-' || c == '.').to_string();
    if t.is_empty() { "repo".into() } else { t.chars().take(60).collect() }
}

// ---------------------------------------------------------------- registri (sisi Windows)

fn file(root: &Path) -> PathBuf {
    root.join("repos.json")
}

pub fn load(root: &Path) -> Vec<Value> {
    std::fs::read_to_string(file(root)).ok().and_then(|t| serde_json::from_str::<Vec<Value>>(&t).ok()).unwrap_or_default()
}

fn save(root: &Path, list: &[Value]) -> Result<(), String> {
    std::fs::write(file(root), serde_json::to_string_pretty(list).unwrap_or_default()).map_err(|e| e.to_string())
}

pub fn summary_text(root: &Path) -> String {
    load(root)
        .iter()
        .map(|r| {
            format!(
                "- {} ({}) di {}; keamanan: {} danger, {} warn",
                r["id"].as_str().unwrap_or("?"),
                r["stack"].as_array().map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("/")).filter(|s| !s.is_empty()).unwrap_or_else(|| "bahasa tak terdeteksi".into()),
                r["path"].as_str().unwrap_or(""),
                r["danger"].as_u64().unwrap_or(0),
                r["warn"].as_u64().unwrap_or(0)
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn detail_text(root: &Path, name: Option<&str>) -> String {
    let list = load(root);
    let pick: Vec<&Value> = match name.filter(|n| !n.trim().is_empty()) {
        Some(n) => list.iter().filter(|r| r["id"].as_str() == Some(n)).collect(),
        None => list.iter().collect(),
    };
    if pick.is_empty() {
        return if list.is_empty() { "Belum ada repo. Pengguna menambahkannya di Ekstensi → Repo.".into() } else { format!("Repo \"{}\" tidak ada. Yang ada: {}", name.unwrap_or(""), list.iter().filter_map(|r| r["id"].as_str()).collect::<Vec<_>>().join(", ")) };
    }
    let single = name.is_some();
    pick.iter()
        .map(|r| {
            let mut t = format!(
                "## {}\nLokasi di box: {}\nSumber: {}\nBahasa/penanda: {} | berkas: {}\nPemeriksaan keamanan: {} danger, {} warn",
                r["id"].as_str().unwrap_or("?"),
                r["path"].as_str().unwrap_or(""),
                r["source"].as_str().unwrap_or(""),
                r["manifests"].as_array().map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")).unwrap_or_default(),
                r["files"].as_u64().unwrap_or(0),
                r["danger"].as_u64().unwrap_or(0),
                r["warn"].as_u64().unwrap_or(0)
            );
            if single {
                for f in r["findings"].as_array().into_iter().flatten().take(40) {
                    t.push_str(&format!("\n- [{}] {} ({}): {}", f["level"].as_str().unwrap_or(""), f["what"].as_str().unwrap_or(""), f["where"].as_str().unwrap_or(""), f["why"].as_str().unwrap_or("")));
                }
                if let Some(rd) = r["readme"].as_str().filter(|x| !x.is_empty()) {
                    t.push_str(&format!("\n\nREADME (awal):\n{rd}"));
                }
            }
            t
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

// ---------------------------------------------------------------- sumber

/// Alamat repo yang boleh diambil: hanya https biasa. Skema lain (ext::, file:, ssh:) ditolak.
pub fn normalize_url(src: &str) -> Result<String, String> {
    let s0 = src.trim().trim_end_matches('/');
    let s1 = if Regex::new(r"^[\w.-]+/[\w.-]+$").unwrap().is_match(s0) {
        format!("https://github.com/{s0}")
    } else if s0.starts_with("github.com/") || s0.starts_with("gitlab.com/") || s0.starts_with("codeberg.org/") {
        format!("https://{s0}")
    } else {
        s0.to_string()
    };
    let re = Regex::new(r"^https://([A-Za-z0-9.-]+)(:\d+)?/([A-Za-z0-9._~%-]+)/([A-Za-z0-9._~%-]+)((/[A-Za-z0-9._~%-]+)*)$").unwrap();
    let c = re.captures(&s1).ok_or("Alamat repo tidak valid. Pakai https://github.com/pemilik/repo (skema lain ditolak demi keamanan).")?;
    let host = &c[1];
    // untuk situs repo besar, ambil hanya pemilik/repo (potong /tree/main/... dst.)
    let known = ["github.com", "gitlab.com", "codeberg.org", "bitbucket.org"];
    if known.contains(&host) {
        let repo = c[4].trim_end_matches(".git");
        return Ok(format!("https://{host}/{}/{repo}", &c[3]));
    }
    Ok(s1)
}

pub fn looks_like_url(src: &str) -> bool {
    let s = src.trim();
    s.starts_with("http") || s.contains("://") || s.starts_with("github.com/") || s.starts_with("gitlab.com/") || (Regex::new(r"^[\w.-]+/[\w.-]+$").unwrap().is_match(s) && !s.contains('\\') && !Path::new(s).exists())
}

fn name_of(src: &str, is_url: bool) -> String {
    if is_url {
        safe_name(src.trim_end_matches('/').rsplit('/').next().unwrap_or("repo").trim_end_matches(".git"))
    } else {
        safe_name(&Path::new(src.trim()).file_stem().map(|x| x.to_string_lossy().into_owned()).unwrap_or_else(|| "repo".into()))
    }
}

// ---------------------------------------------------------------- pemindaian

async fn vet(dir: &str) -> Result<(Vec<Value>, Value), String> {
    let o = exec(&format!("python3 -I - {}", q(dir)), "/", 300, Some(VET_PY.as_bytes().to_vec()), None, None).await?;
    if o.code != Some(0) {
        return Err(format!("Pemindai gagal: {}", o.text.chars().take(600).collect::<String>()));
    }
    let line = o.text.lines().rev().find(|l| l.trim_start().starts_with('{')).ok_or("Pemindai tidak menghasilkan data.")?;
    let v: Value = serde_json::from_str(line).map_err(|e| format!("Keluaran pemindai tidak terbaca: {e}"))?;
    Ok((v["findings"].as_array().cloned().unwrap_or_default(), v["info"].clone()))
}

/// Ambil repo ke area transit di dalam box dan pindai. Belum didaftarkan; hasilnya menunggu `finalize` atau `discard`.
pub async fn stage(source: &str) -> Result<Staged, String> {
    let token = crate::store::uid("r");
    let dir = format!("{INCOMING}/{token}");
    let is_url = looks_like_url(source);
    let name;
    let src_label;
    if is_url {
        let url = normalize_url(source)?;
        name = name_of(&url, true);
        src_label = url.clone();
        let cmd = format!(
            "mkdir -p {INCOMING} && GIT_TERMINAL_PROMPT=0 GIT_LFS_SKIP_SMUDGE=1 git -c core.hooksPath=/dev/null -c core.fsmonitor=false -c protocol.allow=never -c protocol.https.allow=always clone --depth 1 --no-tags -- {} {} 2>&1 | tail -n 8; test -d {}/.git && rm -rf {}/.git/hooks",
            q(&url), q(&dir), q(&dir), q(&dir)
        );
        let o = exec(&cmd, "/", 900, None, None, None).await?;
        if o.code != Some(0) {
            let _ = sh(&format!("rm -rf {}", q(&dir)), 60).await;
            return Err(format!("Gagal mengambil repo: {}", o.text.chars().take(600).collect::<String>()));
        }
    } else {
        let p = PathBuf::from(source.trim());
        name = name_of(source, false);
        src_label = p.display().to_string();
        import_path(&p, &dir).await?;
    }
    let (findings, info) = match vet(&dir).await {
        Ok(x) => x,
        Err(e) => {
            let _ = sh(&format!("rm -rf {}", q(&dir)), 60).await;
            return Err(e);
        }
    };
    let st = Staged { token: token.clone(), name, source: src_label, findings, info };
    staged().lock().unwrap().insert(token, st.clone());
    Ok(st)
}

/// Id repo yang boleh dipakai sebagai nama folder di `/work/repos` (dari jaringan: selalu divalidasi).
pub fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.chars().count() <= 70 && !id.starts_with(['.', '-']) && !id.contains("..") && id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// Seperti `stage`, tetapi sumbernya folder yang SUDAH ada di dalam box (dikirim laptop utama lewat `/lan/box/import` ke
/// `/work/_incoming/<nama>`). Folder itu dipindah ke area transit bertoken lalu dipindai.
pub async fn stage_in_box(box_dir: &str, name: &str, label: &str) -> Result<Staged, String> {
    let rest = box_dir.strip_prefix(&format!("{INCOMING}/")).ok_or("Folder sumber harus di /work/_incoming.")?;
    if rest.is_empty() || rest.contains('/') || rest.contains("..") || !rest.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')) {
        return Err("Nama folder sumber tidak valid.".into());
    }
    let token = crate::store::uid("r");
    let dir = format!("{INCOMING}/{token}");
    sh(&format!("test -d {s} && mv {s} {d}", s = q(box_dir), d = q(&dir)), 120).await.map_err(|e| format!("Folder sumber tidak ada di box: {e}"))?;
    let (findings, info) = match vet(&dir).await {
        Ok(x) => x,
        Err(e) => {
            let _ = sh(&format!("rm -rf {}", q(&dir)), 60).await;
            return Err(e);
        }
    };
    let st = Staged { token: token.clone(), name: safe_name(name), source: label.chars().take(300).collect(), findings, info };
    staged().lock().unwrap().insert(token, st.clone());
    Ok(st)
}

pub fn staged_get(token: &str) -> Option<Staged> {
    staged().lock().unwrap().get(token).cloned()
}

pub async fn discard(token: &str) {
    let had = staged().lock().unwrap().remove(token).is_some();
    if had && token.chars().all(|c| c.is_ascii_alphanumeric()) {
        let _ = sh(&format!("rm -rf {}/{}", INCOMING, token), 60).await;
    }
}

fn counts(findings: &[Value]) -> (usize, usize) {
    (findings.iter().filter(|f| f["level"].as_str() == Some("danger")).count(), findings.iter().filter(|f| f["level"].as_str() == Some("warn")).count())
}

pub(crate) fn entry(id: &str, source: &str, findings: &[Value], info: &Value, strip_note: Option<&str>) -> Value {
    let (d, w) = counts(findings);
    json!({
        "id": id, "source": source, "path": format!("{REPOS}/{id}"), "addedAt": crate::store::now_ms(),
        "danger": d, "warn": w, "findings": findings, "stack": info["stack"], "manifests": info["manifests"],
        "files": info["files"], "bytes": info["bytes"], "readme": info["readme"], "binaries": info["binaries"],
        "note": strip_note,
    })
}

/// Pindahkan dari area transit ke /work/repos/<nama> (di dalam box saja; registri TIDAK ditulis di sini).
/// `taken` = id yang sudah dipakai registri; folder yang sudah ada di box juga dilewati.
pub async fn finalize_in_box(token: &str, taken: &[String]) -> Result<Value, String> {
    let st = staged_get(token).ok_or("Pemeriksaan sudah kedaluwarsa. Ulangi menambah repo.")?;
    let mut id = st.name.clone();
    let mut n = 2;
    loop {
        let used = taken.iter().any(|x| x == &id) || sh(&format!("test -e {} && echo y || echo n", q(&format!("{REPOS}/{id}"))), 30).await? == "y";
        if !used {
            break;
        }
        id = format!("{}-{n}", st.name);
        n += 1;
        if n > 1000 {
            return Err("Terlalu banyak repo dengan nama yang sama.".into());
        }
    }
    sh(&format!("mkdir -p {REPOS} && test ! -e {r}/{id} && mv {i}/{t} {r}/{id}", r = REPOS, id = id, i = INCOMING, t = token), 120).await.map_err(|e| format!("Gagal memindahkan repo: {e}"))?;
    staged().lock().unwrap().remove(token);
    Ok(entry(&id, &st.source, &st.findings, &st.info, None))
}

/// Pindahkan dari area transit ke /work/repos/<nama> dan daftarkan.
pub async fn finalize(root: &Path, token: &str) -> Result<Value, String> {
    let mut list = load(root);
    let taken: Vec<String> = list.iter().filter_map(|r| r["id"].as_str().map(String::from)).collect();
    let e = finalize_in_box(token, &taken).await?;
    list.push(e.clone());
    save(root, &list)?;
    Ok(e)
}

/// Simpan satu entri repo ke registri (laptop utama). Entri dengan id sama diganti; `source` dan `addedAt` lama dipertahankan
/// bila entri baru tidak membawanya (rescan dari laptop 2 tidak tahu sumbernya).
pub fn register(root: &Path, mut e: Value, keep_old: bool) -> Result<Value, String> {
    let mut list = load(root);
    let id = e["id"].as_str().unwrap_or("").to_string();
    if !valid_id(&id) {
        return Err("Id repo dari laptop 2 tidak valid.".into());
    }
    if let Some(i) = list.iter().position(|r| r["id"].as_str() == Some(id.as_str())) {
        if keep_old {
            for k in ["source", "addedAt"] {
                if e[k].as_str().map_or(true, str::is_empty) && !list[i][k].is_null() {
                    e[k] = list[i][k].clone();
                }
            }
        }
        list[i] = e.clone();
    } else {
        list.push(e.clone());
    }
    save(root, &list)?;
    Ok(e)
}

/// Hapus dari registri saja (folder di box sudah dihapus laptop 2).
pub fn unregister(root: &Path, id: &str) -> Result<(), String> {
    let mut list = load(root);
    let Some(i) = list.iter().position(|r| r["id"].as_str() == Some(id)) else { return Err("Repo tidak ada.".into()) };
    list.remove(i);
    save(root, &list)
}

/// Hapus folder repo di dalam box (tanpa menyentuh registri).
pub async fn remove_in_box(id: &str) -> Result<(), String> {
    if !valid_id(id) {
        return Err("Id repo tidak valid.".into());
    }
    sh(&format!("rm -rf {}", q(&format!("{REPOS}/{id}"))), 300).await.map(|_| ())
}

/// Pindai ulang folder repo di box. Entri yang dikembalikan tidak punya `source` (registri yang menyimpannya).
pub async fn rescan_in_box(id: &str) -> Result<Value, String> {
    if !valid_id(id) {
        return Err("Id repo tidak valid.".into());
    }
    let (findings, info) = vet(&format!("{REPOS}/{id}")).await?;
    Ok(entry(id, "", &findings, &info, None))
}

/// Buang berkas bertemuan "danger" dari repo di box berdasarkan pemindaian baru (registri tidak dibaca). Mengembalikan jumlahnya.
pub async fn strip_in_box(id: &str) -> Result<usize, String> {
    if !valid_id(id) {
        return Err("Id repo tidak valid.".into());
    }
    let base = format!("{REPOS}/{id}");
    let (findings, _) = vet(&base).await?;
    let mut files: Vec<String> = findings.iter().filter(|f| f["level"].as_str() == Some("danger")).filter_map(|f| f["file"].as_str()).filter(|f| *f != "." && !f.contains("..") && !f.starts_with('/')).map(String::from).collect();
    files.sort();
    files.dedup();
    if files.is_empty() {
        return Ok(0);
    }
    let args = files.iter().map(|f| q(&format!("{base}/{f}"))).collect::<Vec<_>>().join(" ");
    sh(&format!("rm -f -- {args}"), 120).await?;
    Ok(files.len())
}

pub async fn remove(root: &Path, id: &str) -> Result<(), String> {
    let mut list = load(root);
    let Some(i) = list.iter().position(|r| r["id"].as_str() == Some(id)) else { return Err("Repo tidak ada.".into()) };
    let path = list[i]["path"].as_str().unwrap_or("").to_string();
    if !path.starts_with(&format!("{REPOS}/")) || path.contains("..") {
        return Err("Jalur repo tidak valid.".into());
    }
    sh(&format!("rm -rf {}", q(&path)), 300).await?;
    list.remove(i);
    save(root, &list)
}

/// Hapus berkas yang bertemuan "danger" dari repo (di dalam box). Mengembalikan jumlah berkas yang dihapus.
pub async fn strip(root: &Path, id: &str) -> Result<usize, String> {
    let mut list = load(root);
    let Some(i) = list.iter().position(|r| r["id"].as_str() == Some(id)) else { return Err("Repo tidak ada.".into()) };
    let base = list[i]["path"].as_str().unwrap_or("").to_string();
    let mut files: Vec<String> = list[i]["findings"].as_array().into_iter().flatten().filter(|f| f["level"].as_str() == Some("danger")).filter_map(|f| f["file"].as_str()).filter(|f| *f != "." && !f.contains("..") && !f.starts_with('/')).map(String::from).collect();
    files.sort();
    files.dedup();
    if files.is_empty() {
        return Ok(0);
    }
    let args = files.iter().map(|f| q(&format!("{base}/{f}"))).collect::<Vec<_>>().join(" ");
    sh(&format!("rm -f -- {args}"), 120).await?;
    let (findings, info) = vet_path(&base).await?;
    list[i] = entry(id, list[i]["source"].as_str().unwrap_or(""), &findings, &info, Some("Berkas berisiko tinggi dibuang oleh pengguna."));
    save(root, &list)?;
    Ok(files.len())
}

async fn vet_path(dir: &str) -> Result<(Vec<Value>, Value), String> {
    vet(dir).await
}

pub async fn rescan(root: &Path, id: &str) -> Result<Value, String> {
    let mut list = load(root);
    let Some(i) = list.iter().position(|r| r["id"].as_str() == Some(id)) else { return Err("Repo tidak ada.".into()) };
    let base = list[i]["path"].as_str().unwrap_or("").to_string();
    let (findings, info) = vet(&base).await?;
    let e = entry(id, list[i]["source"].as_str().unwrap_or(""), &findings, &info, None);
    list[i] = e.clone();
    save(root, &list)?;
    Ok(e)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alamat_repo_hanya_https_biasa() {
        assert_eq!(normalize_url("pemilik/repo").unwrap(), "https://github.com/pemilik/repo");
        assert_eq!(normalize_url("github.com/a/b.git").unwrap(), "https://github.com/a/b");
        assert_eq!(normalize_url("https://github.com/a/b/tree/main/sub").unwrap(), "https://github.com/a/b");
        assert_eq!(normalize_url("https://git.contoh.id/tim/proyek").unwrap(), "https://git.contoh.id/tim/proyek");
        for bad in ["ext::sh -c id", "file:///etc/passwd", "ssh://git@x.com/a/b", "http://x.com/a/b", "https://u:p@x.com/a/b", "https://x.com/a b/c", "--upload-pack=id", "https://x.com/a"] {
            assert!(normalize_url(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn nama_aman() {
        assert_eq!(safe_name("../../etc"), "etc");
        assert_eq!(safe_name("a b;c"), "a-b-c");
        assert_eq!(safe_name("..."), "repo");
    }
}
