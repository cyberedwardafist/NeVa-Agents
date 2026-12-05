//! Klien SSE untuk /v1/chat/completions (kompatibel OpenAI: llama-server, Ollama, API online) — port dari `engine/stream.js`.
//! Fase ini: teks + penalaran. Tool-calling (tools/tool_calls) menyusul di fase agen.

use std::time::Duration;

use regex::Regex;
use serde_json::{json, Value};
use tokio::sync::watch;

use crate::engine::Target;

/// Penanda galat bahwa pengguna membatalkan.
pub const ABORTED: &str = "__ABORTED__";

pub enum Ev {
    Thinking(String),
    Text(String),
    Done { finish: Option<String>, usage: Value },
}

/// Memisahkan aliran teks menjadi teks biasa dan <think>…</think>.
#[derive(Default)]
pub struct Splitter {
    think: bool,
    buf: String,
}

impl Splitter {
    /// Hasil: (apakah_penalaran, teks)
    pub fn push(&mut self, chunk: &str) -> Vec<(bool, String)> {
        self.buf.push_str(chunk);
        let mut out = Vec::new();
        loop {
            let tag = if self.think { "</think>" } else { "<think>" };
            if let Some(i) = self.buf.find(tag) {
                let head: String = self.buf[..i].to_string();
                if !head.is_empty() {
                    out.push((self.think, head));
                }
                self.buf = self.buf[i + tag.len()..].to_string();
                self.think = !self.think;
                continue;
            }
            let mut keep = 0;
            for k in (1..tag.len()).rev() {
                if self.buf.ends_with(&tag[..k]) {
                    keep = k;
                    break;
                }
            }
            let cut = self.buf.len() - keep;
            let head: String = self.buf[..cut].to_string();
            if !head.is_empty() {
                out.push((self.think, head));
            }
            self.buf = self.buf[cut..].to_string();
            break;
        }
        out
    }

    pub fn flush(&mut self) -> Vec<(bool, String)> {
        if self.buf.is_empty() {
            return vec![];
        }
        vec![(self.think, std::mem::take(&mut self.buf))]
    }
}

fn host_of(u: &str) -> String {
    let after = u.split_once("://").map(|x| x.1).unwrap_or(u);
    after.split('/').next().unwrap_or("").to_string()
}

/// Ubah galat HTTP menjadi pesan yang jelas (dengan petunjuk perbaikan).
pub fn describe_http_error(status: u16, text: &str, host: &str) -> String {
    let detail = serde_json::from_str::<Value>(text)
        .ok()
        .and_then(|j| {
            j["error"]["message"].as_str().map(String::from)
                .or_else(|| j["error"].as_str().map(String::from))
                .or_else(|| j["message"].as_str().map(String::from))
        })
        .unwrap_or_else(|| text.to_string());
    let detail: String = detail.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(300).collect();
    let lc = detail.to_lowercase();
    let quota = Regex::new(r"(?i)quota|billing|credit|insufficient|balance|exceeded your current").unwrap();
    let msg = if status == 401 {
        format!("Kunci API ditolak oleh {host} (401). Periksa kunci di Model → Atur.")
    } else if status == 402 {
        format!("Saldo atau kuota akun di {host} habis (402).")
    } else if status == 403 {
        format!("Akses ditolak oleh {host} (403). Kunci tidak berhak memakai model ini, atau akun/wilayahmu dibatasi.")
    } else if status == 404 {
        format!("Model atau alamat tidak ditemukan di {host} (404). Periksa ID model dan alamat API di Model → Atur.")
    } else if status == 429 {
        if quota.is_match(&detail) {
            format!("Kuota atau saldo di {host} habis (429).")
        } else {
            format!("Terlalu banyak permintaan ke {host} (429). Tunggu sebentar lalu coba lagi.")
        }
    } else if status == 413 || (status == 400 && ["context", "too long", "too many tokens", "maximum", "token limit", "max_tokens"].iter().any(|k| lc.contains(k))) {
        format!("Percakapan terlalu panjang untuk model ini ({status}). Mulai percakapan baru, atau kecilkan ukuran konteks di Model → Atur.")
    } else if status == 400 && (lc.contains("tool") || lc.contains("function")) {
        format!("Model ini tampaknya tidak mendukung pemanggilan alat / tool calling ({status}).")
    } else if status >= 500 {
        format!("Server {host} sedang bermasalah ({status}).")
    } else {
        format!("Mesin model membalas {status}.")
    };
    if detail.is_empty() { msg } else { format!("{msg} Detail: {detail}") }
}

