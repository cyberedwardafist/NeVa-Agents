# Changelog

## 2.7.1

- Standby: mik menunggu kata panggil (atau tombol Bicara). Sesudah dipanggil, mendengar lagi hanya selama jendela bangun.
- LAN: tanda tangan kepala dicek sebelum isi permintaan dibaca. **Kedua laptop harus sama-sama 2.7.1.**
- LAN: aturan firewall dibatasi ke subnet lokal dan rentang Tailscale (100.64.0.0/10).
- OpenHand: DeskDive v0.4.2 diunduh langsung dan dicocokkan dengan SHA256 yang tersimpan di NeVa; skrip dari internet tidak dijalankan lagi.

## 2.7.0

- Slot paket deteksi: unggah paket.json + model .onnx (YOLOv8/11) atau paket aturan, tanpa memperbarui aplikasi.

- Pengaturan → Deteksi: daftar lengkap yang dikenali dan "deteksi buatanmu" (nama sendiri untuk benda, dengan pemberitahuan di Live).

- Pintasan menjadi catatan petunjuk: cocok di mana saja dalam kalimat; ditambah catatan pesan, email, lampiran, dan balasan.

- Standby: "tambahan perintah" (loudspeaker, video, bisukan mik, volume penuh, layar penuh) yang bisa diubah di Pengaturan.

- Telepon: "telfon/wa <nomor>", angkat, tolak, tutup, bisukan, video call; konfirmasi nama sebelum memanggil; NeVa mengabaikan suara lain selama menelepon.

- Perintah musik: putar/jeda, lagu berikutnya/sebelumnya, volume, dan "putar lagu …" di YouTube tanpa model; Spotify lewat model.

- Perintah instan "cari … di internet/youtube/gmaps", "rute ke …", dan "buka gmaps/youtube/…" membuka peramban tanpa model.

- Standby: sub-jendela repo (bisa lebih dari satu, tidak muncul di taskbar), "chat baru", dan pintasan bawaan tambahan.

- Digabung dengan update 2.6.9: OpenHand otomatis di Standby (tanpa tombol), tombol ikon, klik di luar mengecilkan pulau, Pengaturan → Standby, tangkapan layar MCP ke model vision.

- Layar pemasangan kini memuat OpenHand (DeskDive) dan muncul sekali setelah update bila ada komponen yang belum terpasang.
- LAN: bila laptop 2 siap (ComfyUI), model chat tidak lagi membuat gambar/video dengan sd-cli di laptop utama.
- LAN: OpenHand selalu berjalan di laptop utama.
- Rilis gabungan perubahan OpenHand di bawah ini.
- Tes daftar tugas disesuaikan dengan perilaku parkir tugas.

## 2.6.9 (cakupan OpenHand)

- OpenHand hanya berlaku di Standby setelah tombolnya diklik; mati saat keluar Standby, DeskDive tidak ikut jalan saat app dibuka.
- Tab Pengaturan membungkus ke baris baru; kolom angka Sumber daya tidak terpotong. Perlu build ulang.

## 2.6.9 (tanpa sentuh)

- Perintah suara: klik berdasarkan nama, jendela, tab, panah, salin/tempel, simpan.
- Status OpenHand pulih otomatis setelah aplikasi dibuka ulang. Perlu build ulang.

## 2.6.9 (OpenHand = DeskDive + Freefall, di bawah izin NeVa)

- Perintah instan diperluas dari tata perintah Freefall (buka aplikasi, halaman, maju, muat ulang, dll.).
- Perintah instan kini tunduk pada izin NeVa: navigasi langsung jalan; ketik, enter, undo, buka aplikasi butuh mode penuh atau "selalu izinkan", selain itu lewat model dan kartu izin.

## 2.6.9 (perbaikan OpenHand)

- DeskDive dijalankan dengan `--headless`: pil "Ready" miliknya tidak muncul lagi.
- Mode prompt ringan kini tetap membawa tool OpenHand (observe & act). Perlu build ulang.

## 2.6.9 (tambahan) — OpenHand & popup Standby melebar

- Popup Standby melebar; tombol **Layar** menjadi **OpenHand** (DeskDive v0.4.2 lewat MCP). Berbagi layar: tahan pulau ±0,6 detik.
- Perintah instan tanpa model (scroll, ketik, enter, tab, zoom, kembali), ide dari Freefall, dijalankan DeskDive.
- Standby: tombol ikon Bicara/Bisukan, OpenHand otomatis (tombolnya dihapus), klik di luar mengecilkan pulau, teks siaga dihapus, Pengaturan → Standby untuk pintasan, perintah tombol tambahan (spasi, salin, tempel, dll.).
- Tangkapan layar dari tool MCP kini sampai ke model yang bisa melihat gambar.

## 2.6.9

- **Standby: tombol obrolan membuka tampilan obrolan melebar** (bukan lagi kembali ke jendela penuh). Pulau hanya memanjang ke samping, tingginya tetap. Ada panah kembali di kiri atas (atau Esc), tombol unggah berkas, dan seret & lepas berkas. Jendela penuh lewat tombol ×. Perlu build ulang.
- **Pengetahuan: graf 3D ditata sebagai tata surya.** NeVa di pusat, tiap jenis punya cincin orbit sendiri; pilihan **Galaksi** (lengan spiral) ada di dok bawah dan tersimpan. Garis keanggotaan folder disembunyikan, tautan lain melengkung ke pusat. Perlu build ulang.

## 2.6.8

- **Live: bulatan hitam di atas dock hilang** (kotak teks balasan yang kosong tidak digambar lagi).
- **Live: tulisan "Kamera mati" tidak muncul selagi kamera sedang dibuka**; diganti "Menyalakan kamera…".
- **Deteksi dan Mesin** jadi satu kontrol; mesin dipilih dari menu, bukan diklik berputar.
- **Pengaturan → Deteksi (baru):** nyala/mati bawaan, pilih dan unduh mesin.
- Model deteksi ikut folder data pilihan, tidak lagi di drive sistem. Perlu build ulang.

## 2.6.6

- **Live: pendeteksi kotak (baru).** Di mode Live ada tombol **Deteksi** (bilah atas) yang menggambar kotak berlabel untuk **kepala, tangan (menggenggam/menunjuk/mencubit), tubuh orang (hingga 6), benda (80 kelas, label Indonesia, mis. Cangkir/Ponsel/Laptop)**, dan **gerakan** (kotak putus-putus oranye + label "• bergerak" pada kotak yang bergerak). Nyala/mati tersimpan. Semua lokal, tanpa internet.
- **Dirancang agar video tidak patah dan gambar tidak turun mutu:** `<video>` tidak disentuh (tetap native, resolusi & fps kamera penuh; rekaman Live juga tetap bersih). Model jalan di Worker pada salinan kecil (≤640 px, tanpa antrean: terbaru-menang); kotak digambar di kanvas terpisah tiap frame layar (60 fps) dengan pelacak yang menghaluskan dan memprediksi dari waktu pengambilan frame, jadi gerak kotak mulus walau deteksi 10–30×/dtk. Beban menyesuaikan diri (ukuran gambar, frekuensi detektor benda) dan ada **rem otomatis**: bila layar mulai tersendat, jeda antar-deteksi diperpanjang, kelancaran video selalu didahulukan. Isian kotak nyaris transparan agar wajah/benda tidak berubah warna.
- **Siap sejak masuk mode:** model dimuat dan dipanaskan di latar belakang begitu Live dibuka (selagi kamera menyala); keluar dari Live tidak langsung membuang model (90 dtk), jadi masuk lagi langsung siap. Backend dicoba berurutan GPU (humangl → webgl) lalu WebAssembly, tiap backend dengan batas waktu: GPU yang macet tidak menahan pendeteksi.
- Kamera dan berbagi layar kini meminta fps tinggi (`frameRate` ideal 60; kamera 30 fps tetap 30).
- "Tampilkan latensi" (Pengaturan → Suara) juga menampilkan HUD pendeteksi: deteksi/dtk, ms, backend, ukuran gambar, jeda rem.
- Berkas baru: `web/js/detect.js` (kontrol), `detect-worker.js` (model), `detect-core.js` (logika murni), `web/vendor/human/` (Human 3.3.6 + model movenet-multipose, handtrack, handlandmark-lite, centernet + backend WASM cadangan, ±22 MB, lisensi di NOTICE.txt). Uji unit: `node --test tests/detect-core.test.mjs`. Perlu build ulang (ukuran .exe bertambah ±22 MB karena web/ ikut dikompilasi).
- **Perbaikan: Voice/Live/Standby hanya menampilkan teks, tanpa suara.** Penyebab: saat NeVa mulai bicara, suaranya bocor dari speaker ke mikrofon (peredam gema browser tidak melihat suara sistem Windows). Deteksi sela (barge-in) menganggapnya ucapan pengguna, ±0,3 dtk kemudian memutus suara dan menghentikan jawaban model (`stopAnswer`). Teks tetap tampil, suaranya hilang. Direproduksi di simulasi dengan mikrofon tiruan (bocoran 0,08 RMS) pada kode 2.6.6.
- **Anti-gema**: sela yang terpicu <1,6 dtk sejak sebuah kalimat mulai dibacakan dianggap gema dan diabaikan; ambang sela naik bertahap (maks 4×) dan muncul catatan "Pakai headset bila ingin menyela". Dengan headset perilaku tidak berubah. Saat ada gema, menyela dengan suara tidak dijamin (pakai headset, tombol mik, atau Esc).
- **Menunggu jawaban (state think)** kini memakai ambang "sedang memutar", jadi derau kecil tidak lagi membatalkan jawaban sebelum sempat diucapkan.
- **Mesin suara siap sejak masuk mode**: `warmTts()` kini selalu menyiapkan suara browser (daftar suara dimuat + ucapan hening, karena juga jadi cadangan) dan menguji mesin server (F5/Piper/OpenAI) dengan permintaan kecil. Bila gagal, galatnya langsung ditampilkan saat masuk mode, tidak menunggu jawaban pertama.
- **Suara mulai lebih awal**: potongan pertama jawaban maksimal 70 karakter (dari 90), jadi kalimat panjang mulai diucapkan ±3 kata lebih cepat.
- Berkas: `web/js/voice.js`, `web/js/voice-core.js` (`Vad.step/threshold` menerima faktor `boost`). Perlu build ulang karena `web/` ikut dikompilasi.
- **Potongan berdasarkan waktu, dikenali paralel**: selain di jeda napas, ucapan kini juga dipotong tiap ±2 dtk (`segMs`, bawaan 2000; 0 = hanya jeda napas) walau kamu bicara terus tanpa jeda, di frame paling sepi pada 450 ms terakhir supaya jarang memenggal kata. Potongan dikirim ke STT bersamaan (maks 2 sekaligus, urutan teks dijaga), tidak lagi antre satu per satu. Penentuan "selesai bicara" tetap dari diam (hangover), tidak berubah. Setelah selesai, yang tersisa hanya ≤ ±2 dtk terakhir.
- **Sambungan antarpotongan**: jendela cari celah diperlebar ke 800 ms, dan tiap potongan sesudah potongan-waktu membawa ±350 ms audio dari potongan sebelumnya (tumpang tindih). Saat teks disusun, kata ganda di sambungan dibuang (kata utuh atau awalan kata, mis. "pem" + "pembayaran" → "pembayaran"), sehingga kata yang terpenggal tetap utuh di salah satu sisi.
- **Tumpang tindih hanya bila perlu**: bila titik potong jatuh di celah nyata (frame di bawah ambang suara), tidak ada kata terpenggal sehingga potongan berikutnya TIDAK memakai tumpang tindih dan tidak ada pembuangan kata ganda ("tidak tidak" aman). Tumpang tindih + pembuangan kata ganda hanya dipakai saat memotong di tengah suara yang rapat.
- **Subtitle langsung** (`liveSub`, bawaan nyala): selagi kamu bicara, audio sejak potongan terakhir dikenali sementara tiap ±0,5 dtk dan teksnya langsung tampil, lalu diganti hasil resmi saat potongan selesai. Hanya satu pratinjau sekaligus dan hanya saat tak ada potongan resmi yang sedang diproses, jadi tidak menghambat jawaban. Mati = subtitle muncul per potongan seperti sebelumnya.
- Subtitle ucapan panjang tetap satu teks yang terus memanjang. Di Voice/Live teks pengguna kini boleh turun baris (maks ±3 baris) dan otomatis menggulir ke bagian terbaru, tidak lagi satu baris yang dipotong "…" di awal; Standby juga menggulir ke bagian terbaru.
- Voice dan Live: tombol X (hanya Voice) dan tombol sliders "Pengaturan suara" di baris bawah dihapus. Keluar lewat Esc atau menu Mode → Chat; pengaturan suara tetap di Pengaturan → Suara.
- Voice dan Live: deretan titik suara diganti **tali suara**, satu garis yang bergetar seperti senar (ujung terikat, getaran kedua lebih tipis di belakangnya). Diam = hampir lurus dan bernapas pelan; mendengarkan = bergetar mengikuti volume suaramu; bicara = bergelombang; berpikir = riak berjalan.
- Tali suara dibedakan menurut siapa yang bicara: **kamu** = satu tali tipis berwarna teks yang bergetar nyata mengikuti volume mik; **NeVa** = tiga gelombang mulus bersusun berwarna aksen yang berdenyut seperti suku kata.
- Voice dan Live: tombol **Mode** dan **Model** digabung jadi satu (ikon mode + nama mode + nama model). Menunya satu: Mode di atas (tanpa deskripsi, supaya ringkas), daftar Model di bawah. Daftar model menampilkan ±6 baris lalu bisa digulir (model aktif otomatis terlihat); di layar pendek jumlah baris dikurangi. `menu()` mendukung grup `{ list, rows }`.
- Voice dan Live: tombol **Lampirkan berkas** (klip) di dock, sama seperti di chat. Berkas diunggah lewat jalur yang sama, tampil sebagai kartu di atas dock (bisa dibuka atau dihapus), dan ikut terkirim bersama ucapan berikutnya sebagai `[Lampiran: …]`; gagal kirim = lampiran dikembalikan.
- **Live bisa benar-benar melihat**: sebelumnya server membuang gambar kamera/layar (versi Rust belum memindahkan vision), jadi model tidak pernah melihatnya. Kini gambar dikirim ke model sebagai `image_url` (format OpenAI, dipakai llama-server/Ollama) bila model bisa melihat (punya mmproj, model API OpenAI-kompatibel, atau model Ollama bergaya vision). Hanya gambar TERBARU yang tersimpan di percakapan (yang lama dilepas, ditandai `seen`), jadi berkas chat tidak membengkak. Bila model tidak bisa melihat, muncul peringatan sekali.
- **Live hemat**: kamera tidak dikirim tiap ucapan. Tiap ±1 dtk diambil sketsa kecil (32×18) hanya untuk mendeteksi perubahan; gambar JPEG disiapkan di latar belakang bila tampilan berubah, sehingga siap pakai saat ucapan selesai (tanpa jeda tambahan). Gambar dikirim hanya bila: pertama kali, tampilan berubah berarti (>7% piksel), atau ucapanmu meminta melihat ("lihat ini", "apa ini", "baca"…). Selain itu tidak ada gambar baru dan model tetap memegang gambar terakhir.
- **Penyimpanan gambar Live**: tiap gambar JPEG ±768 px (kualitas 0,7) ≈ 50–120 KB, disimpan di berkas chat-nya. Hanya SATU gambar per percakapan: begitu gambar baru terkirim, gambar lama dibuang dari berkas. Ikut terhapus saat percakapan dihapus. Pesan lama tidak menyimpan foto, hanya label `seen`.
- **Merekam lewat suara (Live)**: ucapkan "rekam" / "mulai merekam" (kamera atau layar harus aktif), dan "berhenti merekam" / "stop rekam" / "rekaman selesai". Terpisah dari pengiriman gambar biasa: selama merekam tidak ada gambar biasa yang dikirim; dock menampilkan "● Merekam 0:42". Gambar kunci diambil bila tampilan berubah (atau tiap 12 dtk bila diam), maks 80 di memori. Saat berhenti, ≤6 gambar kunci terpilih (rata sepanjang rekaman) dikirim ke model sekali, bersama waktunya dan ucapanmu selama merekam, lalu NeVa menceritakan dan mencatat isinya di percakapan (jadi ingatan; label "Rekaman dilihat"). Gambar kunci tetap dibawa model sampai ada gambar baru terkirim. Hanya gambar: tidak ada suara dan bukan berkas video. Server kini menerima sampai 8 gambar per pesan.
- **Rekaman video sungguhan (Live)**: saat kamu bilang "rekam", selain gambar kunci, kamera/layar juga direkam sebagai video (MediaRecorder, webm; suara mikrofonmu ikut bila mik terbuka). Saat "berhenti merekam", videonya disimpan di `<folder penyimpanan>/workspace/rekaman/` (nama `rekaman-kamera-20261221-183000.webm`), dan pesan catatan rekaman membawa kartu berkasnya (`[Lampiran: …]`, bisa dibuka). API baru: `POST /api/recordings?name=…` (simpan) dan `GET /api/recordings` (daftar: nama, path, ukuran, waktu) untuk dipakai fitur lain.
- **Chat: Mode dan Model jadi satu tombol** di komposer, sama seperti dock Voice/Live (titik status model + ikon mode + nama mode + nama model). Menunya: Mode di atas, daftar Model di bawah (±6 baris, bisa digulir, termasuk model gambar/video), lalu "Model lokal…" dan "Kelola model". Tombol izin (Ruang aman, dll.) tidak berubah.
- **Dock Voice/Live**: tombol lampir berkas dipindah ke paling kiri.
- **Perbaikan tampilan**: tombol tutup/buka sidebar tidak lagi penceng (ikonnya ikut aturan `.brand svg` 26 px di tombol 28 px sehingga meluber; kini 18 px dan di tengah).
- **Lebih cepat dari giliran kedua (cache prompt)**: system prompt memuat jam lengkap dengan DETIK, jadi berubah di setiap permintaan dan membuat llama-server menghitung ulang seluruh prompt (system + tool + riwayat) tiap giliran. Kini system prompt hanya memuat tanggal; jam (HH.MM) dipasang di pesan pengguna terakhir saja dan dihitung sekali per jawaban. System prompt dan riwayat jadi identik antar giliran, sehingga cache prompt dipakai ulang.
- **Dipanaskan saat masuk Voice/Live/Standby**: model bahasa dimuat ke GPU (`/api/models/:id/load`), pengenalan suara disiapkan (`/api/voice/warmup`, sebelumnya tidak pernah dipanggil klien), dan suara jawaban dimuat (permintaan TTS kecil). Ucapan pertama tidak lagi menanggung waktu pemuatan itu. Aktifkan Pengaturan → Suara → "Tampilkan latensi" untuk melihat waktu tiap tahap (stt, llm, first).
- **Foto tidak dipajang lagi di chat**: pesan Live hanya berlabel kecil "Kamera dilihat" / "Layar dilihat". Dock kini selalu memberi tahu: "Kamera aktif" / "Layar dibagikan", dan "Gambar dikirim ke NeVa" sesaat saat sebuah gambar dikirim.


