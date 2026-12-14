//! MCP jarak jauh (v2.5.0), sisi laptop 2: menjalankan proses server MCP stdio untuk laptop utama.
//! Konfigurasi, izin, dan daftar tool tetap di laptop utama; di sini hanya proses + pipa JSON-RPC.
//! Semua rute berada di belakang `guard` milik mode pembantu (`lan.rs`).

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::http::StatusCode;
use axum::routing::post;
use axum::{Json, Router};
use serde_json::{json, Value};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::ChildStdin;
use tokio::sync::{watch, Notify};

use crate::error::ApiError;
use crate::server::AppState;

type Res = Result<Json<Value>, ApiError>;

const MAX_SESSIONS: usize = 16;
const MAX_LINE: usize = 8 * 1024 * 1024;
const MAX_LINES: usize = 20_000;
/// Batas total isi penyangga per sesi (supaya 20.000 baris besar tidak menghabiskan memori).
const MAX_BUFFER: usize = 64 * 1024 * 1024;
/// Perkiraan isi satu balasan `recv`; sisanya diambil pada panggilan berikutnya.
const MAX_REPLY: usize = 16 * 1024 * 1024;
const MAX_ERR: usize = 40;
const MAX_WAIT_MS: u64 = 25_000;
const IDLE: Duration = Duration::from_secs(90);

/// Penyangga keluaran server: `seq` selalu naik walau baris tertua dibuang.
#[derive(Default)]
struct Outbox {
    lines: VecDeque<(u64, String)>,
    last_seq: u64,
    bytes: usize,
}

impl Outbox {
    fn push(&mut self, line: String) {
        self.last_seq += 1;
        self.bytes += line.len();
        self.lines.push_back((self.last_seq, line));
        while self.lines.len() > MAX_LINES || (self.bytes > MAX_BUFFER && self.lines.len() > 1) {
            self.drop_front();
        }
    }

    fn drop_front(&mut self) {
        if let Some((_, l)) = self.lines.pop_front() {
            self.bytes -= l.len();
        }
    }

    /// Baris setelah `after`. Baris sampai `after` sudah diterima laptop utama, jadi dibuang.
    fn take_after(&mut self, after: u64) -> (Vec<Value>, u64) {
        while self.lines.front().is_some_and(|(s, _)| *s <= after) {
            self.drop_front();
        }
        let (mut out, mut size, mut next) = (Vec::new(), 0usize, after);
        for (seq, line) in &self.lines {
            if !out.is_empty() && size + line.len() > MAX_REPLY {
                break;
            }
            size += line.len();
            next = *seq;
            out.push(json!({ "seq": seq, "line": line }));
        }
        (out, next)
    }
}

struct State {
    out: Outbox,
    err_tail: VecDeque<String>,
    last_poll: Instant,
    exited: Option<i32>,
    closed: bool,
}

struct Session {
    stdin: tokio::sync::Mutex<ChildStdin>,
    state: Mutex<State>,
    changed: Notify,
    kill: watch::Sender<bool>,
    done: watch::Receiver<bool>,
    dir: PathBuf,
}

impl Session {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn note_err(&self, line: &str) {
        let mut s = self.lock();
        if s.err_tail.len() >= MAX_ERR {
            s.err_tail.pop_front();
        }
        s.err_tail.push_back(line.chars().take(300).collect());
    }

    /// Minta proses (beserta turunannya) dimatikan. Tidak menunggu.
    fn kill_now(&self) {
        self.lock().closed = true;
        let _ = self.kill.send(true);
        self.changed.notify_waiters();
    }

    /// Tunggu proses benar-benar mati, lalu hapus folder kerjanya.
    async fn finish(&self) {
        let mut done = self.done.clone();
        let _ = tokio::time::timeout(Duration::from_secs(8), done.wait_for(|d| *d)).await;
        let dir = self.dir.clone();
        let _ = tokio::task::spawn_blocking(move || std::fs::remove_dir_all(dir)).await;
    }
}

/// Tabel sesi. Rute memakai satu tabel global; tes memakai tabel sendiri.
#[derive(Default)]
struct Table {
    map: Mutex<HashMap<String, Arc<Session>>>,
}

fn table() -> &'static Table {
    static T: OnceLock<Table> = OnceLock::new();
    T.get_or_init(Default::default)
}

fn valid_sid(sid: &str) -> bool {
    sid.len() == 32 && sid.bytes().all(|b| b.is_ascii_hexdigit())
}

