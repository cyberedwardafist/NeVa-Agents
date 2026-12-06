//! Skill = folder berisi SKILL.md (frontmatter name + description), bisa dipasang dari repo GitHub mana pun
//! (port dari `server/skills/manager.js`). Pemasangan dua tahap: unduh + periksa keamanan (stage), baru pasang
//! dari salinan yang sama persis dengan yang diperiksa.

use std::collections::HashMap;
use std::fs;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use regex::Regex;
use serde_json::{json, Map, Value};

use crate::config::atomic_write;
use crate::home::s;
use crate::safety;
use crate::store::{now_ms, uid};

struct Stage {
    tmp: PathBuf,
    root: PathBuf,
    report: Value,
    url: String,
    branch: String,
    subpath: String,
    source: String,
}

#[derive(Default)]
pub struct Skills {
    stages: Mutex<HashMap<String, Stage>>,
}

pub fn codeload_base() -> String {
    std::env::var("NEVA_GH_CODELOAD").unwrap_or_else(|_| "https://codeload.github.com".into()).trim_end_matches('/').to_string()
}

fn state_file(dir: &Path) -> PathBuf {
    dir.join("_status.json")
}

fn sources_file(dir: &Path) -> PathBuf {
    dir.join("_sumber.json")
}

fn read_json(p: &Path, default: Value) -> Value {
    fs::read_to_string(p).ok().and_then(|t| serde_json::from_str(t.trim_start_matches('\u{feff}')).ok()).unwrap_or(default)
}

pub fn parse_frontmatter(text: &str) -> (Map<String, Value>, String) {
    let Some(m) = Regex::new(r"(?s)^---\r?\n(.*?)\r?\n---\r?\n?(.*)$").unwrap().captures(text) else { return (Map::new(), text.to_string()) };
    let mut meta = Map::new();
    let lines: Vec<&str> = m[1].lines().collect();
    let kv = Regex::new(r"^([A-Za-z0-9_-]+):\s*(.*)$").unwrap();
    let block = Regex::new(r"^[>|][+-]?$").unwrap();
    let mut i = 0;
    while i < lines.len() {
        if let Some(c) = kv.captures(lines[i]) {
            let mut v = c[2].trim().to_string();
            if block.is_match(&v) {
                let fold = v.starts_with('>');
                let mut buf: Vec<String> = Vec::new();
                while i + 1 < lines.len() && (lines[i + 1].starts_with(char::is_whitespace) || lines[i + 1].is_empty()) {
                    i += 1;
                    buf.push(lines[i].trim().to_string());
                }
                v = buf.join(if fold { " " } else { "\n" }).trim().to_string();
            } else if v.is_empty() && i + 1 < lines.len() && lines[i + 1].starts_with(char::is_whitespace) && !lines[i + 1].trim().is_empty() {
                let mut buf: Vec<String> = Vec::new();
                while i + 1 < lines.len() && lines[i + 1].starts_with(char::is_whitespace) {
                    i += 1;
                    buf.push(lines[i].trim().to_string());
                }
                v = buf.join(" ");
            }
            let v = v.trim_matches(|ch| ch == '"' || ch == '\'').to_string();
            meta.insert(c[1].to_string(), json!(v));
        }
        i += 1;
    }
    (meta, m[2].to_string())
}

fn is_skill_file(name: &str) -> bool {
    name.eq_ignore_ascii_case("SKILL.md")
}

fn walk_skill_dirs(root: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > 7 {
        return;
    }
    let Ok(rd) = fs::read_dir(root) else { return };
    let ents: Vec<_> = rd.flatten().collect();
    if ents.iter().any(|e| e.file_type().map(|t| t.is_file()).unwrap_or(false) && is_skill_file(&e.file_name().to_string_lossy())) {
        out.push(root.to_path_buf());
        return; // skill tidak bersarang di dalam skill
    }
    for e in ents {
        let name = e.file_name().to_string_lossy().into_owned();
        if e.file_type().map(|t| t.is_dir()).unwrap_or(false) && !["node_modules", ".git", ".github"].contains(&name.as_str()) {
            walk_skill_dirs(&e.path(), depth + 1, out);
        }
    }
}

fn rel_id(base: &Path, dir: &Path) -> String {
    dir.strip_prefix(base).map(|r| s(r).replace('\\', "/")).unwrap_or_else(|_| s(dir))
}

