# Bagian 3 — Suara (Whisper, Piper, F5-TTS, live/standby)

Status: **selesai penuh untuk cakupan bagian 3**. Dikompilasi dan diuji di Linux (rustc 1.100, salinan tanpa `tao`/`wry`, lihat §3c).
Build Windows asli (WebView2) **belum dijalankan** di sini.

## (a) Yang selesai, rute per rute
Semua rute `/api/voice/*` terdaftar lewat `voice::routes()`; tidak ada yang `NOT_PORTED`.

| Rute | Catatan |
|---|---|
| `GET /api/voice/status` | `stt{kind,configured,ready,binary,model,running,lang}`, `tts{kind,ready,voice}`, `wakeWord`, `dir`, `sizes`, `install`, `f5` |
| `POST /api/voice/stt` | badan mentah (batas 40 MB), `?wake=1`, `?engine=distil`; <800 B → `{text:"",ms:0}`; `NO_STT`/`NO_F5` → 501, lainnya 502. Mesin: whisper.cpp, distil-whisper (sidecar), server OpenAI-kompatibel |
| `POST /api/voice/tts` | `{text,voiceId,speed,engine}`; F5, Piper, OpenAI-kompatibel; header `X-Neva-Ms`/`X-Neva-Audio-Sec`; `BROWSER_TTS`/`NO_F5` → 501, lainnya 502 |
| `GET /api/voice/f5`, `POST/DELETE /api/voice/f5/install` | pemasangan venv+PyTorch+f5-tts+faster-whisper 7 langkah, progres, bisa dibatalkan (proses dihentikan) |
| `POST /api/voice/f5/voices` | batas 120 MB; <2000 B → 400; mesin belum ada → 501; ada pekerjaan berjalan → 409 |
| `GET /api/voice/f5/jobs/:id` | 5 langkah (simpan, baca, transkrip, model, contoh), 404 bila tidak ada |
| `GET /api/voice/f5/voices/:id/audio/:which` | `ref`/`contoh`, `audio/wav`, **mendukung Range** |
| `PUT/DELETE /api/voice/f5/voices/:id` | ubah nama/teks (contoh lama dibuang), hapus (voiceId aktif dikosongkan) |
| `POST/DELETE /api/voice/whisper-model` | unduh `ggml-<size>.bin` dengan progres via `jobs::download` (lanjut/Range), batal → `idle` |
| `POST /api/voice/warmup` | `{ok:true}` atau `{ok:false,error}` |
| `GET /api/file` | **dukungan Range** (200/206/416, `Accept-Ranges`, streaming 64 KB) — TODO lama dihapus |

Lainnya:
- `neva_voice.py` identik dengan Node, tersemat lewat `include_str!` (`src/voice_assets/`) dan ditulis ke `<Suara>/py/` setiap dipakai. `NEVA_VOICE_SCRIPT`/`NEVA_VOICE_PYTHON` tetap didukung (dipakai tes).
- Folder Suara selalu dibaca ulang dari `Store::dir("voice")` (tidak ada jalur tersimpan) → pindah folder (bagian 4) aman; diuji unit.
- Proses anak (whisper-server, sidecar F5, pip/venv saat pasang, piper) dihentikan di `server::shutdown` (`voice.shutdown()`), `kill_on_drop`, `taskkill /T` di Windows, `CREATE_NO_WINDOW`. Gagal start/tidak siap (120 dtk whisper, 60 dtk sidecar) → proses dimatikan, tidak menggantung.
- Kunci `voice.stt.apiKey`/`voice.tts.apiKey` sudah ada di `SECRETS`; diuji tidak bocor di `/api/state` dan `/api/voice/status`.
- Mode `voice`/`live`/`standby`: `runs.rs` sudah menerimanya. **Prompt di `agent.rs` ternyata hanya satu kalimat generik**; diganti persis seperti `prompt.js` (judul per mode, aturan kode/path, kalimat gambar khusus `live`). Splitter kalimat/pembersih ucapan/kata panggil/VAD/`encodeWav` hidup di UI (`web/js/voice-core.js`, identik dengan `base/`), bukan server → tidak diport; `Splitter` think/tool di `chatstream.rs` sudah ada.

