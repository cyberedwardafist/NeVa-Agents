//! Klien SSE untuk /v1/chat/completions (kompatibel OpenAI: llama-server, Ollama, API online) — port dari `engine/stream.js`.
//! Fase ini: teks + penalaran. Tool-calling (tools/tool_calls) menyusul di fase agen.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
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
    /// Argumen alat masih ditulis model (belum lengkap), untuk ditampilkan sebagai kemajuan.
    ToolDraft { index: usize, name: String, args: String },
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
            format!("Terlalu banyak permintaan ke {host} (429); sudah dicoba ulang beberapa kali. Tunggu sebentar lalu coba lagi.")
        }
    } else if status == 413 || (status == 400 && ["context", "too long", "too many tokens", "maximum", "token limit", "max_tokens"].iter().any(|k| lc.contains(k))) {
        // Ollama/llama.cpp: "request (N tokens) exceeds the available context size (M tokens)"
        let nums = Regex::new(r"(?i)request \((\d+) tokens?\) exceeds the available context size \((\d+) tokens?\)").unwrap();
        if let Some(c) = nums.captures(&detail) {
            let need: u64 = c[1].parse().unwrap_or(0);
            let have: u64 = c[2].parse().unwrap_or(0);
            let saran = ((need as f64 * 1.3) / 1024.0).ceil() as u64 * 1024;
            format!("Percakapan terlalu panjang untuk model ini ({status}): permintaan {need} token, tetapi konteks model hanya {have} token. Naikkan ukuran konteks di Model → Atur (disarankan ≥ {saran}), atau aktifkan mode prompt ringan di Pengaturan, atau mulai percakapan baru.")
        } else {
            format!("Percakapan terlalu panjang untuk model ini ({status}). Mulai percakapan baru, naikkan ukuran konteks di Model → Atur, atau aktifkan mode prompt ringan di Pengaturan.")
        }
    } else if status == 400 && (lc.contains("tool") || lc.contains("function")) {
        format!("Model ini tampaknya tidak mendukung pemanggilan alat / tool calling ({status}).")
    } else if status >= 500 {
        format!("Server {host} sedang bermasalah ({status}); sudah dicoba ulang beberapa kali.")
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
            let before = c.args.len();
            if let Some(a) = tc["function"]["arguments"].as_str() {
                c.args.push_str(a);
            }
            if !c.name.is_empty() && (tc["function"]["name"].is_string() || before / 200 != c.args.len() / 200) {
                on(Ev::ToolDraft { index: idx, name: c.name.clone(), args: c.args.clone() });
            }
        }
    }
    if let Some(f) = ch["finish_reason"].as_str() {
        *finish = Some(f.to_string());
    }
    Ok(())
}

const RETRY_STATUS: [u16; 8] = [408, 425, 429, 500, 502, 503, 504, 529];

/// Alamat dasar yang menolak `stream_options`: tidak dipakai lagi untuk alamat itu.
fn no_usage() -> &'static Mutex<HashSet<String>> {
    static S: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(HashSet::new()))
}

fn is_loopback(u: &str) -> bool {
    let h = host_of(u);
    let name = if let Some(rest) = h.strip_prefix('[') { rest.split(']').next().unwrap_or("").to_string() } else { h.split(':').next().unwrap_or("").to_string() };
    name == "localhost" || name == "::1" || name.starts_with("127.")
}

fn backoff(n: u32) -> Duration {
    let base = (1000u64 << (n.saturating_sub(1)).min(3)).min(8000);
    Duration::from_millis(base + rand::random::<u64>() % 300)
}

/// `Retry-After` (detik atau tanggal HTTP), dibatasi 30 detik.
fn retry_after(h: &reqwest::header::HeaderMap) -> Option<Duration> {
    let v = h.get("retry-after")?.to_str().ok()?.trim().to_string();
    if let Ok(sec) = v.parse::<f64>() {
        return Some(Duration::from_millis((sec.max(0.0) * 1000.0).min(30_000.0) as u64));
    }
    let d = chrono::DateTime::parse_from_rfc2822(&v).ok()?;
    let ms = (d.timestamp_millis() - chrono::Utc::now().timestamp_millis()).clamp(0, 30_000);
    Some(Duration::from_millis(ms as u64))
}

