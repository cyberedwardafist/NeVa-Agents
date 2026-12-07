# Bagian 2 — MCP + Skill (penyempurnaan 6a) + tools komputer + server MCP Cursor

Status: **selesai penuh untuk Linux (diuji); cabang Windows/macOS BELUM DIUJI** (lingkungan kerja hanya Linux; lihat bagian (e)).
Dikompilasi dan diuji di sini lewat salinan tanpa `tao`/`wry` (pustaka GTK/WebKit tidak ada); selain `window.rs` kode identik.

## (a) Yang selesai

### Audit 6a — daftar selisih terhadap Node dan penutupnya
| # | Selisih ditemukan | Tindakan |
|---|---|---|
| 1 | `scan_zip_entries` tidak ada; pemeriksaan zip tertanam di `stage_github`, ukuran besar = galat keras (Node: peringatan, pengguna memutuskan) | Ditutup: `safety::scan_zip_entries` (+ `ZipEntryInfo`, `ZipScan`), dipanggil sebelum ekstraksi. Besar = temuan WARN seperti Node. Pengaman tambahan (sengaja, tidak ada di Node): arsip > 2 GiB terdeklarasi atau > 1 GiB tertulis ditolak. |
| 2 | Hasil unduhan tidak kedaluwarsa di dalam modul (hanya timer di handler) | Ditutup: TTL 10 menit di `skills.rs` (`purge_expired`, dicek lazy), `discard_all()` dipanggil di `server::shutdown`. |
| 3 | Unduhan repo tanpa batas ukuran (memori) | Ditutup: batas 300 MB (Node tidak membatasi). |
| 4 | Frontmatter: kutip dibuang tidak berpasangan | Ditutup: `strip_pair_quotes` (pasangan sama saja, seperti regex Node). |
| 5 | Urutan `refs` skill tidak deterministik | Ditutup: diurutkan. |
| 6 | `use_skill`: format keluaran dan pesan galat beda dari Node | Ditutup (`tools.rs`): `# Skill: nama`, `(folder: …)`, "Berkas pendukung (baca dengan read_file bila perlu):", "Skill \"x\" tidak ditemukan.". **Beda disengaja:** skill yang dimatikan pengguna tidak dimuat model (Node tetap memuat). |
| 7 | `mcp.rs`: server dimulai berurutan (satu `npx` lambat menahan semua) | Ditutup: `join_all` di `connect_all` dan `save_servers`. |
| 8 | `mcp.rs`: batas waktu sambung 60 dtk tidak mematikan proses (yatim) | Ditutup: sambungan yang sedang dibuka disimpan di `slot` dan ditutup saat timeout. |
| 9 | `mcp.rs`: kejadian "server terputus" dikirim sebagai `mcp-closed` yang tidak didengar UI | Ditutup: kini SSE `mcp` berisi status penuh (seperti `change` di Node), lewat `status_of`. |
| 10 | `mcp.rs`: sambungan lama yang sudah diganti bisa menandai sambungan baru "terputus" | Ditutup: dicek `Arc::ptr_eq`. |
| 11 | `mcp.rs`: hanya proses langsung yang dimatikan (cucu proses `npx → node` yatim) | Ditutup: grup proses di Unix (`kill -KILL -- -pid`), `taskkill /T` di Windows. |
| 12 | Konfigurasi tersimpan berisi `null` (`command`, `url`, `cwd`, `headers`); `headers: null` ikut ke UI | Ditutup: bidang kosong dihilangkan seperti `undefined` Node; `args`=`[]`, `env`=`{}` bawaan. |
| 13 | `permissions.rs`: risiko `ui` dan `mcp` jatuh ke cabang bawaan (tanpa alasan di dialog) | Ditutup: `ui` → "Mengendalikan komputer / membuka aplikasi", `mcp` → "Alat dari server MCP" (persis Node); sisanya sudah sama (tanya/auto-edit/penuh lewat SSE). |
| 14 | `agent.rs`: prompt sistem menyatakan "Belum tersedia… mengendalikan aplikasi/layar" | Ditutup: kalimat dihapus, aturan kerja menyebut aplikasi/tangkapan layar/MCP. |
| 15 | `result.images` selalu kosong | Ditutup: tool boleh mengisi `ToolCtx.images`; ditulis ke `result.images` lewat `set_result_img`. |

