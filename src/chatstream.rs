//! Klien SSE untuk /v1/chat/completions (kompatibel OpenAI: llama-server, Ollama, API online) — port dari `engine/stream.js`.
//! Fase ini: teks + penalaran. Tool-calling (tools/tool_calls) menyusul di fase agen.

use std::time::Duration;

use regex::Regex;
use serde_json::{json, Value};
use tokio::sync::watch;

use crate::engine::Target;

/// Penanda galat bahwa pengguna membatalkan.
pub const ABORTED: &str = "__ABORTED__";

/// Pemanggilan tool mentah dari model (argumen masih berupa teks JSON).
#[derive(Debug, Clone, Default)]
pub struct RawCall {
    pub id: String,
    pub name: String,
    pub args: String,
}

pub enum Ev {
    Thinking(String),
    Text(String),
    ToolCalls(Vec<RawCall>),
    Done { finish: Option<String>, usage: Value },
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Text,
    Think,
    Tool,
}

fn tags_of(m: Mode) -> &'static [&'static str] {
    match m {
        Mode::Text => &["<think>", "<tool_call>"],
        Mode::Think => &["</think>"],
        Mode::Tool => &["</tool_call>"],
    }
}

/// Memisahkan aliran teks menjadi teks biasa, <think>…</think>, dan <tool_call>…</tool_call>
/// (cadangan bila mesin tidak mengurai tool-call sendiri).
pub struct Splitter {
    mode: Mode,
    buf: String,
    tool_buf: String,
    pub tool_texts: Vec<String>,
}

impl Default for Splitter {
    fn default() -> Self {
        Splitter { mode: Mode::Text, buf: String::new(), tool_buf: String::new(), tool_texts: Vec::new() }
    }
}

impl Splitter {
    fn emit(&mut self, text: String, out: &mut Vec<(bool, String)>) {
        if text.is_empty() {
            return;
        }
        match self.mode {
            Mode::Text => out.push((false, text)),
            Mode::Think => out.push((true, text)),
            Mode::Tool => self.tool_buf.push_str(&text),
        }
    }

    /// Hasil: (apakah_penalaran, teks)
    pub fn push(&mut self, chunk: &str) -> Vec<(bool, String)> {
        self.buf.push_str(chunk);
        let mut out = Vec::new();
        loop {
            let tags = tags_of(self.mode);
            let mut found: Option<(usize, &'static str)> = None;
            for t in tags {
                if let Some(i) = self.buf.find(t) {
                    if found.map(|f| i < f.0).unwrap_or(true) {
                        found = Some((i, *t));
                    }
                }
            }
            if let Some((i, tag)) = found {
                let head = self.buf[..i].to_string();
                self.emit(head, &mut out);
                self.buf = self.buf[i + tag.len()..].to_string();
                match tag {
                    "<think>" => self.mode = Mode::Think,
                    "</think>" => self.mode = Mode::Text,
                    "<tool_call>" => {
                        self.mode = Mode::Tool;
                        self.tool_buf.clear();
                    }
                    _ => {
                        let tb = std::mem::take(&mut self.tool_buf);
                        self.tool_texts.push(tb);
                        self.mode = Mode::Text;
                    }
                }
                continue;
            }
            let mut keep = 0;
            for t in tags {
                for k in (1..t.len()).rev() {
                    if k <= self.buf.len() && self.buf.ends_with(&t[..k]) {
                        keep = keep.max(k);
                        break;
                    }
                }
            }
            let cut = self.buf.len() - keep;
            let head = self.buf[..cut].to_string();
            self.emit(head, &mut out);
            self.buf = self.buf[cut..].to_string();
            break;
        }
        out
    }

    pub fn flush(&mut self) -> Vec<(bool, String)> {
        let mut out = Vec::new();
        let rest = std::mem::take(&mut self.buf);
        self.emit(rest, &mut out);
        if self.mode == Mode::Tool && !self.tool_buf.trim().is_empty() {
            let tb = std::mem::take(&mut self.tool_buf);
            self.tool_texts.push(tb);
        }
        self.mode = Mode::Text;
        out
    }
}

/// Urai teks <tool_call>: {"name":..,"arguments":{..}} atau <function=x><parameter=k>v</parameter></function>.
pub fn parse_tool_text(t: &str) -> Vec<(String, String)> {
    let s = t.trim();
    if let Ok(j) = serde_json::from_str::<Value>(s) {
        let items: Vec<Value> = match j {
            Value::Array(a) => a,
            other => vec![other],
        };
        return items
            .iter()
            .filter(|x| x["name"].as_str().is_some())
            .map(|x| {
                let args = match &x["arguments"] {
                    Value::String(a) => a.clone(),
                    Value::Null => {
                        if x["parameters"].is_null() { "{}".to_string() } else { x["parameters"].to_string() }
                    }
                    other => other.to_string(),
                };
                (x["name"].as_str().unwrap_or("").to_string(), args)
            })
            .collect();
    }
    let f = Regex::new(r"(?s)<function=([\w.-]+)>(.*?)</function>").unwrap();
    if let Some(m) = f.captures(s) {
        let mut args = serde_json::Map::new();
        let p = Regex::new(r"(?s)<parameter=([\w.-]+)>\s*(.*?)\s*</parameter>").unwrap();
        for c in p.captures_iter(&m[2]) {
            let raw = c[2].to_string();
            let v = serde_json::from_str::<Value>(&raw).unwrap_or(Value::String(raw));
            args.insert(c[1].to_string(), v);
        }
        return vec![(m[1].to_string(), Value::Object(args).to_string())];
    }
    vec![]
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

fn handle_line(line: &str, host: &str, finish: &mut Option<String>, usage: &mut Value, calls: &mut Vec<RawCall>, on: &mut (dyn FnMut(Ev) + Send)) -> Result<(), String> {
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
    if let Some(tcs) = d["tool_calls"].as_array() {
        for tc in tcs {
            let idx = tc["index"].as_u64().unwrap_or(0) as usize;
            while calls.len() <= idx {
                calls.push(RawCall::default());
            }
            let c = &mut calls[idx];
            if let Some(id) = tc["id"].as_str().filter(|x| !x.is_empty()) {
                c.id = id.to_string();
            }
            if let Some(n) = tc["function"]["name"].as_str() {
                c.name.push_str(n);
            }
            if let Some(a) = tc["function"]["arguments"].as_str() {
                c.args.push_str(a);
            }
        }
    }
    if let Some(f) = ch["finish_reason"].as_str() {
        *finish = Some(f.to_string());
    }
    Ok(())
}

pub async fn chat_stream(
    t: &Target,
    messages: &[Value],
    tools: &Value,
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
        if tools.as_array().map(|a| !a.is_empty()).unwrap_or(false) {
            body["tools"] = tools.clone();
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
    let mut calls: Vec<RawCall> = Vec::new();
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
                    handle_line(&String::from_utf8_lossy(&line), &host, &mut finish, &mut usage, &mut calls, on)?;
                }
            }
            None => {
                if !buf.is_empty() {
                    handle_line(&String::from_utf8_lossy(&buf), &host, &mut finish, &mut usage, &mut calls, on)?;
                }
                break;
            }
        }
    }
    let done: Vec<RawCall> = calls.into_iter().filter(|c| !c.name.is_empty()).collect();
    if !done.is_empty() {
        on(Ev::ToolCalls(done));
    }
    on(Ev::Done { finish, usage });
    Ok(())
}