/// Daftar skill. Setiap elemen punya `dir` (jalur absolut); buang sebelum dikirim ke UI.
pub fn list_skills(base: &Path) -> Vec<Value> {
    let disabled: Vec<String> = read_json(&state_file(base), json!({ "disabled": [] }))["disabled"].as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect();
    let mut dirs = Vec::new();
    walk_skill_dirs(base, 0, &mut dirs);
    let mut out: Vec<Value> = Vec::new();
    for dir in dirs {
        let Some(file) = fs::read_dir(&dir).ok().and_then(|rd| rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).find(|n| is_skill_file(n))) else { continue };
        let Ok(txt) = fs::read_to_string(dir.join(&file)) else { continue };
        let (meta, body) = parse_frontmatter(&txt);
        let rel = rel_id(base, &dir);
        let name = meta.get("name").and_then(Value::as_str).map(|n| n.trim().to_string()).filter(|n| !n.is_empty()).unwrap_or_else(|| dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
        let desc = meta
            .get("description")
            .and_then(Value::as_str)
            .map(String::from)
            .filter(|d| !d.is_empty())
            .unwrap_or_else(|| body.trim().lines().find(|l| !l.trim().is_empty() && !l.starts_with('#')).unwrap_or("").to_string());
        let files = fs::read_dir(&dir).map(|rd| rd.flatten().filter(|e| !is_skill_file(&e.file_name().to_string_lossy())).count()).unwrap_or(0);
        out.push(json!({
            "id": rel, "name": name, "description": desc.trim().chars().take(600).collect::<String>(),
            "source": if rel.contains('/') { rel.split('/').next().unwrap_or("lokal").to_string() } else { "lokal".to_string() },
            "dir": s(&dir), "enabled": !disabled.contains(&rel), "files": files,
        }));
    }
    out.sort_by(|a, b| a["source"].as_str().unwrap_or("").cmp(b["source"].as_str().unwrap_or("")).then(a["name"].as_str().unwrap_or("").to_lowercase().cmp(&b["name"].as_str().unwrap_or("").to_lowercase())));
    out
}

pub fn get_skill(base: &Path, name_or_id: &str) -> Option<Value> {
    let all = list_skills(base);
    let lc = name_or_id.to_lowercase();
    all.iter()
        .find(|x| x["id"].as_str() == Some(name_or_id))
        .or_else(|| all.iter().find(|x| x["name"].as_str().map(|n| n.to_lowercase() == lc).unwrap_or(false) && x["enabled"].as_bool() == Some(true)))
        .or_else(|| all.iter().find(|x| x["name"].as_str().map(|n| n.to_lowercase() == lc).unwrap_or(false)))
        .cloned()
}

/// Isi skill + daftar berkas pendukung (maks 60).
pub fn read_skill(base: &Path, name_or_id: &str) -> Option<Value> {
    let mut sk = get_skill(base, name_or_id)?;
    let dir = PathBuf::from(sk["dir"].as_str()?);
    let file = fs::read_dir(&dir).ok()?.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).find(|n| is_skill_file(n))?;
    let (_, body) = parse_frontmatter(&fs::read_to_string(dir.join(file)).ok()?);
    fn walk(d: &Path, depth: usize, out: &mut Vec<String>) {
        if depth > 2 {
            return;
        }
        let Ok(rd) = fs::read_dir(d) else { return };
        for e in rd.flatten() {
            let p = e.path();
            if e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                walk(&p, depth + 1, out);
            } else if !is_skill_file(&e.file_name().to_string_lossy()) {
                out.push(s(&p));
            }
        }
    }
    let mut refs = Vec::new();
    walk(&dir, 0, &mut refs);
    refs.truncate(60);
    sk["body"] = json!(body);
    sk["refs"] = json!(refs);
    Some(sk)
}

pub fn set_enabled(base: &Path, id: &str, enabled: bool) {
    let mut set: Vec<String> = read_json(&state_file(base), json!({ "disabled": [] }))["disabled"].as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect();
    set.retain(|x| x != id);
    if !enabled {
        set.push(id.to_string());
    }
    let _ = atomic_write(&state_file(base), &json!({ "disabled": set }).to_string());
}

pub fn remove_skill(base: &Path, id: &str) -> bool {
    match list_skills(base).into_iter().find(|x| x["id"].as_str() == Some(id)) {
        Some(sk) => fs::remove_dir_all(sk["dir"].as_str().unwrap_or("")).is_ok(),
        None => false,
    }
}

