//! Mode "Ruang aman": agen bekerja di folder staging, bukan langsung di folder tujuan.
//! - Baca/tulis/perintah yang aman di dalam staging jalan tanpa bertanya.
//! - Yang menyentuh luar staging, memakai jaringan, atau memasang paket tetap bertanya.
//! - Di akhir giliran NeVa membuat laporan (berkas baru/diubah). Pengguna menyetujui (hasil diterapkan ke folder tujuan,
//!   berkas lama dicadangkan) atau menolak dengan alasan (agen memperbaiki staging yang sama atau mengulang dari awal).
//!
//! Catatan jujur: ini pembatas folder + pemeriksaan jalur perintah, BUKAN isolasi proses/VM. Skrip yang dijalankan
//! (mis. `node x.js`) secara teknis masih bisa menjangkau luar staging; pemeriksaan hanya melihat teks perintahnya.

use std::fs;
use std::path::{Component, Path, PathBuf};

use regex::Regex;
use serde_json::{json, Value};

use crate::home::{resolve, s};
use crate::storage;
use crate::store::{now_ms, uid};

const SKIP_DIRS: [&str; 5] = ["node_modules", ".git", "target", "__pycache__", ".venv"];
const MAX_LISTED: usize = 300;

#[derive(Clone, Debug)]
pub struct Sandbox {
    /// Folder kerja sementara tempat agen menulis.
    pub staging: PathBuf,
    /// Folder tujuan: tempat hasil diterapkan setelah disetujui.
    pub target: PathBuf,
}

fn safe_name(id: &str) -> String {
    let n: String = id.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-').collect();
    if n.is_empty() { "chat".into() } else { n }
}

pub fn staging_base(workspace_dir: Option<&Path>) -> PathBuf {
    workspace_dir.map(|w| w.join("_staging")).unwrap_or_else(|| std::env::temp_dir().join("neva-staging"))
}

impl Sandbox {
    /// Siapkan staging untuk satu percakapan. `target` kosong -> pakai folder workspace NeVa; None bila keduanya tidak ada.
    pub fn new(workspace_dir: Option<&Path>, chat_id: &str, target: &str) -> Option<Sandbox> {
        let target = if !target.trim().is_empty() { resolve(target) } else { workspace_dir?.to_path_buf() };
        let staging = resolve(staging_base(workspace_dir).join(safe_name(chat_id)));
        fs::create_dir_all(&staging).ok()?;
        Some(Sandbox { staging, target: resolve(target) })
    }

    pub fn from_review(rv: &Value) -> Option<Sandbox> {
        let st = rv["staging"].as_str().filter(|x| !x.is_empty())?;
        let tg = rv["target"].as_str().filter(|x| !x.is_empty())?;
        Some(Sandbox { staging: resolve(st), target: resolve(tg) })
    }

    /// Hapus seluruh isi staging (setelah diterapkan, atau saat diulang dari awal).
    pub fn cleanup(&self) {
        let _ = fs::remove_dir_all(&self.staging);
        let _ = fs::create_dir_all(&self.staging);
    }
}

/// Bagian relatif `p` terhadap `base` (aman untuk Windows yang tidak peka huruf besar/kecil). None bila `p` bukan di dalam `base`.
fn rel_of(p: &Path, base: &Path) -> Option<String> {
    if !storage::inside(p, base) {
        return None;
    }
    let b = s(&resolve(base));
    let ps = s(&resolve(p));
    if ps.len() < b.len() || !ps.is_char_boundary(b.len()) {
        return None;
    }
    Some(ps[b.len()..].trim_start_matches(['/', '\\']).to_string())
}

/// Tool berkas diarahkan ke staging: tulis/ubah di folder tujuan dipindah ke staging dengan salin-saat-tulis
/// (berkas aslinya disalin dulu ke staging supaya edit_file tetap bekerja); baca memakai salinan staging bila ada.
pub fn remap_args(sb: &Sandbox, name: &str, args: &mut Value) {
    if !matches!(name, "write_file" | "edit_file" | "read_file" | "create_office") {
        return;
    }
    let Some(raw) = args["path"].as_str().map(String::from) else { return };
    let p = crate::tools::resolve_in(&sb.staging, &raw);
    if storage::inside(&p, &sb.staging) {
        return;
    }
    let Some(rel) = rel_of(&p, &sb.target) else { return };
    if rel.is_empty() {
        return;
    }
    let dest = sb.staging.join(&rel);
    if name == "read_file" {
        if dest.is_file() {
            args["path"] = json!(s(&dest));
        }
        return;
    }
    if !dest.exists() && p.is_file() {
        if let Some(parent) = dest.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = fs::copy(&p, &dest);
    }
    args["path"] = json!(s(&dest));
}

