# Bagian 4 — Pindah lokasi data & pemulihan + Ollama + graphify

Status: **selesai & dikompilasi** (`cargo check`, `cargo test`: 20 unit + 3 Ollama + 5 storage, semua lulus; Rust 1.100, Linux).
Belum diuji di Windows (WebView2/`taskkill`/`CREATE_NO_WINDOW` hanya dikompilasi lewat `cfg`, tidak dijalankan).

## (a) Yang selesai, rute per rute
| Rute | Berkas | Catatan |
|---|---|---|
| `POST /api/storage/plan` | `storage_move.rs` | Rencana per jenis: ukuran, ruang kosong, satu-volume, tolak folder bersarang, peringatan drive sistem >2 GB. Pesan sama dengan Node. |
| `POST /api/storage/apply` → `202` | `storage_move.rs` | `mode` `move`/`use`. Menolak: `NEVA_HOME` terkunci, pemindahan lain berjalan, ada chat/unduhan/graphify aktif, folder bersarang / ruang tak cukup, folder tak bisa ditulis. |
| `GET /api/storage/job` | `storage_move.rs` | `null` bila tidak ada; berisi `log` seperti Node. `/api/state` & `/api/storage` memuat `storage.job` tanpa `log`. SSE `storage` dikirim. |
| `POST /api/ollama/start`, `/stop` | `ollama.rs` | `{started}` / `{stopped}`; hanya proses buatan NeVa yang dihentikan. |
| `GET /api/ollama/models` | `ollama.rs` | `[{name,size}]` dari `/api/tags`. |
| `POST /api/ollama/import` | `ollama.rs` | Model `source:"ollama"`, `ctx:8192`, lewati duplikat, jadi aktif bila belum ada. |
| `POST /api/engine/open-download` | `ollama.rs` | Membuka halaman LM Studio (pembuka sendiri, lihat (e)). |
| `GET /api/graphify/status`, `/log`; `POST /install`, `/build` (202), `/cancel` | `graphify.rs` | Bukan stub lagi. |
| `GET /api/engines/detect` | `server.rs` | Kolom Ollama `cli/managed/started/tag` sungguhan. |

Penolakan "belum didukung" yang dibuka: `jobs.rs::run_engine` (pasang Ollama sungguhan, tahap `mesin`), `server.rs` impor lokal `via:"ollama"` dan install `via:"ollama"` (job dengan `opts.via`, unduh ke folder `ollamaGguf`, impor GGUF lewat `ollama create` pada tahap `muat`, penanda `inOllama`), `runs.rs::prepare` (model berkas lokal lewat Ollama). `models_load` dan `engine_unload` ikut mengenal Ollama (`release` = `keep_alive:0`; juga dilepas saat pindah ke llama.cpp/API; pelepas idle `idleUnloadMinutes`).

**Unduhan multi-segmen** (`jobs.rs::download`): sampai 4 koneksi `Range` bila server mendukung & berkas ≥ 2×32 MB; status `.part.json` agar bisa jeda/lanjut; pekerja saling berhenti bila salah satu gagal; tautan CDN kedaluwarsa (403) dicoba ulang ke URL asal; jatuh ke jalur satu koneksi lama bila tanpa Range / ada sisa `.part` lama. SHA256 + header GGUF tetap diverifikasi oleh `run_model`. Env tes: `NEVA_DL_SEGMENTS`, `NEVA_DL_MIN_SEGMENT`.

**Pemulihan (lebih ketat dari Node):** pemindahan transaksional — ganti-nama/salin dulu, sumber lama dihapus **setelah** penunjuk ditulis & lokasi aktif. Gagal di tengah → semua langkah dibatalkan (rename dibalik, berkas salinan dihapus, berkas milik pengguna di tujuan tak disentuh), lokasi lama utuh, model/MCP dinyalakan lagi. Setelah pindah: jalur `workspaces` & `cwd` chat diperbaiki, vault/MCP/jobs dimuat ulang tanpa restart, token ditulis ke root baru, root lama kosong dihapus.