fn bad_sid() -> ApiError {
    ApiError::bad("ID sesi tidak valid.")
}

fn not_found() -> ApiError {
    ApiError::new(StatusCode::NOT_FOUND, "Sesi tidak ditemukan.")
}

/// Baca satu baris dengan batas ukuran. `Some((isi, terlalu_besar))`; `None` = aliran habis.
/// Baris yang melewati batas dihabiskan sampai akhir baris tanpa disimpan seluruhnya.
async fn read_capped<R: AsyncBufRead + Unpin>(r: &mut R, max: usize) -> std::io::Result<Option<(Vec<u8>, bool)>> {
    let (mut line, mut over) = (Vec::new(), false);
    loop {
        let buf = r.fill_buf().await?;
        if buf.is_empty() {
            return Ok((over || !line.is_empty()).then_some((line, over)));
        }
        let (chunk, used, end) = match buf.iter().position(|b| *b == b'\n') {
            Some(i) => (&buf[..i], i + 1, true),
            None => (buf, buf.len(), false),
        };
        let room = max.saturating_sub(line.len());
        over |= chunk.len() > room;
        line.extend_from_slice(&chunk[..chunk.len().min(room)]);
        r.consume(used);
        if end {
            return Ok(Some((line, over)));
        }
    }
}

impl Table {
    fn lock(&self) -> MutexGuard<'_, HashMap<String, Arc<Session>>> {
        self.map.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn get(&self, sid: &str) -> Result<Arc<Session>, ApiError> {
        if !valid_sid(sid) {
            return Err(bad_sid());
        }
        self.lock().get(sid).cloned().ok_or_else(not_found)
    }

    /// Jalankan proses server untuk sesi baru. `dir` = folder kerja (dibuat di sini, dihapus saat tutup).
    fn open(&self, sid: &str, command: &str, args: &[String], env: &[(String, String)], dir: PathBuf) -> Result<u32, ApiError> {
        if !valid_sid(sid) {
            return Err(bad_sid());
        }
        // Kunci dipegang sampai sesi masuk tabel supaya batas dan duplikat tidak bisa dilompati (tanpa `.await`).
        let mut map = self.lock();
        if map.contains_key(sid) {
            return Err(ApiError::new(StatusCode::CONFLICT, "Sesi sudah ada."));
        }
        if map.len() >= MAX_SESSIONS {
            return Err(ApiError::new(StatusCode::TOO_MANY_REQUESTS, "Terlalu banyak server MCP berjalan di laptop 2 (maksimum 16)."));
        }
        std::fs::create_dir_all(&dir).map_err(|e| ApiError::bad(format!("Folder kerja MCP tidak bisa dibuat: {e}")))?;
        let spawned = crate::mcp::spawn_stdio(command, args, env, Some(&dir)).and_then(|mut c| {
            let pipes = (c.stdin.take(), c.stdout.take(), c.stderr.take());
            match pipes {
                (Some(i), Some(o), Some(e)) => Ok((c, i, o, e)),
                _ => Err("Pipa proses tidak tersedia.".to_string()),
            }
        });
        let (mut child, stdin, stdout, stderr) = match spawned {
            Ok(v) => v,
            Err(e) => {
                let _ = std::fs::remove_dir(&dir);
                return Err(ApiError::bad(format!("Di laptop 2: {e}")));
            }
        };
        let pid = child.id().unwrap_or(0);
        let (kill, mut kill_rx) = watch::channel(false);
        let (done_tx, done) = watch::channel(false);
        let state = State { out: Outbox::default(), err_tail: VecDeque::new(), last_poll: Instant::now(), exited: None, closed: false };
        let session = Arc::new(Session { stdin: tokio::sync::Mutex::new(stdin), state: Mutex::new(state), changed: Notify::new(), kill, done, dir });

        let s = session.clone();
        let mut out_task = tokio::spawn(async move {
            let mut r = BufReader::new(stdout);
            while let Ok(Some((line, over))) = read_capped(&mut r, MAX_LINE).await {
                if over {
                    s.note_err("[NeVa] Satu pesan server lebih besar dari 8 MB dan dibuang.");
                } else {
                    let line = String::from_utf8_lossy(&line).trim().to_string();
                    if line.is_empty() {
                        continue;
                    }
                    s.lock().out.push(line);
                }
                s.changed.notify_waiters();
            }
        });
        let s = session.clone();
        let mut err_task = tokio::spawn(async move {
            let mut r = BufReader::new(stderr);
            while let Ok(Some((line, _))) = read_capped(&mut r, 4096).await {
                let line = crate::mcp::strip_ansi(String::from_utf8_lossy(&line).trim());
                if !line.is_empty() {
                    s.note_err(&line);
                }
            }
        });
        // Satu task memiliki proses: menunggu keluar sendiri, atau mematikannya saat diminta.
        let s = session.clone();
        tokio::spawn(async move {
            let code = tokio::select! {
                r = child.wait() => r.ok().and_then(|x| x.code()).unwrap_or(-1),
                _ = async { let _ = kill_rx.wait_for(|k| *k).await; } => {
                    if pid != 0 {
                        crate::mcp::kill_tree(pid).await;
                    }
                    let _ = child.start_kill();
                    let _ = tokio::time::timeout(Duration::from_secs(3), child.wait()).await;
                    -1
                }
            };
            // Unix: cucu proses satu grup bisa masih hidup setelah induknya keluar.
            #[cfg(unix)]
            if pid != 0 {
                crate::mcp::kill_tree(pid).await;
            }
            // Beri waktu keluaran terakhir terbaca; pipa yang masih dipegang proses lain ditinggalkan.
            for task in [&mut out_task, &mut err_task] {
                if tokio::time::timeout(Duration::from_secs(2), &mut *task).await.is_err() {
                    task.abort();
                }
            }
            s.lock().exited = Some(code);
            s.changed.notify_waiters();
            let _ = done_tx.send(true);
        });
        map.insert(sid.to_string(), session);
        Ok(pid)
    }