/// Perintah berisiko di luar urusan lokasi. Menghapus berkas (rm/del/Remove-Item) sengaja TIDAK termasuk: di staging itu aman,
/// dan jalur di luar staging sudah ditolak oleh `exec_check`.
pub fn risky_command(command: &str) -> bool {
    let re = r"(?i)(\bshutdown\b|\bchmod\b|\bchown\b|\bsudo\b|\bnpm\s+publish\b|\bgit\s+push\b|\bgit\s+reset\s+--hard\b|\bkill(all)?\b|taskkill|Stop-Process|\breg\s+(add|delete)\b|Invoke-Expression|\biex\b|\bformat\b|\bcurl\b[^|]*\|\s*(sh|bash)|\biwr\b[^|]*\|\s*iex)";
    Regex::new(re).map(|r| r.is_match(command)).unwrap_or(true)
}

/// Ok(()) bila perintah boleh jalan tanpa bertanya di dalam staging. Err(alasan) bila harus ditanyakan ke pengguna.
pub fn exec_check(command: &str, cwd_arg: Option<&str>, staging: &Path) -> Result<(), String> {
    if let Some(c) = cwd_arg.map(str::trim).filter(|c| !c.is_empty()) {
        let p = crate::tools::resolve_in(staging, c);
        if !storage::inside(&p, staging) {
            return Err(format!("Perintah dijalankan di luar folder staging: {}", p.display()));
        }
    }
    let net = r"(?i)(\b(npm|pnpm|yarn)\s+(i|install|add|ci|exec|dlx|create|publish)\b|\bnpx\b|\b(pip3?|pipx|uv)\s+(install|add)\b|\bcargo\s+(install|add)\b|\bgo\s+(get|install)\b|\bgit\s+(clone|fetch|pull|push|remote)\b|\b(curl|wget|iwr|irm|Invoke-WebRequest|Invoke-RestMethod|Start-BitsTransfer)\b|\b(winget|choco|scoop|apt|apt-get|brew|dnf|pacman)\b)";
    if Regex::new(net).map(|r| r.is_match(command)).unwrap_or(true) {
        return Err("Perintah memakai jaringan atau memasang paket".into());
    }

    // Jalur ke staging sendiri tidak dihitung "luar": ganti dengan "." sebelum memindai.
    let st = s(staging);
    let mut norm = command.to_string();
    for variant in [st.clone(), st.replace('\\', "/"), st.replace('/', "\\")] {
        if variant.len() > 2 {
            let re = Regex::new(&format!("(?i){}", regex::escape(&variant))).map_err(|e| e.to_string())?;
            norm = re.replace_all(&norm, ".").into_owned();
        }
    }
    if Regex::new(r#"(^|[\s"'\\/=(])\.\.([\\/]|$|\s|["')])"#).map(|r| r.is_match(&norm)).unwrap_or(true) {
        return Err("Perintah naik ke folder induk (..) dan bisa keluar dari staging".into());
    }
    let abs = r#"(?i)([a-z]:[\\/][^\s"'|;&<>)]*|\\\\[^\s"'|;&<>)]+|(?:^|[\s"'=(])/[\w.-]+/[^\s"'|;&<>)]*|(?:^|[\s"'=(])~[\\/]?[^\s"'|;&<>)]*|\$HOME[^\s"'|;&<>)]*|\$env:\w+[^\s"'|;&<>)]*|%[a-z_]+%[^\s"'|;&<>)]*)"#;
    let re = Regex::new(abs).map_err(|e| e.to_string())?;
    for m in re.find_iter(&norm) {
        let t = m.as_str().trim_matches(|c: char| c.is_whitespace() || c == '"' || c == '\'' || c == '(' || c == '=');
        if t.eq_ignore_ascii_case("/dev/null") {
            continue;
        }
        return Err(format!("Perintah menyentuh lokasi di luar folder staging: {t}"));
    }
    Ok(())
}

fn skip(name: &str) -> bool {
    SKIP_DIRS.contains(&name)
}