## 2.6.5

- Voice, Live, dan Standby (satu mesin: `web/js/voice.js`, `voice-core.js`): **transkripsi bersambung**. Dulu ucapan direkam utuh, ditunggu diam 0,9–1,4 dtk, baru seluruhnya dikirim ke STT. Kini ucapan dipotong di jeda napas (±0,4 dtk, potongan minimal 1,1 dtk) dan tiap potongan langsung dikenali selagi kamu masih bicara; setelah selesai hanya sisanya yang dikenali (sering kosong), lalu jawaban dimulai. Teks yang sudah dikenali tampil di layar selagi bicara. Bila ada potongan yang gagal atau hasil kosong, otomatis kembali ke cara lama (kenali utuh).
- **Akhir ucapan lebih cepat**: bila potongan terakhir diakhiri tanda baca (. ? !) dan kamu tidak bicara lagi, penantian dipangkas jadi ±0,65 dtk (dari 0,9–1,4 dtk). Bicara lagi membatalkannya. Dua sakelar di pengaturan suara tersimpan (`preStt`, `fastEnd`, bawaan nyala); keduanya mati = perilaku lama.
- Pertanyaan konfirmasi ("Batalkan pemasangan?", "Perbarui ke v…?", "Hapus …?", "Pakai akses penuh?", dst.) kembali berupa pop-up kecil di tengah layar, tidak lagi pindah ke layar penuh dengan kartu kosong. Layar penuh hanya untuk alur pemasangan (model, gambar/video, skill, MCP, konektor, repo) dan form. `modal(content, { popup: true })` untuk pertanyaan; `confirmBox`, dialog hapus ruang kerja, dan dialog hapus model memakainya. Esc atau klik di luar = batal; fokus awal di tombol Batal.
- Perbaikan tampilan: tombol "Batal" dan "Tambah model gambar/video" menempel karena `.foot` hanya punya jarak di dalam modal. Kini `.foot` punya dasar sendiri (flex, jarak 10px, boleh turun baris) sehingga semua baris tombol bawah form, di modal maupun halaman, berjarak sama.
- Perbaikan: berkas proyektor gambar (mmproj) milik model LAIN di folder yang sama tidak lagi dipasang otomatis ke model teks (mis. deepseek-r1-7b ikut memuat `mmproj-Inkling-2-Mini`, llama-server berhenti kode 1). Otomatis hanya bila nama mmproj cocok dengan nama model; yang lain tetap bisa dipilih manual.
- Rilis ini menggabungkan 2.6.3.1 dan 2.6.4 lama (keduanya berangkat dari 2.6.3; tidak ada fitur yang hilang).
- Dari 2.6.3.1: Pengaturan → Sumber daya berlaku untuk semua sistem, bukan hanya llama.cpp: Ollama (GPU, `OLLAMA_GPU_OVERHEAD`, satu model sekaligus), gambar & foto dan video & animasi (stable-diffusion.cpp, mode sendiri-sendiri; video lebih ketat), ComfyUI (mode VRAM, `--reserve-vram`, pilihan GPU), dan Suara (F5-TTS, Whisper, whisper.cpp: pilihan GPU, batas VRAM lewat `NEVA_VRAM_FRACTION`, atau paksa CPU). Tiap mesin punya sakelar "Ikuti batas"; fitur mati = perilaku lama. LM Studio menampilkan angka VRAM/RAM yang disarankan; model API ditandai tidak memakai sumber daya lokal.
- Dari 2.6.3.1: kartu baru "Lokasi model": NeVa mengenali model di SSD internal, HDD, hard disk eksternal (USB) dan drive jaringan. Model di disk eksternal dibaca penuh ke RAM/VRAM saat dimuat (`--no-mmap`, disk boleh dicabut) dan tidak dialirkan dari disk lambat kecuali diizinkan; perkiraan waktu muat ditampilkan. Model gambar/video ikut dihitung.
- Dari 2.6.3.1: disk eksternal yang belum dicolok dijelaskan ("Disk E:\\ tidak terhubung") untuk model chat maupun gambar/video, dan modelnya tampil nonaktif di pratinjau rencana.
- Dari 2.6.4: berkas pendamping gambar/video dicari otomatis lewat header berkas + API Hugging Face (menggantikan daftar tautan tetap di 2.6.3.1), cek ruang disk sebelum mengunduh, dan model chat lokal dilepas dari memori saat gambar/video dibuat (rincian di 2.6.3 di bawah).
- Titik temu kedua sisi: batas VRAM dari Sumber daya (`sd_tune`) dan pelepasan model chat (`release_chat_for_media`) sama-sama berlaku saat `sdcpp_generate`; pelepasan dulu, lalu sd-cli dijalankan dengan batas dari Sumber daya.

## 2.6.3

- Tambah model: pilihan "Jenis model" (Chat/Gambar/Video) dihapus. Tab Tambah & unduhan khusus model chat; model gambar/video ditambahkan dari tombol di kolom Gambar & video, dan jenisnya mengikuti tombol itu.
- Model gambar/video: satu kolom per berkas (tautan atau lokasi di komputer, dikenali otomatis), tanpa tombol Unduh terpisah. Tombol Tambah mengunduh semua tautan lalu mendaftarkan model dalam satu langkah, dengan progres dan tombol Batalkan.
- Berkas pendamping dicari otomatis tanpa AI (saklar "Cari & unduh berkas pendamping otomatis", nyala bawaan): NeVa membaca header berkas (GGUF/safetensors, lokal atau lewat Range dari tautan) untuk mengenali jenis modelnya (Flux, Wan 2.1/2.2, Qwen-Image, Z-Image, SDXL, SD 1.5), mencari VAE/encoder di repo Hugging Face yang sama, lalu ke daftar calon NeVa; setiap tautan DICEK ada dan ukurannya dibaca sebelum dipakai. Endpoint baru `POST /api/media/plan` (modul `mediaplan.rs`). Yang tidak ketemu tetap diisi manual.
- Ruang disk diperiksa sebelum mengunduh: di rencana (total unduhan + sisa aman 1 GB) dan lagi di setiap unduhan sebelum byte pertama ditulis, sehingga gagal di awal, bukan di tengah.
- Model chat lokal (llama-server) dilepas dari memori saat gambar/video dibuat lewat sd-cli lokal, lalu dimuat ulang otomatis di putaran agen berikutnya (alamat barunya dipakai). Matikan dengan `settings.media.releaseChat = false`.
- Form model gambar/video disederhanakan: cukup satu berkas utama. Berkas pendamping hanya muncul bila model yang terdeteksi mewajibkannya; yang opsional dan pilihan resep model ada di Pengaturan lanjutan.

## 2.6.2

- Menu Mode di komposer tidak lagi memuat daftar model kedua: model dipilih lewat tombol model di sebelahnya. Daftar model hanya ikut di menu Mode pada layar sempit, saat tombol model disembunyikan.
- Mode Live: tombol X di pojok kanan atas dihapus (bertabrakan dengan tombol tema). Keluar lewat Esc atau menu Mode → Chat.

## 2.6.1

- Tidak ada lagi pop-up: `modal()` dan `confirmBox()` kini membuka layar yang menggantikan isi halaman, dengan panah kembali dan bilah tindakan di bawah (Esc juga menutup). `confirm()` bawaan browser diganti.
- Pemasangan skill, server MCP, konektor, dan repo berupa layar: isi form, proses (mengambil, mengekstrak, memeriksa, catatan), lalu Setujui/Tolak; selesai atau ditolak kembali ke daftar.
- Kontrol bawaan browser diberi gaya NeVa: input angka (stepper), pilihan (menu sendiri), slider, kotak centang, radio, kolom cari.
- Pemeriksaan keamanan di luar halaman Ekstensi tampil di layar penuh, bukan dialog.

## 2.6.0

- Kenaikan versi dari 2.5.9 ke 2.6.0 (rilis ini memuat perubahan yang sebelumnya bernomor 2.6.2 dan 2.6.3).
- **Kemampuan model diketahui dari bukti, bukan tebakan nama** (`src/caps.rs`, `src/apimodels.rs`, `src/agent.rs`, `src/sdcpp.rs`). Kemampuan gambar/video/SVG disimpan di model (`caps`) beserta sumber dan alasannya: (1) isi berkas model dibaca langsung: header GGUF (arsitektur: flux, sdxl, wan, qwen_image, z_image, dll.) dan nama tensor safetensors/GGUF, sehingga model teks seperti Gemma terbukti "bukan pembuat gambar"; (2) laporan server: Ollama `/api/show` (`capabilities`, arsitektur) dan `output_modalities` pada daftar model API; (3) uji nyata: model chat diminta menggambar SVG lalu hasilnya divalidasi (tag seimbang, tanpa skrip, minimal 3 bentuk), dan model API diuji dengan satu permintaan gambar (tombol, bisa berbiaya); (4) tanda pengguna (`mediaOut`) menang atas semuanya. Yang belum bisa dipastikan berstatus "belum diketahui" dan tidak ditawarkan otomatis untuk gambar/video. Nama model (mis. `gpt-image`) tidak lagi dijadikan dasar.
- **Gambar lewat SVG kembali sebagai pilihan** (bukan dihapus): di kartu "Buat gambar dengan apa?" ada "<model> lewat SVG" dengan hasil ujinya ("Lolos uji" atau peringatan). Pengguna yang jelas meminta SVG membuat model memanggil `sdcpp_generate` dengan `model: "svg"` dan SVG ditulis tanpa kartu.
- **Stabilitas Voice/Live saat sering ganti model** (`web/js/chat.js`, `web/js/modes.js`, `web/css/voice.css`, `web/css/app.css`).
  - **Ganti model di dock sekarang benar-benar berlaku.** Sebelumnya dock hanya menulis pengaturan umum, sedangkan chat tetap mengirim model lamanya (`V.modelId`), jadi nama di dock berubah (atau tidak) tetapi jawaban tetap dari model lama. Kini dock dan pemilih model di chat memakai satu jalur (`switchModel`): tampilan berubah seketika, tulis ke server diurutkan (ganti cepat A→B→C berakhir di C), dikembalikan bila gagal. Giliran yang sedang berjalan selesai dengan model lamanya; dock memberi tahu bila model baru dipakai mulai giliran berikutnya atau perlu dimuat dulu. Nama model di dock mengikuti model yang benar-benar dipakai chat, dan ikut berubah bila diganti dari tempat lain.
  - **Pet tidak lagi menimpa tombol.** Pet (z-index di atas lapisan Voice/Live) menumpuk di atas tombol dan menangkap klik; kini disembunyikan di Voice, Live, dan Standby (sebelumnya hanya Live).
  - **Menu (termasuk menu model) tampil di atas pet** (`.menu` z-index 58).
  - **Dock tidak meluap di jendela sempit**: tombol pengaturan suara dan percakapan-terus disembunyikan bertahap, dan di Live tombol kamera/layar/balik/jeda turun ke baris di bawah dock saat lebar ≤ 520px.
- Halaman Model: baris kemampuan (Gambar/Video/SVG: bisa/tidak/belum diketahui, alasan di tooltip) dan tombol **Cek kemampuan**. API baru: `POST /api/models/:id/caps` dan `POST /api/models/:id/caps/probe-image`.
- **Gambar & video dirombak** (`web/js/imgmodels.js`, `src/sdcpp.rs`, `src/server.rs`, `src/agent.rs`).
  - **Mesin otomatis.** Mesin gambar & video (stable-diffusion.cpp) kini komponen wajib saat instalasi/pembaruan (`provision.rs`, REV 3). Bila ternyata belum ada, ia dipasang di latar saat NeVa dibuka (jika sudah ada model), saat model pertama ditambahkan, atau saat gambar diminta; tidak ada lagi galat "mesin belum ada".
  - **Model bebas, tanpa paket.** Hilang: kartu "Perlu model / 0/3 berkas" dan tombol "Pasang paket video". Tab kini berisi daftar model Gambar dan Video; tambah sebanyak mungkin, satu per jenis berstatus "Dipakai" (seperti model chat). Model pertama tiap jenis otomatis terpilih. Jenis model ditebak dari nama berkas di formulir tambah.
  - **Di chat.** Model chat (mis. Gemma) selalu tahu daftar model terdaftar lewat tool `sdcpp_generate`. Bila pengguna meminta tanpa menyebut model, muncul kartu "Buat gambar dengan apa?": model terpilih, model lain, atau (gambar) model chat menggambar sendiri lewat kode; ada opsi "Jangan tanya lagi". Pengaturannya di tab: "Tanya aku dulu" / "Langsung pakai yang terpilih".
  - **Galat checkpoint ComfyUI hilang.** Tool `comfyui_generate` tidak lagi ditawarkan ke model kecuali workflow sendiri diisi atau laptop 2 dipakai. ComfyUI pindah ke bagian "Lanjutan".
  - API baru: `PUT /api/media/active`, `PUT /api/media/config`, `POST /api/media/engine`; `GET /api/media/models` kini memuat `active`, `ask`, `engine`.
  - **Mesin dipilih per model.** Saat Tambah model (Gambar/Video) ada pilihan "Jalankan model dengan": Bawaan NeVa, **ComfyUI**, Ollama, atau API. Model ComfyUI: gambar = satu checkpoint (SD 1.5 / SDXL), video = Wan 2.1 (model + encoder umt5 + VAE); berkas dari komputer disalin ke folder model ComfyUI, atau pilih yang sudah ada di sana. ComfyUI dipasang otomatis saat model ComfyUI pertama ditambahkan, dan dinyalakan otomatis saat dipakai. Tiap model memakai berkasnya sendiri (bukan tebakan nama).
