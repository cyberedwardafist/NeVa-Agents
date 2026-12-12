# Bagian 1 — Model API online + tes koneksi + gerbang keamanan + katalog/konektor (fase 6b)

> **STATUS: BELUM DIKOMPILASI.** Lingkungan pengerjaan tidak punya `cargo`/jaringan. Semua kode ditulis dengan membaca
> kode Rust yang ada dan Node sebagai acuan, lalu diperiksa manual (keseimbangan kurung, tanda tangan fungsi, tipe).
> Tidak ada tes yang sempat dijalankan. Penggabung **wajib** menjalankan `cargo check`, `cargo clippy -- -D warnings`, `cargo test`.

## (a) Yang selesai, rute per rute

| Rute | Berkas | Catatan kesetaraan dengan Node |
|---|---|---|
| `POST /api/models/api-list` | `apimodels.rs` | `clean_base` → `gate_api` → `GET {base}/models` (timeout 10 dtk); 401/403 = "Kunci API ditolak (…)"; status lain = pesan "ketik nama manual"; hasil dedup + urut (`BTreeSet`) |
| `POST /api/models/add-api` | `apimodels.rs` | gerbang dulu, lalu validasi nama; lewati duplikat (apiName + baseUrl); ctx bawaan 128000 (`Number(x)||128000`); `makeActive` bawaan true; kunci hanya di registri |
| `POST /api/models/:id/test` | `apimodels.rs` | `{ok,host,count,listed}` atau `{ok,host,note}` bila server terhubung tanpa daftar; 404 "Bukan model API." |
| `POST /api/models/import-external` | `apimodels.rs` | memakai `settings.engine.openaiUrl/Key`, timeout 8 dtk; seperti Node tidak membuang duplikat |
| `POST /api/models/:id/relink` | `apimodels.rs` | hanya `source:"local"`; "Pecahan belum lengkap, kurang: …"; hentikan llama bila model itu termuat; jalur disimpan relatif bila di dalam folder model (`to_stored`), `linked` = semua pecahan di luar folder model |
| `GET /api/catalog` | `apps.rs` | `public_catalog()` tanpa `config`, dengan `cmd` |
| `POST /api/apps/:id/connect` | `apps.rs` | `mcp` → `scan_mcp` + `save_servers`; `builtin` → `scan_connector_report` + `settings.connectors[id]` dengan `enabled:true` |
| `POST /api/apps/:id/disconnect` | `apps.rs` | `mcp` → `remove_server`; `builtin` → `enabled:false` |
| `PUT /api/settings` (diubah) | `server.rs` | TODO hilang: gerbang untuk `connectors.<id>.enabled` (app `builtin`) dan untuk `engine.openaiUrl/openaiKey` (hanya bila URL berubah atau kunci dikirim sebagai teks) |
| `PATCH /api/models/:id` (diubah) | `server.rs` | model API: `apiName`, `baseUrl` (dibersihkan), `apiKey`, `clearKey`, `ctxSet`, gerbang bila alamat/kunci berubah. Penolakan `via:"ollama"` dibiarkan (bagian 4) |

Lainnya:
- **Gerbang keamanan**: `safety_api.rs` — `scan_connector`, `scan_connector_report`, `scan_api_endpoint`, `scan_api_report`, `host_of`.
- **Katalog**: `catalog.rs` + `catalog.json` — 5 sumber skill + 20 aplikasi (= 25 entri), diekspor langsung dari `catalog.js` lalu hanya konfigurasi **cursor** diganti ke `{EXE} --mcp-cursor`.
- **Konektor bawaan**: `connectors.rs` — `anythingllm_ask` (net), `comfyui_generate` (net), `upscayl_run` (exec), `buzz_transcribe` (exec). Hanya aktif bila `enabled`.
- **Registri model** (`registry.rs`): ditulis atomik dengan izin `0600` di Unix.
- **Klien stream** (`chatstream.rs`) — hasil audit: versi lama **tidak** punya retry. Ditambahkan: retry 429/5xx/jaringan (408,425,429,500,502,503,504,529) dengan jeda bertahap + `Retry-After` (maks 30 dtk), 429 kuota habis tidak diulang, mesin lokal (127.x/localhost/::1) 0 retry bawaan, batas waktu jawaban pertama (120 dtk), aliran macet (120 dtk), ingatan penolakan `stream_options` per alamat, `tool_choice:"auto"`, pesan 429/5xx "sudah dicoba ulang beberapa kali". `chat_stream` tetap bertanda tangan sama; varian baru `chat_stream_opts` + `StreamOpts` untuk tes.

