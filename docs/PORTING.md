# Status porting Node → Rust

Referensi Node asli ada di `legacy/node/` (kontrak API = apa yang dipanggil UI di `web/js/`).
Rute yang belum dipindah membalas `501 {"code":"NOT_PORTED"}`.

| Fase | Isi | Sumber Node | Status |
|---|---|---|---|
| 1 | Lokasi penyimpanan, token, keamanan Host/Origin/CSP, pengaturan, memori bersama, unggah/berkas, penelusur folder, UI tertanam, jendela WebView2 | `home.cjs`, `config.js`, `storage.js` (sebagian), `index.js` (sebagian), `models/local.js` (browse) | **ditulis, belum dikompilasi** |
| 1b | Pembaruan otomatis dari GitHub Releases (`updater.rs`, spanduk di `web/js/update.js`) | baru | **ditulis, belum dikompilasi** |
| 2 | Rencana & pemindahan lokasi (`/api/storage/plan`, `/apply`), penyimpanan chat (`store.js`), SSE chat | `storage.js`, `store.js`, `agent/runs.js` | belum |
| 3 | Mesin & model: registry, Hugging Face, pengunduh (jeda/lanjut, 4 koneksi), pemasang llama.cpp, llama-server, Ollama, model API | `models/*`, `engine/*` | belum |
| 4 | Agen: loop, prompt, izin, alat (fs, shell, web, komputer, pengetahuan) | `agent/*`, `tools/*` | belum |
| 5 | Vault Obsidian + graf + graphify | `vault/*` | belum |
| 6 | MCP (klien stdio/HTTP), skill GitHub, konektor/katalog, **pemindai keamanan** | `mcp/*`, `skills/*`, `connectors/*`, `catalog.js`, `apps.js`, `safety.js` | belum |
| 7 | Suara: whisper.cpp, Piper, sidecar F5-TTS (Python), live/standby | `voice/*` | belum |

## Paket yang dibundel installer
- `neva-agents.exe` (Rust, UI tertanam)
- `engine/llama.cpp-cpu/` dan `engine/llama.cpp-vulkan/` (llama.cpp resmi, versi di `engine/llama.cpp.versi.txt`)
- `redist/MicrosoftEdgeWebview2Setup.exe` (dipasang otomatis hanya bila Windows belum punya WebView2)

Fase 3 harus memeriksa `<folder aplikasi>/engine/llama.cpp-*/llama-server.exe` lebih dulu sebelum mengunduh apa pun.

## Yang sengaja tidak dibundel
- Model GGUF (pengguna memilih sendiri).
- CUDA build llama.cpp (besar; diunduh aplikasi bila ada GPU NVIDIA).
- Mesin suara F5-TTS (Python + PyTorch, beberapa GB): tetap pasang-sekali dari dalam aplikasi (fase 7).