    async fn send(&self, sid: &str, line: &str) -> Result<(), ApiError> {
        let s = self.get(sid)?;
        if line.len() > MAX_LINE {
            return Err(ApiError::new(StatusCode::PAYLOAD_TOO_LARGE, "Pesan terlalu besar (maksimum 8 MB)."));
        }
        if line.contains(['\n', '\r']) {
            return Err(ApiError::bad("Pesan harus satu baris."));
        }
        {
            let mut st = s.lock();
            st.last_poll = Instant::now();
            if st.exited.is_some() {
                return Err(ApiError::new(StatusCode::CONFLICT, "Server MCP sudah berhenti."));
            }
        }
        let write = async {
            let mut w = s.stdin.lock().await;
            w.write_all(line.as_bytes()).await?;
            w.write_all(b"\n").await?;
            w.flush().await
        };
        match tokio::time::timeout(Duration::from_secs(20), write).await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(e)) => Err(ApiError::new(StatusCode::CONFLICT, format!("Server MCP sudah berhenti: {e}"))),
            Err(_) => Err(ApiError::bad("Server MCP tidak membaca masukan.")),
        }
    }

    /// Long-poll: tunggu baris baru, proses selesai, atau batas waktu.
    async fn recv(&self, sid: &str, after: u64, wait_ms: u64) -> Result<Value, ApiError> {
        let s = self.get(sid)?;
        let deadline = tokio::time::Instant::now() + Duration::from_millis(wait_ms.min(MAX_WAIT_MS));
        loop {
            // Daftarkan pendengar SEBELUM memeriksa isi supaya tidak ada kabar yang terlewat.
            let notified = s.changed.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            {
                let mut st = s.lock();
                st.last_poll = Instant::now();
                if st.closed {
                    return Err(not_found());
                }
                let (lines, next) = st.out.take_after(after);
                if !lines.is_empty() || st.exited.is_some() || tokio::time::Instant::now() >= deadline {
                    let exited = if lines.is_empty() { st.exited } else { None };
                    let stderr: Vec<&String> = st.err_tail.iter().collect();
                    return Ok(json!({ "ok": true, "lines": lines, "next": next, "stderr": stderr, "exited": exited }));
                }
            }
            let _ = tokio::time::timeout_at(deadline, notified).await;
        }
    }

    /// Idempoten: sesi yang sudah tidak ada dianggap tertutup.
    async fn close(&self, sid: &str) -> Result<(), ApiError> {
        if !valid_sid(sid) {
            return Err(bad_sid());
        }
        let s = self.lock().remove(sid);
        if let Some(s) = s {
            s.kill_now();
            s.finish().await;
        }
        Ok(())
    }

    /// Keluarkan sesi yang memenuhi syarat dan matikan prosesnya; pembersihan folder di latar.
    fn drop_where(&self, pred: impl Fn(&Session) -> bool) -> usize {
        let gone: Vec<Arc<Session>> = {
            let mut map = self.lock();
            let ids: Vec<String> = map.iter().filter(|(_, s)| pred(s)).map(|(k, _)| k.clone()).collect();
            ids.iter().filter_map(|k| map.remove(k)).collect()
        };
        let n = gone.len();
        for s in gone {
            s.kill_now();
            if tokio::runtime::Handle::try_current().is_ok() {
                tokio::spawn(async move { s.finish().await });
            }
        }
        n
    }

    fn reap(&self, idle: Duration) -> usize {
        self.drop_where(|s| s.lock().last_poll.elapsed() >= idle)
    }
}

