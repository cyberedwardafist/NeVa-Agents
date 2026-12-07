# Penggabungan bagian 1–4

Hasil: satu pohon `rust/` dari `rust-bagian1..4.zip`. `cargo check --all-targets` bersih, `cargo clippy --all-targets -- -D warnings` **bersih**, `cargo test` = **131 lulus, 0 gagal** (88 unit + 9 bagian1 + 6+10 bagian2 + 10 bagian3 + 3+5 bagian4), dijalankan di Linux dengan Rust 1.100.1 pada salinan **tanpa `tao`/`wry`** (`window.rs` diganti stub, GTK/WebKit tidak ada).

## Cara menggabung
- 131 berkas identik di keempat zip. Berkas yang hanya diubah satu bagian diambil dari bagian itu (`chatstream.rs`, `registry.rs` ← 1; `mcp.rs`, `permissions.rs`, `safety.rs`, `skills.rs` ← 2; `jobs.rs`, `runs.rs`, `vault.rs` ← 4).
- Berkas yang diubah banyak bagian digabung 3-arah (`git merge-file`) terhadap basis yang direkonstruksi: `Cargo.toml`, `main.rs`, `agent.rs`, `server.rs`, `tools.rs`.
- Konflik manual (4): konstruktor `Inner` (semua field bagian 3+4), daftar `.merge(...)` router (bagian 1+3+4), dispatch tool di `agent.rs` (`graph_query` graphify lalu konektor/`tools::run`), `tools::describe` (`computer` lalu `connectors`).
- `Cargo.toml`: `flate2`/`tar` (bagian 4) dikembalikan ke `[dependencies]` (sempat jatuh di bawah `[dev-dependencies]` bagian 1); blok kosong dibuang. `Cargo.lock` dari bagian 4.

## Catatan penggabung yang sudah dikerjakan
1. Hook suara di `storage_move.rs`: `busy()` memakai `voice.installing()`, `before()` memakai `voice.stop_all()` (keduanya baru di `voice.rs`).
2. `ollama.rs::open_download_h` memakai `computer::open_target_ok`.
3. Gambar `comfyui_generate` kini masuk `ctx.images` → tampil di UI lewat `result.images`.
4. Tool: 15 bawaan + 4 komputer + 4 konektor = 23, tanpa nama ganda; tidak ada rute ganda (server tes naik).
5. Komentar usang gerbang API di `runs::prepare_model` diperbarui.

## Audit penutup (sesuai `siapgarap.md`, BAGIAN AKHIR)
- Semua path `/api/*` yang dipanggil `web/js/*.js` punya rute di server (84 path UI vs 87 rute); tidak ada `todo!`/`unimplemented!`/`TODO`; `NOT_PORTED` hanya tersisa sebagai fallback path tak dikenal.
- Clippy: `ApiError.extra` dibungkus `Box` (menghilangkan 105 peringatan `result_large_err`); sisanya diperbaiki satu per satu (regex dikeluarkan dari loop di `vault.rs`, `sort_by_key`, `truncate(false)` pada unduhan yang melanjutkan, dll.). `#[allow]` hanya dipakai pada: `Kind` di `mcp.rs` (ukuran varian), `set_result` di `agent.rs` (banyak argumen), `home::remove_pointers` dan `Running.token` (belum terpakai).
- Rilis: versi 2.1.0 (`Cargo.toml`, `Cargo.lock`), `CHANGELOG.md`, `README.md`, `docs/PORTING.md` diperbarui. `.github/`, `installer/`, `scripts/` tidak merujuk Node/Electron dan tidak berubah.

## Belum dikerjakan / belum teruji
- Build asli dengan `tao`/`wry` (WebView2) dan clippy pada `window.rs` asli; `cfg(windows)` (`creation_flags`, `raw_arg`, `taskkill`); `--mcp-cursor` pada build rilis (`windows_subsystem = "windows"`).
- Skenario `base/tests/e2e-api.test.js` sebagai tes Rust (`base/` tidak ada di zip yang diterima), dan uji manual tiap halaman UI lewat `cargo run -- --server`.
- F5-TTS, whisper.cpp, Piper, graphify asli (hanya jalur tiruan/galat yang diuji).
- Retry stream berjalan senyap (tanpa kejadian `retry` ke UI).
- `legacy/node/` hanya berisi `desktop/main.cjs`; putuskan nasibnya setelah uji paritas.

## Verifikasi ulang (2026-12-07, build asli Linux dengan tao/wry)
- Pembaruan folder `rust` terbaru diterapkan ke hasil gabungan: `web/css/jobs.css`, tautan di `web/index.html`, dan `web/js/models.js` ("Pakai di tempat", kartu unduhan). Sisi Rust dari pembaruan itu (`scan_api_report`, `clean_base`, `gate_api`, rute model API, `put_settings`/`models_patch`) sudah ada di `apimodels.rs`/`safety_api.rs` gabungan, jadi tidak diduplikasi. Pesan "Ollama belum didukung" di versi itu tidak dipakai karena Ollama sudah penuh.
- Dengan `libgtk-3-dev` + `libwebkit2gtk-4.1-dev`: `cargo check --all-targets`, `cargo clippy --all-targets -- -D warnings` bersih (termasuk `window.rs` asli), `cargo test` = 131 lulus.
- `cargo run -- --server` + `curl`: rute bagian 1-4 membalas sesuai (state, catalog, voice, storage, ollama, graphify, api-list 409 UNSAFE, test/relink 404, connect cursor).
- Masih belum teruji: build target Windows (`cfg(windows)`, WebView2), `--mcp-cursor` pada build rilis, engine suara/graphify asli.
- CI Windows (GitHub Actions): `home.rs` kini mendahulukan `USERPROFILE` untuk penunjuk di folder rumah (`dirs::home_dir()` di Windows mengabaikan env, sehingga tes menulis ke profil runner dan saling mengganggu). Tes yang khusus Unix diberi `cfg(unix)`; tes `remap`, `find_cursor`, MCP "perintah tidak ada" dan graphify "install tanpa Python" disesuaikan untuk Windows.