async fn wait_abortable(d: Duration, abort: &mut watch::Receiver<bool>) -> Result<(), String> {
    tokio::select! {
        _ = tokio::time::sleep(d) => Ok(()),
        _ = wait_abort(abort) => Err(ABORTED.to_string()),
    }
}

/// Pengaturan klien. `retries: None` = 0 untuk mesin lokal (127.0.0.1/localhost), 3 untuk server online.
#[derive(Clone, Copy)]
pub struct StreamOpts {
    pub retries: Option<u32>,
    pub first_byte: Duration,
    pub idle: Duration,
}

impl Default for StreamOpts {
    fn default() -> Self {
        StreamOpts { retries: None, first_byte: Duration::from_secs(120), idle: Duration::from_secs(120) }
    }
}

impl StreamOpts {
    /// Batas waktu menurut jenis server.
    /// - Mesin lokal (Ollama/llama-server): byte pertama baru keluar setelah model selesai dimuat DAN seluruh prompt
    ///   selesai diproses (prefill). Model besar dengan riwayat agen yang panjang gampang melewati 2 menit, jadi
    ///   dikasih napas panjang; tombol berhenti tetap bisa dipakai kapan saja.
    /// - API online: 3 menit cukup, tapi model penalar bisa diam lama di tengah jawaban, jadi jeda antar-data dilonggarkan.
    pub fn for_target(base_url: &str) -> Self {
        if is_loopback(base_url) {
            StreamOpts { retries: None, first_byte: Duration::from_secs(1800), idle: Duration::from_secs(900) }
        } else {
            StreamOpts { retries: None, first_byte: Duration::from_secs(180), idle: Duration::from_secs(300) }
        }
    }
}

pub async fn chat_stream(
    t: &Target,
    messages: &[Value],
    tools: &Value,
    temperature: f64,
    abort: &mut watch::Receiver<bool>,
    on: &mut (dyn FnMut(Ev) + Send),
) -> Result<(), String> {
    chat_stream_opts(t, messages, tools, temperature, abort, on, StreamOpts::for_target(&t.base_url)).await
}

