//! Manajer "run": jawaban berjalan di server (tetap jalan walau jendela ditutup); UI berlangganan lewat SSE dengan replay.
//! Port dari `server/agent/runs.js` (fase ini tanpa persetujuan tool).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::http::StatusCode;
use serde_json::{json, Value};
use tokio::sync::{broadcast, oneshot, watch};

use crate::agent;
use crate::chatstream::{wait_abort, ABORTED};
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
    approvals: Mutex<HashMap<String, oneshot::Sender<String>>>,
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

    /// Minta persetujuan pengguna untuk sebuah tool. Mengembalikan "allow" | "always" | "deny".
    pub async fn ask_approval(&self, req: Value, abort: &mut watch::Receiver<bool>) -> String {
        self.ask_kind("approval", req, abort, "deny").await
    }

    /// Minta pengguna memilih skill (kartu pilih skill). Jawaban = larik JSON id skill, mis. `["antislop","docx"]`; `[]` = tanpa skill.
    pub async fn ask_skills(&self, req: Value, abort: &mut watch::Receiver<bool>) -> String {
        self.ask_kind("skill_pick", req, abort, "[]").await
    }

    /// Minta pengguna memilih model gambar/video (atau model chat sendiri). Jawaban = JSON `{"choice":"<id>|chat","remember":bool}`.
    pub async fn ask_media(&self, req: Value, abort: &mut watch::Receiver<bool>) -> String {
        self.ask_kind("media_pick", req, abort, "{}").await
    }

    async fn ask_kind(&self, kind: &str, mut req: Value, abort: &mut watch::Receiver<bool>, fallback: &str) -> String {
        let id = uid("ap_");
        let (tx, rx) = oneshot::channel::<String>();
        self.approvals.lock().unwrap().insert(id.clone(), tx);
        self.set_state("waiting_approval");
        req["type"] = json!(kind);
        req["id"] = json!(id);
        self.push(req);
        let ans = tokio::select! {
            r = rx => r.unwrap_or_else(|_| fallback.to_string()),
            _ = wait_abort(abort) => fallback.to_string(),
        };
        self.approvals.lock().unwrap().remove(&id);
        self.set_state("running");
        ans
    }

    pub fn answer_approval(&self, id: &str, decision: &str) -> bool {
        let tx = self.approvals.lock().unwrap().remove(id);
        match tx {
            Some(t) => t.send(decision.to_string()).is_ok(),
            None => false,
        }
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

    pub fn answer(&self, chat_id: &str, approval_id: &str, decision: &str) -> bool {
        self.get(chat_id).map(|r| r.answer_approval(approval_id, decision)).unwrap_or(false)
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
    /// id skill yang disematkan pengguna lewat menu `/` untuk pesan ini.
    pub skills: Option<Vec<String>>,
    /// Gambar kamera/layar dari mode Live (data URL JPEG/PNG). Hanya yang terbaru yang disimpan dan dibawa ke model.
    pub images: Option<Vec<String>>,
    /// Asal gambar: "camera" atau "screen" (untuk label di pesan; gambarnya sendiri tidak ditampilkan).
    pub source: Option<String>,
}

pub fn pick_model(app: &AppState, chat: &Value, wanted: Option<&str>) -> Option<Value> {
    let dir = app.store.dir("models");
    let settings = app.store.load_settings();
    // Id berawalan "sd_" = model gambar/video dari Model → Tambah model (bukan model obrolan di registry).
    let by = |id: Option<&str>| {
        id.and_then(|i| {
            if i.starts_with("sd_") {
                crate::sdcpp::run_model(&settings, i)
            } else {
                dir.as_ref().and_then(|d| registry::get(d, i))
            }
        })
    };
    by(wanted)
        .or_else(|| by(chat["modelId"].as_str()))
        .or_else(|| by(settings["activeModel"].as_str()))
        .or_else(|| dir.as_ref().and_then(|d| registry::list(d).into_iter().next()))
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
    let text = args.text.clone().unwrap_or_default();
    // Gambar Live: maksimal 8 (rekaman memakai sampai 6), harus data URL gambar dan tidak lebih dari ±3 MB.
    let frames: Vec<Value> = args.images.iter().flatten().filter(|u| u.starts_with("data:image/") && u.len() <= 3_000_000).take(8).map(|u| json!(u)).collect();
    // Daftar tugas yang sudah selesai semua tidak dibawa ke pesan berikutnya; yang belum selesai tetap tampil.
    let tasks_done = !text.trim().is_empty()
        && chat["tasks"].as_array().is_some_and(|t| !t.is_empty() && t.iter().all(|x| x["status"] == "completed"));
    if tasks_done {
        chat["tasks"] = json!([]);
    }
    // Tugas yang terhenti (galat/dibatalkan/belum selesai) hanya dilanjutkan bila pengguna memintanya; pesan lain tidak ikut membawanya.
    let mut tasks_event: Option<Value> = tasks_done.then(|| json!([]));
    if !text.trim().is_empty() {
        if crate::taskpark::is_continue(&text) {
            if crate::taskpark::restore(&mut chat) {
                tasks_event = Some(chat["tasks"].clone());
            }
        } else if crate::taskpark::park(&mut chat) {
            tasks_event = Some(json!([]));
        }
    }
    // Skill yang disematkan: hanya yang ada dan aktif; disimpan di pesan ({id, name}) supaya tampil sebagai chip dan ikut terkirim ke model.
    let mut pins: Vec<Value> = Vec::new();
    if let (Some(ids), Some(base)) = (args.skills.as_ref(), app.store.dir("skills")) {
        for i in ids.iter().take(12) {
            if let Some(sk) = crate::skills::get_skill(&base, i) {
                let sid = sk["id"].clone();
                if sk["enabled"].as_bool() == Some(true) && !pins.iter().any(|p| p["id"] == sid) {
                    pins.push(json!({ "id": sid, "name": sk["name"] }));
                }
            }
        }
    }
    if !text.trim().is_empty() {
        if let Some(a) = chat["messages"].as_array_mut() {
            let mut msg = json!({ "id": uid("m_"), "role": "user", "content": text, "ts": now_ms() });
            if !pins.is_empty() {
                msg["skills"] = Value::Array(pins);
            }
            if !frames.is_empty() {
                // Hanya gambar terbaru yang dibawa ke model; yang lama dilepas (pesannya tetap berlabel `seen`) supaya berkas percakapan tidak membengkak.
                for m in a.iter_mut() {
                    if let Some(o) = m.as_object_mut() {
                        if o.remove("images").is_some() {
                            o.entry("seen").or_insert(json!("camera"));
                        }
                    }
                }
                msg["images"] = Value::Array(frames);
                msg["seen"] = json!(match args.source.as_deref() { Some("screen") => "screen", Some("record") => "record", _ => "camera" });
            }
            a.push(msg);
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
        approvals: Mutex::new(HashMap::new()),
    });
    app.runs.map.lock().unwrap().insert(chat_id.to_string(), run.clone());
    run.push(json!({ "type": "run_start", "model": model["id"] }));
    if let Some(t) = tasks_event {
        run.push(json!({ "type": "tasks", "tasks": t }));
    }
    let out = json!({ "runId": run.id, "modelId": model["id"], "vision": crate::agent::model_sees(&model) });
    tokio::spawn(execute(app.clone(), run, chat, model, mode));
    Ok(out)
}

/// Siapkan mesin untuk model -> alamat dasar API.
async fn prepare(app: &AppState, model: &Value, run: &Run) -> Result<Target, String> {
    let stage = |t: &str| run.push(json!({ "type": "status", "text": t }));
    prepare_model(app, model, &stage).await
}

/// Siapkan mesin untuk model (llama.cpp / Ollama / API) -> alamat dasar API. Dipakai juga oleh graphify.
pub async fn prepare_model(app: &AppState, model: &Value, stage: &(dyn Fn(&str) + Sync)) -> Result<Target, String> {
    let settings = app.store.load_settings();
    let source = model["source"].as_str().unwrap_or("local");
    // Gerbang keamanan alamat/kunci API dijalankan saat menyimpan (add-api, PATCH model, PUT /api/settings), bukan di sini (sama dengan Node).
    if source == "openai" {
        if !app.ollama.local_in_use() {
            app.llama.stop().await;
            app.ollama.release(&settings).await;
        }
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
        return app.ollama.prepare(app, model, stage).await;
    }
    app.ollama.release(&settings).await; // pindah ke llama.cpp -> lepas model Ollama
    let loc = app.store.locations();
    let bin = engine::find_binary(&settings, &loc.app_root, loc.dir("engine").as_deref());
    app.llama.ensure(model, &settings, bin, stage).await
}

async fn execute(app: AppState, run: Arc<Run>, mut chat: Value, model: Value, mode: String) {
    let chats_dir = app.store.dir("chats").unwrap_or_default();
    let is_media = model["source"].as_str() == Some("media");
    let prepared = if is_media {
        // Model gambar/video tidak punya server obrolan: tidak ada yang perlu disiapkan. Bebaskan VRAM dari model obrolan
        // supaya sd-cli leluasa memakainya (model obrolan dimuat ulang otomatis pada pesan berikutnya).
        if !app.ollama.local_in_use() {
            let settings = app.store.load_settings();
            app.llama.stop().await;
            app.ollama.release(&settings).await;
        }
        Ok(Target { base_url: String::new(), api_model: String::new(), bearer: None })
    } else {
        run.push(json!({ "type": "status", "text": "Menyiapkan model…" }));
        prepare(&app, &model, &run).await
    };
    let mut distill_target: Option<Target> = None; // untuk ringkasan keputusan otomatis setelah giliran selesai
    let (outcome, error): (String, Option<String>) = match prepared {
        Err(e) => {
            let msg = if e == engine::MISSING {
                "Mesin llama.cpp tidak ditemukan. Pasang ulang NeVa Agents (mesin ikut terbundel), atau isi lokasi llama-server di Pengaturan → Mesin.".to_string()
            } else {
                e
            };
            ("error".to_string(), Some(msg))
        }
        Ok(target) => {
            distill_target = Some(target.clone());
            run.push(json!({ "type": "status", "text": Value::Null }));
            let _busy = app.ollama.busy_guard(!matches!(model["source"].as_str(), Some("openai" | "media")));
            let settings = app.store.load_settings();
            let loc = app.store.locations();
            let home = loc.root.as_ref().map(|r| s(r)).unwrap_or_default();
            let vault = loc.dir("vault").map(|v| s(&v)).unwrap_or_default();
            let default_cwd = settings["workspaces"][0].as_str().unwrap_or("").to_string();
            let rx = run.abort.subscribe();
            // Ruang aman hanya untuk mode chat; tujuannya folder kerja percakapan (atau folder utama).
            let sandbox = if mode == "chat" && settings["permissionMode"].as_str() == Some("sandbox") {
                let target = chat["cwd"].as_str().filter(|c| !c.is_empty()).unwrap_or(&default_cwd).to_string();
                crate::sandbox::Sandbox::new(loc.dir("workspace").as_deref(), &run.chat_id, &target)
            } else {
                None
            };
            let cx = agent::AgentCtx {
                app: &app,
                run: run.clone(),
                chats_dir: &chats_dir,
                model: &model,
                target: &target,
                mode: &mode,
                abort: rx,
                home: &home,
                vault: &vault,
                default_cwd: &default_cwd,
                sandbox: sandbox.clone(),
            };
            match agent::run_agent(cx, &mut chat).await {
                Ok(o) => {
                    // Selesai di ruang aman -> laporan perubahan yang menunggu persetujuan pengguna.
                    if let (Some(sb), "done") = (&sandbox, o) {
                        let prev = chat["review"]["round"].as_u64().unwrap_or(0);
                        if let Some(rv) = crate::sandbox::build_report(sb, prev) {
                            chat["review"] = rv.clone();
                            run.push(json!({ "type": "review", "review": rv }));
                        }
                    }
                    (o.to_string(), None)
                }
                Err(e) if e == ABORTED => ("aborted".to_string(), None),
                Err(e) => ("error".to_string(), Some(e)),
            }
        }
    };

    // Giliran berakhir dengan tugas belum selesai (galat, dihentikan, model berhenti): jangan biarkan berputar selamanya.
    if crate::taskpark::park(&mut chat) {
        run.push(json!({ "type": "tasks", "tasks": [] }));
    }
    let _ = save(&chats_dir, &mut chat);
    if let Some(mem) = app.store.dir("memory") {
        crate::journal::record(&mem, &chat, &outcome, error.as_deref(), model["name"].as_str().unwrap_or("")); // riwayat kerja otomatis (lintas sesi/model)
    }
    crate::server::vault_sync(&app, &chat);
    run.set_state("finished");
    run.push(json!({ "type": "done", "outcome": outcome, "error": error }));
    if let Some(t) = distill_target {
        tokio::spawn(crate::distill::after_run(app.clone(), t, chat.clone(), outcome.clone()));
    }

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
