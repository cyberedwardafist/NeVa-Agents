# NeVa Agents (Rust)

Asisten agen lokal: model GGUF pilihan sendiri, MCP + skill, akses komputer. Versi 2 ditulis ulang dalam Rust:
satu `.exe`, UI web tertanam, jendela WebView2 (tanpa Electron, tanpa Node).

> **Status:** porting bertahap. Fase 1 (inti) sudah ditulis tetapi **belum pernah dikompilasi**; fitur lain
> (chat, model, agen, MCP, suara) masih di `legacy/node/`. Lihat [docs/PORTING.md](docs/PORTING.md).

## Membangun (Windows)
Butuh: [Rust](https://rustup.rs) (toolchain MSVC) dan Visual Studio Build Tools.
```
cargo run                 # jendela desktop
cargo run -- --server     # server saja, URL dicetak di terminal
cargo build --release     # target\release\neva-agents.exe
```
Setelah build pertama berhasil, **commit `Cargo.lock`**.

## Rilis ke GitHub dan pembaruan otomatis
Langkah lengkap: [docs/GITHUB.md](docs/GITHUB.md). Ringkasnya:
```
git init && git add . && git commit -m "NeVa Agents 2"
git remote add origin https://github.com/<akun>/<repo>.git
git push -u origin main
.\scripts\release.ps1 2.0.0-alpha.1     # buat tag v2.0.0-alpha.1 dan dorong
```
Tag `vX.Y.Z` memicu `.github/workflows/release.yml`: build, unduh llama.cpp, buat installer (`NeVa-Agents-Setup-X.Y.Z.exe`),
zip portabel, `SHA256SUMS.txt`, lalu terbitkan di Releases (tag dengan `-` otomatis pre-release).

## Struktur
```
src/        kode Rust (home, config, storage, server, window)
web/        UI (HTML/CSS/JS), ditanam ke .exe saat build
installer/  skrip Inno Setup
legacy/     server Node asli (acuan porting)
```
# NeVa-Agents
