# NeVa Agents (Rust)

Asisten agen lokal: model GGUF pilihan sendiri, MCP + skill, akses komputer. Versi 2 ditulis ulang dalam Rust:
satu `.exe`, UI web tertanam, jendela WebView2 (tanpa Electron, tanpa Node).

> **Status:** semua fase porting sudah dipindah ke Rust dan lulus `cargo check` + `cargo test` di Linux (tanpa jendela).
> Build Windows asli (WebView2) dan beberapa jalur Windows/macOS belum dijalankan. Lihat [docs/PORTING.md](docs/PORTING.md) dan [docs/porting/penggabungan.md](docs/porting/penggabungan.md).

## Membangun (Windows)
Butuh: [Rust](https://rustup.rs) (toolchain MSVC) dan Visual Studio Build Tools.
```
cargo run                 # jendela desktop
cargo run -- --server     # server saja, URL dicetak di terminal
cargo build --release     # target\release\neva-agents.exe
```
`Cargo.lock` sudah disertakan; commit bersama kode.

## Rilis ke GitHub dan pembaruan otomatis
Langkah lengkap: [docs/GITHUB.md](docs/GITHUB.md). Ringkasnya:
```
git init && git add . && git commit -m "NeVa Agents 2"
git remote add origin https://github.com/<akun>/<repo>.git
git push -u origin main
.\scripts\release.ps1 2.1.0     # buat tag v2.1.0 dan dorong
```
Tag `vX.Y.Z` memicu `.github/workflows/release.yml`: build, unduh llama.cpp, buat installer (`NeVa-Agents-Setup-X.Y.Z.exe`),
zip portabel, `SHA256SUMS.txt`, lalu terbitkan di Releases (tag dengan `-` otomatis pre-release).

## Struktur
```
src/        kode Rust: server, agen, model/engine, MCP/skill, suara (voice/f5/whisper), storage_move, ollama, graphify, ...
tests/      tes integrasi per bagian (bagian1..4)
docs/porting/  laporan tiap bagian porting + catatan penggabungan
web/        UI (HTML/CSS/JS), ditanam ke .exe saat build
installer/  skrip Inno Setup
legacy/     acuan Node (hanya `desktop/main.cjs`; server Node asli ada di `base/` pada zip sumber)
```

## Dua laptop (LAN)

Panduan lengkap (kabel langsung, firewall, pembagian tugas, pemecahan masalah): [PANDUAN-LAN.md](PANDUAN-LAN.md).

1. Pasang versi yang sama di kedua laptop. Paling stabil: **satu kabel LAN langsung** (tanpa router); Wi-Fi/router juga bisa.
2. Laptop 2: **Pengaturan → Perangkat (LAN)** → **Laptop pembantu** → salin kode (pilih IP berlabel Kabel). NeVa mencoba membuat aturan firewall sendiri; bila tidak bisa, perintahnya tampil di layar.
3. Laptop utama: menu yang sama → **Laptop utama** → tempel kode → **Hubungkan**. Model AI tetap di laptop utama.
4. Di laptop utama kamu bisa mengukur kecepatan kabel, melihat kesiapan laptop 2 (Python, Node, Git, WSL, ...) dan memasang kekurangannya dari sana. Perintah, ComfyUI, suara, server MCP (per server), dan ruang kerja WSL (opsional) bisa dikerjakan laptop 2.

Jangan port-forward 8899 dan jangan nyalakan di jaringan umum: tanda tangan mencegah perintah palsu, tetapi isi tidak dienkripsi.