fn walk(dir: &Path, base: &Path, out: &mut Vec<(String, PathBuf)>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    let mut items: Vec<_> = rd.flatten().collect();
    items.sort_by_key(|e| e.file_name());
    for e in items {
        let p = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_symlink() {
            continue;
        }
        if ft.is_dir() {
            if !skip(&name) {
                walk(&p, base, out);
            }
        } else if ft.is_file() {
            let rel = p.strip_prefix(base).map(|r| r.to_string_lossy().replace('\\', "/")).unwrap_or(name);
            out.push((rel, p));
        }
    }
}

fn same_content(a: &Path, b: &Path) -> bool {
    let (Ok(ma), Ok(mb)) = (fs::metadata(a), fs::metadata(b)) else { return false };
    if ma.len() != mb.len() || ma.len() > 8 * 1024 * 1024 {
        return false;
    }
    matches!((fs::read(a), fs::read(b)), (Ok(x), Ok(y)) if x == y)
}

fn line_count(p: &Path, size: u64) -> Option<usize> {
    if size > 512 * 1024 {
        return None;
    }
    let t = fs::read_to_string(p).ok()?;
    Some(t.lines().count())
}

/// Laporan perubahan: berkas di staging yang baru atau berbeda dari folder tujuan. None bila tidak ada perubahan.
pub fn build_report(sb: &Sandbox, prev_round: u64) -> Option<Value> {
    let mut all = Vec::new();
    walk(&sb.staging, &sb.staging, &mut all);
    let mut files: Vec<Value> = Vec::new();
    let mut total = 0usize;
    for (rel, p) in all {
        let dst = sb.target.join(&rel);
        let status = if dst.is_file() {
            if same_content(&p, &dst) {
                continue;
            }
            "diubah"
        } else {
            "baru"
        };
        total += 1;
        if files.len() < MAX_LISTED {
            let size = fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
            files.push(json!({ "path": rel, "status": status, "size": size, "lines": line_count(&p, size) }));
        }
    }
    if total == 0 {
        return None;
    }
    Some(json!({
        "id": uid("rv_"),
        "status": "pending",
        "staging": s(&sb.staging),
        "target": s(&sb.target),
        "files": files,
        "total": total,
        "more": total.saturating_sub(MAX_LISTED),
        "round": prev_round + 1,
        "createdAt": now_ms(),
    }))
}

fn clean_rel(rel: &str) -> Option<PathBuf> {
    let p = PathBuf::from(rel.replace('\\', "/"));
    if p.as_os_str().is_empty() || p.is_absolute() {
        return None;
    }
    p.components().all(|c| matches!(c, Component::Normal(_))).then_some(p)
}

/// Terapkan berkas dari staging ke folder tujuan. Berkas yang ditimpa dicadangkan dulu ke `backup`.
/// Hasil: daftar path relatif yang berhasil diterapkan.
pub fn apply(sb: &Sandbox, backup: &Path, files: &[String]) -> Result<Vec<String>, String> {
    let mut done = Vec::new();
    for rel in files {
        let Some(r) = clean_rel(rel) else { return Err(format!("Path tidak valid di laporan: {rel}")) };
        let src = sb.staging.join(&r);
        let dst = sb.target.join(&r);
        if !storage::inside(&src, &sb.staging) || !storage::inside(&dst, &sb.target) {
            return Err(format!("Path di luar folder yang diizinkan: {rel}"));
        }
        if !src.is_file() {
            return Err(format!("Berkas di staging sudah tidak ada: {rel}"));
        }
        if dst.is_file() {
            let b = backup.join(&r);
            if let Some(par) = b.parent() {
                fs::create_dir_all(par).map_err(|e| format!("Gagal membuat folder cadangan: {e}"))?;
            }
            fs::copy(&dst, &b).map_err(|e| format!("Gagal mencadangkan {rel}: {e}"))?;
        }
        if let Some(par) = dst.parent() {
            fs::create_dir_all(par).map_err(|e| format!("Gagal membuat folder {}: {e}", par.display()))?;
        }
        fs::copy(&src, &dst).map_err(|e| format!("Gagal menyalin {rel}: {e}"))?;
        done.push(rel.clone());
    }
    Ok(done)
}

