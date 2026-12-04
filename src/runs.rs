//! Manajer "run": jawaban berjalan di server (tetap jalan walau jendela ditutup); UI berlangganan lewat SSE dengan replay.
//! Port dari `server/agent/runs.js` (fase ini tanpa persetujuan tool).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::http::StatusCode;
use serde_json::{json, Value};
use tokio::sync::{broadcast, watch};

use crate::agent;
use crate::chatstream::ABORTED;
use crate::engine::{self, Target};
use crate::error::ApiError;
use crate::home::s;
use crate::models::via_of;
use crate::server::AppState;
use crate::store::{get_chat, save, uid, now_ms};
use crate::registry;

struct RunInner {
    state: String,
    seq: u64,
    events: Vec<Value>,
}

pub struct Run {
    pub id: String,
    pub chat_id: String,
    inner: Mutex<RunInner>,
    tx: broadcast::Sender<Value>,
    abort: watch::Sender<bool>,
}

impl Run {
    pub fn push(&self, mut ev: Value) {
        let mut g = self.inner.lock().unwrap();
        g.seq += 1;
        ev["seq"] = json!(g.seq);
        g.events.push(ev.clone());
        if g.events.len() > 4000 {
            let n = g.events.len() - 3000;
            g.events.drain(..n);
        }
        let _ = self.tx.send(ev); // dikirim saat mengunci supaya urutan replay + langsung konsisten
    }

    pub fn state(&self) -> String {
        self.inner.lock().unwrap().state.clone()
    }

    pub fn seq(&self) -> u64 {
        self.inner.lock().unwrap().seq
    }

    fn set_state(&self, st: &str) {
        self.inner.lock().unwrap().state = st.to_string();
    }

    /// (kejadian yang terlewat setelah `last`, penerima langsung). Tanpa celah dan tanpa duplikat.
    pub fn subscribe(&self, last: u64) -> (Vec<Value>, broadcast::Receiver<Value>) {
        let g = self.inner.lock().unwrap();
        let rx = self.tx.subscribe();
        let replay = g.events.iter().filter(|e| e["seq"].as_u64().unwrap_or(0) > last).cloned().collect();
        (replay, rx)
    }
}

#[derive(Default)]
pub struct Runs {
    map: Mutex<HashMap<String, Arc<Run>>>,
}

impl Runs {
    pub fn get(&self, chat_id: &str) -> Option<Arc<Run>> {
        self.map.lock().unwrap().get(chat_id).cloned()
    }

    pub fn active(&self) -> Vec<Value> {
        self.map
            .lock()
            .unwrap()
            .values()
            .filter(|r| r.state() != "finished")
            .map(|r| json!({ "chatId": r.chat_id, "state": r.state() }))
            .collect()
    }

    pub fn stop(&self, chat_id: &str) -> bool {
        match self.get(chat_id) {
            Some(r) if r.state() != "finished" => {
                let _ = r.abort.send(true);
                true
            }
            _ => false,
        }
    }
}

#[derive(Default)]
pub struct StartArgs {
    pub text: Option<String>,
    pub model_id: Option<String>,
    pub cwd: Option<String>,
    pub mode: Option<String>,
}

pub fn pick_model(app: &AppState, chat: &Value, wanted: Option<&str>) -> Option<Value> {
    let dir = app.store.dir("models")?;
    let settings = app.store.load_settings();
    let by = |id: Option<&str>| id.and_then(|i| registry::get(&dir, i));
    by(wanted)
        .or_else(|| by(chat["modelId"].as_str()))
        .or_else(|| by(settings["activeModel"].as_str()))
        .or_else(|| registry::list(&dir).into_iter().next())
}

pub fn start_run(app: &AppState, chat_id: &str, args: StartArgs) -> Result<Value, ApiError> {
    let dir = app.store.dir("chats").ok_or_else(|| ApiError::bad("Pilih lokasi penyimpanan dulu."))?;
    let mut chat = get_chat(&dir, chat_id).ok_or_else(|| ApiError::bad("Percakapan tidak ditemukan.").with_code("NO_CHAT"))?;
    if let Some(r) = app.runs.get(chat_id) {
        if r.state() != "finished" {
            return Err(ApiError::bad("Percakapan ini sedang dijawab.").with_code("BUSY"));
        }
    }
    let model = pick_model(app, &chat, args.model_id.as_deref())
        .ok_or_else(|| ApiError::new(StatusCode::CONFLICT, "Belum ada model lokal terpasang.").with_code("NO_MODEL"))?;
    if let Some(c) = args.cwd.as_deref().filter(|c| !c.is_empty()) {
        chat["cwd"] = json!(c);
    }
    if args.model_id.is_some() {
        chat["modelId"] = model["id"].clone();
    }
    let mode = match args.mode.as_deref() {
        Some(m @ ("chat" | "voice" | "live" | "standby")) => m.to_string(),
        _ => "chat".to_string(),
    };
    let text = args.text.unwrap_or_default();
    if !text.trim().is_empty() {
        if let Some(a) = chat["messages"].as_array_mut() {
            a.push(json!({ "id": uid("m_"), "role": "user", "content": text, "ts": now_ms() }));
        }
        if chat["title"].as_str() == Some("Percakapan baru") {
            let t: String = text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(56).collect();
            if !t.is_empty() {
                chat["title"] = json!(t);
            }
        }
    }
    chat["pending"] = Value::Null;
    save(&dir, &mut chat)?;

    let (tx, _) = broadcast::channel(1024);
    let (abort, _) = watch::channel(false);
    let run = Arc::new(Run {
        id: uid("r_"),
        chat_id: chat_id.to_string(),
        inner: Mutex::new(RunInner { state: "running".into(), seq: 0, events: vec![] }),
        tx,
        abort,
    });
    app.runs.map.lock().unwrap().insert(chat_id.to_string(), run.clone());
    run.push(json!({ "type": "run_start", "model": model["id"] }));
    let out = json!({ "runId": run.id, "modelId": model["id"] });
    tokio::spawn(execute(app.clone(), run, chat, model, mode));
    Ok(out)
}

