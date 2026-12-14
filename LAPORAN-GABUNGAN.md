# LAPORAN GABUNGAN — NeVa Agents v2.5.0 "LAN penuh"

Zip fondasi tidak ikut diunggah, jadi dasar penggabungan = zip Bagian 3 (fondasi + inti jaringan). Berkas milik Bagian 1 dan 2 ditimpa dari zip masing-masing sesuai §3 rancangan. Cargo.toml/Cargo.lock identik di ketiga bagian (tidak ada dependensi baru).

## Asal berkas
- **Bagian 1:** `src/lan_mcp.rs`, `src/mcp.rs`, `web/js/ext.js`, `tests/lan_mcp.rs`
- **Bagian 2:** `src/lan_box.rs`, `src/wslbox.rs`, `src/repos.rs`, `src/box_api.rs`, `installer/neva.iss`, `web/js/repo.js`, `tests/lan_box.rs`
- **Bagian 3:** `src/lan_net.rs`, `src/lan.rs`, `src/provision.rs`, `web/js/settings-lan.js`, `web/js/provision.js`, `web/css/lan.css`, `PANDUAN-LAN.md`, `README.md`, `tests/lan_net.rs`
- **CHANGELOG.md:** tiga blok penanda disatukan (blok 1 dari Bagian 1, blok 2 dari Bagian 2, blok 3 dari Bagian 3).
- **Dibuang:** `data/.token` (ikut tak sengaja di zip Bagian 2), `LAPORAN-BAGIAN-*.md` lama (ada di zip terpisah).

## Konflik & penyelesaian
Tidak ada berkas yang diubah dua bagian sekaligus. Bagian 1 dan 2 tidak menyentuh `lan.rs`, dan keduanya tidak meminta perubahan di sana.

## Hasil pemeriksaan §4.2
| Pemeriksaan | Hasil |
|---|---|
| `cargo check --all-targets` (rustc 1.91.1, Linux) | Lulus, 0 peringatan |
| `cargo test` penuh | **Lulus semua**: 175 unit + 9+11+10+10+3+5+2+3 tes lama + `lan_box` 5, `lan_mcp` 2, `lan_net` 8 |
| `cargo clippy -D warnings` | Gagal pada lint gaya (agent.rs, mcp.rs:553, lan.rs:127, tests/lan_net.rs:215); tidak memengaruhi perilaku, sebagian sudah ada di fondasi |
| `cargo fmt --check` | Tidak dijalankan (fondasi memang tidak rustfmt) |
| `node --check` semua `web/js/*.js` | Lulus |
| `STUB fondasi` / `todo!()` / `unimplemented!()` di `src/` | Kosong |
| Titik sambung §2.4 di `lan.rs` (3 `.merge`, hook `offload`, `bind`, caps `v/mcp/box`, `is_json_path`) | Utuh |
| Tanda tangan lintas modul (`lan_mcp::{bind,app,available,active,shutdown_all,routes}`, `lan_box::{routes,available,offload,box_target,...}`, `lan::{helper,call,enabled,log_note,Job,Helper}`) | Cocok (dibaca silang) |
| Rute `/lan/*` ganda | Tidak ada; rute biner (`/lan/box/import`) terdaftar di `is_json_path` |

Audit statis kode baru: tidak ada `.lock()` yang dipegang melewati `.await`; `unwrap()` hanya pada kunci Mutex; proses anak memakai `kill_on_drop` + `CREATE_NO_WINDOW`; panggilan memblokir di `lan_net` lewat `spawn_blocking`. **Belum teruji:** Windows/MSVC, dua laptop sungguhan, tampilan UI di peramban.

## Perbaikan sesudah CI Windows
`tests/lan_net.rs::fake_tools` membuat tata letak Linux saja, sehingga 2 tes gagal di Windows (Node/uv palsu tidak terbaca). Kini tata letak mengikuti OS (`node.exe`+`npm.cmd`, `uv.exe` di Windows). Kode aplikasi tidak diubah. Lint `assert_eq!(…, true)` ikut dibereskan.

## Perbaikan model F5-TTS hilang dari cache
`neva_voice.py`: error `FileNotFoundError` pada folder cache `models--…` kini dikenali sebagai cache rusak, sehingga repo itu dikarantina lalu diunduh ulang otomatis (sebelumnya hanya Errno 22 dan berkas terpotong). Jalur ckpt/vocab diperiksa tepat sebelum dimuat dan diberi awalan jalur panjang Windows bila >230 karakter. Pesan galat bila tetap gagal kini jelas.

## Catatan dari laporan bagian
- Bagian 2: `status.stale` = distro yatim; `status.orphan` tetap arti lama. `box_on(st)` sinkron memakai cache ≤15 dtk.
- Bagian 3: ada rute tambahan `/lan/prov/cancel`; `lan::addresses(prefer)` berubah tanda tangan (dipakai internal `lan.rs`).
- Bagian 1: server MCP `helper` tidak tersambung otomatis saat NeVa baru dibuka (tekan Sambung ulang).

## Daftar centang uji manual (dua laptop, kabel langsung)
- [ ] Kabel + IP manual 192.168.1.10/20 → kode `192.168.1.20:8899#…` → tambahkan di laptop utama
- [ ] WiFi + kabel aktif → kode kabel dipakai; uji kecepatan ratusan Mbps
- [ ] Firewall menolak → perintah tampil → setelah dijalankan tersambung
- [ ] `run_command` (npm, python) jalan di laptop 2
- [ ] MCP `runOn:"helper"`: alat muncul & terpanggil; cabut kabel → galat jelas; sambung ulang berhasil
- [ ] `lan.box=true`: ambil repo, pindai, `box_exec`; cabut kabel saat `box_exec` → tidak diulang
- [ ] Uninstall–install ulang → `neva-box` yatim dibersihkan
- [ ] "Pasang kelengkapan di laptop 2" → progres & komponen terpasang
- [ ] Semua sakelar mati → perilaku seperti v2.4.9

## Batasan yang diketahui
Lalu lintas LAN ditandatangani tetapi tidak dienkripsi (aman untuk kabel langsung saja); MCP yang butuh berkas laptop utama tidak cocok `runOn:"helper"`; keluaran `box_exec` dikirim setelah selesai; ruang kerja WSL lama tidak ikut pindah; pemasangan otomatis hanya Windows.
