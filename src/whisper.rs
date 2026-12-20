//! whisper.cpp (`whisper-server`) sebagai proses anak yang dikelola NeVa + unduh model GGML.
//! Port dari bagian STT `server/voice/index.js`.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tokio::sync::{watch, Mutex as AMutex};

use crate::config::Store;
use crate::jobs::{JErr, Prog};
use crate::server::AppState;
use crate::voice::{self, find_bin, find_whisper_model, last_lines, need_dir, or, vcfg, WH_SIZES};

struct WProc {
    child: tokio::process::Child,
    port: u16,
    model: PathBuf,
    bin: PathBuf,
}

#[derive(Clone, Default)]
struct Inst {
    state: String,
    size: Option<String>,
    done: u64,
    total: u64,
    error: Option<String>,
}

pub struct Whisper {
    slot: AMutex<Option<WProc>>,
    inst: Arc<Mutex<Inst>>,
    cancel: Mutex<Option<watch::Sender<bool>>>,
}

impl Default for Whisper {
    fn default() -> Self {
        Whisper { slot: AMutex::new(None), inst: Arc::new(Mutex::new(Inst { state: "idle".into(), ..Default::default() })), cancel: Mutex::new(None) }
    }
}

impl Whisper {
    /// Proses whisper-server sedang ada (atau sedang dimulai).
    pub async fn running(&self) -> bool {
        match self.slot.try_lock() {
            Ok(mut g) => match g.as_mut() {
                Some(p) => p.child.try_wait().ok().flatten().is_none(),
                None => false,
            },
            Err(_) => true,
        }
    }

    /// Pastikan whisper-server berjalan dengan model dan biner saat ini; kembalikan port-nya.
    /// Bila gagal start atau tidak siap dalam 2 menit, prosesnya dihentikan (tidak menggantung).
    pub async fn ensure(&self, st: &Store) -> Result<u16, String> {
        let c = vcfg(st);
        let s = &c["stt"];
        let bin = find_bin(st, s["binary"].as_str().unwrap_or(""), "whisper-server");
        let model = find_whisper_model(st, s["model"].as_str().unwrap_or(""));
        let Some(bin) = bin else { return Err("whisper-server tidak ditemukan. Pasang whisper.cpp lalu isi lokasinya di Pengaturan → Suara.".into()) };
        let Some(model) = model else { return Err("Model suara (ggml-*.bin) belum ada. Pasang lewat Pengaturan → Suara.".into()) };

        let mut g = self.slot.lock().await;
        if let Some(p) = g.as_mut() {
            if p.child.try_wait().ok().flatten().is_none() && p.model == model && p.bin == bin {
                return Ok(p.port);
            }
        }
        if let Some(mut old) = g.take() {
            let _ = old.child.kill().await;
        }
        let port = voice::free_port().await.map_err(|e| e.to_string())?;
        let mut cmd = tokio::process::Command::new(&bin);
        cmd.arg("-m").arg(&model).args(["--host", "127.0.0.1", "--port", &port.to_string(), "-l", &or(&s["lang"], "id"), "-nt"]);
        // Pengaturan → Sumber daya: whisper.cpp di CPU bila GPU tidak boleh dipakai suara.
        let rs = st.load_settings();
        if !crate::resources::voice_gpu_allowed(&rs).await {
            cmd.arg("-ng");
        }
        for (k, v) in crate::resources::voice_env(&rs).await {
            cmd.env(k, v);
        }
        let (child, log) = voice::spawn_logged(cmd).map_err(|e| format!("whisper-server tidak bisa dijalankan: {e}"))?;
        let mut proc = WProc { child, port, model, bin };

        let client = voice::local_client();
        let t0 = Instant::now();
        loop {
            if t0.elapsed() > Duration::from_secs(120) {
                let _ = proc.child.kill().await;
                return Err("whisper-server tidak siap dalam 2 menit.".into());
            }
            if let Ok(Some(_)) = proc.child.try_wait() {
                // beri waktu sebentar supaya sisa log terbaca
                tokio::time::sleep(Duration::from_millis(100)).await;
                return Err(format!("whisper-server berhenti: {}", last_lines(&log, 2)));
            }
            if let Ok(r) = client.get(format!("http://127.0.0.1:{port}/")).timeout(Duration::from_millis(1500)).send().await {
                if r.status().as_u16() < 500 {
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        *g = Some(proc);
        Ok(port)
    }

    pub async fn stop(&self) {
        let taken = match tokio::time::timeout(Duration::from_secs(2), self.slot.lock()).await {
            Ok(mut g) => g.take(),
            Err(_) => None, // sedang dimulai: kill_on_drop mematikannya saat aplikasi keluar
        };
        if let Some(mut p) = taken {
            voice::kill_tree(p.child.id());
            let _ = p.child.kill().await;
        }
    }

    // ------------------------------------------------------------ unduh model GGML

    pub fn install_view(&self) -> Value {
        let i = self.inst.lock().unwrap().clone();
        json!({ "state": i.state, "size": i.size, "done": i.done, "total": i.total, "error": i.error })
    }

    pub fn start_model_install(&self, app: &AppState, size: &str) -> Result<Value, String> {
        if !WH_SIZES.iter().any(|(k, _)| *k == size) {
            return Err("Ukuran model tidak dikenal.".into());
        }
        if self.inst.lock().unwrap().state == "downloading" {
            return Err("Unduhan model suara sedang berjalan.".into());
        }
        let dir = need_dir(&app.store)?;
        let url = format!("{}/ggerganov/whisper.cpp/resolve/main/ggml-{size}.bin", crate::hf::hf_base());
        let dest = dir.join(format!("ggml-{size}.bin"));
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let token = app.store.load_settings()["hfToken"].as_str().unwrap_or("").to_string();
        let (tx, mut rx) = watch::channel(false);
        *self.cancel.lock().unwrap() = Some(tx);
        *self.inst.lock().unwrap() = Inst { state: "downloading".into(), size: Some(size.to_string()), done: 0, total: 0, error: None };
        let inst = self.inst.clone();
        let app2 = app.clone();
        tokio::spawn(async move {
            let i2 = inst.clone();
            let res = crate::jobs::download(&url, &dest, 0, &token, &mut rx, &mut move |p| {
                let mut g = i2.lock().unwrap();
                match p {
                    Prog::Init { done, size } => {
                        g.done = done;
                        if size > 0 {
                            g.total = size;
                        }
                    }
                    Prog::Bytes(n) => g.done += n,
                }
            })
            .await;
            let mut g = inst.lock().unwrap();
            match res {
                Ok(()) => {
                    // tanpa ini model "small" yang lama tetap dipilih otomatis
                    let _ = app2.store.save_settings(&json!({ "voice": { "stt": { "model": crate::home::s(&dest) } } }));
                    g.state = "ready".into();
                    let n = std::fs::metadata(&dest).map(|m| m.len()).unwrap_or(0);
                    g.done = n;
                    g.total = n;
                }
                Err(JErr::Paused) => g.state = "idle".into(),
                Err(JErr::Fail(m)) => {
                    g.state = "error".into();
                    g.error = Some(m);
                }
            }
        });
        Ok(self.install_view())
    }

    pub fn cancel_model_install(&self) {
        if let Some(tx) = self.cancel.lock().unwrap().as_ref() {
            let _ = tx.send(true);
        }
    }
}