/// Tahan banting untuk API online: batas waktu, ulang otomatis (429/5xx/jaringan) dengan jeda bertahap dan `Retry-After`,
/// cadangan tanpa `stream_options`, dan pesan galat yang bisa dimengerti.
pub async fn chat_stream_opts(
    t: &Target,
    messages: &[Value],
    tools: &Value,
    temperature: f64,
    abort: &mut watch::Receiver<bool>,
    on: &mut (dyn FnMut(Ev) + Send),
    o: StreamOpts,
) -> Result<(), String> {
    // TCP keepalive menjaga sambungan lewat NAT/proxy/ISP yang memutus koneksi "diam"; connect_timeout supaya
    // alamat yang mati tidak menggantung sampai batas byte pertama.
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(20))
        .tcp_keepalive(Duration::from_secs(30))
        .build()
        .unwrap_or_else(|_| reqwest::Client::new());
    let host = host_of(&t.base_url);
    let local = is_loopback(&t.base_url);
    let max_retries = o.retries.unwrap_or(if is_loopback(&t.base_url) { 0 } else { 3 });
    let mut with_usage = !no_usage().lock().unwrap().contains(&t.base_url);
    let opts_re = Regex::new(r"(?i)stream_options|include_usage|unknown (parameter|field|argument)|unrecognized|extra inputs|additional properties").unwrap();
    let quota_re = Regex::new(r"(?i)quota|billing|credit|insufficient|balance|exceeded your current").unwrap();
    // Sambungan putus / macet SEBELUM ada satu pun keluaran sampai ke pengguna aman diulang (belum ada yang terduplikasi).
    // Kalau sudah ada teks yang tampil, mengulang akan menggandakan jawaban, jadi galat langsung dilaporkan.
    let max_stream_retries: u32 = o.retries.map(|n| n.min(2)).unwrap_or(if local { 0 } else { 2 });
    let mut stream_retries: u32 = 0;
    let emitted = AtomicBool::new(false);

    'again: loop {
    let mut attempt: u32 = 0;

    let resp = loop {
        if *abort.borrow() {
            return Err(ABORTED.to_string());
        }
        let mut body = json!({ "model": t.api_model, "messages": messages, "stream": true, "temperature": temperature });
        if with_usage {
            body["stream_options"] = json!({ "include_usage": true });
        }
        if tools.as_array().map(|a| !a.is_empty()).unwrap_or(false) {
            body["tools"] = tools.clone();
            body["tool_choice"] = json!("auto");
        }
        let mut rb = client.post(format!("{}/chat/completions", t.base_url)).json(&body);
        if let Some(b) = &t.bearer {
            rb = rb.bearer_auth(b);
        }
        let sent = tokio::select! {
            r = tokio::time::timeout(o.first_byte, rb.send()) => r,
            _ = wait_abort(abort) => return Err(ABORTED.to_string()),
        };
        let r = match sent {
            Ok(Ok(r)) => r,
            other => {
                let timed_out = other.is_err();
                if attempt < max_retries {
                    attempt += 1;
                    wait_abortable(backoff(attempt), abort).await?;
                    continue;
                }
                return Err(match other {
                    Err(_) if local => format!("Server {host} tidak menjawab dalam {} detik. Model lokal kemungkinan masih dimuat atau memproses prompt yang sangat panjang (riwayat chat + hasil tool menumpuk). Coba chat baru, kecilkan konteks, atau pakai model yang lebih kecil.", o.first_byte.as_secs()),
                    Err(_) => format!("Server {host} tidak menjawab dalam {} detik.", o.first_byte.as_secs()),
                    Ok(Err(e)) if !timed_out => format!("Tidak bisa menghubungi {host}: {e}"),
                    _ => format!("Tidak bisa menghubungi {host}."),
                });
            }
        };
        if r.status().is_success() {
            break r;
        }
        let status = r.status().as_u16();
        let wait = retry_after(r.headers());
        let text: String = r.text().await.unwrap_or_default().chars().take(1500).collect();
        // Sebagian penyedia menolak stream_options: ulangi tanpa itu (dan ingat untuk alamat ini).
        if status == 400 && with_usage && opts_re.is_match(&text) {
            with_usage = false;
            no_usage().lock().unwrap().insert(t.base_url.clone());
            continue;
        }
        if RETRY_STATUS.contains(&status) && attempt < max_retries && !(status == 429 && quota_re.is_match(&text)) {
            attempt += 1;
            wait_abortable(wait.unwrap_or_else(|| backoff(attempt)), abort).await?;
            continue;
        }
        return Err(describe_http_error(status, &text, &host));
    };

    let mut resp = resp;
    let mut buf: Vec<u8> = Vec::new();
    let mut finish: Option<String> = None;
    let mut usage = Value::Null;
    let mut calls: Vec<RawCall> = Vec::new();
    let mut emit = |ev: Ev| {
        emitted.store(true, Ordering::Relaxed);
        on(ev)
    };
    loop {
        let got: Result<Option<_>, String> = tokio::select! {
            c = tokio::time::timeout(o.idle, resp.chunk()) => match c {
                Ok(Ok(v)) => Ok(v),
                Ok(Err(e)) => Err(format!("Koneksi ke {host} terputus di tengah jawaban: {e}")),
                Err(_) => Err(format!("Server {host} berhenti mengirim data selama {} detik; sambungan diputus.", o.idle.as_secs())),
            },
            _ = wait_abort(abort) => return Err(ABORTED.to_string()),
        };
        let chunk = match got {
            Ok(c) => c,
            Err(msg) => {
                if !emitted.load(Ordering::Relaxed) && stream_retries < max_stream_retries {
                    stream_retries += 1;
                    wait_abortable(backoff(stream_retries), abort).await?;
                    continue 'again;
                }
                return Err(msg);
            }
        };
        match chunk {
            Some(b) => {
                buf.extend_from_slice(&b);
                while let Some(i) = buf.iter().position(|&c| c == b'\n') {
                    let line: Vec<u8> = buf.drain(..=i).collect();
                    handle_line(&String::from_utf8_lossy(&line), &host, &mut finish, &mut usage, &mut calls, &mut emit)?;
                }
            }
            None => {
                if !buf.is_empty() {
                    handle_line(&String::from_utf8_lossy(&buf), &host, &mut finish, &mut usage, &mut calls, &mut emit)?;
                }
                break;
            }
        }
    }
    let done: Vec<RawCall> = calls.into_iter().filter(|c| !c.name.is_empty()).collect();
    if !done.is_empty() {
        emit(Ev::ToolCalls(done));
    }
    emit(Ev::Done { finish, usage });
    return Ok(());
    }
}