## (b) Berkas
Baru: `src/voice.rs`, `src/f5.rs`, `src/whisper.rs`, `src/rangefile.rs` (modul kecil tambahan: parser/penyaji Range), `src/voice_assets/neva_voice.py`, `tests/bagian3_suara.rs`, `docs/porting/bagian-3.md`.

Zona bersama (diff ringkas):
- `src/main.rs`: `mod f5; mod rangefile; mod voice; mod whisper;`
- `src/server.rs`: field `pub voice: Arc<crate::voice::Voice>` di `Inner` + `voice: Arc::new(crate::voice::Voice::default())` di konstruktor; `.merge(crate::voice::routes())` sebelum `.fallback(fallback)`; `app.voice.shutdown().await;` di `shutdown`; `file_get` kini menerima `HeaderMap` dan memakai `rangefile::serve` (CSP tetap).
- `src/agent.rs`: blok `if mode != "chat"` pada `build_system_prompt` (lihat atas).
- `Cargo.toml`: hanya komentar `# --- bagian 3 ---` (tanpa dependensi baru). `config.rs` tidak diubah (default `voice` sudah ada).

## (c) Tes
Perintah: `cargo test` (unit: 21 lulus, integrasi `tests/bagian3_suara.rs`: 10 lulus).
- Unit: `torch_index_for`, `pip_detail`, kueri STT, pembersih teks STT, multipart, ekor log, angka JS, Range (3), prompt mode suara, **folder Suara dipindah → suara kloning dibaca dari lokasi baru**.
- Integrasi (biner asli `--server`): status, 501/NO_STT/NO_F5/BROWSER_TTS tanpa mesin, alur F5 lengkap (unggah → 5 langkah terlihat berjalan → suara siap → TTS+STT+Range+sunting+hapus), rekaman gagal tidak meninggalkan sisa, whisper.cpp tiruan (argumen `-m/--host/--port/-l/-nt`, multipart, `[BLANK_AUDIO]` dibuang, proses dipakai ulang), **whisper & sidecar berhenti setelah aplikasi ditutup**, Piper tiruan, server OpenAI tiruan (Bearer, badan, kunci tak bocor), unduh model + batal (server HF tiruan), `/api/file` Range.
- Tes whisper/piper berupa skrip shell → hanya Linux/macOS (`cfg(unix)`); tes sidecar/OpenAI/unduh/Range jalan juga di Windows bila ada `python`/`py`.
- Tes UI `web/js/voice-core.js` (Node): 5/5 tes suara lulus terhadap salinan `rust/web/js` (tes keenam bukan suara).
- **Tidak diuji:** pemasangan nyata F5-TTS (butuh Python+PyTorch+unduhan GB), whisper.cpp/Piper asli, mikrofon/WebView2.
- Build uji memakai salinan tanpa `tao`/`wry` + `window.rs` stub (GTK/WebKit tidak ada). Berkas `window.rs`/`Cargo.toml` di zip **tidak diubah**.

## (d) Keterbatasan
- `cargo clippy` menghasilkan ~84 peringatan `result_large_err` karena `ApiError` besar — sudah ada di seluruh kode lama; berkas baru memakai pola yang sama. `-D warnings` belum bisa lulus sebelum itu diperbaiki (mis. `Box<ApiError>`), tidak ada kategori peringatan baru dari bagian 3.
- `GET /api/file` tidak mengirim ETag/Last-Modified (Express mengirim). Multi-range dilayani sebagai 200 penuh.
- Unduhan model Whisper satu koneksi (multi-segmen = bagian 4).

## (e) Untuk penggabung
- Tiga bagian lain juga menambah `mod`, `.merge(...)`, field `AppState`, baris `shutdown`; pastikan field/konstruktor `Inner` bersatu.
- `server.rs::file_get` dan `agent.rs::build_system_prompt` diubah di tempat; periksa bila bagian 2 menyentuh prompt skill/tools.
- `jobs::download`, `JErr`, `Prog`, `hf::hf_base/pct_encode`, `engine::which_on_path`, `chatstream::wait_abort` dipakai dari luar — jangan ubah visibilitas/tanda tangannya.
- Bagian 4 (pindah data) cukup memanggil `Store::activate`; suara kloning ikut karena jalur dibaca ulang. Hentikan sidecar/whisper sebelum memindahkan folder Suara: `app.voice.whisper.stop().await` dan `app.voice.f5.stop_sidecar().await` (publik).
