# Changelog

## 2.0.0 (dalam pengerjaan)
- Penulisan ulang ke Rust (axum + WebView2 lewat tao/wry), menggantikan Node + Electron.
- Fase 1: lokasi penyimpanan, keamanan server, pengaturan, memori, berkas, jendela desktop.
- Pembaruan otomatis dari GitHub Releases (cek, unduh, verifikasi SHA256, pasang senyap).
- Installer Windows (Inno Setup) dan zip portabel, dengan llama.cpp dibundel.
- Server Node lama dipindah ke `legacy/node/` sebagai acuan porting.