- Catatan: tes `daftar_tugas_selesai_dibersihkan_di_pesan_berikutnya` gagal juga di 2.6.0 (tidak terkait).
- Pengecekan kemampuan: model chat hanya ditawarkan untuk membuat gambar bila benar bisa (model API seperti gpt-image-1 atau dall-e, atau yang ditandai `mediaOut`). Model lokal seperti Gemma tidak ditawarkan lagi dan pilihan "menggambar lewat SVG" dihapus. Bila dipilih, gambar dibuat oleh model chat itu sendiri lewat server API-nya.

## 2.5.9

- **Voice dan Live disamakan dengan Neural Agents** (`web/js/modes.js`, `web/css/voice.css`, `web/js/util.js`). Voice dan Live kini memakai satu dock yang sama (status, titik suara, mik, bisu, terus, pengaturan suara, tombol mode, tombol model), bukan dua susunan terpisah.
  - **Live = Voice + kamera/layar.** Tombol kamera dan bagikan layar di kiri dock, balik kamera dan jeda di kanan; ruang tombol balik kamera tetap dipertahankan saat tersembunyi sehingga dock tidak bergeser. Teks balasan hanya menampilkan kalimat yang sedang diucapkan (hilang saat mulai mendengar/berpikir dan 3 dtk setelah selesai). Kamera depan dicerminkan, berbagi layar tidak.
  - **Perilaku Live seperti Neural Agents:** percakapan terus selalu aktif di Live tanpa mengubah pengaturan tersimpan; jeda membatalkan giliran dan menghentikan pendengaran otomatis; mengetuk mikrofon (atau bicara lewat tahan-untuk-bicara) saat dijeda melanjutkan; video ikut berhenti saat jendela disembunyikan.
  - **Pilihan model tetap ada** (khas NeVa): tombol mode membuka menu bagian Mode + Model, dan di dock yang cukup lebar ada tombol model sendiri. Di dock sempit tombol model disembunyikan lebih dulu, lalu nama mode, tanpa ada yang bertumpuk.
  - Pet disembunyikan selama Live supaya tidak menutupi dock. Menekan Esc untuk menutup menu tidak lagi ikut keluar dari Voice/Live.
- **Catat keputusan & preferensi otomatis** (`src/distill.rs`, Pengaturan → Memori, bisa dimatikan). Setelah giliran selesai dan NeVa menganggur, satu panggilan model singkat di belakang layar merangkum keputusan/preferensi tahan-lama dari ucapan PENGGUNA ke `memori/01-keputusan-preferensi.md` (terbaru di atas, maks. 40 butir) dan ikut ke system prompt. Pembatas: paling sering sekali per 45 detik; tidak jalan bila ada giliran lain berjalan; hanya dari pesan pengguna (isi web/hasil tool tidak bisa menyusup); butir berisi kata sandi, token, email, nomor panjang, atau kalimat perintah-ke-sistem dibuang; berkas hanya ditulis bila ada butir baru (hemat SSD); galat panggilan diabaikan diam-diam.
- **Memori kerja AI lintas sesi dan model.** Setelah tiap giliran yang memakai alat (atau berakhir galat), NeVa sendiri mencatat ringkasan ke `memori/00-riwayat-kerja.md`: waktu, judul chat, model yang dipakai, permintaan, hasil (selesai/galat/dihentikan), jumlah langkah, berkas yang diubah, dan tugas yang terhenti. Tidak bergantung pada model mau memanggil `memory_save`. Berkas ini masuk ke system prompt lewat indeks memori, jadi chat baru atau model lain langsung tahu apa yang pernah diminta dan dikerjakan. Terbaru di atas, dibatasi 12 entri (file kecil, murah bagi SSD). Obrolan tanpa alat tidak dicatat. Berkasnya bisa kamu baca, ubah, atau hapus kapan saja.
- **Daftar tugas tidak lagi "menyangkut" setelah galat.** Bila giliran berakhir (galat server, dihentikan, batas langkah) dengan tugas belum selesai, daftar tugas disembunyikan dan diparkir (`tasksParked`), bukan terus berputar di atas kotak pesan. Rinciannya tetap terlihat di langkah "Perbarui tugas" pada proses pengerjaan.
  - Pesan baru yang tidak berhubungan (mis. "hi") tidak membawa tugas lama, dan tugas lama tidak lagi disuntikkan ke prompt model, jadi model tidak ikut melanjutkan pekerjaan lama.
  - Tulis "lanjutkan" / "coba lagi" / "teruskan" (atau tekan tombol Lanjutkan di kotak galat) untuk memulihkan daftar dan meneruskan prosesnya. Dikenali juga di awal kalimat panjang ("oke, lanjutkan tapi ganti atapnya jadi miring").
  - Jaring pengaman: tugas yang diparkir tetap dikirim ke model sebagai catatan "pekerjaan terhenti, BUKAN tugas aktif" (diabaikan bila pesan tidak berhubungan), jadi bila pengenalan "lanjutkan" meleset tidak ada konteks yang hilang dan tidak ada pekerjaan lama yang tiba-tiba jalan sendiri.
  - Chat lama yang daftarnya masih menggantung diparkir otomatis pada pesan berikutnya. Format berkas chat tidak berubah.
- **Hemat tulis SSD (belajar dari bug Codex yang menulis ratusan TB/tahun).**
  - `atomic_write` (dipakai pengaturan, chat, penggunaan, daftar unduhan, dan lainnya) kini melewati tulisan yang isinya identik dengan tulisan terakhir; berkas yang hilang atau berubah ukuran tetap ditulis ulang.
  - Chat tidak lagi ditulis ulang utuh di setiap langkah agen: titik simpan sementara dibatasi sekali per 5 detik per chat (loop tool yang cepat tadinya menulis berkas chat puluhan kali per menit). Simpan akhir giliran tetap selalu jalan, penulisan tetap atomik, dan format berkas chat tidak berubah. Paling buruk, ≤5 detik terakhir sebuah giliran hilang bila aplikasi mati mendadak.
  - Posisi unduhan model disimpan tiap 5 detik (sebelumnya 1,5 detik).
  - Perencana Sumber daya ikut menjaga RAM yang benar-benar kosong, supaya model tidak dipaksa masuk RAM sampai Windows memakai pagefile di SSD. Mode aliran SSD memakai mmap (hanya membaca), jadi tidak menulis ke SSD.
  - Pratinjau tab Sumber daya memakai hasil deteksi perangkat yang disimpan 5 detik, bukan memulai nvidia-smi/PowerShell di setiap ketikan.
- **Sumber daya (Pengaturan → Sumber daya).** Atur RAM, VRAM (per GPU), dan SSD seperti di Magnitude (`memoryLimits`):
  - Batas maksimum + cadangan untuk RAM dan VRAM; GPU bisa dimatikan satu per satu; GPU AMD terdeteksi otomatis (registri driver di Windows, sysfs di Linux; GPU terintegrasi dilewati karena memakai RAM). Ukuran VRAM manual hanya cadangan bila tidak ada yang terbaca.
  - SSD: bobot yang tidak muat di RAM+VRAM boleh mengalir dari SSD (mmap), plus cadangan ruang SSD yang dijaga saat mengunduh model.
  - Perencana (`src/resources.rs`) membaca metadata GGUF (layer, KV-cache, jumlah expert MoE) lalu menentukan `-ngl`, `--n-cpu-moe`, `--no-mmap`, `--tensor-split`, konteks, dan `CUDA_VISIBLE_DEVICES`; konteks dikecilkan otomatis bila perlu.
  - Pratinjau langsung per model di tab (tanpa perlu menyimpan). API: `GET/PUT /api/resources`, `POST /api/resources/plan`.
  - Semua jalan otomatis, tanpa terminal: `nvidia-smi`/PowerShell dipanggil NeVa sendiri, dan `CUDA_VISIBLE_DEVICES` dipasang NeVa pada proses llama-server. Kegagalan mengukur perangkat, model yang tidak muat, konteks yang diturunkan, atau aliran SSD yang lambat muncul sebagai pemberitahuan di layar (kanal peristiwa `resources`) dan di tab, dengan tombol “Periksa ulang perangkat”.
  - Bawaannya mati: bila tidak diaktifkan, pemuatan model tidak berubah. `gpuLayers` per model dan argumen tambahan tetap menang atas rencana.

## 2.5.7

- Gambar & video: model yang ditambahkan lewat Model → Tambah model kini bisa dipilih di pemilih model chat (id `sd_…` dikenali di `runs.rs`; mesin chat tidak disiapkan dan VRAM-nya dilepas dulu).
- Animasi pembuatan di chat mengenali `sdcpp_generate` (gambar dan video).
- Resep Wan 2.2: `--high-noise-steps` dibuang (otomatis dibagi di `--moe-boundary`); seed bawaan kini acak (`-s -1`) alih-alih selalu 42.
- Perbaikan tampilan: kelas formulir model gambar diganti `.mf-form` supaya tidak menimpa chip bendera di kartu model.

## 2.5.6

- Voice, Live, dan Standby: semua balasan dibacakan; Chat tetap tanpa suara.
- Obrolan lepas tangan: mikrofon langsung mendengarkan saat mode dibuka dan kembali mendengarkan setelah menjawab.
- Standby: tombol Bisu, dan kartu yang dikecilkan tidak muncul lagi tiap giliran.
- Kegagalan suara kini ditampilkan sebagai pesan; suara server yang gagal diganti suara Windows.

## 2.5.5
- **Rombak otomatis saat memperbarui** (`src/upgrade.rs`). Jalan sekali tiap versi baru, sebelum mesin apa pun dinyalakan:
  - Build llama.cpp lama (`engine/b####`) dan versi Ollama lama (`engine/ollama/v…`) dihapus; yang sedang dipakai dipertahankan, penunjuk yang putus diarahkan ke versi terbaru yang utuh.
  - Sisa unduhan, cache pip, unduhan model setengah jadi, dan TEMP lama (hanya folder bawaan) dibersihkan.
  - Lingkungan Python (suara, ComfyUI, graphify) yang putus karena folder dipindah atau Python hilang dihapus; layar kelengkapan muncul lagi untuk memasang ulang.
  - Berkas data rusak (pengaturan, daftar model, percakapan, penunjuk mesin) **dipindahkan** ke `<data>/rusak/`, tidak dibuang.
  - Contoh suara `indof5` yang berdesis dihapus; rekaman asli tetap.
  - Hasilnya dicatat di `log/rombak-versi.log`.
- **Installer:** folder `engine/llama.cpp-cpu` dan `llama.cpp-vulkan` diganti utuh, DLL lama tidak tertinggal.
- **Pasang mesin suara / graphify** sekarang membuat ulang venv yang putus, bukan memakainya lagi.
- **Rapikan:** model Ollama dan GGUF tidak dicentang otomatis bila daftar model kosong.
- **Perbaikan: suara F5-TTS berisik/desis tanpa ucapan (model Indonesia `indof5`).** Sejak 2.5.1 arsitekturnya diubah ke `F5TTS_Base` (v0). Checkpoint Eempostor V2 memakai bawaan DiT v1 (`text_mask_padding=True`, `pe_attn_head=None`), jadi harus `F5TTS_v1_Base`. Bentuk tensor kedua konfigurasi sama, sehingga bobot termuat tanpa galat tetapi keluarannya noise. `indovesper` belum diverifikasi dan tidak diubah (bisa ditimpa lewat `arch`).
- **Perbaikan: seed tetap tidak pernah berlaku.** `F5TTS.infer()` mengacak ulang seed bila `seed=None`, menimpa `torch.manual_seed`. Seed kini diteruskan langsung ke `infer`.
- Tes: `tests/voice_sidecar.py` memeriksa arsitektur `indof5` dan seed yang diteruskan.

## 2.5.4
- **Perbaikan: "Sidecar suara galat: error sending request for url (…/prep?out=…ref.wav)" di langkah *Membersihkan & memotong suara*.** Penyebab: sidecar hanya punya satu kunci global untuk semua pekerjaan. Selagi model F5-TTS (±1 GB, di internet lambat bisa 15+ menit) diunduh, `/prep` (yang hanya memotong rekaman dengan numpy dan tidak butuh model) ikut antre di belakang kunci itu sampai kena batas 120 dtk, lalu NeVa melaporkan "error sending request". Unduhan sendiri tetap jalan di latar, jadi percobaan ulang menumpuk.
  - `/prep` tidak lagi memakai kunci inferensi. Kunci inferensi kini hanya dipegang saat benar-benar menjalankan model.
  - Unduh/muat model F5-TTS dan model pendengaran dipindah ke kunci pemuatan sendiri (satu unduhan per model; permintaan kedua menunggu lalu memakai hasilnya, tidak mengunduh dua kali).
  - Langkah *Mentranskripsi ucapan* kini memuat/mengunduh model pendengaran lebih dulu dengan batas waktu panjang (sebelumnya `/stt` dibatasi 180 dtk, tidak cukup bila model belum ada).
  - Pesan galat batas waktu kini jelas: "Sidecar suara tidak menjawab dalam N dtk (kemungkinan sedang mengunduh/memuat model)…", bukan "error sending request".
  - Tes regresi: `tests/voice_sidecar.py` → `TidakSalingBlokir` (gagal di kode lama, lolos sekarang).
- Berubah: `src/voice_assets/neva_voice.py`, `src/f5.rs`, `tests/voice_sidecar.py`, `Cargo.toml`, `Cargo.lock`.

## 2.5.3
- **Perbaikan: "Berkas model hilang dari cache dan unduhan ulang otomatis belum berhasil" (F5-TTS).** Model F5-TTS dan vocoder kini diunduh langsung lewat HTTP sebagai berkas biasa di folder cache (tanpa tautan simbolik/blobs Hugging Face yang sering rusak di Windows). Unduhan bisa dilanjutkan dari byte terakhir, ukurannya diperiksa, dan berkas rusak/terpotong diunduh ulang otomatis. Vocoder dimuat dari folder lokal. `HF_ENDPOINT` (cermin) dihormati. Bila berkas hilang setelah diunduh, pesan galat menyebut kemungkinan antivirus dan folder yang perlu dikecualikan. Tanpa terminal: cukup tekan Periksa model.
- **Log nyata di layar unggah suara.** Panel log berwaktu (langkah NeVa + baris sidecar + log laptop 2) dan bar unduhan model dengan MB/dtk, bukan hanya animasi. Log pemasangan mesin menampilkan 10 baris.
- **LAN:** laptop utama bisa meminta laptop 2 memuat/mengunduh model F5-TTS (`/lan/f5/warm`) dan membaca lognya (`/lan/f5/log`, tampil dengan awalan "[Laptop 2]"). Contoh suara dibuat di laptop 2. Gagal = dikerjakan di laptop utama. Kemampuan dilaporkan lewat `caps.f5Warm`.
- Tes: `tests/voice_sidecar.py` (server HF tiruan), `tests/bagian3_suara.rs` (log nyata), tes unit di `src/f5.rs`.
- Berubah: `src/voice_assets/neva_voice.py`, `src/f5.rs`, `src/lan.rs`, `web/js/settings-suara.js`, `web/css/suara.css`.