// ---------------------------------------------------------------- titik sambung

static APP: OnceLock<AppState> = OnceLock::new();

/// Dipanggil sekali dari `lan::autostart`, supaya `mcp.rs` bisa memakai `lan::helper`.
pub fn bind(st: &AppState) {
    let _ = APP.set(st.clone());
}

pub fn app() -> Option<AppState> {
    APP.get().cloned()
}

/// Laptop ini (sebagai laptop 2) bisa menjalankan server MCP untuk laptop utama.
pub fn available() -> bool {
    true
}

/// Jumlah sesi yang sedang dijalankan laptop ini untuk laptop utama.
pub fn active() -> usize {
    table().lock().len()
}

/// Matikan semua sesi (mode pembantu dimatikan atau aplikasi ditutup).
pub fn shutdown_all() {
    table().drop_where(|_| true);
}

/// Pembersih latar: sesi tanpa kabar > 90 dtk, atau semua sesi bila mode pembantu sudah dimatikan.
fn start_cleaner() {
    static ONCE: OnceLock<()> = OnceLock::new();
    if ONCE.set(()).is_err() {
        return;
    }
    tokio::spawn(async {
        loop {
            tokio::time::sleep(Duration::from_secs(15)).await;
            if app().is_some_and(|a| a.store.load_settings()["lan"]["share"].as_bool() != Some(true)) {
                shutdown_all();
            } else {
                table().reap(IDLE);
            }
        }
    });
}

// ---------------------------------------------------------------- rute

fn body_json(body: &Bytes) -> Result<Value, ApiError> {
    serde_json::from_slice(body).map_err(|_| ApiError::bad("Badan permintaan bukan JSON."))
}

/// Isi permintaan `open` yang sudah divalidasi: perintah, argumen, env.
type OpenArgs = (String, Vec<String>, Vec<(String, String)>);

fn parse_open(b: &Value) -> Result<OpenArgs, ApiError> {
    let command = b["command"].as_str().unwrap_or("").to_string();
    if command.trim().is_empty() || command.len() > 4096 || command.contains(['\0', '\n', '\r']) {
        return Err(ApiError::bad("Perintah server MCP tidak valid."));
    }
    let bad_args = || ApiError::bad("Argumen server MCP tidak valid.");
    let mut args = Vec::new();
    for a in b["args"].as_array().ok_or_else(bad_args)? {
        let a = a.as_str().filter(|a| a.len() <= 32 * 1024 && !a.contains('\0')).ok_or_else(bad_args)?;
        args.push(a.to_string());
    }
    let bad_env = || ApiError::bad("Variabel lingkungan server MCP tidak valid.");
    let mut env = Vec::new();
    for (k, v) in b["env"].as_object().ok_or_else(bad_env)? {
        let v = v.as_str().filter(|v| v.len() <= 32 * 1024 && !v.contains('\0')).ok_or_else(bad_env)?;
        if k.is_empty() || k.len() > 256 || k.contains(['=', '\0']) {
            return Err(bad_env());
        }
        env.push((k.clone(), v.to_string()));
    }
    if args.len() > 256 || env.len() > 256 {
        return Err(ApiError::bad("Argumen atau variabel lingkungan terlalu banyak."));
    }
    Ok((command, args, env))
}

async fn h_open(axum::extract::State(st): axum::extract::State<AppState>, body: Bytes) -> Res {
    let b = body_json(&body)?;
    let sid = b["sid"].as_str().unwrap_or("").to_string();
    if !valid_sid(&sid) {
        return Err(bad_sid());
    }
    let (command, args, env) = parse_open(&b)?;
    let root = st.store.root().unwrap_or_else(std::env::temp_dir);
    let dir = root.join("lan-work").join("mcp").join(&sid);
    start_cleaner();
    let pid = table().open(&sid, &command, &args, &env, dir)?;
    // Hanya nama programnya: argumen dan env bisa berisi rahasia.
    let name: String = command.rsplit(['/', '\\']).next().unwrap_or("").chars().take(60).collect();
    crate::lan::log_note("info", format!("MCP dimulai: {name}"));
    Ok(Json(json!({ "ok": true, "pid": pid })))
}