Sudah sama dan tidak diubah: format nama alat `mcp__<server>__<alat>`, batas 5 menit per panggilan, status `menyambung/siap/terputus/galat/mati`, masking `env`/`headers`/kredensial URL, `cwd`, `headers` HTTP + `Mcp-Session-Id`, balasan SSE, `normalize_input` (`mcpServers`, `servers`, objek tunggal, peta langsung), `parse_github`, cabang `tree/<branch>`, `walk_skill_dirs`, `install_from_dir`, `remove_source`, `list_sources`.
Node **tidak** punya "perintah satu baris" di `normalizeInput` (UI yang menyusun JSON `mcpServers`), jadi tidak ada yang dipindah. Node juga tidak mendukung token GitHub/repo privat, jadi tidak ditambahkan.

### Tools komputer (`src/computer.rs`)
`open_path`, `launch_app`, `screenshot`, `send_keys` (risiko `ui`): Windows via PowerShell (`-NoProfile -NonInteractive -ExecutionPolicy Bypass`), macOS (`open`, `screencapture`, `osascript`), Linux (`xdg-open`, `gnome-screenshot`/`scrot`/`import`/`grim`, `xdotool`). Tanpa jendela konsol di Windows. Tangkapan disimpan di folder `shots` ("tangkapan") dan ditampilkan lewat `result.images`.
- `computer::open_target(target) -> ProcOut{code,out,timed_out}` dan `open_target_ok(target) -> Result<(),String>` (tidak pernah galat, sama dengan Node). `server.rs::open_target` kini memanggilnya (handler `open-dir`, `open-home`, `open-models-dir`, Obsidian tidak dipindah).
- Beda dari Node: `launch_app` di Linux membiarkan aplikasi tetap hidup (Node mematikannya setelah 3 dtk).
- Node **tidak** mengirim gambar hasil tool ke model (hanya ke UI); Rust sama. (Catatan berkas bagian 2 menyebut "dikirim ke model bila mendukung": tidak ada padanannya di `agent/loop.js`.)

### Server MCP Cursor (`src/cursor_mcp.rs`)
`neva-agents --mcp-cursor` (ditangani di `main.rs` sebelum server/jendela; stdout hanya JSON-RPC). Alat `cursor_open`, `cursor_agent`; env `CURSOR_COMMAND`/`CURSOR_AGENT_COMMAND`; pencarian PATH + lokasi umum per OS. Permintaan jalan paralel (cursor_agent panjang tidak menahan `ping`).
- Beda dari Node (keamanan): untuk `.cmd/.bat` di Windows argumen dikutip dan `"`→`'`, `%`→`％`, baris baru→spasi (Node meneruskan argumen mentah ke `cmd.exe` → injeksi perintah lewat teks prompt).
- `cursor_open` tidak mematikan pohon proses saat timeout (supaya editor tidak tertutup); `cursor_agent` mematikannya.

## (b) Berkas
Baru: `src/computer.rs`, `src/cursor_mcp.rs`, `tests/bagian2_skills_mcp.rs`, `tests/bagian2_agent.rs`, `docs/porting/bagian-2.md`.
Diubah: `src/safety.rs` (tambah di akhir + tes), `src/skills.rs`, `src/mcp.rs`, `src/tools.rs`, `src/permissions.rs`, `src/agent.rs`.
Zona bersama (ringkasan diff):
- `main.rs`: `mod computer;` dan `mod cursor_mcp;` + blok `--mcp-cursor` di awal `main()`.
- `server.rs`: isi `open_target` (4 baris) dan satu baris `app.skills.discard_all();` di `shutdown`. Tidak ada `.merge`, field `AppState`, atau perubahan router (bagian ini tidak punya rute baru).
- `tools.rs`: `ToolCtx` +2 field (`shots_dir`, `images`); `definitions()` jadi `let mut v = vec![…]; v.extend(crate::computer::tools()); v`; `describe` jatuh ke `computer::describe`; satu arm di `run`; `use_skill` ditulis ulang.
- `agent.rs`: `ToolCtx { shots_dir, images }` di konstruktor, `set_result_img`, dua perubahan teks prompt.
- `Cargo.toml`, `config.rs`: **tidak diubah** (tidak ada dependensi baru; tes memakai dependensi biasa `reqwest/axum/zip/tokio`).

