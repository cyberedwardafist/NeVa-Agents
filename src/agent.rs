//! Loop agen — FASE 2: percakapan streaming tanpa tools (model → jawaban).
//! Port dari `server/agent/loop.js` + `prompt.js`. Tool-calling, izin, dan konteks vault menyusul di fase 4–5.

use std::path::Path;

use chrono::{Datelike, Local, Timelike};
use serde_json::{json, Value};
use tokio::sync::watch;

use crate::chatstream::{self, Ev, Splitter, ABORTED};
use crate::engine::Target;
use crate::home::s;
use crate::models::ctx_of;
use crate::runs::Run;
use crate::store::{now_ms, save, uid};

pub fn est_tokens(t: &str) -> usize {
    (t.chars().count() as f64 / 3.2).ceil() as usize
}

fn content_tokens(v: &Value) -> usize {
    v.as_str().map(est_tokens).unwrap_or(0)
}

/// Pesan tersimpan -> format OpenAI (fase ini: tanpa gambar dan tool-call).
pub fn to_openai(messages: &[Value]) -> Vec<Value> {
    let mut out = Vec::new();
    for m in messages {
        match m["role"].as_str() {
            Some("user") => {
                let n = m["images"].as_array().map(|a| a.len()).unwrap_or(0);
                let text = m["content"].as_str().unwrap_or("");
                let content = if n > 0 {
                    format!("{text}\n\n[{n} gambar dibagikan pengguna di giliran ini; analisis gambar belum tersedia di versi Rust]")
                } else {
                    text.to_string()
                };
                out.push(json!({ "role": "user", "content": content }));
            }
            Some("assistant") => out.push(json!({ "role": "assistant", "content": m["content"].as_str().unwrap_or("") })),
            _ => {}
        }
    }
    out
}

/// Pangkas riwayat agar muat konteks: buang giliran tertua, sisakan prompt sistem dan 3 pesan terakhir.
pub fn fit_context(mut msgs: Vec<Value>, budget: usize) -> Vec<Value> {
    let total = |m: &[Value]| -> usize { m.iter().map(|x| content_tokens(&x["content"]) + 4).sum() };
    if total(&msgs) <= budget {
        return msgs;
    }
    let sys = if msgs.first().map(|m| m["role"] == "system").unwrap_or(false) { 1 } else { 0 };
    while total(&msgs) > budget && msgs.len() - sys > 3 {
        msgs.remove(sys);
    }
    if msgs.get(sys).map(|m| m["role"] != "user").unwrap_or(false) {
        msgs.insert(sys, json!({ "role": "user", "content": "(riwayat awal dipangkas agar muat konteks)" }));
    }
    msgs
}

pub fn build_system_prompt(cwd: &str, home: &str, vault: &str, user_prompt: &str, mode: &str) -> String {
    let os_name = if cfg!(windows) { "Windows" } else if cfg!(target_os = "macos") { "macOS" } else { "Linux" };
    let shell = if cfg!(windows) { "PowerShell" } else { "bash" };
    let now = Local::now();
    let hari = ["Senin", "Selasa", "Rabu", "Kamis", "Jumat", "Sabtu", "Minggu"][now.weekday().num_days_from_monday() as usize];
    let bulan = ["Januari", "Februari", "Maret", "April", "Mei", "Juni", "Juli", "Agustus", "September", "Oktober", "November", "Desember"][now.month0() as usize];
    let user_home = dirs::home_dir().map(|h| s(&h)).unwrap_or_default();
    let mut parts: Vec<String> = vec![
        "Kamu adalah NeVa, asisten agen yang berjalan langsung di komputer pengguna dan memakai model AI lokal. Kamu tidak punya kepribadian atau karakter khusus: jawab lugas, jelas, dan sopan tanpa basa-basi, tanpa roleplay, tanpa menyebut dirimu \"manusia\".\nGunakan bahasa yang dipakai pengguna (bawaan: Bahasa Indonesia). Format jawaban Markdown; kode selalu dalam blok kode berbahasa.".to_string(),
        format!(
            "## Lingkungan\n- Sistem: {os_name} ({}), shell bawaan: {shell}\n- Tanggal sekarang: {hari}, {} {bulan} {}, {:02}.{:02}.{:02}\n- Folder kerja saat ini: {cwd}\n- Folder rumah pengguna: {user_home}\n- Penyimpanan NeVa: {home}\n- Vault Obsidian: {vault}",
            std::env::consts::ARCH, now.day(), now.year(), now.hour(), now.minute(), now.second()
        ),
        "## Cara bekerja\n- Pada versi ini kamu BELUM punya akses tools (berkas, perintah, web, aplikasi). Jangan berpura-pura menjalankan tool atau mengarang keluarannya.\n- Bila pengguna meminta sesuatu yang membutuhkan tools, jelaskan dengan jujur bahwa itu belum tersedia dan bantu sebisanya lewat penjelasan atau kode yang bisa mereka jalankan sendiri.\n- Jangan pernah mengarang path, fakta, atau hasil. Bila tidak tahu, katakan tidak tahu.".to_string(),
    ];
    if mode != "chat" {
        parts.push("## Mode suara\nJawabanmu akan DIBACAKAN dengan suara: jawab seperti bicara, kalimat pendek dan alami (biasanya 1–4 kalimat), tanpa tabel, daftar panjang, emoji, atau tautan mentah.".to_string());
    }
    if !user_prompt.trim().is_empty() {
        parts.push(format!("## Instruksi dari pengguna\n{}", user_prompt.trim()));
    }
    parts.join("\n\n")
}

