# NeVa Agents

Asisten agen lokal bergaya Claude — **tanpa kepribadian**, satu folder penyimpanan, model AI lokal pilihanmu sendiri, MCP + skill, dan akses ke komputermu. Aplikasi lain (GitHub, Notion, Cursor, dll.) dihubungkan lewat **Ekstensi → Konektor**.

## Menjalankan
```
Windows : klik dua kali  Mulai-NeVa.bat      (butuh Node.js 20+)
Mac/Linux: ./mulai-neva.sh
Manual  : npm install && npm start
```
Peramban terbuka otomatis. Pertama kali kamu akan melihat animasi logo, lalu halaman kosong tanpa model. **Tidak ada model yang terpasang otomatis.**

## Tampilan & navigasi
Sidebar bergrup (Utama, Kemampuan, Bicara, Pengaturan, Percakapan) dengan tautan langsung ke tiap tab: `#/ekstensi/skill|mcp|konektor`, `#/pengaturan/umum|izin|mesin|suara|memori|tampilan`. Beranda `#/` = kotak tanya + strip ringkas; chat kosong di `#/baru`. Pengaturan → **Tampilan**: tema, warna aksen, keburaman kaca, latar, kepadatan, lebar sidebar & kolom chat, ukuran teks (disimpan di peramban).

## Mode: Chat · Voice · Live · Standby
Pemilih mode ada di kotak ketik (tombol “Chat ⌄” di kanan bawah); tombol mikrofon di sebelahnya langsung membuka Voice. Semua mode memakai **satu percakapan** yang sama (riwayatnya tersimpan seperti chat biasa).

| Mode | Fungsi |
|---|---|
| **Chat** | Antarmuka ketik biasa. |
| **Voice** | Layar bicara-dengar: mikrofon terus dipantau (VAD adaptif), ucapanmu dikenali lewat Whisper, jawaban **dibacakan per kalimat selagi model masih menulis**, bisa **disela** dengan bicara, **percakapan terus** (otomatis mendengar lagi), tahan **Ctrl+Spasi** = tahan-untuk-bicara, Spasi = bicara/berhenti, Esc = keluar. Kode tidak dibacakan (“kodenya kutampilkan di layar”). Izin tool bisa dijawab dengan suara (“izinkan” / “tolak”). |
| **Live** | Voice + **kamera atau layar** penuh. Tangkapan terbaru ikut dikirim ke model tiap giliran bicara (butuh model vision / mmproj; model tanpa vision hanya diberi catatan teks). Tombol: kamera, bagikan layar, balik kamera. |
| **Standby** | **Pulau kecil melayang** di tepi layar yang siaga menunggu kata panggil (“Hai Neva”, bisa diganti di Pengaturan → Suara). Klik = buka kartu, **tahan diam ±0,6 dtk = bagikan layar**, seret = pindah ke tepi mana pun. Berjalan di dalam jendela NeVa (bukan widget tingkat-OS). |

