# Status porting Node → Rust

Referensi Node asli ada di `legacy/node/` (kontrak API = apa yang dipanggil UI di `web/js/`).
Rute yang belum dipindah membalas `501 {"code":"NOT_PORTED"}`.

| Fase | Isi | Sumber Node | Status |
|---|---|---|---|
| 1 | Lokasi penyimpanan, token, keamanan Host/Origin/CSP, pengaturan, memori bersama, unggah/berkas, penelusur folder, UI tertanam, jendela WebView2 | `home.cjs`, `config.js`, `storage.js` (sebagian), `index.js` (sebagian), `models/local.js` (browse) | **dikompilasi & diuji (Linux)** |
| 1b | Pembaruan otomatis dari GitHub Releases (`updater.rs`, spanduk di `web/js/update.js`) | baru | **dikompilasi & diuji (Linux)** |
| 2a | Penyimpanan chat, daftar/cari/ubah/hapus chat, manajer run + SSE dengan replay, loop jawaban streaming (tanpa tools), pemisah `<think>` | `store.js`, `agent/runs.js`, `agent/loop.js` (sebagian), `agent/prompt.js` (ringkas) | **dikompilasi & diuji (Linux)** |
| 2b | Rencana & pemindahan lokasi (`/api/storage/plan`, `/apply`) | `storage.js` | **ditulis, dikompilasi & diuji (Linux)** |
| 3a | Registry model, impor berkas .gguf lokal (dipakai di tempat), pengelola llama-server (cari mesin terbundel/terpasang/PATH, muat, ganti, bongkar), klien stream OpenAI-compatible, model API & Ollama-bawaan (tanpa gerbang keamanan) | `models/registry.js`, `models/local.js`, `engine/llama.js`, `engine/stream.js` | **dikompilasi & diuji (Linux)** |
| 3b | Hugging Face (tautan/repo/varian), pengunduh satu koneksi yang bisa dijeda/dilanjutkan (Range + .part), verifikasi SHA256 + header GGUF, job + progres lewat SSE, impor lokal mode salin/pindah/pakai-di-tempat, pemasang llama.cpp (CPU/Vulkan/CUDA) | `models/hf.js`, `downloader.js`, `installer.js`, `engine/runtime.js` | **dikompilasi & diuji (Linux)** |
| 3c | Ollama (pasang, impor model berkas, daftar model), unduhan multi-segmen 4 koneksi | `engine/ollama.js`, `downloader.js` | **ditulis, dikompilasi & diuji (Linux)** |
| 4a | Loop agen dengan tool-calling (native + cadangan `<tool_call>`), izin & persetujuan lewat SSE, tools: read/write/edit file, list_dir, search_files, run_command (foreground/background), web_search, web_fetch, update_tasks, memory_save/read | `agent/*`, `tools/{fs,shell,web,misc}.js` | **dikompilasi & diuji (Linux)** |
| 4b | Tools komputer (buka aplikasi, tangkapan layar, kendali UI) dan tools pengetahuan | `tools/computer.js`, `tools/knowledge.js` | **ditulis, dikompilasi & diuji (Linux)** |
| 5a | Vault Obsidian: catatan Markdown tiap percakapan/sumber/berkas/model, memori, graf tautan + tag, pencarian, buka di Obsidian; tools note_save/note_search/graph_query | `vault/index.js`, `tools/knowledge.js` | **dikompilasi & diuji (Linux)** |
| 5b | graphify (graf konsep berbasis Python) | `vault/graphify.js` | **ditulis, dikompilasi & diuji (Linux)** |
| 6a | Klien MCP (stdio + HTTP), pemasang skill dari GitHub dua tahap, **pemeriksa keamanan** (server MCP + skill) dengan gerbang 409 UNSAFE, tool use_skill + tool MCP di agen, penghentian proses anak saat aplikasi ditutup | `mcp/manager.js`, `skills/manager.js`, `safety.js` (sebagian) | **dikompilasi & diuji (Linux)** |
| 6b | Konektor/katalog aplikasi, pemeriksaan alamat API model, model API online (add-api/api-list/test/relink) | `catalog.js`, `apps.js`, `safety.js` (sisanya), `models/*` | **ditulis, dikompilasi & diuji (Linux)** |
| 7 | Suara: whisper.cpp, Piper, sidecar F5-TTS (Python), live/standby | `voice/*` | **ditulis, dikompilasi & diuji (Linux)** |

> Semua fase sudah dipindah. Windows/macOS (WebView2, `cfg(windows)`, `--mcp-cursor` pada build rilis) belum dijalankan; lihat `docs/porting/penggabungan.md`.

## Paket yang dibundel installer
- `neva-agents.exe` (Rust, UI tertanam)
- `engine/llama.cpp-cpu/` dan `engine/llama.cpp-vulkan/` (llama.cpp resmi, versi di `engine/llama.cpp.versi.txt`)
- `redist/MicrosoftEdgeWebview2Setup.exe` (dipasang otomatis hanya bila Windows belum punya WebView2)

Fase 3 harus memeriksa `<folder aplikasi>/engine/llama.cpp-*/llama-server.exe` lebih dulu sebelum mengunduh apa pun.

## Yang sengaja tidak dibundel
- Model GGUF (pengguna memilih sendiri).
- CUDA build llama.cpp (besar; diunduh aplikasi bila ada GPU NVIDIA).
- Mesin suara F5-TTS (Python + PyTorch, beberapa GB): tetap pasang-sekali dari dalam aplikasi (fase 7).