## (c) Tes
`cargo test` (di salinan tanpa jendela): **48 lulus, 0 gagal** (32 unit termasuk `scan_zip_entries`, `strip_pair_quotes`, TTL stage, pembentuk skrip komputer, protokol/pencarian Cursor; 10 di `bagian2_skills_mcp`; 6 di `bagian2_agent`).
- `bagian2_skills_mcp`: skill aman langsung terpasang/toggle/hapus; berisiko → 409 + laporan, Batal membersihkan folder sementara, Lanjutkan memasang; zip slip & symlink dilaporkan dan tidak pernah diekstrak; repo tanpa skill/tidak ada/URL buruk/token tak dikenal; MCP berisiko ditahan sampai `force`; MCP aman (server `--mcp-cursor`) siap + alat terdaftar; restart/toggle/hapus; format input & masking rahasia; proses anak berhenti setelah SIGINT; MCP HTTP (header, id sesi, balasan SSE).
- `bagian2_agent` (LLM tiruan kompatibel-OpenAI, program tiruan di PATH): 4 tools komputer lewat chat sungguhan (argumen, folder kerja, gambar via `/api/file`), persetujuan/penolakan `ui` dan `mcp`, tanpa alat tangkapan layar/xdotool, `open-models-dir`, tool MCP Cursor + env konfigurasi digabung env proses, `use_skill`, daftar skill di prompt.
Perintah: `cargo test --test bagian2_skills_mcp --test bagian2_agent` dan `cargo test`.
`cargo clippy --all-targets`: tidak ada peringatan baru di berkas bagian ini (peringatan lama di `agent.rs:210` `set_result`, `mcp.rs` ukuran varian, `safety.rs`); `-D warnings` penuh gagal karena peringatan lama itu.

## (d) Ditunda / keterbatasan
- Windows/macOS tidak dijalankan; kode `cfg(windows)` (creation_flags, `raw_arg`, taskkill) hanya ditinjau terhadap API tokio 1.54.
- Spawn MCP Windows (`cmd /c` untuk non-`.exe`) tidak diubah dari 6a; path dengan spasi pada perintah non-`.exe` belum dikutip khusus.
- Modus `--mcp-cursor` pada build rilis Windows (`windows_subsystem = "windows"`): stdio diwarisi dari klien MCP lewat pipa, harus dicoba di Windows.
- Bagian "Mode"/"Pengetahuan" di `build_system_prompt` tidak disentuh (milik bagian 3/4).

## (e) Untuk penggabung
- `ToolCtx` diubah di `tools.rs` + satu konstruktor di `agent.rs`; bagian 1 (konektor `comfyui_generate` menyimpan gambar) bisa memakai `ctx.images` dan `ctx.shots_dir`. Bila bagian lain juga menambah field `ToolCtx`, gabungkan di dua tempat itu.
- Urutan tools: 15 bawaan → 4 komputer (`v.extend(computer::tools())`) → tambahkan `connectors::tools()` setelahnya → MCP dimuat dinamis di `agent.rs`.
- `open_target` ganda: pertahankan satu di `computer.rs`; bagian 4 (`/api/engine/open-download`) cukup `computer::open_target_ok(url)`.
- Konfigurasi katalog "cursor" (bagian 1): `command = current_exe()`, `args = ["--mcp-cursor"]`, `env.CURSOR_COMMAND`/`CURSOR_AGENT_COMMAND` opsional — sudah teruji bekerja lewat `mcp.rs`.
- `Cargo.lock` tidak disertakan (dilarang); tes memakai harness lokal tanpa `tao/wry`.