## (b) Berkas baru dan perubahan zona bersama

Baru: `src/safety_api.rs`, `src/apimodels.rs`, `src/catalog.rs`, `src/catalog.json`, `src/apps.rs`, `src/connectors.rs`, `tests/bagian1_api_models.rs`, `docs/porting/bagian-1.md`.

Lama diubah (banyak): `src/registry.rs` (fungsi `write` + hapus impor `atomic_write`), `src/chatstream.rs` (bagian `chat_stream` + pesan 429/5xx + tes).

Zona bersama (ringkasan diff):
- `src/main.rs`: `mod apimodels; mod apps; mod catalog; mod connectors; mod safety_api;` (5 baris, setelah `mod agent;`).
- `src/server.rs`: (1) `.merge(crate::apimodels::routes())` dan `.merge(crate::apps::routes())` tepat sebelum `.fallback(fallback)`; (2) `put_settings`: baca `force` sebelum dihapus + blok gerbang menggantikan komentar TODO; (3) `models_patch`: blok model API menggantikan komentar "menunggu gerbang". **Tidak ada field `AppState` baru** (bagian 1 tidak butuh).
- `src/agent.rs` (di luar daftar resmi, perubahan kecil dan perlu): field `workspace_dir` di `Env`; `defs.extend(crate::connectors::tools(...))` setelah `tools::definitions()`; sebelum `tools::run(...)` ada cabang `if connectors::is_connector(&name) {...} else {...}` (hasilnya ditampung di `result`). Alasan: daftar tools dibentuk di `agent.rs`, bukan `tools.rs`, dan konektor butuh `settings` yang tidak ada di `ToolCtx`.
- `src/tools.rs`: satu baris — cabang `_ =>` di `describe()` kini `crate::connectors::describe(name, a)`.
- `Cargo.toml`: blok `# --- bagian 1 ---` + `[dev-dependencies]` kosong (tidak ada dependensi baru; tes memakai `axum`/`tokio`/`reqwest` yang sudah ada).
- `config.rs`: tidak diubah (default `connectors.*` sudah ada).
- `SECRETS` di `server.rs`: tidak diubah (kunci model hidup di registri, bukan di settings; `connectors.anythingllm.apiKey` sudah tercakup).

## (c) Tes (belum dijalankan)

Perintah: `cargo test` (atau `cargo test bagian1` untuk integrasi).
- Unit `safety_api.rs`: alamat wajar lolos / http luar + kunci = danger / `['warn']` tanpa kunci / LAN / kredensial di URL; konektor shell = danger, program asli aman.
- Unit `apps.rs`, `catalog.rs`: isi katalog, `build_app_config` (cursor, github, filesystem), `builtin_values`, `public_catalog`.
- Unit `apimodels.rs`: `clean_base`, `ctx_from`, `gate_api`.
- Unit `connectors.rs`: tools hanya saat `enabled`, templat workflow, workflow bawaan, `describe`.
- Unit `chatstream.rs` (server axum tiruan): teks+usage+header kunci; tool call terakit; 401 tanpa ulang; 429 + `Retry-After` lalu sukses; 429 kuota tidak diulang; 503 berulang lalu gagal; lokal tanpa ulang; `stream_options` ditolak lalu diingat; batas waktu jawaban pertama; aliran macet; pembatalan saat menunggu ulang; galat di tengah aliran; `describe_http_error`; `is_loopback`/`retry_after`.
- Integrasi `tests/bagian1_api_models.rs` (biner `--server`, `NEVA_HOME` sementara): api-list + add-api (ctx 128k, kunci tak bocor, registri 0600), test koneksi, duplikat/nama kosong, PATCH ctx→`ctxSet`/ganti & hapus kunci, 409 UNSAFE + `force`, alamat tidak valid, 404, katalog, konektor jauh ditahan / lokal aktif / disconnect, jalan pintas `PUT /api/settings` (konektor dan `engine.openaiUrl`), import-external.
- **Tidak ada tes** untuk `relink` sukses (butuh berkas GGUF) dan untuk tools konektor yang memanggil layanan luar — hanya jalur 404 dan unit murni.