**Menyiapkan suara (sekali):** Pengaturan → **Suara**.
- *Pengenalan suara*: pasang [whisper.cpp](https://github.com/ggml-org/whisper.cpp/releases) (`whisper-server`), lalu tekan **Unduh** model suara (small ≈ 488 MB, kamu yang memicu — tidak ada unduhan otomatis). Alternatif: alamat server kompatibel OpenAI (`/v1/audio/transcriptions`).
- **F5-TTS + distil-whisper (disarankan)**: Pengaturan → Suara → tile paling atas. Tekan **Pasang mesin suara** (Python venv + PyTorch + F5-TTS + faster-whisper + model, semuanya di folder jenis data “Suara”, ada animasi per langkah). Lalu **Unggah suara** (6–12 detik, satu pembicara): NeVa memotong/merapikan rekaman, mentranskripnya, memuat model, dan membuat contoh suara, tiap langkah beranimasi. Teks rekaman bisa kamu perbaiki sendiri (teks yang tepat = suara lebih mirip). **Uji coba** menampilkan waktu pembuatan dan pemutar audio, plus **Uji pendengaran** lewat mikrofon. Model suara bawaan **IndoF5** (bahasa Indonesia); F5-TTS v1 (Inggris/Mandarin) dan model kustom juga bisa. Catatan: model **distil-whisper hanya mengerti bahasa Inggris**; untuk pendengaran bahasa Indonesia pilih `large-v3-turbo` di “Model pendengaran”. Tanpa GPU NVIDIA, F5-TTS berjalan di CPU dan lambat.
- *Suara balasan*: bawaan memakai suara browser (tanpa pasang apa pun). Untuk suara lebih bagus pilih **Piper** (biner + berkas `.onnx`) atau server kompatibel OpenAI (`/v1/audio/speech`, mis. Kokoro-FastAPI). Folder suara: jenis data “Suara” (bawaan `<induk>/suara`).
- Di mode suara, NeVa menjawab ringkas dan lisan (prompt sistem otomatis menyesuaikan).

## Memasang model lokal (“+ Model lokal”)
1. Tekan **+ Model lokal** (di pemilih model, halaman Model, atau otomatis saat mengirim pesan tanpa model).
2. Tempel tautan GGUF Hugging Face, mis.  
   `https://huggingface.co/huihui-ai/…/resolve/main/….gguf`  
   Juga bisa halaman repo (kamu memilih kuantisasi) atau `hf.co/user/repo:Q4_K_M`. Model pecahan (`-00001-of-0000N`) dikenali.
3. NeVa menampilkan halaman pemasangan ala Steam: **Mengunduh** (4 koneksi paralel, jeda/lanjut, tahan putus, kecepatan + sisa waktu) → **Memverifikasi** (sha256 dari Hugging Face) → **Memasang mesin** (hanya bila belum ada: llama.cpp resmi dipilih sesuai OS/GPU) → **Menyiapkan** → **Memuat** → **Siap**.
4. Kalau pemasangan dimulai dari sebuah perintah, perintah itu **otomatis dijalankan** begitu model siap.

### Sudah punya berkas GGUF? (tanpa unduh ulang)
Di dialog **+ Model lokal** pilih tab **Dari file di komputer**, lalu **Telusuri…** (bisa melihat semua drive/hardisk) atau tempel path langsung, mis. `D:\Model\model-Q4_K.gguf`. NeVa memeriksa berkas (header GGUF, kuantisasi, ukuran, kelengkapan pecahan `-0000N-of-0000M`), lalu pilih:
- **Pakai di lokasi aslinya** (disarankan): tidak menyalin apa pun, langsung siap. Hardisk harus tetap tersambung. Menghapus model hanya melepasnya dari daftar; berkas aslimu aman.
- **Salin** ke penyimpanan NeVa (dengan progres; cek ruang disk dulu) atau **Pindahkan** (instan di disk yang sama).

### Pilih mesin per model: llama.cpp atau Ollama
Setiap kali menambah model (tautan maupun file) kamu memilih **Jalankan model dengan**: **llama.cpp** (bawaan NeVa) atau **Ollama**. Pilihan bisa diganti kapan saja lewat **Atur**. **Perpindahan mesin otomatis**: saat kamu memakai model Ollama lalu berpindah ke model llama.cpp (atau sebaliknya, atau ke model llama.cpp lain), NeVa melepas memori mesin sebelumnya dan memuat yang baru sendiri — tidak ada yang perlu diatur manual. Pengaturan → “Mesin bawaan” hanya pilihan awal di dialog Tambah model. Kartu model memberi ikon kecil + label mesinnya. Memilih Ollama saat Ollama belum terpasang/berjalan ditolak dengan pesan jelas.

### Folder model & memindahkan ke disk eksternal
- Unduhan lewat tautan masuk ke **Folder model** (`models/<nama-model>/` di lokasi penyimpanan). Di halaman **Model**: **Buka folder** dan **Ubah lokasi…** (pindahkan model ke disk lain, yang terpasang ikut dipindahkan).
- Mau memindahkan model? Cut saja berkasnya di Explorer/Finder. NeVa menandai model itu **“berkas tidak ditemukan”**; tekan **Cari berkas…** dan tunjuk lokasi barunya — tanpa unduh ulang.
- Dengan model berjalan lewat **Ollama**, saat pemasangan NeVa mendaftarkannya ke Ollama (`ollama create` menyalin ke penyimpanan Ollama). Sesudah itu berkas .gguf aslinya boleh dihapus: model ditandai **“sudah di Ollama”** dan tetap jalan. Dengan llama.cpp berkas .gguf dibaca langsung, jadi harus tetap ada.

Mesin lain: Ollama (impor model yang sudah ada) atau server OpenAI-compatible (LM Studio dll.) — Pengaturan → Mesin & model.

## Kemampuan agen
- **Komputer**: baca/tulis/ubah berkas, cari, jalankan perintah (PowerShell/bash), buka berkas/URL/aplikasi, tangkapan layar, kirim tombol.
- **Cursor** kini server MCP bawaan (`server/mcp/servers/cursor.mjs`): hubungkan di Ekstensi → Konektor → Cursor. Alatnya tetap `cursor_open` dan `cursor_agent`.
- **Web**: cari (DuckDuckGo) dan baca halaman.
- **Skill**: pasang dari repo GitHub mana pun yang berisi `SKILL.md` (obra/superpowers, mattpocock/skills, vercel-labs/agent-skills, …) di Ekstensi → Skill.
- **MCP**: tambah server stdio/HTTP (format sama dengan Claude Desktop/Cursor), ada preset siap pakai.
- **Konektor** (galeri aplikasi): kartu aplikasi siap hubung (GitHub, Notion, Slack, Supabase, PostgreSQL, Figma, Cursor, ComfyUI, AnythingLLM, dll.) dengan formulir token/pengaturan sendiri, ditambah tombol **Tambah aplikasi** untuk server MCP apa pun (program lokal, URL, atau tempel JSON). Aplikasi baru cukup ditambah sebagai satu entri di `server/catalog.js` (`apps`).
- **Konektor**: AnythingLLM (RAG), ComfyUI (gambar), Upscayl, Buzz (transkripsi) — Ekstensi → Konektor.
- **Memori bersama** lintas percakapan, **daftar tugas** langsung, chat berjalan terus di server walau jendela ditutup.

## Keamanan
- Server hanya `127.0.0.1`, token rahasia per-instalasi (cookie HttpOnly), pemeriksaan Host/Origin (anti DNS-rebinding/CSRF).
- Mode izin: **Tanya dulu** (bawaan) / **Edit otomatis** / **Akses penuh**. Perintah yang pasti merusak (`rm -rf /`, `format`, `mkfs`, …) diblokir di semua mode.
- Rahasia (token HF, API key) disamarkan di UI.

### Pemeriksaan saat menambah skill, server MCP, atau konektor

Setiap kali kamu memasang skill dari GitHub, menambah server MCP (katalog, URL, perintah, atau JSON), atau menghubungkan konektor, NeVa memeriksanya dulu. Tidak ada yang dijalankan selama pemeriksaan.

- **Lolos** → langsung dipasang, tanpa dialog tambahan.
- **Ada yang mencurigakan** → muncul dialog yang menyebut *bagian mana* dan *kenapa*, dengan pilihan **Lanjutkan** (dipasang seperti biasa) atau **Batal** (tidak ada yang dipasang atau diubah).

Yang diperiksa: skill (instruksi pembajak agen, unduh-lalu-jalankan, perintah tersamar, akses kunci/kata sandi, penampung data pihak ketiga, karakter tak terlihat, berkas biner, tautan simbolik, zip-slip), server MCP (shell/kode inline, paket npm/PyPI tak dikenal atau mirip paket resmi, paket dari git/URL, folder terlalu luas, `http://` dengan token, env yang membajak proses, Docker berhak istimewa), dan konektor (URL tanpa enkripsi, program yang dijalankan, berkas workflow yang sensitif). Pemeriksaannya heuristik: lolos bukan jaminan, dan temuan bisa saja salah baca. Gerbangnya ada di server (jawaban `409 UNSAFE` sampai klien mengirim `force: true`), jadi tidak bisa dilewati lewat jalur API lain. Kode: `server/safety.js`.

## Penyimpanan: kamu yang memilih lokasinya
Saat pertama dijalankan NeVa **menanyakan di mana menyimpan data** (daftar drive + ruang kosong, penelusur folder, tombol “Buat folder”). Tidak ada yang otomatis ke drive C. Setelah itu bisa diubah kapan saja di **Pengaturan → Memori & penyimpanan** atau lewat tombol **Ubah lokasi…** di halaman Model.

- **Folder induk** + **folder sendiri per jenis data**: Model AI, Mesin & alat, Vault Obsidian, Data percakapan, Skill, MCP, Suara, GGUF untuk Ollama, Ruang kerja, Tangkapan layar, Log, Cache, Berkas sementara. Mis. model di `E:\Model`, vault di `D:\Obsidian\NeVa`, sisanya di `D:\NeVaData`.
- Cache npm/pip/Hugging Face dan TEMP semua proses yang dijalankan NeVa (llama-server, MCP, perintah agen) diarahkan ke folder pilihanmu.
- Mengubah lokasi: NeVa menampilkan rencana (ukuran, ruang kosong, peringatan), lalu **memindahkan** datanya dengan progres (rename bila satu disk; selain itu salin → verifikasi ukuran → hapus sumber) atau **hanya menunjuk** lokasi baru (untuk folder yang sudah berisi data NeVa). Model & MCP dihentikan sebentar saat memindahkan; ditolak bila ada percakapan/unduhan berjalan.
- Pilihan diingat di `neva-lokasi.json` (di folder instalasi; bila tidak bisa ditulis, `~/.neva-lokasi.json`). `NEVA_HOME=<folder>` tetap bisa dipakai dan **mengunci** lokasi. Data lama di `<instalasi>/data` atau `~/NeVaAgents` tetap dikenali.
- Aplikasi desktop (Electron): cache/sesi/log Electron pindah ke lokasi pilihan mulai peluncuran berikutnya; di peluncuran pertama dipakai folder kecil `.neva-boot` di samping aplikasi.

## Vault Obsidian, graf neuron 3D, graphify
Semua yang diproses NeVa ditulis sebagai catatan Markdown di **vault** (folder jenis “Vault Obsidian”), yang bisa dibuka langsung di Obsidian (*Open folder as vault*; tampilan graf Obsidian sudah diwarnai per jenis):

| Folder | Isi |
|---|---|
| `Percakapan/` | satu catatan per percakapan (pesan, hasil alat sebagai callout, tautan ke sumber/berkas/model/memori); ditulis ulang tiap percakapan berubah, dihapus bila percakapannya dihapus |
| `Memori/` | memori bersama (`memory_save`) |
| `Sumber/` | halaman web & hasil pencarian yang dibaca agen |
| `Berkas/` | satu catatan per berkas yang dibaca/diubah agen |
| `Model/` | model yang dipakai menjawab |
| `Pengetahuan/` | catatan dari alat `note_save` + `GRAPH_REPORT.md` dari graphify |

Salinan kerja percakapan (JSON) tetap di “Data percakapan”; vault adalah catatan yang bisa dibaca manusia, Obsidian, dan graphify.

**Halaman Pengetahuan** (`#/pengetahuan`) adalah peta pengetahuan bergaya kaca dengan dua tampilan. **Graf** menampilkan vault (tautan `[[wiki]]`, tag, folder, + konsep graphify) sebagai jaringan 3D: simpul tegas berwarna per jenis, tautan melengkung, impuls yang merambat, label kaca anti-tabrakan, dan kamera orbit berinersia yang otomatis pas ke layar (seret = putar, gulir = zoom, Shift+seret = geser, klik = detail, klik ganda = fokus). **Daftar** menampilkan catatan sebagai kartu terurut terbaru. Legenda jenis (klik untuk sembunyikan), dok alat melayang (zoom, putar otomatis, impuls, label, pas ke layar), pencarian dengan jumlah cocok (`/` untuk fokus), dan panel detail (isi catatan, tag, tetangga, buka percakapan / Obsidian, salin `[[tautan]]`). Kanvas mengikuti tema terang/gelap dan warna aksen. Dirender di canvas tanpa pustaka tambahan.

**graphify** ([graphifyy](https://pypi.org/project/graphifyy/)) menyimpan *pengetahuan* sebagai graf konsep: tombol **Pasang graphify** membuat venv Python di folder “Mesin & alat” (butuh Python 3.10+), **Bangun graf** menjalankan `graphify extract` pada vault. Mode *Semantik* memakai model lokal NeVa sendiri lewat endpoint OpenAI-compatible (`--backend openai`, 1 permintaan sekaligus, anggaran token ≈ 40% konteks model); mode *Hanya kode* tanpa LLM. Opsi bangun otomatis setelah percakapan. Agen punya alat `note_save`, `note_search`, `graph_query` (memakai `graphify query` bila ada, selain itu tautan vault) dan menerima daftar catatan pengetahuan terbaru di prompt sistem.

## Aplikasi desktop (Electron)
```
npm i -D electron electron-builder
npm run desktop      # jalankan
npm run dist         # bangun installer (Windows NSIS / dmg / AppImage)
```
(Pembungkus Electron ditulis tetapi belum diuji di lingkungan pembuatan.)

## Tes
`npm test` — tes (pengunduh, pemilihan/pemindahan lokasi, vault, graphify, F5-TTS + distil-whisper, alur pasang model end-to-end dengan Hugging Face & llama-server tiruan, agen + izin, MCP, skill, keamanan).  
UI: `node tests/helpers/serve-demo.mjs` lalu `python tests/helpers/ui_flow.py <URL> <HFBASE> <folder>` (butuh Playwright).

## Model lewat API (OpenAI, OpenRouter, Groq, Gemini, LM Studio, dll.)
- **Konteks**: bawaan 128.000 token untuk model API (bisa diubah di Model → Atur).
- **Memori**: memakai model API otomatis melepas model lokal (llama.cpp & Ollama) dari memori, kecuali ada jawaban lain yang sedang berjalan di model lokal. Pengaturan "bongkar setelah idle" berlaku untuk llama.cpp **dan** Ollama.
- **Tahan banting**: batas waktu (120 dtk tanpa kabar), ulang otomatis untuk 429/5xx/jaringan dengan jeda bertahap (hormati `Retry-After`), cadangan tanpa `stream_options` bila penyedia menolaknya, dan pesan galat yang jelas untuk 401/402/403/404/429/konteks kepanjangan/tool tak didukung. Mesin lokal tidak diulang.
- **Keamanan**: alamat API diperiksa seperti konektor — mis. kunci lewat `http://` ke host luar, IP langsung, atau kredensial di alamat memunculkan dialog Lanjutkan/Batal. Kunci disimpan di `data/models/registry.json` (izin 0600 di Linux/Mac) dan tidak pernah dikirim ke UI.

## Catatan jujur
Belum diuji dengan model nyata (termasuk graphify mode Semantik, yang butuh model lokal berjalan; mode “Hanya kode” dan alur pasang/jalankan sudah diuji dengan graphify asli di Linux), unduhan Hugging Face/GitHub nyata, model F5-TTS/distil-whisper sungguhan (pemasangan dan unduh model), Windows, atau Cursor/ComfyUI/Upscayl/Buzz/AnythingLLM/GitHub/Notion/Slack sungguhan (lingkungan pembuatan tidak punya akses ke sana). Semuanya diuji lewat server tiruan.
Kalau model baru gagal dimuat dengan “arsitektur tidak dikenal”, perbarui mesin (Model → Mesin → Perbarui).
Model vision (mmproj) baru diunduh/dimuat, belum bisa menerima gambar dari UI.

**Pengaturan → Memori & penyimpanan** (v29): meter disk bertumpuk per jenis data, kartu per jenis (ukuran, path yang bisa disalin, ubah/bawaan/buka), tile vault, dan Memori bersama berupa kartu yang bisa diedit (penanda belum disimpan, Ctrl+S, cari, tambah). Dialog pindah lokasi ikut didesain ulang.