async fn h_send(body: Bytes) -> Res {
    let b = body_json(&body)?;
    let line = b["line"].as_str().ok_or_else(|| ApiError::bad("Isi line."))?;
    table().send(b["sid"].as_str().unwrap_or(""), line).await?;
    Ok(Json(json!({ "ok": true })))
}

async fn h_recv(body: Bytes) -> Res {
    let b = body_json(&body)?;
    let sid = b["sid"].as_str().unwrap_or("");
    Ok(Json(table().recv(sid, b["after"].as_u64().unwrap_or(0), b["wait_ms"].as_u64().unwrap_or(0)).await?))
}

async fn h_close(body: Bytes) -> Res {
    let b = body_json(&body)?;
    let sid = b["sid"].as_str().unwrap_or("");
    let had = table().lock().contains_key(sid);
    table().close(sid).await?;
    if had {
        crate::lan::log_note("info", "MCP ditutup");
    }
    Ok(Json(json!({ "ok": true })))
}

/// Rute sisi laptop 2 (`/lan/mcp/*`). Masuk ke router mode pembantu di belakang `guard`.
pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/lan/mcp/open", post(h_open))
        .route("/lan/mcp/send", post(h_send))
        .route("/lan/mcp/recv", post(h_recv))
        .route("/lan/mcp/close", post(h_close))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sid(n: u32) -> String {
        format!("{n:032x}")
    }

    #[test]
    fn sid_harus_32_hex() {
        assert!(valid_sid(&sid(1)));
        assert!(!valid_sid("abc"));
        assert!(!valid_sid(&"g".repeat(32)));
        assert!(!valid_sid(&format!("../{}", "a".repeat(29))));
        assert!(!valid_sid(&"a".repeat(33)));
    }

    #[test]
    fn seq_tetap_naik_walau_baris_dibuang() {
        let mut o = Outbox::default();
        for i in 0..MAX_LINES + 5 {
            o.push(i.to_string());
        }
        assert_eq!(o.lines.len(), MAX_LINES);
        assert_eq!(o.lines.front().unwrap().0, 6);
        let (lines, next) = o.take_after(MAX_LINES as u64);
        assert_eq!(lines.len(), 5);
        assert_eq!(next, (MAX_LINES + 5) as u64);
        o.push("x".into());
        assert_eq!(o.take_after(next).1, next + 1);
    }

    #[test]
    fn balasan_dibatasi_ukurannya() {
        let mut o = Outbox::default();
        for _ in 0..4 {
            o.push("a".repeat(MAX_REPLY / 2));
        }
        let (lines, next) = o.take_after(0);
        assert_eq!((lines.len(), next), (2, 2));
        assert_eq!(o.take_after(next).0.len(), 2);
    }

    #[tokio::test]
    async fn baris_terlalu_besar_ditandai_dan_tidak_merusak_baris_berikutnya() {
        let mut r = BufReader::with_capacity(4, &b"0123456789abc\nok\n\nsisa"[..]);
        assert_eq!(read_capped(&mut r, 5).await.unwrap(), Some((b"01234".to_vec(), true)));
        assert_eq!(read_capped(&mut r, 5).await.unwrap(), Some((b"ok".to_vec(), false)));
        assert_eq!(read_capped(&mut r, 5).await.unwrap(), Some((Vec::new(), false)));
        assert_eq!(read_capped(&mut r, 5).await.unwrap(), Some((b"sisa".to_vec(), false)));
        assert_eq!(read_capped(&mut r, 5).await.unwrap(), None);
    }

    #[test]
    fn badan_open_divalidasi() {
        assert!(parse_open(&json!({ "command": "npx", "args": ["-y"], "env": { "A": "1" } })).is_ok());
        for bad in [
            json!({ "command": "", "args": [], "env": {} }),
            json!({ "command": "x\ny", "args": [], "env": {} }),
            json!({ "command": "x", "args": [1], "env": {} }),
            json!({ "command": "x", "args": [], "env": { "A=B": "1" } }),
            json!({ "command": "x", "args": [], "env": { "A": 1 } }),
        ] {
            assert!(parse_open(&bad).is_err(), "{bad}");
        }
    }

    #[cfg(unix)]
    mod proses {
        use super::*;

        const FAKE: &str = r#"
while IFS= read -r line; do
  case "$line" in
    *'"initialize"'*) echo '{"jsonrpc":"2.0","id":1,"result":{}}';;
    *'"tools/list"'*) echo '{"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"halo"}]}}';;
    keluar) echo 'pamit' >&2; exit 3;;
    *) echo "gema:$line:$RAHASIA";;
  esac