pub async fn wait_abort(rx: &mut watch::Receiver<bool>) {
    loop {
        if *rx.borrow() {
            return;
        }
        if rx.changed().await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}

fn handle_line(line: &str, host: &str, finish: &mut Option<String>, usage: &mut Value, on: &mut (dyn FnMut(Ev) + Send)) -> Result<(), String> {
    let line = line.trim();
    let Some(data) = line.strip_prefix("data:") else { return Ok(()) };
    let data = data.trim();
    if data.is_empty() || data == "[DONE]" {
        return Ok(());
    }
    let Ok(j) = serde_json::from_str::<Value>(data) else { return Ok(()) };
    if !j["error"].is_null() {
        let m = j["error"]["message"].as_str().map(String::from).unwrap_or_else(|| j["error"].to_string());
        return Err(format!("{host}: {m}"));
    }
    if !j["usage"].is_null() {
        *usage = j["usage"].clone();
    }
    let ch = &j["choices"][0];
    if ch.is_null() {
        return Ok(());
    }
    let d = &ch["delta"];
    let reasoning = d["reasoning_content"].as_str().or_else(|| d["reasoning"].as_str());
    if let Some(r) = reasoning.filter(|r| !r.is_empty()) {
        on(Ev::Thinking(r.to_string()));
    }
    if let Some(c) = d["content"].as_str().filter(|c| !c.is_empty()) {
        on(Ev::Text(c.to_string()));
    }
    if let Some(f) = ch["finish_reason"].as_str() {
        *finish = Some(f.to_string());
    }
    Ok(())
}

pub async fn chat_stream(
    t: &Target,
    messages: &[Value],
    temperature: f64,
    abort: &mut watch::Receiver<bool>,
    on: &mut (dyn FnMut(Ev) + Send),
) -> Result<(), String> {
    let client = reqwest::Client::new();
    let host = host_of(&t.base_url);
    let mut with_usage = true;
    let opts_re = Regex::new(r"(?i)stream_options|include_usage|unknown (parameter|field|argument)|unrecognized|extra inputs|additional properties").unwrap();

    let resp = loop {
        let mut body = json!({ "model": t.api_model, "messages": messages, "stream": true, "temperature": temperature });
        if with_usage {
            body["stream_options"] = json!({ "include_usage": true });
        }
        let mut rb = client.post(format!("{}/chat/completions", t.base_url)).json(&body);
        if let Some(b) = &t.bearer {
            rb = rb.bearer_auth(b);
        }
        let sent = tokio::select! {
            r = rb.send() => r,
            _ = wait_abort(abort) => return Err(ABORTED.to_string()),
        };
        let r = sent.map_err(|e| format!("Tidak bisa menghubungi {host}: {e}"))?;
        if r.status().is_success() {
            break r;
        }
        let status = r.status().as_u16();
        let text: String = r.text().await.unwrap_or_default().chars().take(1500).collect();
        if status == 400 && with_usage && opts_re.is_match(&text) {
            with_usage = false;
            continue;
        }
        return Err(describe_http_error(status, &text, &host));
    };

    let mut resp = resp;
    let mut buf: Vec<u8> = Vec::new();
    let mut finish: Option<String> = None;
    let mut usage = Value::Null;
    loop {
        let chunk = tokio::select! {
            c = tokio::time::timeout(Duration::from_secs(120), resp.chunk()) => match c {
                Ok(Ok(v)) => v,
                Ok(Err(e)) => return Err(format!("Koneksi ke {host} terputus di tengah jawaban: {e}")),
                Err(_) => return Err(format!("Server {host} berhenti mengirim data selama 120 detik; sambungan diputus.")),
            },
            _ = wait_abort(abort) => return Err(ABORTED.to_string()),
        };
        match chunk {
            Some(b) => {
                buf.extend_from_slice(&b);
                while let Some(i) = buf.iter().position(|&c| c == b'\n') {
                    let line: Vec<u8> = buf.drain(..=i).collect();
                    handle_line(&String::from_utf8_lossy(&line), &host, &mut finish, &mut usage, on)?;
                }
            }
            None => {
                if !buf.is_empty() {
                    handle_line(&String::from_utf8_lossy(&buf), &host, &mut finish, &mut usage, on)?;
                }
                break;
            }
        }
    }
    on(Ev::Done { finish, usage });
    Ok(())
}