#[cfg(test)]
mod tests {
    //! Port dari `tests/api-engine.test.js` (klien stream): server tiruan = server axum kecil di sini.
    use std::convert::Infallible;
    use std::future::Future;
    use std::pin::Pin;
    use std::sync::{Arc, Mutex};

    use axum::body::{Body, Bytes};
    use axum::http::{header, HeaderMap, StatusCode};
    use axum::response::{IntoResponse, Response};
    use axum::Router;
    use futures_util::StreamExt;

    use super::*;

    type H = Arc<dyn Fn(usize, Value) -> Pin<Box<dyn Future<Output = Response> + Send>> + Send + Sync>;
    type Reqs = Arc<Mutex<Vec<(HeaderMap, Value)>>>;

    fn h<F, Fut>(f: F) -> H
    where
        F: Fn(usize, Value) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Response> + Send + 'static,
    {
        Arc::new(move |n, v| Box::pin(f(n, v)))
    }

    async fn fake(handler: H) -> (String, Reqs) {
        let reqs: Reqs = Arc::new(Mutex::new(Vec::new()));
        let r2 = reqs.clone();
        let app = Router::new().fallback(move |headers: HeaderMap, body: Bytes| {
            let handler = handler.clone();
            let r2 = r2.clone();
            async move {
                let v: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
                let n = {
                    let mut g = r2.lock().unwrap();
                    g.push((headers, v.clone()));
                    g.len()
                };
                handler(n, v).await
            }
        });
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(async move {
            let _ = axum::serve(l, app).await;
        });
        (format!("http://127.0.0.1:{port}/v1"), reqs)
    }

    fn sse(parts: &[Value]) -> Response {
        let mut body = String::new();
        for p in parts {
            body.push_str(&format!("data: {p}\n\n"));
        }
        body.push_str("data: [DONE]\n\n");
        ([(header::CONTENT_TYPE, "text/event-stream")], body).into_response()
    }

    fn ok_stream() -> Response {
        sse(&[
            json!({ "choices": [{ "delta": { "content": "Ha" } }] }),
            json!({ "choices": [{ "delta": { "content": "lo" } }] }),
            json!({ "choices": [{ "delta": {}, "finish_reason": "stop" }], "usage": { "prompt_tokens": 5, "completion_tokens": 2 } }),
        ])
    }

    fn jerr(status: u16, body: Value) -> Response {
        (StatusCode::from_u16(status).unwrap(), [(header::CONTENT_TYPE, "application/json")], body.to_string()).into_response()
    }

    fn opts(retries: Option<u32>) -> StreamOpts {
        StreamOpts { retries, first_byte: Duration::from_secs(5), idle: Duration::from_secs(5) }
    }

    async fn go(url: &str, o: StreamOpts) -> (Result<(), String>, String, Value, Vec<RawCall>) {
        let (_tx, mut rx) = watch::channel(false);
        let t = Target { base_url: url.into(), api_model: "m".into(), bearer: Some("k".into()) };
        let mut text = String::new();
        let mut usage = Value::Null;
        let mut calls: Vec<RawCall> = Vec::new();
        let r = {
            let mut on = |e: Ev| match e {
                Ev::Text(d) => text.push_str(&d),
                Ev::Done { usage: u, .. } => usage = u,
                Ev::ToolCalls(c) => calls = c,
                _ => {}
            };
            chat_stream_opts(&t, &[json!({ "role": "user", "content": "hai" })], &json!([]), 0.6, &mut rx, &mut on, o).await
        };
        (r, text, usage, calls)
    }

    #[tokio::test]
    async fn teks_penggunaan_token_dan_header_kunci() {
        let (url, reqs) = fake(h(|_, _| async { ok_stream() })).await;
        let (r, text, usage, _) = go(&url, opts(None)).await;
        assert!(r.is_ok(), "{r:?}");
        assert_eq!(text, "Halo");
        assert_eq!(usage["completion_tokens"], 2);
        let g = reqs.lock().unwrap();
        assert_eq!(g[0].0.get("authorization").unwrap(), "Bearer k");
        assert_eq!(g[0].1["stream_options"]["include_usage"], true);
    }