done
"#;

        fn dir(tag: &str) -> PathBuf {
            std::env::temp_dir().join(format!("neva-lanmcp-{}-{tag}", std::process::id()))
        }

        fn open(t: &Table, n: u32, tag: &str) -> Result<u32, ApiError> {
            let args = vec!["-c".to_string(), FAKE.to_string()];
            t.open(&sid(n), "sh", &args, &[("RAHASIA".into(), "s3".into())], dir(tag).join(n.to_string()))
        }

        fn alive(pid: u32) -> bool {
            std::process::Command::new("sh").arg("-c").arg(format!("kill -0 {pid} 2>/dev/null")).status().unwrap().success()
        }

        async fn lines(t: &Table, n: u32, after: u64) -> Value {
            t.recv(&sid(n), after, 5000).await.ok().expect("recv")
        }

        #[tokio::test]
        async fn kirim_terima_lalu_tutup_mematikan_proses() {
            let t = Table::default();
            let pid = open(&t, 1, "a").ok().unwrap();
            t.send(&sid(1), r#"{"method":"initialize"}"#).await.ok().unwrap();
            let r = lines(&t, 1, 0).await;
            assert!(r["lines"][0]["line"].as_str().unwrap().contains("\"id\":1"), "{r}");
            assert!(r["exited"].is_null());
            t.send(&sid(1), "hai").await.ok().unwrap();
            let r = lines(&t, 1, r["next"].as_u64().unwrap()).await;
            assert_eq!(r["lines"][0]["line"], "gema:hai:s3", "env sampai ke proses");
            assert!(t.send(&sid(1), "a\nb").await.is_err());
            assert!(t.send(&sid(1), &"x".repeat(MAX_LINE + 1)).await.is_err());
            assert!(alive(pid));
            t.close(&sid(1)).await.ok().unwrap();
            assert!(!alive(pid), "proses harus mati");
            assert!(!dir("a").join("1").exists(), "folder kerja dihapus");
            assert!(t.close(&sid(1)).await.is_ok(), "idempoten");
            assert!(t.send(&sid(1), "x").await.is_err());
        }

        #[tokio::test]
        async fn proses_mati_sendiri_menghasilkan_exited() {
            let t = Table::default();
            open(&t, 1, "b").ok().unwrap();
            t.send(&sid(1), "keluar").await.ok().unwrap();
            let r = lines(&t, 1, 0).await;
            assert_eq!(r["exited"], 3, "{r}");
            assert_eq!(r["stderr"][0], "pamit");
            assert!(t.send(&sid(1), "x").await.is_err());
            t.close(&sid(1)).await.ok().unwrap();
        }

        #[tokio::test]
        async fn batas_16_sesi_duplikat_dan_pembersih_idle() {
            let t = Table::default();
            let pids: Vec<u32> = (0..MAX_SESSIONS as u32).map(|n| open(&t, n, "c").ok().unwrap()).collect();
            assert_eq!(open(&t, 99, "c").err().unwrap().status, StatusCode::TOO_MANY_REQUESTS);
            assert_eq!(open(&t, 0, "c").err().unwrap().status, StatusCode::CONFLICT);
            assert_eq!(t.reap(Duration::from_secs(60)), 0);
            tokio::time::sleep(Duration::from_millis(80)).await;
            t.recv(&sid(0), 0, 0).await.ok().unwrap(); // yang masih ditanyai tidak ikut dibuang
            assert_eq!(t.reap(Duration::from_millis(60)), MAX_SESSIONS - 1);
            tokio::time::sleep(Duration::from_millis(800)).await;
            assert!(alive(pids[0]));
            assert!(pids[1..].iter().all(|p| !alive(*p)));
            t.close(&sid(0)).await.ok().unwrap();
            let _ = std::fs::remove_dir_all(dir("c"));
        }
    }
}
