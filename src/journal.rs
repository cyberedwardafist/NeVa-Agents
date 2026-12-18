//! Riwayat kerja otomatis: setelah tiap giliran yang memakai alat (atau berakhir galat), NeVa menulis ringkasan singkat
//! ke `memory/00-riwayat-kerja.md` TANPA mengandalkan model mau memanggil memory_save. Berkas itu masuk ke system prompt lewat
//! indeks memori, jadi sesi baru atau model berbeda langsung tahu apa yang pernah diminta, dikerjakan, dan apa yang terhenti.
//! Terbaru di atas, dibatasi `KEEP` entri, sehingga ukurannya kecil dan penulisan ulangnya murah bagi SSD.

use std::path::Path;

use chrono::{DateTime, Local};
use serde_json::Value;

use crate::config::atomic_write;

pub const FILE: &str = "00-riwayat-kerja.md";
const KEEP: usize = 12;
const HEADER: &str = "# Riwayat kerja (dicatat otomatis oleh NeVa)\nRingkasan pekerjaan terakhir lintas sesi dan model, terbaru di atas. Pakai sebagai konteks tentang apa yang sudah pernah diminta dan dikerjakan; jangan mengulang yang sudah selesai. Detail lengkap percakapan ada di vault (cari dengan note_search).\n";

fn one_line(s: &str, max: usize) -> String {
    let t: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let t = t.trim_start_matches('#').trim().to_string();
    if t.chars().count() > max {
        format!("{}…", t.chars().take(max).collect::<String>())
    } else {
        t
    }
}

fn args_path(call: &Value) -> Option<String> {
    let a = &call["args"];
    let v: Value = match a.as_str() {
        Some(s) => serde_json::from_str(s).ok()?,
        None => a.clone(),
    };
    v["path"].as_str().map(|p| p.to_string())
}

fn short_path(p: &str) -> String {
    let parts: Vec<&str> = p.split(['/', '\\']).filter(|x| !x.is_empty()).collect();
    parts[parts.len().saturating_sub(2)..].join("/")
}

/// Satu entri riwayat untuk giliran terakhir. `None` bila tidak ada yang perlu dicatat (obrolan tanpa alat dan tanpa galat).
pub fn entry(chat: &Value, outcome: &str, error: Option<&str>, model_name: &str, now: DateTime<Local>) -> Option<String> {
    let msgs = chat["messages"].as_array()?;
    let ui = msgs.iter().rposition(|m| m["role"] == "user")?;
    let request = one_line(msgs[ui]["content"].as_str().unwrap_or(""), 160);
    if request.is_empty() {
        return None;
    }
    let mut files: Vec<String> = vec![];
    let (mut calls, mut failed) = (0usize, 0usize);
    for m in &msgs[ui + 1..] {
        for c in m["toolCalls"].as_array().map(|a| a.as_slice()).unwrap_or(&[]) {
            calls += 1;
            if c["status"] == "error" {
                failed += 1;
            }
            if matches!(c["name"].as_str(), Some("write_file" | "edit_file")) && c["status"] == "done" {
                if let Some(p) = args_path(c) {
                    let sp = short_path(&p);
                    if !files.contains(&sp) {
                        files.push(sp);
                    }
                }
            }
        }
    }
    if calls == 0 && error.is_none() {
        return None;
    }
    let result = match (outcome, error) {
        (_, Some(e)) => format!("galat: {}", one_line(e, 110)),
        ("done", _) => "selesai".to_string(),
        ("aborted", _) => "dihentikan pengguna".to_string(),
        ("length", _) => "terpotong (konteks penuh)".to_string(),
        ("max_steps", _) => "berhenti (batas langkah)".to_string(),
        (o, _) => o.to_string(),
    };
    let title = one_line(chat["title"].as_str().unwrap_or(""), 60);
    let mut out = format!("### {} · {} · {}\n- Permintaan: {request}\n- Hasil: {result}", now.format("%d/%m/%Y %H:%M"), title, one_line(model_name, 40));
    if calls > 0 {
        out.push_str(&format!("\n- Langkah: {calls} alat dipakai{}", if failed > 0 { format!(", {failed} gagal") } else { String::new() }));
    }
    if !files.is_empty() {
        let extra = files.len().saturating_sub(6);
        out.push_str(&format!("\n- Berkas diubah: {}{}", files.iter().take(6).cloned().collect::<Vec<_>>().join(", "), if extra > 0 { format!(" (+{extra})") } else { String::new() }));
    }
    // Tugas yang terhenti (sudah diparkir) atau tersisa.
    for key in ["tasksParked", "tasks"] {
        if let Some(t) = chat[key].as_array().filter(|t| !t.is_empty()) {
            let done = t.iter().filter(|x| x["status"] == "completed").count();
            let left: Vec<String> = t.iter().filter(|x| x["status"] != "completed").take(3).map(|x| one_line(x["text"].as_str().unwrap_or(""), 60)).collect();
            if left.is_empty() {
                out.push_str(&format!("\n- Tugas: {done}/{} selesai", t.len()));
            } else {
                out.push_str(&format!("\n- Tugas terhenti: {done}/{} selesai; belum: {}", t.len(), left.join("; ")));
            }
            break;
        }
    }
    Some(out)
}