## (b) Berkas
Baru: `src/storage_move.rs`, `src/ollama.rs`, `src/graphify.rs`, `tests/bagian4_storage.rs`, `tests/bagian4_ollama.rs`, `docs/porting/bagian-4.md`.

Diubah (zona bersama, minimal):
- `main.rs`: `mod graphify; mod ollama; mod storage_move;`
- `Cargo.toml`: blok `# --- bagian 4 ---` → `flate2 = "1"`, `tar = "0.4"` (tidak ada dev-dependencies baru).
- `server.rs`: field `AppState` `storage_move`, `ollama`, `graphify` (+ konstruktor); `.merge(storage_move::routes())`, `.merge(ollama::routes())`, `.merge(graphify::routes())`; **hapus** 5 rute & 4 handler stub graphify; `shutdown` += `graphify.cancel(); ollama.stop();`; `state`/`storage_get` (job, `ollamaModelId`); `engines_detect`; `vault_status`/`vault_graph` (graphify); `models_import_local`, `models_install` (via Ollama, mode default `link` untuk Ollama), `models_load`, `engine_unload`.
- `jobs.rs`: `ModelOpts.via`, `LocalOpts.via`, `install_ollama`, `download_segmented`; `download` kini memilih mode. (Ditambah modul `tests`.)
- `runs.rs`: `prepare_model` publik (dipakai graphify), cabang Ollama/release, `busy_guard`.
- `vault.rs`: `build_graph_with(vault, graphify)` (gabung simpul `konsep`, tautan `sumber`/`graphify`); `build_graph` tetap ada.
- `agent.rs`: satu blok: `graph_query` mencoba `graphify.query` dulu.

## (c) Tes
`cargo test` → semua lulus. Mencakup: `plan` (nested ditolak, langkah/ukuran, belum dikonfigurasi), batal-salinan tidak menyentuh berkas pengguna, remap jalur, `pick_ollama_asset` per OS/arch, ekstrak tgz, pasang dari GitHub tiruan → jalan → hentikan → impor (Unix + python3), mesin tak dikenal ditolak, unduhan multi-segmen (Range tiruan, ≥4 segmen, tanpa Range, jeda), pembukaan pertama, pindah jenis data/folder induk/kembali ke bawaan, mode `use`, `NEVA_HOME` terkunci, graphify tanpa pemasangan.

## (d) Keterbatasan
- graphify **tidak diuji dengan paket Python asli** (butuh jaringan PyPI + LLM); alur install/build/query dikompilasi dan jalur galat diuji, bukan jalur sukses.
- Windows tidak dijalankan. Tes Ollama dilewati di Windows.
- Rollback otomatis diuji di tingkat unit, bukan lewat kegagalan disk nyata (container berjalan sebagai root).
- Tes "model hilang → Cari berkas" milik bagian 1 (`relink`); di sini hanya jalur relatif/absolut `to_stored` yang dipertahankan.
- Resume unduhan segmen dari proses yang mati di tengah belum punya tes otomatis (hanya jeda sebelum mulai).

## (e) Untuk penggabung
1. `storage_move.rs` memanggil `app.graphify.working()/cancel()` dan `app.ollama.stop()`. **Tambahkan** hook suara bagian 3: di `busy()` (`voice.installing()` → "Model suara sedang diunduh.") dan `before()` (`voice.stop_all()`); ada komentar penanda.
2. `ollama.rs::open_download_h` memakai `open::that` sendiri; ganti ke `computer::open_target` bagian 2.
3. `server.rs` Inner: tiga field milik bagian 4; ketiganya `Default`.
4. `runs.rs::prepare_model` perlu disatukan dengan perubahan bagian 1 (cabang `source == "openai"`: gerbang keamanan API). Cabang itu kini memanggil `ollama.release` bila tak ada jawaban lokal berjalan.
5. `models_patch` (bagian 1) tidak saya sentuh; `via` valid `llama.cpp|ollama` tetap.
6. Cek rute ganda: bagian 4 mendaftarkan `/api/storage/{plan,apply,job}`, `/api/ollama/*`, `/api/engine/open-download`, `/api/graphify/*`.