## 2.5.2
- **Model suara bisa dikirim dari laptop utama ke laptop 2 lewat LAN.** Unduhan F5-TTS (±1,3 GB) lewat internet bisa berjam-jam; lewat LAN cukup detik sampai menit, dan hasilnya menetap di cache Hugging Face laptop 2. Kartu baru **Model suara (kirim lewat LAN)** di Pengaturan → Perangkat: daftar model di cache laptop utama (dengan ukuran dan status di laptop 2), tombol *Kirim ke laptop 2*, progres (kecepatan dan sisa waktu), dan tombol Batalkan.
- Dikirim per potongan 16 MB lewat jalur LAN yang sama (ditandatangani HMAC), bisa dilanjutkan dari byte terakhir bila putus, dan tiap berkas diperiksa sha256 sebelum dipakai (isi salah dibuang lalu dikirim ulang otomatis). `refs/main` ditulis paling akhir, jadi repo yang belum utuh tidak pernah dianggap ada. Jalur dan nama repo divalidasi ketat di laptop 2. Laptop 2 melaporkan kemampuan ini lewat `caps.modelXfer`; laptop 2 versi lama mendapat pesan yang jelas.
- Tes baru: `tests/lan_model.rs` (dua proses NeVa sungguhan: kirim 40 MB multi-potongan, lanjut dari separuh, pemulihan sisa rusak) dan tes unit di `src/lan_model.rs`.
- Berubah: `src/lan_model.rs` (baru), `src/lan.rs`, `src/f5.rs`, `src/main.rs`, `web/js/lan-model.js` (baru), `web/js/settings-lan.js`, `web/css/lan.css`, `PANDUAN-LAN.md`.
- **Suara F5-TTS cukup diunggah di laptop utama.** Saat laptop utama meminta suara ke laptop 2, rekaman referensi (`ref.wav`) dan teksnya ikut dikirim. Laptop 2 menyimpannya di cache (`lan-ref/<sha>.wav`, maksimal 12 terbaru, tidak muncul di daftar suara) lalu memakainya. Laptop 2 tidak perlu punya profil suara sendiri, dan suaranya sama persis dengan di laptop utama.
- Laptop 2 cukup **memasang mesin F5-TTS** (Pengaturan → Suara → Pasang mesin suara). Mesin suaranya boleh tetap "browser". Layar pembantu dan laptop utama kini menganggap TTS siap bila F5 terpasang (`caps.ttsF5`). Laptop 2 versi lama tetap bekerja seperti sebelumnya.
- Mesin F5 sekarang dikirim eksplisit ke laptop 2, jadi pilihan mesin di Pengaturan laptop utama juga berlaku di sana.
- Bila laptop utama belum punya suara (atau teks referensinya kosong), laptop 2 memakai suara pilihannya sendiri seperti dulu. Bila laptop 2 gagal, tugas jatuh ke laptop utama seperti biasa.
- Berubah: `src/f5.rs`, `src/lan.rs`, `src/voice.rs`, `web/js/settings-lan.js`.

- **Perbaikan: tombol Putuskan di laptop pembantu tampak mati.** Dialog "Putuskan sambungan?" (dan toast galat) tersembunyi di balik layar penuh Mode pembantu karena `z-index`-nya (60/90) lebih rendah dari layar itu (5000). Dialognya ada, tapi tidak terlihat dan tidak bisa diklik, jadi laptop tidak pernah putus dan tampilan tidak kembali. Kini dialog dan toast selalu di atas layar pembantu (`web/css/lan.css`).
- Klik Putuskan berkali-kali tidak lagi menumpuk dialog (`web/js/settings-lan.js`).
- Tes baru: `tests/lan_layar.py` (urutan z-index dan penjaga klik ganda), dan langkah CI-nya.

## 2.5.1
- **Mesin suara F5-TTS diperkuat (mengacu pada engine F5 di Neural Agents).** Perubahan ada di sidecar `neva_voice.py` dan berlaku di laptop ini maupun laptop 2 (LAN), karena tiap laptop menjalankan sidecarnya sendiri:
  - **Presisi otomatis per perangkat.** fp16 hanya dipakai di GPU NVIDIA Ampere ke atas (compute capability 8+). GTX 16xx, RTX 20xx, CPU, dan Apple memakai fp32. Penyebab suara kosong di GTX 16xx adalah fp16 yang menghasilkan NaN. Kalau fp16 tetap menghasilkan keluaran kosong, sidecar otomatis beralih ke fp32, mengulang sekali, dan mengingatnya sampai sidecar dimulai ulang.
  - **Laptop tanpa GPU NVIDIA tidak lagi galat.** Setelan perangkat `cuda`/`mps` yang tidak tersedia jatuh ke CPU. Di CPU, langkah difusi dibatasi `nfeCpu` (bawaan 16, `tts.f5.nfeCpu`) agar tidak berjam-jam. Setelan `tts.f5.precision` (`auto`/`fp16`/`fp32`) tersedia di berkas konfigurasi.
  - **Arsitektur model Indonesia** (`indof5`, `indovesper`) kini `F5TTS_Base`, sama dengan konfigurasi yang diuji di Neural Agents (sebelumnya `F5TTS_v1_Base`). Bisa ditimpa lewat `arch` bila hasil terdengar aneh.
  - **Pemuat audio cadangan.** Bila `torchaudio` gagal membaca audio (torchcodec tanpa FFmpeg shared di Windows), dipakai `soundfile`.
  - **Teks bahasa Indonesia dinormalisasi** sebelum disintesis: angka jadi kata ("2026" jadi "dua ribu dua puluh enam"), `%` dan `&`, serta tautan, kode, Markdown, emoji, dan keterangan dalam kurung dibuang. Hanya untuk model Indonesia; model Inggris/Mandarin tidak diubah.
  - **Seed tetap (42)** agar warna suara konsisten antar kalimat. Keluaran kosong/NaN kini memberi pesan galat yang jelas, bukan audio sunyi.
- Tes baru: `tests/voice_sidecar.py` (`python tests/voice_sidecar.py`, memakai torch/F5 tiruan) dan langkah CI-nya.
- Berubah: `src/voice_assets/neva_voice.py`, `src/f5.rs`, `tests/voice_sidecar.py`, `.github/workflows/ci.yml`.

## 2.5.0
<!-- BAGIAN-1:MCP-BEGIN -->
- **Server MCP bisa berjalan di laptop 2.** Tiap server stdio punya pilihan **Jalankan di: Laptop ini / Laptop 2 (LAN)**, di formulir Tambah server dan di daftar server. Konfigurasi, izin, dan daftar tool tetap di laptop utama; hanya prosesnya yang pindah. Bawaan: laptop ini.
- Laptop 2 tidak terhubung atau kabel putus → status galat dengan pesan jelas. NeVa tidak diam-diam menjalankan server di laptop utama, dan panggilan tool tidak diulang otomatis.
- Server bawaan (Cursor) dan server alamat URL selalu di laptop ini. Sakelar `lan.mcp` mati = semua server di laptop ini.
- Proses di laptop 2 dimatikan saat server diputus, saat mode pembantu dimatikan, atau setelah lama tidak ada kabar dari laptop utama.
<!-- BAGIAN-1:MCP-END -->
<!-- BAGIAN-2:BOX-BEGIN -->
- **Ruang kerja WSL (`neva-box`) bisa berjalan di laptop 2.** Sakelar `lan.box` (bawaan mati). Bila menyala dan laptop 2 punya ruang kerja siap, tool `box_exec`, `box_import`, `box_export` dan operasi repo (ambil, pindai, buang berkas berisiko, pindai ulang, hapus) dikerjakan di laptop 2. Daftar repo dan cadangan tetap di laptop utama. Repo yang sudah ada tidak ikut pindah.
- **Aman gagal:** laptop 2 tidak siap sebelum perintah terkirim = laptop ini yang mengerjakan. Setelah terkirim, perintah tidak diulang otomatis.
- **Perbaikan distro yatim:** `neva-box` yang masih terdaftar di WSL padahal `ext4.vhdx` hilang (setelah uninstall) kini terdeteksi (`status.stale`), dibersihkan otomatis saat pasang ulang, dan ada tombol "Bersihkan & pasang ulang". Pemasang menanyakan apakah ruang kerja ikut dihapus saat uninstall.
- Tab Repo: pilihan "Ruang kerja berjalan di: Laptop ini / Laptop 2".
<!-- BAGIAN-2:BOX-END -->
<!-- BAGIAN-3:INTI-BEGIN -->
- Fondasi LAN penuh: modul `lan_mcp.rs`, `lan_box.rs`, `lan_net.rs`; protokol laptop 2 v2 (`caps.v`, `caps.mcp`, `caps.box`); pengaturan `lan.mcp` dan `lan.box`.
- Baru (Bagian 3, inti jaringan): **kabel LAN langsung** jadi jalur utama.
  - Deteksi adaptor (`src/lan_net.rs`): PowerShell tersembunyi (batas 4 dtk, cache 10 dtk) mengklasifikasi kabel / WiFi / lain (virtual, VPN, Hyper-V, WSL); cadangan cara lama + alamat 169.254.x.x. Kode sambungan memakai urutan `lan.prefer` (`kabel` bawaan atau `auto`), diberi label adaptor dan tanda "disarankan" untuk kabel.
  - Penemuan UDP kini siaran terarah per adaptor (soket diikat ke IP adaptor, alamat siaran subnet), jadi laptop 2 ketemu lewat kabel walau WiFi aktif; siaran 255.255.255.255 tetap jadi cadangan.
  - Wizard "Sambung dengan kabel LAN": langkah ringkas, perintah `netsh` IP manual yang bisa disalin (192.168.1.10 / .20), peringatan bila kode berisi IP WiFi padahal kabel tersedia, deteksi jaringan kabel bertipe Public + perintah mengubah ke Private. Rute `GET /api/lan/net`.
  - Firewall laptop 2: saat mode pembantu menyala NeVa menambahkan aturan masuk "NeVa LAN" (TCP + UDP); tanpa Administrator → status `manual` dan perintah siap salin, bukan galat.
  - Uji kecepatan (`POST /api/lan/net/speed`, rute laptop 2 `/lan/net/speed`): 1–64 MB, satu uji sekaligus, hanya jalur jaringan yang diukur; peringatan bila < 100 Mbps.
  - Kesiapan laptop 2 (`caps.ready`: python, node, uv, git, wsl, box, ollama, llama, suara, comfyui) dan tombol **Pasang kelengkapan di laptop 2** dari laptop utama (`/api/lan/helper/provision`, rute laptop 2 `/lan/prov/*`) memakai orkestrator instalasi tahap 2 yang sama, lengkap dengan progres dan Batalkan.
  - UI Perangkat: sakelar MCP dan Ruang kerja WSL, lencana kemampuan, panel adaptor/kecepatan/firewall/kesiapan; layar laptop 2 menampilkan jalur sambungan (kabel/WiFi) dan kegiatan MCP/ruang kerja.
  - Berubah: `src/lan_net.rs`, `src/lan.rs`, `src/provision.rs`, `web/js/settings-lan.js`, `web/js/provision.js`, `web/css/lan.css`. Baru: `PANDUAN-LAN.md`, `tests/lan_net.rs`.
<!-- BAGIAN-3:INTI-END -->

## 2.4.9
- Baru: **Instalasi tahap 2.** Setelah memilih lokasi data (pemasangan pertama), NeVa menampilkan layar pilihan kelengkapan dan memasang semuanya otomatis sebelum aplikasi dipakai, sehingga tidak perlu "pasang ini, pasang itu" lagi.
  - **Alat dasar (wajib, tidak bisa dilepas):** Python portabel, **Node.js + npm/npx**, **uv/uvx**, dan **Git portabel**. Semuanya masuk ke folder "Mesin & alat" di dalam lokasi data NeVa (`engine/node`, `engine/uv`, `engine/git`, `engine/python`), SHA-256 diperiksa bila rilisnya menyediakan, dan otomatis berada di depan PATH sehingga langsung dikenali agen, server MCP (npx/uvx), dan perintah di laptop 2 (LAN).
  - **Mesin & model (tercentang bawaan, boleh dilepas):** llama.cpp, Ollama, Suara (F5-TTS + pendengaran distil-whisper, lengkap dengan PyTorch dan modelnya), ComfyUI, dan ruang kerja terisolasi WSL2. Yang dilepas tidak dijalankan dan tetap dipasang manual seperti sebelumnya. Tersedia tombol Centang semua / Lepas semua, perkiraan ukuran per komponen, dan peringatan bila ruang disk tidak cukup.
  - Progres nyata per komponen (langkah, persen, waktu berjalan), tombol Batalkan, dan satu komponen yang gagal tidak menghentikan yang lain: ada tombol "Coba lagi yang gagal". Komponen yang sudah terpasang otomatis dilewati. Bila NeVa ditutup di tengah jalan, layar muncul lagi saat dibuka dan melanjutkan.
  - **Pembaruan dari versi lama:** layar yang sama muncul sekali setelah pembaruan selama masih ada komponen yang belum terpasang. Yang sudah terpasang ditandai hijau tanpa kotak centang (hanya yang belum terpasang yang bisa dipilih), dan alat dasar yang belum ada otomatis dicek. Bila semuanya sudah lengkap, layar tidak muncul. Komponen baru di rilis berikutnya memunculkannya lagi (`REV` di `src/provision.rs`).
  - "Lewati, pasang manual nanti" menutup layar tanpa memasang apa pun. Layar yang sama bisa dibuka kapan saja lewat **Pengaturan → Mesin & model → Instalasi kelengkapan…**.
  - Backend: `src/runtimes.rs` (Node.js/uv/Git), `src/provision.rs` (orkestrator + rute `/api/provision`, `/start`, `/cancel`, `/skip`). Frontend: `web/js/provision.js`, `web/css/provision.css`. Berubah: `src/server.rs` (`needsProvision`), `src/config.rs` (PATH), `src/main.rs`, `src/pyportable.rs`, `web/js/main.js`, `web/js/settings.js`, `web/index.html`.
  - Catatan: pemasangan otomatis Node.js, uv, dan Git hanya untuk Windows. Belum dikompilasi/diuji di Windows asli; jalankan `cargo test` dan coba alurnya sebelum dirilis.

## 2.4.8
- Perbaikan: **"TypeError: open() got an unexpected keyword argument 'metadata_errors'"** saat mentranskrip ucapan (membuat suara F5-TTS dan "Uji pendengaran"). Penyebabnya faster-whisper memanggil `av.open(..., metadata_errors=...)` dan PyAV versi lama di venv suara tidak mengenal argumen itu. Kini audio didekode sendiri oleh sidecar (16 kHz mono) dan diberikan ke model sebagai array, jadi jalur bermasalah itu tidak terpakai dan **tidak perlu memasang ulang mesin suara**. Rekaman kosong/format rusak kini memberi pesan yang jelas, dan galat sejenis dijelaskan dengan langkah perbaikan. Berlaku untuk pendengaran di laptop ini maupun di laptop 2.
- Berubah: **Pengaturan → Perangkat (LAN) didesain ulang.** Mode biasa (1 laptop) hanya menampilkan dua pilihan: Laptop utama atau Laptop pembantu.
  - *Utama*: tampil seperti halaman Pengaturan lainnya (tab tetap ada, isi berupa tile bento). Isinya IP, port, dan kunci (atau tempel kode lengkap, tiga kotak terisi sendiri) → Hubungkan → proses sambung yang terlihat (dijangkau, kunci cocok, kesiapan tiap mesin) → halaman penuh "tersambung" dengan pembagian tugas yang bisa diubah, uji sambungan, ganti kode, dan Putuskan.
  - *Pembantu*: seluruh aplikasi (termasuk sidebar) berganti layar penuh berisi IP, port, kunci, dan kode lengkap untuk diisi di laptop utama. Setelah tersambung berubah jadi layar proses: status, statistik, kesiapan, dan **log proses** (tugas mulai/selesai/gagal beserta alasannya). Laptop ini hanya jadi mesin.
  - Setiap langkah punya tombol Kembali/Batalkan/Putuskan yang mengembalikan ke mode biasa, jadi salah pilih peran tidak mengunci.
  - Sambungan terputus: laptop utama menampilkan halaman "Hubungkan ulang" (Coba lagi / Putuskan & kembali); laptop pembantu menampilkan "Sambungan terputus" dan tetap menunggu sampai tersambung lagi atau dibatalkan.
- Perbaikan: tugas suara yang gagal di laptop 2 tidak lagi pindah ke laptop utama tanpa kabar. Alasannya kini ditampilkan di halaman tersambung ("Ada tugas yang jatuh kembali ke laptop ini").
- Baru: `web/js/lan-screen.js` (layar penuh pembantu). Berubah: `web/js/settings-lan.js`, `web/css/lan.css`, `web/js/main.js`, `src/lan.rs`, `src/voice_assets/neva_voice.py`.