/// Sisipkan entri baru di paling atas dan potong sampai `KEEP` entri.
pub fn merge(existing: &str, new_entry: &str) -> String {
    let old: Vec<&str> = existing.split("\n### ").skip(1).collect();
    let mut entries: Vec<String> = vec![new_entry.trim().to_string()];
    for (i, e) in old.iter().enumerate() {
        let e = e.trim_end();
        // entri pertama setelah header diawali "### " yang tadi dipotong; sisanya juga
        let _ = i;
        entries.push(format!("### {e}"));
    }
    entries.truncate(KEEP);
    format!("{HEADER}\n{}\n", entries.join("\n\n"))
}

/// Tulis ke folder memori. Galat diabaikan (best-effort), tidak boleh mengganggu giliran.
pub fn record(memory_dir: &Path, chat: &Value, outcome: &str, error: Option<&str>, model_name: &str) {
    let Some(e) = entry(chat, outcome, error, model_name, Local::now()) else { return };
    let path = memory_dir.join(FILE);
    let existing = std::fs::read_to_string(&path).unwrap_or_default();
    let _ = atomic_write(&path, &merge(&existing, &e));
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use serde_json::json;

    fn now() -> DateTime<Local> {
        Local.with_ymd_and_hms(2026, 12, 19, 5, 40, 0).unwrap()
    }

    fn chat() -> Value {
        json!({ "title": "Rumah minimalis", "tasks": [], "tasksParked": [{ "text": "Render model", "status": "pending" }, { "text": "Rancang model", "status": "completed" }],
            "messages": [
                { "role": "user", "content": "buatkan desain\n3d rumah" },
                { "role": "assistant", "content": "", "toolCalls": [
                    { "name": "write_file", "status": "done", "args": "{\"path\":\"D:\\\\proyek\\\\rumah\\\\model.glb\"}" },
                    { "name": "run_command", "status": "error", "args": "{}" } ] } ] })
    }

    #[test]
    fn entri_memuat_permintaan_hasil_berkas_dan_tugas_terhenti() {
        let e = entry(&chat(), "error", Some("Server 503"), "kimi-k3.1-pro", now()).unwrap();
        assert!(e.starts_with("### 19/12/2026 05:40 · Rumah minimalis · kimi-k3.1-pro"), "{e}");
        assert!(e.contains("Permintaan: buatkan desain 3d rumah") && e.contains("galat: Server 503"), "{e}");
        assert!(e.contains("2 alat dipakai, 1 gagal") && e.contains("rumah/model.glb"), "{e}");
        assert!(e.contains("Tugas terhenti: 1/2 selesai; belum: Render model"), "{e}");
    }

    #[test]
    fn obrolan_tanpa_alat_tidak_dicatat_tapi_galat_dicatat() {
        let c = json!({ "title": "x", "messages": [{ "role": "user", "content": "hi" }, { "role": "assistant", "content": "halo" }] });
        assert!(entry(&c, "done", None, "m", now()).is_none());
        assert!(entry(&c, "error", Some("503"), "m", now()).is_some());
    }

    #[test]
    fn riwayat_dibatasi_terbaru_di_atas_dan_header_tetap() {
        let mut text = String::new();
        for i in 0..20 {
            text = merge(&text, &format!("### e{i}\n- Permintaan: p{i}"));
        }
        assert!(text.starts_with("# Riwayat kerja"));
        assert_eq!(text.matches("\n### ").count() + text.starts_with("### ") as usize, KEEP);
        let first = text.find("### e19").unwrap();
        let last = text.find("### e8").unwrap();
        assert!(first < last && !text.contains("### e7\n"));
    }

    #[test]
    fn teks_pengguna_tidak_bisa_merusak_struktur() {
        let c = json!({ "title": "t", "messages": [{ "role": "user", "content": "### palsu\n### lagi" }, { "role": "assistant", "toolCalls": [{ "name": "x", "status": "done", "args": "{}" }] }] });
        let e = entry(&c, "done", None, "m", now()).unwrap();
        assert_eq!(e.matches("\n### ").count(), 0, "{e}");
    }
}
