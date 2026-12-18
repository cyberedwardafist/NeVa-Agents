//! Daftar tugas yang terhenti (galat, dibatalkan, atau model berhenti sebelum selesai) tidak boleh terus tampil berputar
//! dan tidak boleh ikut ke pesan berikutnya yang tidak berhubungan. Tugas "diparkir" di `chat["tasksParked"]`
//! dan hanya dipulihkan bila pengguna minta melanjutkan. Bentuk `chat["tasks"]` tidak berubah, jadi berkas lama tetap terbaca.

use serde_json::{json, Value};

/// Ada tugas dan belum semuanya selesai.
pub fn unfinished(tasks: &Value) -> bool {
    tasks.as_array().is_some_and(|t| !t.is_empty() && t.iter().any(|x| x["status"] != "completed"))
}

/// Apakah pesan ini meminta melanjutkan pekerjaan sebelumnya? Pesan pendek (≤60 huruf): kata lanjut di mana saja.
/// Pesan panjang: kata lanjut harus muncul di awal (6 kata pertama), mis. "oke, lanjutkan tapi ganti atapnya jadi miring".
/// Kalau tebakan ini meleset pun tidak fatal: tugas yang diparkir tetap dikirim ke model sebagai catatan, lihat `parked_note`.
pub fn is_continue(text: &str) -> bool {
    let t = text.trim().to_lowercase();
    if t.is_empty() {
        return false;
    }
    let all: Vec<&str> = t.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    let words: &[&str] = if t.chars().count() <= 60 { &all } else { &all[..all.len().min(6)] };
    const ONE: [&str; 11] = ["lanjut", "lanjutkan", "lanjutin", "teruskan", "terusin", "continue", "resume", "retry", "ulangi", "gas", "lanjutkeun"];
    let single = words.iter().enumerate().any(|(i, w)| ONE.contains(w) && words.get(i + 1) != Some(&"usia"));
    single || words.windows(2).any(|p| matches!((p[0], p[1]), ("coba", "lagi") | ("go", "on") | ("kerjakan", "lagi") | ("terus", "kerjakan")))
}

/// Catatan untuk system prompt bila ada tugas yang diparkir: model tahu ada pekerjaan terhenti, tapi diperintahkan
/// tidak menyentuhnya kecuali pengguna memintanya. Jadi walau deteksi "lanjutkan" meleset, tidak ada konteks yang hilang,
/// dan pesan yang tidak berhubungan tidak membuat model melanjutkan pekerjaan lama.
pub fn parked_note(parked: &Value) -> Option<String> {
    if !unfinished(parked) {
        return None;
    }
    let mut out = String::from(
        "\n\n## Pekerjaan sebelumnya yang terhenti (BUKAN tugas aktif)\nDaftar ini terhenti dan belum dilanjutkan. Jangan mengerjakannya kecuali pengguna jelas memintanya (mis. \"lanjutkan\", \"coba lagi\", atau menyebut pekerjaan itu). Bila pesan pengguna tidak berhubungan, abaikan sepenuhnya dan jangan menyebutnya. Bila pengguna memang ingin meneruskannya, panggil update_tasks untuk mengaktifkannya lagi.\n",
    );
    for t in parked.as_array()?.iter().take(40) {
        let mark = match t["status"].as_str() {
            Some("completed") => "[x]",
            Some("in_progress") => "[>]",
            _ => "[ ]",
        };
        out.push_str(&format!("- {mark} {}\n", t["text"].as_str().unwrap_or("")));
    }
    Some(out)
}

/// Pindahkan tugas yang belum selesai ke `tasksParked`. `true` bila ada yang dipindah.
pub fn park(chat: &mut Value) -> bool {
    if !unfinished(&chat["tasks"]) {
        return false;
    }
    chat["tasksParked"] = chat["tasks"].take();
    chat["tasks"] = json!([]);
    true
}

/// Kembalikan tugas yang diparkir bila daftar aktif kosong. `true` bila dipulihkan.
pub fn restore(chat: &mut Value) -> bool {
    let empty = chat["tasks"].as_array().map_or(true, |t| t.is_empty());
    if empty && unfinished(&chat["tasksParked"]) {
        chat["tasks"] = chat["tasksParked"].take();
        chat["tasksParked"] = Value::Null;
        return true;
    }
    false
}

/// Model membuat daftar baru → yang lama tidak relevan lagi.
pub fn drop_parked(chat: &mut Value) {
    if !chat["tasksParked"].is_null() {
        chat["tasksParked"] = Value::Null;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tasks() -> Value {
        json!([{ "text": "a", "status": "in_progress" }, { "text": "b", "status": "pending" }])
    }

    #[test]
    fn kata_lanjut_dikenali_dan_pesan_baru_tidak() {
        for t in ["lanjutkan", "Lanjut!", "oke lanjutkan tugasnya", "coba lagi", "continue", "go on", "terusin dong", "oke, lanjutkan tapi ganti atapnya jadi miring dan tambah garasi", "Coba lagi ya, tadi servernya error"] {
            assert!(is_continue(t), "{t}");
        }
        for t in ["hi", "buatkan aku desain 3d rumah minimalis yg modern", "", "apa kabar", "buatkan aplikasi untuk panti lanjut usia", "tolong buatkan desain rumah dua lantai dengan taman yang luas lalu lanjutkan ke interior"] {
            assert!(!is_continue(t), "{t}");
        }
    }

    #[test]
    fn pesan_baru_memarkir_tugas_dan_lanjutkan_memulihkan() {
        let mut c = json!({ "tasks": tasks() });
        assert!(park(&mut c));
        assert_eq!(c["tasks"], json!([]));
        assert_eq!(c["tasksParked"].as_array().unwrap().len(), 2);
        assert!(!park(&mut c), "tidak ada yang tersisa untuk diparkir");
        assert!(restore(&mut c));
        assert_eq!(c["tasks"].as_array().unwrap().len(), 2);
        assert!(c["tasksParked"].is_null());
        assert!(!restore(&mut c));
    }

    #[test]
    fn catatan_tugas_terparkir_menyuruh_model_mengabaikan_bila_tak_berhubungan() {
        let n = parked_note(&tasks()).unwrap();
        assert!(n.contains("BUKAN tugas aktif") && n.contains("- [>] a") && n.contains("abaikan sepenuhnya"));
        assert!(parked_note(&json!([])).is_none() && parked_note(&Value::Null).is_none());
        assert!(parked_note(&json!([{ "text": "a", "status": "completed" }])).is_none());
    }

    #[test]
    fn tugas_selesai_semua_tidak_diparkir() {
        let mut c = json!({ "tasks": [{ "text": "a", "status": "completed" }] });
        assert!(!park(&mut c));
        assert_eq!(c["tasks"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn daftar_baru_membuang_yang_lama() {
        let mut c = json!({ "tasks": tasks() });
        park(&mut c);
        drop_parked(&mut c);
        assert!(!restore(&mut c));
    }

    #[test]
    fn berkas_lama_tanpa_bidang_baru_aman() {
        let mut c = json!({ "tasks": [] });
        assert!(!park(&mut c) && !restore(&mut c));
        let mut d = json!({});
        assert!(!park(&mut d) && !restore(&mut d));
    }
}