pub fn remove_source(base: &Path, source: &str) -> bool {
    let clean: String = source.chars().filter(|c| *c != '/' && *c != '\\').collect();
    if clean.is_empty() || clean == "." || clean == ".." {
        return false;
    }
    let dir = base.join(&clean);
    if !dir.exists() {
        return false;
    }
    let ok = fs::remove_dir_all(&dir).is_ok();
    let mut src = read_json(&sources_file(base), json!({}));
    if let Some(o) = src.as_object_mut() {
        o.remove(source);
    }
    let _ = atomic_write(&sources_file(base), &serde_json::to_string_pretty(&src).unwrap_or_default());
    ok
}

pub fn list_sources(base: &Path) -> Value {
    read_json(&sources_file(base), json!({}))
}

pub struct Gh {
    pub owner: String,
    pub repo: String,
    pub branch: Option<String>,
    pub subpath: String,
}

pub fn parse_github(input: &str) -> Result<Gh, String> {
    let t = input.trim();
    let t = t.strip_suffix(".git").or_else(|| t.strip_suffix(".GIT")).unwrap_or(t);
    let full = Regex::new(r"(?i)^(?:https?://)?(?:www\.)?github\.com/([^/\s]+)/([^/\s#?]+)(?:/tree/([^/\s#?]+)(?:/(.+?))?)?/?(?:[#?].*)?$").unwrap();
    if let Some(m) = full.captures(t) {
        return Ok(Gh {
            owner: m[1].to_string(),
            repo: m[2].to_string(),
            branch: m.get(3).map(|x| x.as_str().to_string()),
            subpath: m.get(4).map(|x| x.as_str().trim_end_matches('/').to_string()).unwrap_or_default(),
        });
    }
    if let Some(m) = Regex::new(r"^([A-Za-z0-9][\w.-]*)/([\w.-]+)$").unwrap().captures(t) {
        return Ok(Gh { owner: m[1].to_string(), repo: m[2].to_string(), branch: None, subpath: String::new() });
    }
    Err("Bukan tautan GitHub yang dikenali. Contoh: https://github.com/obra/superpowers".into())
}