/// Entri kartu berkas setelah penerapan: satu folder bila semua berkas ada di satu folder teratas yang sama, selain itu per berkas.
pub fn deliver_entries(sb: &Sandbox, applied: &[String]) -> Vec<Value> {
    let firsts: Vec<&str> = applied.iter().filter_map(|r| r.split('/').next().filter(|_| r.contains('/'))).collect();
    if !applied.is_empty() && firsts.len() == applied.len() && firsts.iter().all(|f| *f == firsts[0]) {
        let dir = sb.target.join(firsts[0]);
        return vec![json!({ "path": s(&dir), "name": firsts[0], "size": 0, "dir": true })];
    }
    applied
        .iter()
        .take(20)
        .map(|r| {
            let p = sb.target.join(r);
            let size = fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
            let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            json!({ "path": s(&p), "name": name, "size": size, "dir": false })
        })
        .collect()
}

/// Tambahan system prompt saat ruang aman aktif.
pub fn prompt_section(sb: &Sandbox) -> String {
    format!(
        "## Ruang aman (aktif)\n- Kamu bekerja di folder staging: `{st}`. Folder kerja saat ini adalah staging itu; semua path relatif dan semua perintah berjalan di sana.\n- Hasil akhir akan diterapkan ke folder tujuan `{tg}` hanya setelah pengguna menyetujui laporanmu. Jangan menulis langsung ke folder tujuan; bila kamu menyebut path di folder tujuan, tulisannya otomatis dialihkan ke staging (berkas lama disalin dulu).\n- Kerjakan sampai tuntas tanpa meminta izin: baca, tulis, dan perintah lokal di staging berjalan otomatis. Hanya perintah yang memakai jaringan/memasang paket atau menyentuh luar staging yang akan ditanyakan; hindari bila tidak perlu.\n- Jangan memakai present_files; NeVa menampilkan laporan dan meminta persetujuan setelah kamu selesai.\n- Setelah selesai, tulis ringkasan singkat: apa yang dibuat/diubah, cara menjalankan, dan apa yang belum selesai. Jangan menyalin isi berkas ke jawaban.\n- Bila pesan pengguna menyatakan hasil ditolak beserta alasannya: perbaiki berkas yang sudah ada di staging sesuai alasan itu (kecuali diminta mengulang dari awal), jangan membuat ulang semuanya.",
        st = s(&sb.staging),
        tg = s(&sb.target)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("neva-sbx-{name}-{}", now_ms()));
        fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn exec_check_allows_local_and_blocks_outside() {
        let st = tmp("exec");
        assert!(exec_check("dir", None, &st).is_ok());
        assert!(exec_check("mkdir src; echo hi > src/a.txt", None, &st).is_ok());
        assert!(exec_check("node index.js", None, &st).is_ok());
        assert!(exec_check("cat ../secret.txt", None, &st).is_err());
        assert!(exec_check("type C:\\Users\\x\\.ssh\\id_rsa", None, &st).is_err());
        assert!(exec_check("ls ~/Documents", None, &st).is_err());
        assert!(exec_check("npm install express", None, &st).is_err());
        assert!(exec_check("curl https://example.com", None, &st).is_err());
        assert!(exec_check("dir", Some("/etc"), &st).is_err());
        let inside = format!("type {}", st.join("a.txt").display());
        assert!(exec_check(&inside, None, &st).is_ok());
    }

    #[test]
    fn report_and_apply_roundtrip() {
        let root = tmp("rt");
        let sb = Sandbox { staging: root.join("stg"), target: root.join("tgt") };
        fs::create_dir_all(sb.staging.join("site")).unwrap();
        fs::create_dir_all(sb.target.join("site")).unwrap();
        fs::write(sb.staging.join("site/index.html"), "baru").unwrap();
        fs::write(sb.staging.join("site/style.css"), "a").unwrap();
        fs::write(sb.target.join("site/style.css"), "lama").unwrap();
        fs::write(sb.staging.join("site/same.txt"), "x").unwrap();
        fs::write(sb.target.join("site/same.txt"), "x").unwrap();
        let rv = build_report(&sb, 0).unwrap();
        assert_eq!(rv["total"], 2);
        let files: Vec<String> = rv["files"].as_array().unwrap().iter().map(|f| f["path"].as_str().unwrap().to_string()).collect();
        let done = apply(&sb, &root.join("bak"), &files).unwrap();
        assert_eq!(done.len(), 2);
        assert_eq!(fs::read_to_string(sb.target.join("site/style.css")).unwrap(), "a");
        assert_eq!(fs::read_to_string(root.join("bak/site/style.css")).unwrap(), "lama");
        assert_eq!(deliver_entries(&sb, &done)[0]["dir"], true);
        assert!(apply(&sb, &root.join("bak"), &["../evil.txt".to_string()]).is_err());
    }
}