## (d) Keterbatasan / sengaja ditunda

- **Belum dikompilasi** (lihat atas). Area paling berisiko: `connectors.rs::run_process` (`creation_flags` di Windows tanpa impor trait — tokio menyediakannya sebagai metode bawaan), `chatstream.rs` cabang `other =>` di pengiriman (pola `Result<Result<..>,Elapsed>`), makro `json!` dengan kunci `(id.clone())` di `apps.rs`, closure `fake()` di tes `chatstream.rs` (tipe handler `H`), `registry::update` yang menyimpan `apiKey:null` untuk `clearKey` (Node juga menyimpan null).
- Retry **tidak** memancarkan kejadian `retry` ke UI (Node memancarkannya); menambah varian `Ev::Retry` akan memecah `match` di `agent.rs`. Ditunda; retry berjalan senyap.
- Hasil tools konektor hanya teks: Node juga mengembalikan `images` agar gambar ditampilkan; `ToolOut` Rust belum punya bidang gambar (jalur file dicantumkan di teks).
- `comfyui_generate`: nama berkas dari server ComfyUI dibersihkan (hanya nama akhir) — sedikit lebih ketat dari Node (anti path traversal).
- Pesan galat jaringan di `api-list` memakai teks Indonesia ("sambungan gagal…", "waktu habis") bukan kode `ECONNREFUSED` seperti Node.
- Server MCP `--mcp-cursor` dibuat **bagian 2**; bagian ini hanya menghasilkan konfigurasi `command=<exe saat ini>`, `args=["--mcp-cursor"]` dan mengujinya di unit test `apps.rs`.

## (e) Yang harus dicek penggabung

1. `cargo check/clippy/test` bersih; perbaiki tipe/lifetime bila ada.
2. Tidak ada rute ganda: bagian 1 mendaftarkan `/api/models/api-list`, `/add-api`, `/import-external`, `/api/models/:id/test`, `/api/models/:id/relink`, `/api/catalog`, `/api/apps/:id/connect|disconnect`. Pastikan bagian lain tidak mendaftarkan yang sama.
3. `agent.rs`: bagian 2 juga menambah tools (komputer) — gabungkan di tempat yang sama (`defs.extend(...)`) dan cabang dispatch (`is_connector` / `computer::...`); pastikan tidak ada nama tool ganda (target: 15 bawaan + 4 konektor + 4 komputer + MCP).
4. `tools.rs::describe`: bagian 2 mungkin juga mengubah cabang `_ =>`; satukan (panggil `computer::describe` lalu `connectors::describe`).
5. `open_target` ganda (bagian 2/4) tidak menyentuh bagian ini.
6. `Cargo.toml`: blok bagian 1 hanya komentar + `[dev-dependencies]` kosong; hapus duplikat tabel `[dev-dependencies]` bila bagian lain menambahkannya.
7. Jalankan UI: Pengaturan → Model → "Tambah API", "Uji koneksi", "Cari berkas…"; halaman Aplikasi/Katalog (`web/js/models.js`, `web/js/ext.js`).
