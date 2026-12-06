# Changelog

## 2.0.0 (dalam pengerjaan)
- Penulisan ulang ke Rust (axum + WebView2 lewat tao/wry), menggantikan Node + Electron.
- Fase 6b: model API online (daftar, tambah, tes, hubungkan ulang) dengan pemeriksaan alamat API.
- Opsi "Pakai di tempat" untuk impor GGUF lokal dan kartu unduhan yang lebih rapi.
- Fase 6a: MCP, skill dari GitHub, pemeriksa keamanan; llama-server dan server MCP dihentikan saat aplikasi ditutup.
- Fase 5a: vault Obsidian (catatan otomatis, graf tautan, pencarian) dan tools note_save/note_search/graph_query.
- Fase 4a: agen dengan tools (berkas, perintah, web), izin dan persetujuan.
- Data selalu di folder `data` samping aplikasi (tidak lagi memakai ~/NeVaAgents di drive C secara otomatis).
- Fase 3b: unduhan Hugging Face dengan jeda/lanjut, job + progres, impor lokal salin/pindah, pemasang llama.cpp.
- Fase 2a/3a: chat tersimpan, run streaming dengan replay SSE, llama-server terkelola, registry model.
- Fase 1: lokasi penyimpanan, keamanan server, pengaturan, memori, berkas, jendela desktop.
- Pembaruan otomatis dari GitHub Releases (cek, unduh, verifikasi SHA256, pasang senyap).
- Installer Windows (Inno Setup) dan zip portabel, dengan llama.cpp dibundel.
- Server Node lama dipindah ke `legacy/node/` sebagai acuan porting.