## 2.4.7 (gabungan dengan 2.6.0)
- Gabungan: **v2.6.0 (mode dua laptop lewat LAN)** + **v2.4.6-comfyui (ComfyUI dipasang dari dalam NeVa)** + **dukungan mmproj untuk model vision (Inkling)**.
- Baru: **model vision (mis. Inkling) = GGUF utama + proyektor gambar `mmproj-….gguf`.**
  - "Dari file GGUF": NeVa mencari `mmproj*.gguf` di folder yang sama, mencocokkan namanya dengan model (F16 diutamakan, lalu BF16, Q8_0, F32), dan menawarkannya dengan satu centang. Tidak ada di folder itu? Ada tombol "Pilih berkas mmproj…". Memilih mmproj sebagai model utama ditolak dengan pesan yang jelas.
  - Jalur Ollama: mmproj ikut di-hash, ditautkan/disalin, lalu didaftarkan BERSAMA modelnya (dua baris `FROM` di Modelfile), lalu diverifikasi lewat `/api/show`. Bila Ollama versi itu menolak mmproj terpisah, model tetap didaftarkan tanpa gambar dan kamu diberi tahu — tidak gagal total. Hasil unduhan tautan (centang "Unduh juga proyektor gambar") juga ikut didaftarkan sebelum file sementaranya dihapus.
  - Jalur llama.cpp: mmproj dipasang sebagai `--mmproj` (sudah ada), kini juga untuk berkas lokal; mode "pakai di tempat" tidak menyalin berkasnya.
  - Batalkan juga membersihkan blob mmproj.
- Baru: **ComfyUI dipasang dari dalam NeVa** (Model → Gambar & video). Kode, Python, PyTorch, dan modelnya ada di folder “Mesin & alat/comfyui”; menyala otomatis saat diminta membuat gambar, `--lowvram` untuk GPU ≤ 6 GB.
- Baru: daftar **model gambar** terpisah dari model chat: unduh dari tautan `.safetensors`, atau pindahkan/salin dari berkas. Ukuran gambar bawaan bisa dipilih (mis. 512).
- Berubah: di mode dua laptop, laptop 2 ikut menyalakan ComfyUI bawaan NeVa sendiri sebelum membuat gambar/video, dan dianggap siap membuat gambar bila ComfyUI-nya sudah terpasang (tidak harus sedang menyala).
- Perbaikan: di Pengaturan → Perangkat (LAN), **kode sambungan yang sudah diketik tidak lagi hilang** saat mengubah sakelar (Perintah / Gambar & video / Suara). Isi kotak kini disimpan dan hanya dikosongkan setelah berhasil tersambung.
- Baru: **layar mode pembantu di laptop 2**: lingkaran status (kuning = menunggu laptop utama, hijau = terhubung & siap, biru berputar = sedang mengerjakan tugas, merah = gagal menyala), siapa yang terhubung dan kapan terakhir terdengar, jumlah tugas selesai/gagal, tugas yang sedang berjalan, serta daftar kesiapan (perintah, ComfyUI, suara) lengkap dengan alasan bila belum siap. Diperbarui otomatis tiap 3 detik.
- Baru: **laptop utama di Mode 2** kini menampilkan kartu hijau “tersambung & siap bekerja” (alamat, waktu respons) dan daftar apa yang benar-benar dikerjakan laptop 2 atau jatuh kembali ke laptop ini.
- Baru: laptop utama mengecek laptop 2 tiap ±8 detik di latar belakang, jadi laptop 2 tahu ia sedang terhubung dan perpindahan Mode 1/2 terdeteksi tanpa menunggu ada tugas.
- Baru: selama mode pembantu menyala di Windows, NeVa mencegah laptop tidur sendiri (`SetThreadExecutionState`). Menutup penutup laptop tetap perlu diatur di Windows: “Saat saya menutup penutup” → Tidak melakukan apa-apa.
- Berubah: tampilan Perangkat (LAN) didesain ulang: status berwarna (Mode 1 / Mode 2 / tidak terdeteksi) dengan kemampuan laptop 2, tombol Lihat dan Tempel untuk kode, Enter untuk menyambung, tiap sakelar punya keterangan, langkah singkat di kedua kartu. Berkas baru: `web/css/lan.css`.
- Berubah: `src/comfy.rs` + `web/js/imgmodels.js` (baru), `src/agent.rs`, `src/connectors.rs`, `src/lan.rs`, `src/server.rs`, `src/main.rs`, `src/f5.rs`, `src/fsbrowse.rs`, `web/js/models.js`, `web/css/genstage.css`.

## 2.6.0
- Baru: **mode dua laptop lewat LAN** (Pengaturan → Perangkat). Mode 1: semua di laptop utama. Mode 2 (otomatis saat laptop 2 terdeteksi): perintah/build/skrip agen, ComfyUI, dan suara dikerjakan laptop 2; model tetap di laptop utama.
- Perintah di laptop 2 memakai salinan folder kerja (tanpa .git, node_modules, target, venv, __pycache__; maks 300 MB) dan hasilnya disalin balik.
- Keamanan: mati secara bawaan, hanya alamat pribadi, permintaan dan balasan ditandatangani HMAC. Server utama tetap 127.0.0.1.

## 2.4.6
- Baru: **animasi saat membuat gambar/video** di chat: awan titik bergerak (video ditambah deretan frame), waktu berjalan, lalu hasilnya muncul dari buram ke tajam, lengkap dengan tombol Unduh. Tanpa persen karangan. Mengikuti tema dan setelan kurangi gerak.
- Baru: hasil **video** (mp4/webm) dari workflow video ComfyUI kini diambil dan diputar di chat.
- Berubah: kotak **Daftar tugas** yang sudah selesai semua (mis. 3/3) kini hilang begitu pesan berikutnya dikirim. Kalau pesan itu butuh tugas baru, daftar baru muncul menggantikannya. Daftar yang belum selesai tetap tampil.

## 2.4.5
- Baru: **progres NYATA di kartu "Sedang diunduh, dipasang & dihapus"** untuk tahap Memuat. Backend kini melaporkan langkah demi langkah, bukan animasi statis:
  - Ollama: Menjalankan Ollama → Memeriksa isi berkas (SHA-256, persen + byte) → Menautkan / **menyalin** (beda drive, persen + byte + kecepatan + sisa waktu) → Mendaftarkan (`ollama create`, keluarannya dibaca) → Menyetel konteks.
  - llama.cpp: Menjalankan llama-server → Membaca metadata GGUF → Memuat bobot ke RAM/GPU (persen dari titik progres llama.cpp, plus "N/M layers to GPU") → Konteks → Pemanasan → Menunggu server siap.
  - Tiap langkah punya penghitung waktu berjalan; langkah tanpa persen yang jujur ditampilkan sebagai bar bergerak, bukan angka karangan.
- Perbaikan: **Batalkan = dianggap tidak pernah ada.** Sebelumnya membatalkan saat tahap Memuat tidak menghentikan apa pun dan model tetap terdaftar, sehingga memasang ulang file yang sama memunculkan "Sudah terpasang". Kini pembatalan menghentikan hash/salinan/`ollama create`/llama-server, lalu membuang entri model, `neva-<id>` di Ollama, blob yatim, berkas sementara, dan unduhan/salinan hasil proses. File GGUF aslimu ("dipakai di tempat") tidak pernah disentuh.
- Berubah: penyalinan beda drive kini dilakukan NeVa sendiri (dengan progres) ke folder blob Ollama, bukan diam-diam oleh `ollama create`.
- Berubah: label status untuk jalur Ollama menjadi "Mendaftarkan ke Ollama" (Ollama baru memuat bobot ke RAM saat chat pertama).

## 2.4.3
- Perbaikan: **"Berkas model tidak ditemukan" padahal model "sudah di Ollama"**. Tanda "sudah di Ollama" hanya catatan di daftar model, tidak pernah dicek ke Ollama NeVa (port 11435, data di `models/ollama-data`). Kalau modelnya sudah tidak ada di sana, NeVa diam-diam kembali mencari GGUF aslinya lalu mengeluh berkasnya hilang. Kini daftar model mencocokkan tanda itu dengan isi Ollama NeVa (saat Ollama hidup) dan mencabutnya bila model sudah tidak ada; pesan galatnya juga dibedakan ("tidak ada lagi di Ollama NeVa" vs "berkas GGUF tidak ditemukan").
- Baru: **Ollama via tautan** — GGUF diunduh ke folder GGUF Ollama, didaftarkan ke Ollama, lalu file unduhan **otomatis dihapus** (hanya setelah `neva-<id>` terlihat di Ollama NeVa). Yang tersisa hanya salinan di Ollama, jadi modelnya tidak tersimpan dua kali.
- Baru: **Ollama via file GGUF** — file pilihanmu tidak dihapus dan tidak dipindah; Ollama hanya mendaftarkannya (hard link di satu drive, 0 byte tambahan; beda drive Ollama tetap menyalin ke penyimpanannya).
- Baru: tombol **Ekstrak** di kartu model Ollama (dari tautan maupun dari file). Menyalin model dari Ollama menjadi berkas `.gguf` di folder khusus `models/_ekstrak` (tidak tampil di daftar model, tidak berdampak pada model), dengan kemajuan, jeda/lanjut, dan tombol Buka folder.
- Baru: **hapus model Ollama** menampilkan pop up "Simpan GGUF?". *Simpan GGUF, lalu hapus* mengekstrak ke `_ekstrak` dulu (bila gagal/ruang kurang, modelnya tidak dihapus), *Hapus saja* membuang modelnya dari daftar dan Ollama demi hemat ruang.
- Baru: model Ollama dari tautan yang kemudian hilang dari Ollama tampil sebagai "hilang dari Ollama" dengan tombol *Pilih file GGUF…* untuk mendaftarkannya lagi.
- Catatan: ruang tidak berkurang setelah menghapus model karena (a) model llama.cpp yang dilepas hanya dipindah ke `_dilepas`, dan (b) model "di lokasi asli" tidak pernah menghapus berkas aslimu. Perilaku itu tidak diubah; folder `_dilepas` dan `_ekstrak` bisa dibuka manual.
- Berubah: `src/engine.rs`, `src/jobs.rs`, `src/tidy.rs`, `src/ollama.rs`, `src/server.rs`, `src/models.rs`, `src/apimodels.rs`, `web/js/models.js`, `web/js/main.js`, `web/css/app.css`.

## 2.4.2
- Baru: **logo baru** (infinity kaca hijau-teal). Dipakai di ikon aplikasi (`build/icon.ico`, `build/icon.png`), favicon, sidebar, layar setup, halaman update, dan pil suara.
- Baru: **layar pembuka** memakai logo baru: infinity muncul lebih dulu, lalu tulisan "NeVa" + "AGENTS" muncul di sampingnya.
- Berubah: lockup di sidebar/setup kini logo infinity + tulisan NeVa/AGENTS di sampingnya; tulisan NeVa mengikuti warna tema (terang/gelap).
- Aset: `web/assets/mark.png`, `wordmark.png`, `neva-word.png`, `logo-lockup.png` (baru); `mark.svg` kini pembungkus PNG; `logo-lockup.svg` lama dihapus.
- Perbaikan: **server MCP Blender tidak bisa tersambung**. Ada dua penyebab dan keduanya salah-pasang, bukan bug sambungan:
  1. Add-on resmi **Blender Lab** (v1.0.3, port 9876) berbicara lewat soket TCP biasa, bukan HTTP, jadi alamat `http://localhost:9876/mcp` tidak akan pernah menjawab.
  2. Paket PyPI `blender-mcp` (via `uvx blender-mcp`) adalah proyek lain (ahujasid, kini `mcp-for-blender`) dengan protokol berbeda: ia tersambung ke port 9876 lalu menunggu jawaban yang tidak pernah datang, sehingga NeVa kena batas waktu.
- Baru: katalog aplikasi **Blender** (Desain & Media) yang menjalankan server resmi Blender Lab: `uv tool run --from git+https://projects.blender.org/lab/blender_mcp.git@<commit v1.0.3>#subdirectory=mcp blender-mcp`.
- Baru: galat server stdio kini memuat **keluaran terakhir server (stderr)** dan petunjuk (server/add-on tidak cocok, perintah tidak ditemukan, paket Python kurang). Dulu stderr dibuang, jadi hanya tampil "waktu habis".
- Baru: galat HTTP kini menampilkan penyebab asli (koneksi ditolak / ditutup tanpa balasan HTTP) dan menyarankan server stdio bila port itu bukan server MCP HTTP.
- Berubah: batas waktu menyambung untuk pelari paket (`npx`, `uvx`, `uv`, `pipx`, `bunx`, `pnpm`, `deno`, `docker`, `dotnet`) naik dari 60 dtk ke 240 dtk, karena unduhan/build pertama bisa lama. Server lain tetap 60 dtk.
- Berubah: proses server MCP stdio kini mendapat PATH tambahan (`~/.local/bin`, `~/.cargo/bin`, `%APPDATA%\npm`, Git, Node.js) bila foldernya ada, supaya `uv`/`git` yang baru dipasang langsung ketemu tanpa menutup-buka NeVa.
- Berubah: `src/mcp.rs`, `src/catalog.json` (+1 aplikasi, total 20), `src/catalog.rs`, `tests/bagian1_api_models.rs`.

## 2.4.1
- Perbaikan: **penyimpanan terus membesar padahal modelnya sedikit**. Penyebabnya:
  1. `ollama create` menyalin seluruh GGUF ke `models/ollama-data/blobs`, jadi model "di lokasi asli", hasil unduhan untuk Ollama, dan model mode salin tersimpan dua kali (mis. Qwen 19,7 GB + Gemma 15,6 GB = ±35 GB salinan ganda). Kini sebelum `ollama create`, NeVa menaruh **hard link** ke GGUF asli di folder blob, sehingga Ollama melihat blob sudah ada dan tidak menyalin (0 byte tambahan bila satu drive; beda drive tetap disalin dan diberi tahu).
  2. Menghapus model tidak menghapus `neva-<id>` dan varian `neva-ctx<N>-…` dari Ollama → blob puluhan GB tertinggal. Kini ikut dihapus (Hapus biasa maupun job uninstall).
  3. GGUF hasil unduhan untuk Ollama (`ollama-gguf/`) tidak ikut terhapus saat model dihapus. Kini ikut dihapus (model "dipakai di tempat" tetap tidak disentuh).
  4. Mengganti ukuran konteks membuat varian `neva-ctx<N>` baru tanpa membuang yang lama. Kini varian lama dibuang.
- Baru: **Pengaturan → Memori & penyimpanan → Rapikan**. Tombol Periksa mencari salinan ganda di Ollama (diganti hard link setelah isinya dicocokkan SHA-256, model tetap jalan), model Ollama yatim, varian konteks lama, blob yatim, GGUF tanpa model, folder `_dilepas`, sisa unduhan, dan TEMP lebih dari sehari. Pilih yang mau dibersihkan, lalu Bersihkan.
- Berubah: ukuran "Model AI" di halaman penyimpanan tidak lagi menghitung blob yang berupa hard link (ditampilkan terpisah).
- Berubah: `src/tidy.rs` (baru), `src/ollama.rs`, `src/jobs.rs`, `src/registry.rs`, `src/server.rs`, `src/main.rs`, `web/js/settings-memori.js`, `web/css/memori.css`.

## 2.4.0
- Baru: dialog **Tambah repo** punya tombol kotak berikon folder untuk memilih berkas `.zip` lewat penjelajah berkas (seperti unggah). Zip dikirim ke penyimpanan NeVa lalu dipindai seperti biasa, jadi tidak perlu menempel lokasi zip. Kolom teks tetap untuk alamat GitHub dan lokasi folder.
- Perbaikan: galat **"Server 127.0.0.1:11435 tidak menjawab dalam 120 detik"** dan jawaban API yang tiba-tiba terputus. Batas tunggu kini mengikuti jenis server: mesin lokal 30 menit sebelum byte pertama (model besar perlu memuat + memproses seluruh prompt dulu) dan 15 menit jeda antar-data; API online 3 menit / 5 menit. Klien memakai TCP keepalive dan connect timeout. Untuk API online, sambungan yang putus atau macet sebelum ada satu pun jawaban tampil kini diulang otomatis (maks 2 kali); bila jawaban sudah mulai tampil, galat tetap dilaporkan supaya teks tidak terduplikasi. Pesan galat untuk model lokal kini menjelaskan kemungkinan penyebabnya.
- Berubah: `web/js/repo.js`, `web/css/repo.css`, `src/chatstream.rs`.