fn tidy(s: &str) -> String {
    let mut t = s.to_string();
    while t.contains("\n\n\n") {
        t = t.replace("\n\n\n", "\n\n");
    }
    t.trim_end().to_string()
}

/// Satu giliran jawaban. Mengembalikan hasil: "done" | "length" | "aborted".
pub async fn run_agent(
    run: &Run,
    chats_dir: &Path,
    chat: &mut Value,
    model: &Value,
    target: &Target,
    mode: &str,
    mut abort: watch::Receiver<bool>,
    home: &str,
    vault: &str,
    user_prompt: &str,
    default_cwd: &str,
) -> Result<&'static str, String> {
    let cwd = chat["cwd"].as_str().filter(|c| !c.is_empty()).unwrap_or(default_cwd).to_string();
    let sys = json!({ "role": "system", "content": build_system_prompt(&cwd, home, vault, user_prompt, mode) });
    let budget = ((ctx_of(model) as f64 * 0.8) as usize).saturating_sub(600).max(1500);
    let history = to_openai(chat["messages"].as_array().map(|v| v.as_slice()).unwrap_or(&[]));
    let mut all = vec![sys];
    all.extend(history);
    let messages = fit_context(all, budget);

    let msg_id = uid("m_");
    let t0 = now_ms();
    if let Some(a) = chat["messages"].as_array_mut() {
        a.push(json!({ "id": msg_id, "role": "assistant", "content": "", "thinking": "", "toolCalls": [], "ts": t0, "model": model["id"] }));
    }
    run.push(json!({ "type": "assistant_start", "id": msg_id }));

    let mut split = Splitter::default();
    let mut content = String::new();
    let mut thinking = String::new();
    let mut usage = Value::Null;
    let mut finish: Option<String> = None;

    let result = {
        let mut on = |ev: Ev| match ev {
            Ev::Text(d) => {
                for (think, t) in split.push(&d) {
                    if think {
                        thinking.push_str(&t);
                        run.push(json!({ "type": "thinking", "id": msg_id, "delta": t }));
                    } else {
                        content.push_str(&t);
                        run.push(json!({ "type": "text", "id": msg_id, "delta": t }));
                    }
                }
            }
            Ev::Thinking(d) => {
                thinking.push_str(&d);
                run.push(json!({ "type": "thinking", "id": msg_id, "delta": d }));
            }
            Ev::Done { finish: f, usage: u } => {
                finish = f;
                usage = u;
            }
        };
        chatstream::chat_stream(target, &messages, 0.6, &mut abort, &mut on).await
    };
    // sisa buffer pemisah
    for (think, t) in split.flush() {
        if think {
            thinking.push_str(&t);
            run.push(json!({ "type": "thinking", "id": msg_id, "delta": t }));
        } else {
            content.push_str(&t);
            run.push(json!({ "type": "text", "id": msg_id, "delta": t }));
        }
    }

    let content = tidy(&content);
    let est = est_tokens(&format!("{content}{thinking}"));
    let stats = json!({
        "ms": now_ms().saturating_sub(t0),
        "tokens": usage["completion_tokens"].as_u64().unwrap_or(est as u64),
        "promptTokens": usage["prompt_tokens"],
        "finish": finish,
    });
    let err_text = match &result {
        Err(e) if e != ABORTED => Some(e.clone()),
        _ => None,
    };
    if let Some(last) = chat["messages"].as_array_mut().and_then(|a| a.last_mut()) {
        last["content"] = json!(content);
        last["thinking"] = json!(thinking);
        last["stats"] = stats.clone();
        if let Some(e) = &err_text {
            last["error"] = json!(e);
        }
    }
    run.push(json!({ "type": "assistant_end", "id": msg_id, "stats": stats }));
    let _ = save(chats_dir, chat);

    match result {
        Ok(()) => Ok(if finish.as_deref() == Some("length") { "length" } else { "done" }),
        Err(e) if e == ABORTED => Ok("aborted"),
        Err(e) => Err(e),
    }
}