/// Siapkan mesin untuk model -> alamat dasar API.
async fn prepare(app: &AppState, model: &Value, run: &Run) -> Result<Target, String> {
    let settings = app.store.load_settings();
    let source = model["source"].as_str().unwrap_or("local");
    // CATATAN: gerbang keamanan alamat/kunci API (safety.js) belum dipindah (fase 6).
    if source == "openai" {
        app.llama.stop().await;
        let base = model["baseUrl"].as_str().filter(|b| !b.is_empty()).or_else(|| settings["engine"]["openaiUrl"].as_str()).unwrap_or("");
        let base = base.trim_end_matches('/').to_string();
        if base.is_empty() {
            return Err("Alamat API untuk model ini belum diisi. Buka Model → Atur.".into());
        }
        let key = model["apiKey"].as_str().filter(|k| !k.is_empty()).or_else(|| settings["engine"]["openaiKey"].as_str()).filter(|k| !k.is_empty());
        return Ok(Target {
            base_url: base,
            api_model: model["apiName"].as_str().or_else(|| model["id"].as_str()).unwrap_or("").to_string(),
            bearer: key.map(String::from),
        });
    }
    if via_of(model, &settings) == "ollama" {
        if source != "ollama" {
            return Err("Menjalankan model berkas lokal lewat Ollama belum didukung di versi Rust (fase 3). Pilih mesin llama.cpp di Model → Atur.".into());
        }
        app.llama.stop().await;
        let url = settings["engine"]["ollamaUrl"].as_str().unwrap_or("http://127.0.0.1:11434").trim_end_matches('/').to_string();
        return Ok(Target { base_url: format!("{url}/v1"), api_model: model["apiName"].as_str().unwrap_or("").to_string(), bearer: None });
    }
    let loc = app.store.locations();
    let bin = engine::find_binary(&settings, &loc.app_root, loc.dir("engine").as_deref());
    let stage = |t: &str| run.push(json!({ "type": "status", "text": t }));
    app.llama.ensure(model, &settings, bin, &stage).await
}

async fn execute(app: AppState, run: Arc<Run>, mut chat: Value, model: Value, mode: String) {
    let chats_dir = app.store.dir("chats").unwrap_or_default();
    let mut outcome = "done".to_string();
    let mut error: Option<String> = None;

    run.push(json!({ "type": "status", "text": "Menyiapkan model…" }));
    match prepare(&app, &model, &run).await {
        Err(e) => {
            outcome = "error".into();
            error = Some(if e == engine::MISSING {
                "Mesin llama.cpp tidak ditemukan. Pasang ulang NeVa Agents (mesin ikut terbundel), atau isi lokasi llama-server di Pengaturan → Mesin.".to_string()
            } else {
                e
            });
        }
        Ok(target) => {
            run.push(json!({ "type": "status", "text": Value::Null }));
            let settings = app.store.load_settings();
            let loc = app.store.locations();
            let home = loc.root.as_ref().map(|r| s(r)).unwrap_or_default();
            let vault = loc.dir("vault").map(|v| s(&v)).unwrap_or_default();
            let default_cwd = settings["workspaces"][0].as_str().unwrap_or("").to_string();
            let user_prompt = settings["systemPrompt"].as_str().unwrap_or("").to_string();
            let rx = run.abort.subscribe();
            match agent::run_agent(&run, &chats_dir, &mut chat, &model, &target, &mode, rx, &home, &vault, &user_prompt, &default_cwd).await {
                Ok(o) => outcome = o.to_string(),
                Err(e) => {
                    outcome = if e == ABORTED { "aborted".into() } else { "error".into() };
                    error = Some(e);
                }
            }
        }
    }

    let _ = save(&chats_dir, &mut chat);
    run.set_state("finished");
    run.push(json!({ "type": "done", "outcome": outcome, "error": error }));

    // Bersihkan dari daftar setelah semua pelanggan sempat membaca akhir aliran.
    let chat_id = run.chat_id.clone();
    let app2 = app.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(60)).await;
        let mut m = app2.runs.map.lock().unwrap();
        if m.get(&chat_id).map(|r| Arc::ptr_eq(r, &run)).unwrap_or(false) {
            m.remove(&chat_id);
        }
    });
}