async fn fetch_zip(owner: &str, repo: &str, branch: Option<&str>) -> Result<(Vec<u8>, String), String> {
    let client = reqwest::Client::builder().user_agent("NeVaAgents").timeout(Duration::from_secs(120)).build().map_err(|e| e.to_string())?;
    let tries: Vec<String> = match branch {
        Some(b) => vec![b.to_string()],
        None => vec!["HEAD".into(), "main".into(), "master".into()],
    };
    let mut last = 0u16;
    for b in tries {
        let r#ref = if b == "HEAD" { "HEAD".to_string() } else { format!("refs/heads/{b}") };
        let r = client.get(format!("{}/{owner}/{repo}/zip/{}", codeload_base(), r#ref)).send().await.map_err(|e| format!("Tidak bisa menghubungi GitHub: {e}"))?;
        if r.status().is_success() {
            let bytes = r.bytes().await.map_err(|e| e.to_string())?;
            return Ok((bytes.to_vec(), b));
        }
        last = r.status().as_u16();
        if last == 404 && branch.is_some() {
            break;
        }
    }
    Err(if last == 404 { format!("Repo {owner}/{repo} tidak ditemukan (atau privat).") } else { format!("GitHub membalas {last}.") })
}

fn copy_dir(src: &Path, dst: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dst)?;
    for e in fs::read_dir(src)?.flatten() {
        let name = e.file_name();
        if name == ".git" {
            continue;
        }
        let ft = e.file_type()?;
        if ft.is_symlink() {
            continue; // tautan simbolik tidak diikuti (bisa menunjuk ke berkas di luar skill)
        }
        let (sp, dp) = (e.path(), dst.join(&name));
        if ft.is_dir() {
            copy_dir(&sp, &dp)?;
        } else {
            fs::copy(&sp, &dp)?;
        }
    }
    Ok(())
}

impl Skills {
    pub fn discard_stage(&self, token: &str) {
        let st = self.stages.lock().unwrap().remove(token);
        if let Some(st) = st {
            let _ = fs::remove_dir_all(st.tmp);
        }
    }

    pub fn stage_report(&self, token: &str) -> Option<Value> {
        self.stages.lock().unwrap().get(token).map(|s| s.report.clone())
    }

    /// Unduh repo, ekstrak ke folder sementara, dan periksa keamanannya. Belum memasang apa pun.
    pub async fn stage_github(&self, input: &str) -> Result<(String, Value), (String, Option<&'static str>)> {
        let gh = parse_github(input).map_err(|e| (e, None))?;
        let (buf, used) = fetch_zip(&gh.owner, &gh.repo, gh.branch.as_deref()).await.map_err(|e| (e, None))?;
        let token = uid("sk_");
        let tmp = std::env::temp_dir().join(format!("neva-skill-{token}"));
        let (owner, repo, subpath) = (gh.owner.clone(), gh.repo.clone(), gh.subpath.clone());
        let tmp2 = tmp.clone();
        let work = tokio::task::spawn_blocking(move || -> Result<(PathBuf, Value), (String, Option<&'static str>)> {
            let mut zip = zip::ZipArchive::new(Cursor::new(buf)).map_err(|e| (format!("Arsip tidak valid: {e}"), None))?;
            // periksa entri berbahaya (zip slip, symlink, ukuran) sebelum mengekstrak apa pun
            let mut findings: Vec<Value> = Vec::new();
            let mut skip: Vec<usize> = Vec::new();
            let (mut slip, mut links) = (Vec::new(), Vec::new());
            let mut total: u64 = 0;
            for i in 0..zip.len() {
                let Ok(f) = zip.by_index(i) else { continue };
                total += f.size();
                let name = f.name().to_string();
                if f.enclosed_name().is_none() || name.contains('\0') {
                    slip.push(name);
                    skip.push(i);
                } else if f.unix_mode().map(|m| m & 0o170000 == 0o120000).unwrap_or(false) {
                    links.push(name);
                    skip.push(i);
                }
            }
            if let Some(first) = slip.first() {
                findings.push(safety::finding(safety::DANGER, "Arsip repo", &format!("{} entri menunjuk ke luar folder (mis. “{first}”)", slip.len()), "Teknik “zip slip”: berkas bisa ditulis ke luar folder skill dan menimpa berkas lain di komputermu. Entri ini dilewati kalau kamu melanjutkan.", None));
            }
            if let Some(first) = links.first() {
                findings.push(safety::finding(safety::DANGER, "Arsip repo", &format!("{} tautan simbolik (mis. “{first}”)", links.len()), "Tautan bisa menunjuk ke berkas lain di komputermu lalu ikut tersalin. Entri ini dilewati kalau kamu melanjutkan.", None));
            }
            if total > 300 * 1024 * 1024 || zip.len() > 20000 {
                findings.push(safety::finding(safety::WARN, "Arsip repo", "Ukuran arsip sangat besar setelah diekstrak", "Arsip yang “mengembang” sebesar ini bisa menghabiskan disk (zip bomb) atau menyembunyikan banyak berkas.", None));
                return Err(("Arsip terlalu besar untuk diperiksa dengan aman.".to_string(), None));
            }
            fs::create_dir_all(&tmp2).map_err(|e| (e.to_string(), None))?;
            for i in 0..zip.len() {
                if skip.contains(&i) {
                    continue;
                }
                let Ok(mut f) = zip.by_index(i) else { continue };
                let Some(rel) = f.enclosed_name() else { continue };
                let out = tmp2.join(rel);
                if f.is_dir() {
                    let _ = fs::create_dir_all(&out);
                } else {
                    if let Some(p) = out.parent() {
                        let _ = fs::create_dir_all(p);
                    }
                    if let Ok(mut o) = fs::File::create(&out) {
                        let mut limited = (&mut f).take(50 * 1024 * 1024);
                        let _ = std::io::copy(&mut limited, &mut o);
                    }
                }
            }
            let top = fs::read_dir(&tmp2).ok().and_then(|rd| rd.flatten().find(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false)).map(|e| e.path())).ok_or(("Arsip kosong.".to_string(), None))?;
            let root = if subpath.is_empty() { top } else { top.join(&subpath) };
            if !root.exists() {
                return Err((format!("Subfolder \"{subpath}\" tidak ada di repo."), None));
            }
            let mut dirs = Vec::new();
            walk_skill_dirs(&root, 0, &mut dirs);
            if dirs.is_empty() {
                return Err(("Repo ini tidak berisi skill (tidak ada SKILL.md). Kalau ini sebuah aplikasi/alat, cari di tab Konektor.".to_string(), Some("NO_SKILLS")));
            }
            let mut items: Vec<(String, Vec<Value>)> = vec![(format!("{owner}/{repo} (arsip)"), findings)];
            for d in &dirs {
                let rel = rel_id(&root, d);
                items.push((if rel.is_empty() || rel == s(d) { d.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() } else { rel }, safety::scan_skill_dir(d)));
            }
            Ok((root, safety::make_report("skill", &format!("{owner}/{repo}"), items)))
        })
        .await
        .map_err(|e| (e.to_string(), None))?;
        let (root, report) = match work {
            Ok(x) => x,
            Err(e) => {
                let _ = fs::remove_dir_all(&tmp);
                return Err(e);
            }
        };
        self.stages.lock().unwrap().insert(
            token.clone(),
            Stage { tmp, root, report: report.clone(), url: format!("https://github.com/{}/{}", gh.owner, gh.repo), branch: used, subpath: gh.subpath.clone(), source: format!("{}__{}", gh.owner, gh.repo) },
        );
        Ok((token, report))
    }

    /// Pasang hasil `stage_github` (pemanggil sudah memutuskan lanjut/batal).
    pub fn install_staged(&self, base: &Path, token: &str) -> Result<Value, String> {
        let st = self.stages.lock().unwrap().remove(token).ok_or_else(|| "Pemeriksaan sudah kedaluwarsa. Ulangi pemasangan.".to_string())?;
        let meta = json!({ "url": st.url, "branch": st.branch, "subpath": st.subpath });
        let res = install_from_dir(base, &st.root, &st.source, meta);
        let _ = fs::remove_dir_all(&st.tmp);
        res
    }
}