    #[tokio::test]
    async fn tool_call_terakit_dari_potongan() {
        let (url, _) = fake(h(|_, _| async {
            sse(&[
                json!({ "choices": [{ "delta": { "tool_calls": [{ "index": 0, "id": "c1", "function": { "name": "read_", "arguments": "{\"pa" } }] } }] }),
                json!({ "choices": [{ "delta": { "tool_calls": [{ "index": 0, "function": { "name": "file", "arguments": "th\":\"a\"}" } }] } }] }),
                json!({ "choices": [{ "delta": {}, "finish_reason": "tool_calls" }] }),
            ])
        }))
        .await;
        let (r, _, _, calls) = go(&url, opts(None)).await;
        assert!(r.is_ok());
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].name, "read_file");
        assert_eq!(calls[0].args, "{\"path\":\"a\"}");
    }

    #[tokio::test]
    async fn putus_sebelum_ada_jawaban_diulang_otomatis() {
        let (url, reqs) = fake(h(|n, _| async move {
            if n == 1 {
                // header terkirim, lalu sambungan putus sebelum satu data pun
                let s = futures_util::stream::iter(vec![Err::<Bytes, std::io::Error>(std::io::Error::new(std::io::ErrorKind::ConnectionReset, "reset"))]);
                Response::builder().status(200).header(header::CONTENT_TYPE, "text/event-stream").body(Body::from_stream(s)).unwrap()
            } else {
                ok_stream()
            }
        }))
        .await;
        let (r, text, ..) = go(&url, opts(Some(2))).await;
        assert!(r.is_ok(), "{r:?}");
        assert_eq!(text, "Halo");
        assert_eq!(reqs.lock().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn status_401_jelas_dan_tidak_diulang() {
        let (url, reqs) = fake(h(|_, _| async { jerr(401, json!({ "error": { "message": "Incorrect API key" } })) })).await;
        let (r, ..) = go(&url, opts(Some(3))).await;
        let e = r.unwrap_err();
        assert!(e.contains("Kunci API ditolak") && e.contains("127.0.0.1") && e.contains("Incorrect API key"), "{e}");
        assert_eq!(reqs.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn status_429_diulang_hormati_retry_after_lalu_berhasil() {
        let (url, reqs) = fake(h(|n, _| async move {
            if n == 1 {
                let mut r = jerr(429, json!({ "error": { "message": "slow down" } }));
                r.headers_mut().insert("retry-after", "0".parse().unwrap());
                r
            } else {
                ok_stream()
            }
        }))
        .await;
        let t0 = std::time::Instant::now();
        let (r, text, ..) = go(&url, opts(Some(3))).await;
        assert!(r.is_ok(), "{r:?}");
        assert_eq!(text, "Halo");
        assert_eq!(reqs.lock().unwrap().len(), 2);
        assert!(t0.elapsed() < Duration::from_millis(900), "Retry-After: 0 harus menang atas jeda bertahap");
    }

    #[tokio::test]
    async fn status_429_kuota_habis_tidak_diulang() {
        let (url, reqs) = fake(h(|_, _| async { jerr(429, json!({ "error": { "message": "You exceeded your current quota" } })) })).await;
        let (r, ..) = go(&url, opts(Some(3))).await;
        assert!(r.unwrap_err().contains("Kuota atau saldo"));
        assert_eq!(reqs.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn status_503_terus_menerus_diulang_sebatas_batas_lalu_gagal() {
        let (url, reqs) = fake(h(|_, _| async { jerr(503, json!({ "error": "down" })) })).await;
        let (r, ..) = go(&url, opts(Some(1))).await;
        assert!(r.unwrap_err().contains("sedang bermasalah (503)"));
        assert_eq!(reqs.lock().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn mesin_lokal_tidak_diulang_secara_bawaan() {
        let (url, reqs) = fake(h(|_, _| async { jerr(503, json!({})) })).await;
        let (r, ..) = go(&url, opts(None)).await;
        assert!(r.is_err());
        assert_eq!(reqs.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn stream_options_ditolak_diulang_tanpa_itu_dan_diingat() {
        let (url, reqs) = fake(h(|_, v| async move {
            if v.get("stream_options").is_some() {
                jerr(400, json!({ "error": { "message": "Unknown parameter: stream_options" } }))
            } else {
                ok_stream()
            }
        }))
        .await;
        let (r, text, ..) = go(&url, opts(None)).await;
        assert!(r.is_ok(), "{r:?}");
        assert_eq!(text, "Halo");
        assert_eq!(reqs.lock().unwrap().len(), 2);
        let (r2, ..) = go(&url, opts(None)).await;
        assert!(r2.is_ok());
        let g = reqs.lock().unwrap();
        assert_eq!(g.len(), 3, "permintaan berikutnya langsung tanpa stream_options");
        assert!(g[2].1.get("stream_options").is_none());
    }

    #[tokio::test]
    async fn batas_waktu_menunggu_jawaban_pertama() {
        let (url, _) = fake(h(|_, _| async {
            tokio::time::sleep(Duration::from_secs(3)).await;
            ok_stream()
        }))
        .await;
        let o = StreamOpts { retries: Some(0), first_byte: Duration::from_millis(300), idle: Duration::from_secs(5) };
        let (r, ..) = go(&url, o).await;
        assert!(r.unwrap_err().contains("tidak menjawab"));
    }

    #[tokio::test]
    async fn aliran_macet_diputus_teks_yang_sudah_datang_tetap_sampai() {
        let (url, _) = fake(h(|_, _| async {
            let first = Bytes::from(format!("data: {}\n\n", json!({ "choices": [{ "delta": { "content": "Sebagian" } }] })));
            let s = futures_util::stream::iter(vec![Ok::<Bytes, Infallible>(first)]).chain(futures_util::stream::pending());
            ([(header::CONTENT_TYPE, "text/event-stream")], Body::from_stream(s)).into_response()
        }))
        .await;
        let o = StreamOpts { retries: Some(0), first_byte: Duration::from_secs(5), idle: Duration::from_millis(300) };
        let (r, text, ..) = go(&url, o).await;
        assert!(r.unwrap_err().contains("berhenti mengirim data"));
        assert_eq!(text, "Sebagian");
    }

    #[tokio::test]
    async fn pembatalan_saat_menunggu_ulang_berhenti_cepat() {
        let (url, _) = fake(h(|_, _| async { jerr(503, json!({})) })).await;
        let (tx, mut rx) = watch::channel(false);
        let t = Target { base_url: url, api_model: "m".into(), bearer: None };
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(200)).await;
            let _ = tx.send(true);
        });
        let mut on = |_: Ev| {};
        let t0 = std::time::Instant::now();
        let r = chat_stream_opts(&t, &[json!({ "role": "user", "content": "hai" })], &json!([]), 0.6, &mut rx, &mut on, opts(Some(3))).await;
        assert_eq!(r.unwrap_err(), ABORTED);
        assert!(t0.elapsed() < Duration::from_secs(2));
    }

    #[tokio::test]
    async fn galat_dari_server_di_tengah_aliran_diteruskan() {
        let (url, _) = fake(h(|_, _| async { sse(&[json!({ "choices": [{ "delta": { "content": "x" } }] }), json!({ "error": { "message": "kapasitas penuh" } })]) })).await;
        let (r, ..) = go(&url, opts(None)).await;
        assert!(r.unwrap_err().contains("kapasitas penuh"));
    }

    #[test]
    fn describe_http_error_konteks_panjang_dan_tool_tak_didukung() {
        let a = describe_http_error(400, r#"{"error":{"message":"maximum context length exceeded"}}"#, "h");
        assert!(a.contains("terlalu panjang"), "{a}");
        let n = describe_http_error(400, r#"{"error":{"message":"request (17661 tokens) exceeds the available context size (4096 tokens), try increasing it"}}"#, "h");
        assert!(n.contains("17661") && n.contains("4096") && n.contains("Naikkan"), "{n}");
        assert!(!n.contains("kecilkan"), "{n}");
        let b = describe_http_error(400, r#"{"error":{"message":"tools are not supported"}}"#, "h");
        assert!(b.contains("tool calling"), "{b}");
        assert!(describe_http_error(500, "", "h").contains("sudah dicoba ulang"));
    }

    #[test]
    fn loopback_dan_retry_after() {
        assert!(is_loopback("http://127.0.0.1:8080/v1"));
        assert!(is_loopback("http://localhost:11434/v1"));
        assert!(is_loopback("http://[::1]:1234/v1"));
        assert!(!is_loopback("https://api.openai.com/v1"));
        let mut hm = reqwest::header::HeaderMap::new();
        hm.insert("retry-after", "7".parse().unwrap());
        assert_eq!(retry_after(&hm), Some(Duration::from_secs(7)));
        hm.insert("retry-after", "999".parse().unwrap());
        assert_eq!(retry_after(&hm), Some(Duration::from_secs(30)));
    }
}