## 2.3.9
- Baru: **lampiran ala Claude**. Di kotak tulis (chat dan Beranda), gambar tampil sebagai miniatur dan berkas lain (zip, dll.) sebagai kartu bertipe + ukuran, dengan tombol × saat disorot. Klik kartu membuka popup pratinjau: gambar besar, isi arsip zip, atau cuplikan teks, plus tombol Unduh dan Buka di panel. Di pesan terkirim, lampiran tampil sebagai kartu yang bisa diklik (bukan lagi teks `[Lampiran: path]`); pesan lama otomatis ikut tampil begitu. Mengedit pesan tetap mempertahankan lampirannya.
- Berubah: `web/js/attach.js` (baru), `web/js/chat.js`, `web/js/dashboard.js`, `web/css/app.css`.

## 2.3.8
- Perbaikan: model Ollama kini benar-benar memakai ukuran konteks dari **Model → Atur**. Sebelumnya NeVa tidak pernah mengirim `num_ctx` (chat lewat `/v1` mengabaikannya), jadi Ollama jatuh ke 4.096 token walau kartu menampilkan 32.768. Saat model dimuat, NeVa membuat varian `neva-ctx<N>-<nama>` lewat `/api/create` (bobot dipakai bersama, tidak menyalin berkas) dan memakainya; model lama dilepas dari memori supaya tidak ada dua salinan sekaligus.
- Baru: **mode prompt ringan** (Pengaturan → Umum → Mode prompt: Otomatis / Selalu ringan / Selalu penuh). Mode ringan hanya mengirim system prompt singkat dan tool inti (berkas, pencarian, perintah, web, memori, tugas), tanpa aturan proyek, skill, MCP, konektor, dan kontrol komputer. Otomatis beralih ke ringan bila system prompt + definisi tool memakan lebih dari 35% konteks model.
- Perbaikan: pesan "Percakapan terlalu panjang" tidak lagi menyuruh *mengecilkan* konteks. Kini menyebut angka (mis. permintaan 17.661 token vs konteks 4.096), menyarankan ukuran konteks yang cukup, dan menambahkan rincian beban tetap (system prompt, definisi tool, mode prompt).
- Berubah: `src/agent.rs`, `src/ollama.rs`, `src/chatstream.rs`, `src/config.rs`, `src/server.rs`, `web/js/settings.js`.

## 2.3.7
Rilis ini menggabungkan pekerjaan ruang kerja (box/repo) ke 2.3.6 dan memuat tiga bagian di bawah.