pub fn install_from_dir(base: &Path, root: &Path, source_name: &str, meta: Value) -> Result<Value, String> {
    let mut found = Vec::new();
    walk_skill_dirs(root, 0, &mut found);
    if found.is_empty() {
        return Err("Repo ini tidak berisi skill (tidak ada SKILL.md).".into());
    }
    let clean: String = source_name.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-' || *c == '.').collect();
    if clean.is_empty() || clean == "." || clean == ".." {
        return Err("Nama sumber tidak valid.".into());
    }
    let dest = base.join(&clean);
    let _ = fs::remove_dir_all(&dest);
    let mut names: Vec<String> = Vec::new();
    for d in &found {
        let rel = d.strip_prefix(root).map(|r| s(r).replace(['\\', '/'], "__")).unwrap_or_default();
        let name = if rel.is_empty() { root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "skill".into()) } else { rel };
        copy_dir(d, &dest.join(&name)).map_err(|e| e.to_string())?;
        names.push(name);
    }
    let mut src = read_json(&sources_file(base), json!({}));
    let mut entry = meta;
    entry["installedAt"] = json!(now_ms());
    entry["count"] = json!(found.len());
    src[clean.as_str()] = entry;
    atomic_write(&sources_file(base), &serde_json::to_string_pretty(&src).unwrap_or_default()).map_err(|e| e.to_string())?;
    Ok(json!({ "source": clean, "count": found.len(), "names": names }))
}

/// Daftar skill aktif untuk prompt sistem.
pub fn skills_prompt(base: &Path) -> String {
    let on: Vec<Value> = list_skills(base).into_iter().filter(|x| x["enabled"].as_bool() == Some(true)).collect();
    if on.is_empty() {
        return String::new();
    }
    let lines: Vec<String> = on
        .iter()
        .take(80)
        .map(|x| format!("- {}: {}", x["name"].as_str().unwrap_or(""), x["description"].as_str().unwrap_or("").split_whitespace().collect::<Vec<_>>().join(" ").chars().take(220).collect::<String>()))
        .collect();
    format!(
        "Skill tersedia (panggil use_skill dengan namanya begitu tugas cocok dengan deskripsinya, SEBELUM mengerjakan):\n{}{}",
        lines.join("\n"),
        if on.len() > 80 { format!("\n… dan {} lainnya (use_skill menerima nama apa pun).", on.len() - 80) } else { String::new() }
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_tautan_github() {
        let g = parse_github("https://github.com/obra/superpowers").unwrap();
        assert_eq!((g.owner.as_str(), g.repo.as_str()), ("obra", "superpowers"));
        let g = parse_github("obra/superpowers").unwrap();
        assert_eq!(g.repo, "superpowers");
        let g = parse_github("https://github.com/a/b/tree/dev/skills/x").unwrap();
        assert_eq!(g.branch.as_deref(), Some("dev"));
        assert_eq!(g.subpath, "skills/x");
        assert!(parse_github("bukan tautan").is_err());
    }

    #[test]
    fn frontmatter() {
        let (m, body) = parse_frontmatter("---\nname: contoh\ndescription: >\n  baris satu\n  baris dua\n---\nIsi skill\n");
        assert_eq!(m["name"], "contoh");
        assert_eq!(m["description"], "baris satu baris dua");
        assert_eq!(body.trim(), "Isi skill");
    }
}
