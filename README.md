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

1. Pasang versi yang sama di kedua laptop, satu jaringan Wi-Fi/kabel.
2. Laptop 2: **Pengaturan → Perangkat (LAN)** → nyalakan **Jadikan laptop ini pembantu** → **Salin kode**. Izinkan di Windows Firewall (Private).
3. Laptop utama: menu yang sama → tempel kode → **Sambungkan**. Model tetap dipilih di laptop utama.
4. Laptop 2 perlu punya alatnya sendiri: Node/Python/dll. untuk perintah, ComfyUI (konektor dinyalakan) untuk gambar/video, mesin suara untuk STT/TTS. Yang belum ada tetap dikerjakan laptop utama.

Jangan port-forward 8899 dan jangan nyalakan di Wi-Fi umum: tanda tangan mencegah perintah palsu, tetapi isi tidak dienkripsi.