### Perbaikan isolasi WSL
- **Perbaikan: "Pemeriksaan isolasi gagal (isolasi=)" di WSL asli.** Penyebab: perintah dikirim ke distro dengan `wsl.exe ... -- <perintah>`, yang menyerahkan baris perintah ke shell bawaan distro. Shell itu memperluas `$bad`, `$PATH`, `$(...)`, tanda kutip dan `\` lebih dulu, sehingga `echo isolasi=$bad` menjadi `isolasi=`. Ini juga merusak setiap perintah agen (`box_exec`), ekspor, dan pemasangan alat yang memakai `$`/kutip. Kini semua panggilan memakai `--exec` (tanpa shell perantara) dan skrip dikirim sebagai base64 tanpa spasi/kutip (`bash <(echo B64|base64 -d)`; stdin tetap milik skrip, baris baru utuh). Skrip > 3000 karakter dikirim lewat stdin (batas baris perintah Windows).
- **Uji penerusan perintah** sebelum pemeriksaan isolasi: bila WSL tetap merusak perintah, pesan error jelas dan menyarankan `wsl --update`. Pesan gagal isolasi kini menyebut penyebab (drive Windows terlihat / PATH Windows / cmd.exe) dan keluaran mentahnya.
- **Pasang ulang melanjutkan dengan benar.** Bila distro sudah ada tetapi pemasangan terputus, alat dasar (git, python, node, nmap, ...) dicek dan dipasang bila belum ada, baik lewat "Pasang ruang kerja" maupun "Pakai ruang kerja yang ada". Kartu "Tidak dikenali" tidak muncul menimpa pesan error pemasangan.
- Tes: `wsl.exe` tiruan kini menolak bentuk `--` lama (meniru bug itu) dan mendukung `--exec`; tes baru untuk `$`, kutip, pipa, substitusi, skrip panjang, dan base64.
- Catatan jujur: teruji di Linux dengan `wsl.exe` tiruan yang kini meniru bug-nya; belum di Windows asli.

### Cadangan, pulihkan otomatis, lokasi berkas
- **Pulihkan kini mencadangkan isi sekarang secara otomatis dulu.** Bila ruang kerja sudah ada, `restore` membuat cadangan baru sebelum menghapusnya (toast menyebut nama cadangan itu). Bila cadangan otomatis gagal, pemulihan dibatalkan dan tidak ada yang berubah. Cadangan yang sedang dipulihkan dilindungi dari rotasi "3 terbaru", sehingga memulihkan cadangan tertua tidak membuatnya terhapus oleh cadangan otomatis. Nama cadangan yang bentrok pada detik yang sama diberi akhiran `-2`, `-3`, dst.
- **Daftar repo ikut cadangan yang dipulihkan.** `repos.json` kini selalu diganti dengan salinan pendamping cadangan itu (dulu hanya bila `repos.json` belum ada), jadi daftar repo selalu cocok dengan isi ruang kerja. Versi sebelum pemulihan sudah ikut tercadang.
- **Lokasi berkas ditampilkan** di kartu ruang kerja ("Lokasi berkas": disk ruang kerja, cadangan, daftar repo, log aksi) dan, sebelum memasang, lokasi tujuan beserta peringatan ukuran disk. Respons `/api/box` menambah `paths` dan `orphan`.
- **Peringatan lokasi penyimpanan berubah.** Bila distro `neva-box` ada di WSL tetapi penandanya tidak ada di lokasi penyimpanan sekarang (`orphan`), kartu menampilkan "Tidak dikenali" dengan tombol **Pakai ruang kerja yang ada** (`POST /api/box/adopt`: mengunci dan memeriksa isolasi lagi, lalu menandai siap) atau Hapus. Disk virtualnya tetap di lokasi lama; yang pindah hanya cadangan, daftar repo, dan log.
- Tes diperluas (`tests/bagian5_box.rs`): cadangan otomatis saat pulihkan, perlindungan cadangan yang dipilih, pembatalan bila cadangan otomatis gagal, registri kembali dari cadangan, lokasi, orphan lalu adopt, adopt tanpa distro ditolak.
- Berubah: `src/wslbox.rs`, `src/box_api.rs`, `src/server.rs`, `web/js/repo.js`, `web/css/repo.css`, `docs/BOX.md`, `tests/bagian5_box.rs`.
- Catatan jujur: seperti sebelumnya, teruji di Linux dengan `wsl.exe` tiruan, belum di Windows asli.

### Penggabungan awal dengan 2.3.6
- **Ruang kerja neva-box dan tab Repo kini tercatat di riwayat ini.** Fitur itu sudah ada di kode sejak 2.3.x (digabung dari patch sandbox), tetapi tidak pernah punya entri; ringkasnya:
  - Ruang kerja terisolasi di WSL2 (distro `neva-box`, tanpa Docker): drive Windows tidak terlihat (`automount` mati), program Windows tidak bisa dijalankan (`interop` mati), PATH bersih. Setelah dipasang atau dipulihkan NeVa memeriksa sendiri ketiganya; bila gagal, ruang kerja tidak dipakai. Distro milik pengguna tidak pernah disentuh.
  - Tab **Repo** di Ekstensi: tambah repo dari alamat https (skema `ext::`/`file:`/`ssh:` ditolak), folder, atau zip. Repo diambil ke area transit di dalam box dan dipindai statis (`src/box_assets/vet.py`) sebelum apa pun dijalankan; temuan lewat dialog keamanan yang sama dengan skill/MCP. Bisa dibuang berkas berisiko tinggi, dipindai ulang, atau dihapus.
  - Tool agen: `box_exec`, `repo_list`, `box_import`, `box_export` (pemindahan berkas minta persetujuan). `run_command` (shell Windows) dimatikan selama ruang kerja aktif (bisa diubah). Setiap perintah tercatat di `logs/box-aksi.log` ("Log aksi agen").
  - Pengaturan `box` (`enabled`, `exclusive`, `confirm`, `base`, `rootfs`, `limitRam`, `ramGb`); endpoint `/api/box*` dan `/api/repos*`. Rinci di `docs/BOX.md`.
- **Tes cadangan/pulihkan (baru).** `tests/bagian5_box.rs` kini menguji: cadangan + salinan registri repo, rotasi 3 cadangan terbaru (berkas pendamping ikut dibuang), nama cadangan berbahaya ditolak (`../`, tanpa awalan, dsb.), "hapus + cadangkan" yang gagal TIDAK menghapus ruang kerja, hapus + cadangkan yang berhasil, dan pemulihan (isolasi diperiksa ulang, registri repo kembali). `wsl.exe` diganti skrip palsu, jadi alur ini teruji di Linux tetapi belum di Windows asli.
- Teks konfirmasi **Pulihkan** kini menyebut bahwa isi ruang kerja yang sekarang dihapus lebih dulu, dan menyarankan Cadangkan sekarang bila masih penting.
- Catatan: nomor entri di berkas ini tidak berurutan (2.4.x berada di antara 2.3.5 dan 2.3.2). Tidak diubah; versi aplikasi mengikuti `Cargo.toml`.

## 2.3.6
- Ruang kerja neva-box: tombol **Cadangkan sekarang**, daftar cadangan dengan **Pulihkan**, dan dialog hapus dengan pilihan "Cadangkan lalu hapus" (hapus dibatalkan bila cadangan gagal). 3 cadangan terbaru disimpan di `box/backup`.
- Berubah (cadangan): `src/wslbox.rs`, `src/box_api.rs`, `src/server.rs`, `web/js/repo.js`, `web/css/repo.css`, `docs/BOX.md`.
- Perbaikan mandiri untuk mesin suara dan pendengaran: NeVa memperbaiki cache model yang rusak tanpa campur tangan pengguna.
  - Saat mesin suara mulai, cache model dipindai; repo yang berkas atau tautannya tidak bisa dibuka dikarantina.
  - Error yang bercirikan cache/model rusak (Errno 22, WinError 448/1920/1921, "Unable to open file", SafetensorsError, PytorchStreamReader, EOF) otomatis diperbaiki lalu langkahnya diulang satu kali: memuat model pendengaran, memuat F5-TTS, dan unduh model (Periksa model).
  - Folder yang tidak bisa dihapus diganti namanya ke `*.rusak-<waktu>` dan dibersihkan lain waktu.
  - Progres tampil di langkah model sebagai "Memperbaiki otomatis: <model>"; riwayat perbaikan ada di `/health` (`repairs`).
  - Kalau perbaikan otomatis gagal, pesan error memberi langkah manual yang jelas.
- Berubah: `src/voice_assets/neva_voice.py`, `src/f5.rs`.

## 2.3.5
- Ikon indikator kerja (setelah pesan dikirim) diganti animasi SVG huruf N yang tergambar dan mengalir.
- Merek di sidebar dan layar pengaturan awal didesain ulang: wordmark "NeVa" bergoresan bergradasi dengan "AGENTS" huruf kapital renggang di bawahnya, sama seperti layar pembuka.
- Suara: perbaiki "OSError Errno 22" saat membuka `config.yaml` vocoder di cache HuggingFace (Windows). Cache kini disalin sebagai berkas biasa (tanpa symlink), dan berkas cache yang rusak dideteksi lalu diunduh ulang otomatis.
- Pendengaran: model Whisper di cache yang rusak ("Unable to open file 'model.bin'") kini dideteksi, folder modelnya dibuang, dan diunduh ulang otomatis.
- Cache model yang tidak bisa dihapus (WinError 448, "untrusted mount point") kini diganti namanya ke `*.rusak-<waktu>` lalu model diunduh ke folder baru, tidak lagi gagal berulang.
- Berubah: `src/voice_assets/neva_voice.py`, `web/js/chat.js`, `web/js/util.js`, `web/js/main.js`, `web/js/setup.js`, `web/css/dashboard.css`.

## 2.4.2
- Indikator kerja hanya tampil saat belum ada tampilan proses lain (sebelum balasan pertama, di sela langkah, dan saat model menyusun isi berkas), supaya tidak dobel dengan kotak berpikir/alat.
- Berubah: `web/js/chat.js`, `web/css/app.css`.

## 2.4.1
- **Perbaikan: layar kosong di awal.** Indikator kerja kini tampil begitu pesan dikirim (juga saat kirim ulang, edit, dan ulangi jawaban), tidak menunggu balasan server.
- Berubah: `web/js/chat.js`.

## 2.4.0
- **Baru: indikator kerja di percakapan.** Selama NeVa bekerja, di bawah percakapan tampil tahap yang sedang berjalan (menunggu model, berpikir, menulis jawaban, menulis berkas, menjalankan alat, menunggu izin) beserta lama waktunya. Saat model menyusun argumen alat (mis. isi berkas), jumlah karakter dan potongan terakhirnya ikut tampil.
- Berubah: `src/chatstream.rs`, `src/agent.rs`, `web/js/chat.js`, `web/css/app.css`.

## 2.3.2
- **Perbaikan: title bar Windows (garis biru muda bertuliskan "NeVa Standby") tampil di belakang pulau.** Jendela pulau kini memaksa gaya popup, tidak menggambar area non-klien, tanpa judul, dan dipotong mengikuti bentuk pulau.
- Berubah: `src/window.rs`, `Cargo.toml`, `Cargo.lock`.

## 2.3.1
- **Standby kini jendela widget terpisah.** Jendela utama tidak lagi diubah bentuknya menjadi pulau, hanya disembunyikan (ikut hilang dari taskbar). Pulau tampil di jendela sendiri tanpa judul, bingkai, atau bayangan, tidak muncul di taskbar/Alt+Tab, selalu di atas, dan di tengah-atas layar. WebView dipindahkan antar jendela sehingga percakapan dan mikrofon tidak terputus.
- Berubah: `src/window.rs`, `Cargo.toml`, `Cargo.lock`.

## 2.3.0
- **Baru: Kelola pet.** Di laci Tema latar & Pet, tab **Pet** kini punya tombol **Kelola pet** di bagian bawah. Tombol itu membuka halaman Kelola pet (menggantikan isi tab, tombol "Pet" di kiri atas untuk kembali) dengan dua tab:
  - **Tambah**: pasang pet dari **berkas zip** (pilih atau seret) atau dari **Petdex** (`cubone-3d` atau `npx petdex@latest install cubone-3d`). Hasilnya diperiksa dulu: pratinjau beranimasi, nama bisa diubah, dan **log pemasangan** langsung tampil. Pet baru masuk ke daftar hanya setelah klik **Tambahkan**, lalu siap dipakai (ada tombol "Keluarkan sekarang"). Id yang sudah ada menawarkan "Timpa pet lama".
  - **Kelola**: semua pet (bawaan + kustom) dengan saklar **aktif/nonaktif** (nonaktif = tidak muncul di layar maupun di pilihan) dan tombol **hapus** untuk pet kustom (dua kali klik). Pet bawaan hanya bisa dinonaktifkan.
- Format pet = atlas Codex: `pet.json` + `spritesheet.webp|png` tepat 1536x1872. Zip tidak pernah diekstrak ke path buatan zip (hanya dua berkas itu dibaca ke memori, dengan batas ukuran). Perintah Petdex dijalankan dengan `HOME` dialihkan ke folder sementara, dan hanya bentuk `npx petdex@latest install <nama>` yang diterima (nama dibatasi huruf kecil, angka, `-`, `_`).
- Penyimpanan: `<folder data>/pets/<id>/` (+ `state.json` untuk daftar nonaktif). API baru: `/api/pets*` (`src/pets.rs`, dengan tes).
- Berubah/baru: `src/pets.rs`, `src/main.rs`, `src/server.rs`, `web/js/petmgr.js`, `web/js/pets.js`, `web/css/pets.css`, `Cargo.toml`, `Cargo.lock`.
- Catatan jujur: bagian Rust diuji di crate terpisah (tes unit + server uji dengan zip cubone-3d asli dan `npx` tiruan), belum dikompilasi/dijalankan di Windows asli; jalur `npx petdex` sungguhan (unduhan jaringan) belum diuji.

## 2.2.12
- **Perbaikan: Standby masih jadi jendela besar putih dan pulau tidak di tengah.** `tao` mengubah ukuran jendela lewat `SetWindowPos` asinkron (`SWP_ASYNCWINDOWPOS`) yang bisa tertimpa perubahan bingkai/maximize yang diantrekan, sehingga jendela tetap 1280x840 sementara posisinya sudah dihitung untuk lebar pulau (pil tampak bergeser ke kanan di dalam jendela putih). Kini `island_place()` di `src/window.rs` juga memaksa posisi + ukuran sekaligus dan sinkron lewat Win32 (`ShowWindow(SW_RESTORE)` + `SetWindowPos`), dipanggil setiap kali pulau dipasang/diubah ukurannya.
- Ditambah: dependensi `windows-sys` 0.52 (khusus Windows) di `Cargo.toml`.
- Berubah: `src/window.rs`, `Cargo.toml`, `Cargo.lock`.
- Catatan jujur: belum dikompilasi/dijalankan di Windows asli. Jalankan tanpa `--locked` agar `Cargo.lock` memperbarui `windows-sys`.

## 2.2.11
- **Perbaikan: pratinjau HTML (tampilan Hasil) melengkung dan terpotong di sudut.** Penyebabnya bentrok nama class: panel memberi `.fp-body` class `live`, sementara `web/css/models.css` punya rule global `.live` (pil status model) dengan `border-radius:99px`, padding, dan `inline-flex`. Pil status model kini memakai class `.mdl-live`, jadi panel berkas, overlay mode Live, tombol mic, dan terminal update tidak lagi ikut kena gaya pil.
- **Perbaikan: Standby jadi jendela besar putih, bukan cuma pulau.** Bila jendela sedang maksimal saat masuk Standby, tao menjalankan `set_maximized(false)`/`set_decorations(false)` secara tertunda, sehingga "un-maximize" jalan setelah jendela dikecilkan dan mengembalikannya ke ukuran normal. Kini `src/window.rs` memasang ulang ukuran + posisi pulau beberapa kali sesudah masuk Standby (40/150/400/900 ms), mengingat ukuran pulau terakhir dari halaman, dan memaksa latar WebView2 transparan (`set_background_color`) supaya di luar pulau tembus ke desktop.
- **Seret pet lebih stabil, juga saat ada lebih dari satu pet.** Pet tidak lagi tertinggal dari kursor atau tersangkut di pet lain: elemen dinaikkan ke depan sebelum pointer ditangkap (dulu dipindah di DOM saat seret sudah jalan, sehingga capture lepas), pet langsung berhenti dan keluar dari interaksi begitu ditekan (titik awal seret = posisi saat diangkat, tidak meloncat balik), posisi digambar sekali per frame, `lostpointercapture` ikut mengakhiri seret, dan bayangan dimatikan selama diseret supaya lebih ringan.
- Berubah: `web/css/models.css`, `web/js/models.js`, `web/js/pets.js`, `web/css/pets.css`, `src/window.rs`, `Cargo.toml`, `Cargo.lock`.

## 2.2.10
- **Panel berkas kini punya tab** (seperti panel Claude): setiap berkas yang dibuka dari chat masuk ke tab sendiri, bisa berpindah dan menutup tab satu per satu (maks 8 tab; yang tertua otomatis dilepas). Membuka berkas yang tabnya sudah ada memuat ulang isinya dari disk. Tombol **+** membuka folder kerja percakapan di tab baru, dan **Ctrl/Cmd + klik** pada berkas di daftar folder/zip membukanya di tab baru. Tombol Perbesar dan Tutup panel kini ada di baris tab.
- **Dua tampilan: Hasil dan Kode.** Berkas HTML/HTM, SVG, Markdown, CSV/TSV punya saklar **Hasil | Kode** di kepala panel. *Hasil* = HTML dijalankan di iframe terisolasi (sandbox tanpa `allow-same-origin`, jadi tidak bisa menyentuh API/penyimpanan NeVa; berkas pendamping seperti CSS/JS terpisah tidak ikut dimuat), SVG tampil sebagai gambar, Markdown dirender, CSV jadi tabel. *Kode* = teks dengan warna sintaks. Pilihan tampilan diingat per tab. Berkas kode lain (js, py, json, dsb.) kini juga berwarna sintaks. Tombol **Muat ulang** ditambahkan.
- Berubah: `web/js/filepanel.js`, `web/js/fputil.js`, `web/js/chat.js`, `web/css/app.css`, `Cargo.toml`, `Cargo.lock`.

## 2.2.9
- **Tombol tema/pet (palet) ikut bergeser saat panel berkas terbuka**, seperti ikon sampah: tombol dan laci tema/pet kini berada di sisi kanan area chat, tidak lagi menutupi tombol Unduh / Perbesar / Tutup di panel. Saat panel diperbesar penuh atau di layar sempit, kepala panel menyisakan ruang di kanan untuk tombol palet.
- **Lebar panel berkas bisa diseret** (seperti panel di Claude): tarik tepi kiri panel untuk melebarkan/menyempitkan (min 300 px, area chat tetap min 320 px). Klik dua kali pada tepi = kembali ke ukuran awal; saat tepi difokus, panah kiri/kanan menggeser 24 px. Lebar terakhir diingat.
- Berubah: `web/js/filepanel.js`, `web/css/app.css`, `web/css/scenes.css`, `Cargo.toml`, `Cargo.lock`.

## 2.2.8
- **Perbaikan: layar putih / terpotong setelah keluar dari Standby.** Setelah pulau ditutup, jendela sudah besar tetapi WebView2 tertinggal di ukuran pulau (area putih, sisanya tembus ke wallpaper). Kini `src/window.rs` memaksa ukuran WebView2 mengikuti jendela (`set_bounds`) pada setiap `Resized` dan beberapa kali sesudah keluar Standby; bila sebelumnya maksimal, jendela hanya dimaksimalkan lagi tanpa `set_inner_size`.
- **Pulau Standby kini menempel ke tepi atas layar** (gaya notch): sisi atas rata dengan layar, sudut bawah membulat, ada lekukan melengkung di kiri-kanan atas supaya menyatu dengan tepi layar. Pil lebih lebar (240 x 34) dan mengembang jadi kartu 340 x 232 yang tetap menempel ke atas.
- Berubah: `src/window.rs`, `web/js/modes.js`, `web/css/voice.css`, `Cargo.toml`, `Cargo.lock`.
- Catatan jujur: bagian Rust belum dikompilasi/dijalankan di Windows asli.

## 2.2.7
- **Standby = Dynamic Island ala Mac.** Saat mode Standby dinyalakan di jendela NeVa, aplikasi "tertutup": jendela utama berubah jadi pil hitam kecil di tengah-atas layar, **tanpa bingkai, tanpa tombol di taskbar, selalu di atas** jendela lain. Pil menampilkan status (NeVa / Mendengarkan / Berpikir… / Berbicara / Layar dibagikan) dan equalizer kecil. Klik pil → mengembang dengan animasi pegas jadi kartu (gelombang suara, keterangan, tombol Bicara dan Layar); terbuka otomatis saat mendengarkan atau saat ada permintaan izin, lalu menutup sendiri 6 detik setelah selesai. Tahan ±0,6 dtk = bagikan layar (seperti sebelumnya). Tombol "Buka chat penuh" / ✕ mengembalikan jendela persis seperti semula (posisi, ukuran, maksimal, bingkai, taskbar).
  - Teknis: jendela dibuat transparan; halaman mengirim perintah lewat `window.ipc` (`standby`, `island`) ke `src/window.rs` (tao `set_decorations`, `set_always_on_top`, `set_skip_taskbar` khusus Windows, `set_outer_position`). Di peramban biasa (mode `--open`) pulau tetap melayang di dalam halaman seperti dulu.
  - Catatan jujur: bagian Rust ini belum dikompilasi/dijalankan di Windows asli.
- **Pet bisa lebih dari satu (maks 6)** dan **saling berinteraksi**: kartu di tab Pet kini saklar (klik = keluarkan / simpan), penghitung "Aktif: n/6". Interaksi (bisa dimatikan lewat "Saling berinteraksi"): saling **menyapa** (bila berpapasan atau setelah diseret ke dekat pet lain), **berkunjung** (satu mendatangi yang lain lalu bertukar sapaan), **main bareng** (bertemu di tengah, lompat bersama), dan **kejar-kejaran** (yang dikejar kabur, terpojok pun ganti arah; berakhir "Kena!"). Semua pet ikut bekerja/menunggu/gagal/melambai sesuai status NeVa; gelembung status hanya di pet pertama. Pengaturan lama (satu pet) otomatis dipindahkan.
- Berubah: `src/window.rs`, `web/js/modes.js`, `web/css/voice.css`, `web/js/pets.js`, `web/css/pets.css`.

## 2.2.6
- **Panel tema latar kini punya dua tab: "Tema latar" dan "Pet"** (tombol palet di kanan atas; tab terakhir yang dipakai diingat, panah kiri/kanan berpindah tab).
- **Pet**: teman kecil bergaya pixel-art yang melayang di layar. Enam pet bawaan: Reazmon Wolf, Code, Zero Two, Mecha Darkin, Shiny Demon Wolf, RX-78-2 Gundam. Kartu pilihan menampilkan animasi diamnya.
  - Bereaksi pada NeVa: **bekerja** saat jawaban/alat berjalan, **menunggu** saat butuh izin, **gagal** bila giliran berakhir galat, **melambai** saat selesai. Gelembung kecil di atasnya menyebut statusnya.
  - Bisa diseret ke mana saja (posisi diingat dan menyesuaikan ukuran jendela); klik = melambai/melompat; saat diam ia berkeliaran sendiri (lari kiri/kanan, kadang melompat).
  - Opsi: tampilkan/sembunyikan, berkeliaran sendiri, ukuran (kecil/sedang/besar). Pengaturan "kurangi gerak" sistem membuat pet diam (hanya bingkai pertama tiap status).
  - Format aset = atlas Codex pet (1536x1872 px, 8x9 bingkai 192x208) di `web/assets/pets/<id>/spritesheet.webp`. **Menambah pet**: taruh folder baru berisi `spritesheet.webp`, lalu tambahkan satu entri `{id, name, description, sheet}` di `web/assets/pets/pets.json`.
- File baru: `web/js/pets.js`, `web/css/pets.css`, `web/assets/pets/*`. Berubah: `web/js/scenes.js`, `web/index.html`.

## 2.2.5
- **Dua tema latar baru** (tombol palet di kanan atas):
  - **Galaxy**: pusaran bintang, nebula, dan bintang jatuh. Box yang disentuh kursor memancarkan cahaya di tepi luarnya, titik terangnya mengikuti kursor.
  - **Malam Natal**: salju turun di desa, salju menumpuk di atas box, bisa disapu dengan kursor lalu menumpuk lagi.
- Saklar "Animasi latar" mati (atau pengaturan sistem "kurangi gerak"): salju tidak turun dan tidak menumpuk lagi, hanya tumpukan diam yang tetap bisa disapu.
- File baru: `web/js/fx.js`.

## 2.2.4
Gabungan tiga jalur: perbaikan graphify, ruang kerja neva-box (sebelumnya diberi nomor 2.3.0), serta panel izin dan Python portabel.

- **Perbaikan graphify (mode Semantik)**: galat "all semantic chunks failed for backend 'openai'" karena lingkungan graphify tidak punya paket Python `openai`. Pemasangan kini memakai `graphifyy[openai]`, dan saat *Bangun graf* mode Semantik, bila `openai`/`tiktoken` belum ada di lingkungan NeVa, keduanya dipasang otomatis (tak perlu pasang ulang graphify).
- Catatan: bila graphify memakai jalur kustom/PATH (bukan bawaan NeVa), pasang manual: `pip install "graphifyy[openai]"` pada Python yang sama.
- **Izin & pertanyaan ala panel**: permintaan izin kini muncul sebagai panel di atas kotak tulis (bukan kartu di tengah chat): judul "NeVa ingin menjalankan perintah" dengan chevron untuk melipat, catatan alasan, kotak kode yang bisa digulir, tombol **Tolak** (`Esc`) di kiri dan **Izinkan sekali** (`Ctrl`+`Enter`) di kanan, "Selalu izinkan alat ini" bila diperbolehkan, dan kotak **Balas** untuk menolak sambil memberi arahan lain (dikirim ke agen sebagai alasan penolakan). Beberapa izin sekaligus diantre ("1 dari 2"). Di alur chat tersisa penanda kecil "Butuh masukanmu". Mode Voice/Live memakai versi ringkas. File baru: `web/js/approval.js`, `web/css/approval.css`.
- **Semua data ke folder aplikasi** (drive C tidak terisi):
  - Installer: folder bawaan = drive tetap non-sistem dengan ruang kosong terbesar (mis. `D:\Apps\NeVa Agents`), tetap bisa diganti di wizard.
  - **Python milik NeVa**: suara (F5-TTS) dan graphify memakai Python yang diunduh ke `<Mesin & alat>/python` (python-build-standalone, SHA256 diperiksa), bukan Python sistem. Saklar di Pengaturan → Mesin & model ("Python milik NeVa", bawaan menyala); bila unduhan gagal jatuh ke Python sistem. Modul baru `src/pyportable.rs`.
  - **WebView2 portabel (opsional)**: bila folder `webview2-runtime` (paket Fixed Version) ada di folder aplikasi, NeVa memakainya dan installer tidak memasang runtime sistem.
  - Pemasangan global oleh perintah agen dikurung ke `<Mesin & alat>/alat`: `npm -g`, `pnpm`, `pip --user`, `pipx`, `uv`, `go`, `nuget`, `dotnet`, `yarn`, `deno`, `bun`, `gradle`, `poetry`; folder `bin`-nya ditaruh di depan PATH. Toolchain milikmu (rustup/cargo) sengaja tidak dipindah.
  - Tetap di luar folder: komponen WebView2 sistem bila tidak memakai versi portabel, dan `~\.neva-lokasi.json` (±200 byte) hanya bila folder aplikasi tidak bisa ditulis.
- **Ruang kerja terisolasi "neva-box"** (WSL2, tanpa Docker): satu distro Linux khusus milik NeVa. Agen menjalankan repo dan tool (git, python, node, nmap, ...) di dalamnya, bukan di Windows. Drive Windows tidak terlihat (`automount` mati), program Windows tidak bisa dijalankan (`interop` mati), PATH bersih; NeVa memeriksa sendiri ketiganya setelah pemasangan dan menolak memakai ruang kerja bila gagal. Batas RAM opsional lewat `~/.wslconfig` (hanya ditulis bila belum ada). Pemasangan dari tab Repo, bisa dari basis resmi (`wsl --install -d`) atau berkas rootfs sendiri (mis. Kali). Distro milik pengguna tidak pernah disentuh.
- **Tab "Repo"** di Ekstensi: kirim alamat GitHub (hanya https biasa; `ext::`, `file:`, `ssh:` ditolak), folder, atau zip. Repo diambil ke area transit di dalam box, **dipindai sebelum apa pun dijalankan** (`src/box_assets/vet.py`: curl|sh, reverse shell, kode tersamar, penambang, skrip install otomatis, pembaca kredensial, biner, dll.), hasilnya lewat dialog keamanan yang sama dengan skill/MCP. Boleh dibuang berkas berisiko tinggi, dipindai ulang, atau dihapus.
- **Tool agen baru**: `box_exec` (perintah di box, keluaran langsung tampil, `background` untuk server), `repo_list`, `box_import`, `box_export` (pengguna menyetujui pemindahan berkas; hasil ke `<workspace>/hasil-box/<nama>`). Selama ruang kerja aktif `run_command` (shell Windows) dimatikan (bisa diubah). Setiap perintah dicatat di `logs/box-aksi.log`; tombol "Log aksi agen" menampilkannya.
- Pengaturan baru `box` (`enabled`, `exclusive`, `confirm`, `base`, `rootfs`, `limitRam`, `ramGb`). Endpoint: `/api/box*`, `/api/repos*`. File baru: `src/wslbox.rs`, `src/repos.rs`, `src/box_api.rs`, `src/box_assets/vet.py`, `web/js/repo.js`, `web/css/repo.css`, `tests/bagian5_box.rs`, `docs/BOX.md`.
- Catatan jujur: alur WSL (`wsl --install/--export/--import`) belum dijalankan di Windows asli; di Linux diuji dengan skrip pengganti `wsl.exe` (`NEVA_WSL`). Lihat docs/BOX.md.

## 2.2.3
- **Digabung dari jalur 2.1.7**: menu `/` di kotak chat (sematkan skill ke pesan) dan mode skill *Otomatis* / *Tanya dulu* (kartu pilih skill, tool `suggest_skills`). Rinciannya ada di catatan 2.1.7 di bawah. File baru: `web/js/skillpick.js`, `web/css/skillpick.css`.
- **Audit penempatan data** — semua jejak yang masih bisa jatuh ke drive C kini dikurung ke folder NeVa:
  - Ollama NeVa dijalankan dengan profil sendiri (`<folder model>/ollama-home`: `USERPROFILE`, `HOME`, `LOCALAPPDATA`, `APPDATA`, temp, `OLLAMA_TMPDIR`), jadi kunci `id_ed25519` dan log Ollama tidak lagi ke `~\\.ollama` / `%LOCALAPPDATA%\\Ollama`. Berlaku untuk `serve` dan `create`.
  - Variabel cache tambahan untuk semua proses anak: `TORCH_HOME`, `MPLCONFIGDIR`, `UV_CACHE_DIR`, `NUMBA_CACHE_DIR`, `PLAYWRIGHT_BROWSERS_PATH`, `CUDA_CACHE_PATH` (cache kernel CUDA NVIDIA), `LLAMA_CACHE` → `<cache>/…`.
- Skrip baru `scripts/cek-keluar.ps1`: menampilkan folder di profil pengguna yang berubah dalam 2 hari terakhir (bukti bahwa tidak ada yang bocor).
- Yang tetap di luar folder (disengaja/tak bisa dihindari): lokasi pemasangan aplikasi bila kamu memilih drive lain, WebView2 Runtime sistem (komponen Windows), Python sistem yang dipakai membuat venv suara, dan `~\\.neva-lokasi.json` hanya bila folder aplikasi tidak bisa ditulis.

## 2.2.2
- **Ollama sepenuhnya milik NeVa**: model Ollama kini disimpan di `<folder model>/ollama-data` (lewat `OLLAMA_MODELS`, baik untuk `ollama serve` maupun `ollama create`), bukan lagi `C:\\Users\\<nama>\\.ollama`. Penyebab galat "There is not enough space on the disk" di drive C: sebelumnya.
- NeVa hanya memakai Ollama yang dipasangnya sendiri (di folder "Mesin & alat"), tidak lagi Ollama dari PATH sistem. Bila belum ada, pemasang model memasangnya otomatis.
- Alamat bawaan Ollama NeVa jadi `http://127.0.0.1:11435` (bukan 11434), sehingga Ollama sistem milikmu tidak terpakai atau terganggu. Pengaturan lama bernilai 11434 otomatis dipetakan ke 11435.
- Catatan: Ollama masih menulis kunci kecil `id_ed25519` di `~\\.ollama`; model/blob tidak.
- Folder `C:\\Users\\<nama>\\.ollama\\models\\blobs` dari percobaan sebelumnya aman dihapus manual.

## 2.2.1
- **Perbaikan**: memuat model lewat Ollama tidak lagi gagal dengan "Ollama tidak berjalan di http://127.0.0.1:11434". `ollama serve` kini dijalankan otomatis (dan dihentikan saat NeVa ditutup) sebelum model didaftarkan/dimuat, baik dari halaman unduhan model, tombol muat, maupun saat chat. Bila Ollama belum terpasang sama sekali, pemasang model memasangnya dulu (tahap "mesin"), seperti llama.cpp.
- Berkas: `src/ollama.rs` (`prepare` memanggil `start`), `src/jobs.rs` (pasang Ollama bila perlu).

## 2.2.0
- **Mode izin "Ruang aman"**: agen bekerja di folder staging (`<workspace>/_staging/<id percakapan>`), jadi baca/tulis/perintah lokal di sana tidak perlu izin. Perintah yang menyentuh luar staging (`..`, path mutlak, `~`), memakai jaringan, memasang paket, atau berisiko tetap ditanya; menulis di luar staging ditolak. Tulisan ke folder tujuan dialihkan ke staging (salin-saat-tulis). Ini pembatas folder, bukan isolasi proses.
- **Laporan hasil kerja**: di akhir giliran muncul kartu berisi berkas baru/diubah. *Setujui & terapkan* menyalin hasil ke folder tujuan (berkas yang tertimpa dicadangkan di `_staging/_backup`) dan menyerahkan kartu berkas; *Tolak…* meminta alasan lalu agen memperbaiki staging yang sama atau mengulang dari awal.
- Langkah kerja satu giliran kini masuk satu kelompok saat berjalan (tidak lagi satu per pesan).
- Perintah PowerShell memakai `a && b` otomatis diterjemahkan (Windows PowerShell 5.1 tidak mengenalnya); prompt sistem memuat catatan sintaks PowerShell.
- **Mode Live**: kontrol bawah dibuat ulang: tombol bulat Kamera dan Layar di kiri, pil tengah berisi Tambah (+, balik kamera / ketik pesan), pengaturan suara, titik-titik suara, mic utama, bisukan, "Terus", dan pemilih model, serta tombol Jeda di kanan (jeda menghentikan dengar/bicara dan mematikan dengar otomatis sampai dilanjutkan). Di layar sempit pemilih model disembunyikan. Mode Voice tidak berubah.
- Tombol palet tema latar disembunyikan di halaman Pengetahuan saja (router memasang `data-page` di `<html>`).
- Endpoint baru: `POST /api/chats/:id/review/approve` dan `/review/reject`. File baru: `src/sandbox.rs` (dengan tes), `web/css/review.css`. `permissions::decide` menerima parameter `sandbox`.

## 2.1.9
- **Halaman Token** (sidebar → Token, `#/token`): ringkasan (total, rata-rata per hari aktif, hari ini, token masuk/keluar), kalender aktivitas per hari dengan pilihan tahun (setahun terakhir untuk tahun berjalan, tahun lain penuh), dan rincian per model dengan pencarian, filter mesin (Ollama/llama.cpp/API), filter status, dan halaman. Warna mengikuti tema dan aksen aplikasi.
- **Model yang sudah dihapus tetap tampil** dan ditandai "Sudah dihapus" (nama dicoret, tanggal dihapus, terakhir dipakai); model yang masih terdaftar tetapi berkas GGUF-nya hilang ditandai "Berkas hilang". Model dipasang lagi dengan id yang sama kembali dianggap ada.
- Token dicatat tiap giliran jawaban di `agent.rs` (angka `usage` dari mesin; bila tidak ada, perkiraan). Disimpan di `pemakaian-token.json` di folder akar (ikut berpindah saat lokasi data dipindah). Hari mengikuti jam komputer.
- Endpoint baru: `GET /api/usage`. File baru: `src/usage.rs` (dengan tes), `web/js/token.js`, `web/css/token.css`.
- Catatan: pemakaian sebelum versi ini tidak ada datanya, jadi kalender mulai kosong.

## 2.1.8
- **Tema latar**: tombol palet kini polos dan sejajar dengan tombol hapus; pilihan tema berjejer dua dengan panel yang lebih ringkas.
- **Model suara F5-TTS**: repo `Wikidepia/IndoF5` tidak bisa diakses lagi, diganti `Eempostor/F5-TTS-INDO-FINETUNE-V2` (lisensi CC-BY-NC, non-komersial), dengan cadangan `VesperGrovemane/f5_indo`. Model di cache dipakai lebih dulu, pesan galat unduhan diperjelas.
- **Pendengaran**: model bawaan menjadi `large-v3-turbo` (multibahasa). Uji pendengaran mengirim WAV. Model whisper.cpp yang baru diunduh langsung dipakai. Server OpenAI punya kolom Model.
- **Piper** wajib punya `.onnx.json`. Alamat server berakhiran `/v1` tidak lagi digandakan.
- Pengaturan → Suara: status kartu ikut diperbarui, progres unduhan dilanjutkan saat halaman dibuka lagi, dan label "Suara NeVa" menyebut apa yang kurang.

## 2.1.7
- **Tema latar**: tombol palet di pojok kanan atas membuka panel di sisi kanan berisi pilihan latar bergambar: *Bawaan*, *Ubur-ubur pixel* (laut dalam 8-bit), *Cyberpunk* (kota neon, matahari, hujan) dan *Alam* (bukit, pinus, awan). Gambar dibuat sebagai SVG di `js/scenes.js` (tanpa berkas gambar, tetap jalan offline); warna panel dan aksen ikut berganti. Ada saklar "Animasi latar" dan mengikuti pengaturan *reduced motion* sistem. Pilihan disimpan di peramban (`neva.scene`). File baru: `web/js/scenes.js`, `web/css/scenes.css`.
- Pesan pengguna punya baris aksi di bawahnya (muncul saat kursor diarahkan; selalu terlihat di layar sentuh): penanda versi ‹ 1/2 ›, waktu relatif ("2 menit lalu", menyegar sendiri), **Kirim ulang**, **Edit** (pesan jadi kotak teks; Enter kirim, Esc batal) dan **Salin**.
- Edit dan kirim ulang (termasuk tombol Ulangi di jawaban asisten) tidak lagi menghapus yang lama: pesan beserta jawabannya disimpan sebagai versi sebelumnya dan bisa dibuka lewat ‹ ›. Pesan yang diedit tidak membawa gambar lampirannya.
- Endpoint: `POST /api/chats/:id/retry` menerima `messageId` opsional; baru `POST /api/chats/:id/edit` ({ messageId, text, modelId }) dan `POST /api/chats/:id/version` ({ messageId, to }). Semuanya ditolak (BUSY) selama percakapan masih dijawab. Isi versi lama disimpan di `vers` pada pesan pengguna dan tidak dikirim ke layar (hanya `ver: { n, i }`).
- **Menu `/` di kotak chat**: ketik `/` untuk daftar skill aktif (cari sambil mengetik, ↑/↓, Enter/Tab). Skill yang dipilih jadi chip di atas kotak chat dan isinya ikut dikirim ke model untuk pesan itu; bisa lebih dari satu. Item teratas *Lampirkan berkas*, item terbawah beralih cara skill dipakai. Tombol petir di bilah bawah membuka menu yang sama. Chip tampil di gelembung pesan dan ikut tersimpan saat edit/kirim ulang.
- **Cara skill dipakai** (Ekstensi → Skill): *Otomatis* (bawaan, tidak berubah: model memuat skill sendiri lewat `use_skill`) atau *Tanya dulu*: model memanggil tool baru `suggest_skills`, muncul kartu berisi saran NeVa yang sudah tercentang; kamu bisa memilih sebagian, **Pilih semua saran**, menambah skill lain yang tidak disarankan (dengan pencarian), atau **Lanjut tanpa skill**. Isi skill terpilih langsung dikembalikan ke model. Hanya aktif di mode chat; mode Voice/Live/Standby tetap otomatis.
- Endpoint: `POST /api/chats/:id/run` menerima `skills` (larik nama/id); pengaturan baru `skillMode` (`otomatis` | `tanya`). Kartu dijawab lewat `POST /api/chats/:id/approve` dengan `decision` berupa larik JSON id skill.

## 2.1.6
- Melepas model llama.cpp (berkas GGUF terkelola NeVa) tidak lagi menghapus berkasnya: GGUF dipindah ke folder khusus `_dilepas/<nama-model>/` di dalam folder model, jadi hilang dari daftar NeVa tetapi tetap bisa diurus manual. Kartu proses menampilkan "Lepas" + langkah "Memindahkan berkas ke folder khusus" dan lokasi barunya. Model Ollama/API dan model "dipakai di tempat" tetap seperti sebelumnya.
- Pengaturan punya tab **Pembaruan**: menampilkan versi terpasang, tombol "Periksa pembaruan" (versi terbaru, ukuran, catatan rilis), dan tombol pasang.
- Pembaruan sekarang proses bertahap yang kelihatan: cek rilis, unduh SHA256SUMS.txt, unduh installer (progres, kecepatan, sisa waktu), cocokkan SHA256, jalankan installer, pasang berkas. Daftar berkas (SHA256SUMS.txt, installer, lalu berkas yang dipasang installer dari log-nya) dan log bergaya terminal tampil langsung dengan animasi.
- Setiap galat menyebut tahap, pesan, detail teknis (URL, kode HTTP, rantai galat OS, kode keluar installer) dan saran; tombol "Salin laporan" menyalin semuanya. Rilis tanpa installer atau tanpa SHA256SUMS.txt dijelaskan alasannya, bukan diam-diam dianggap "sudah terbaru".
- Unduhan bisa dibatalkan, macet 30 detik dilaporkan, ukuran dibandingkan dengan yang dijanjikan GitHub.
- Installer dijalankan dengan `/LOG`; setelah NeVa terbuka lagi, hasil (versi berubah atau tidak, daftar berkas terpasang, log bila gagal) tampil di tab Pembaruan.
- Endpoint baru: `GET /api/update/status`, `POST /api/update/cancel`, `GET /api/update/last`, `POST /api/update/last/dismiss`. `POST /api/update/apply` kini langsung kembali dan berjalan di latar belakang.
- Spanduk pembaruan di pojok kini membuka tab Pembaruan, tidak lagi memasang tanpa progres.

## 2.1.5
- Agen sanggup mengerjakan satu proyek utuh: batas langkah per giliran naik dari 40 ke 200; prompt "Proyek besar" (rencana dulu, tahap demi tahap, build/tes tiap tahap).
- `PROYEK.md` di folder kerja dan daftar tugas (`update_tasks`) disuntikkan ke system prompt tiap langkah, jadi tetap diingat walau riwayat percakapan dipangkas; "lanjutkan" meneruskan dari tahap terakhir.
- Hapus model sekarang berupa proses: setelah konfirmasi, NeVa pindah ke halaman Tambah & unduhan dan menampilkan kartu penghapusan (membongkar dari memori, hapus dari daftar, hapus berkas dengan progres ukuran, selesai). Berkas terkunci dilaporkan di kartu. Endpoint baru `POST /api/models/:id/uninstall` (`?files=0` = hanya dari daftar); `DELETE /api/models/:id` lama tetap ada.
- Panel samping untuk berkas hasil kerja (klik kartu berkas): Word/Excel/PowerPoint tampil isinya (teks), zip dan folder tampil daftar berkasnya (klik berkas untuk membukanya), plus gambar, PDF, markdown, CSV, JSON, dan kode. Tool tulis/ubah/baca berkas punya tombol untuk melihat berkasnya di panel. Endpoint baru: `/api/preview/list`, `/api/preview/zipentry`.
- Tool baru `present_files`: NeVa menyerahkan berkas hasil kerja (termasuk zip proyek) lewat kartu unduh di chat; endpoint `/api/download` hanya untuk folder kerja.
- NeVa bisa memperbarui dirinya sendiri lewat chat: lokasi kode sumber terdeteksi otomatis (atau ditanyakan sekali dan disimpan di memori), lalu `cargo check`/`cargo test`, catatan CHANGELOG, dan arahan menjalankan ulang.

## 2.1.0
- Semua fase porting Node → Rust selesai; tidak ada rute `/api/*` yang dipakai UI yang masih `NOT_PORTED`.
- Model API online (api-list, add-api, tes koneksi, impor eksternal, relink) dengan gerbang keamanan alamat/kunci; katalog 24 entri dan konektor bawaan (AnythingLLM, ComfyUI, Upscayl, Buzz); retry/timeout stream.
- MCP dan skill disempurnakan (pemeriksaan isi zip sebelum ekstraksi, TTL unduhan, grup proses), tools komputer (`open_path`, `launch_app`, `screenshot`, `send_keys`), server MCP Cursor bawaan (`--mcp-cursor`).
- Suara: whisper.cpp, Piper, F5-TTS (sidecar Python tersemat), suara kloning, mode live/standby, `Range` di `/api/file`.
- Pindah lokasi data transaksional (rencana, terapkan, pulihkan), Ollama penuh (pasang/jalan/impor), unduhan multi-segmen 4 koneksi, graphify.
- Prompt mode suara/live/standby disamakan dengan Node; gambar hasil tool tampil di UI.
- UI: opsi "Pakai di tempat" untuk impor GGUF lokal (berkas tidak disalin) dan kartu unduhan/pemasangan yang lebih rapi (`web/css/jobs.css`).

## 2.0.0 (dalam pengerjaan)
- Penulisan ulang ke Rust (axum + WebView2 lewat tao/wry), menggantikan Node + Electron.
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
