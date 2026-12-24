# Panduan LAN: dua laptop dengan kabel langsung (NeVa Agents 2.5.0)

Laptop utama fokus ke model AI dan percakapan. Laptop 2 mengerjakan "mesin" lain. Data dan pengaturan tetap di laptop utama.
Model AI **tidak** lewat LAN. Manfaat kabel langsung: stabil, tanpa router, latensi rendah.

## Siapa mengerjakan apa

| Tugas | Di mana | Catatan |
|---|---|---|
| Model AI, percakapan, pengaturan, berkas asli | laptop utama | tidak pernah pindah |
| Perintah agen (`run_command`: npm, python, build) | laptop 2 | pada salinan folder kerja; hasil disalin balik |
| Gambar & video (ComfyUI), suara (STT/TTS) | laptop 2 | bila mesinnya siap di sana |
| Server MCP | pilihan **per server**: laptop ini / laptop 2 | bawaan laptop ini |
| Repo + ruang kerja WSL (`neva-box`) | pilihan: laptop ini / laptop 2 | bawaan laptop ini |

## Langkah dari nol (kabel langsung)

1. **Pasang versi yang sama (2.5.0) di kedua laptop.**
2. **Colok kabel LAN** langsung antara kedua laptop.
3. **IP manual** bila tidak ada IP yang muncul (Windows memberi alamat 169.254.x.x otomatis dalam beberapa puluh detik; itu juga bekerja). Di **PowerShell sebagai Administrator**:
   - laptop utama: `netsh interface ipv4 set address name="Ethernet" static 192.168.1.10 255.255.255.0`
   - laptop 2: `netsh interface ipv4 set address name="Ethernet" static 192.168.1.20 255.255.255.0`
   - gateway dan DNS dikosongkan. Ganti `Ethernet` dengan nama adaptor kabelmu. Perintah siap salin ada di Pengaturan → Perangkat → *Sambung dengan kabel LAN*.
   - Kembali ke otomatis: `netsh interface ipv4 set address name="Ethernet" source=dhcp`.
4. **Laptop 2:** Pengaturan → Perangkat (LAN) → **Laptop pembantu**. Layar penuh menampilkan IP, port, dan kunci. Pilih IP berlabel **Kabel ★**.
5. **Firewall (laptop 2):** NeVa mencoba membuat aturan masuk "NeVa LAN" (TCP + UDP, port 8899) sendiri. Tanpa hak Administrator, layar menampilkan perintah yang bisa disalin; jalankan di PowerShell Administrator.
6. **Laptop utama:** Pengaturan → Perangkat → **Laptop utama** → tempel kode lengkap → **Hubungkan**.
7. **WiFi:** matikan WiFi di salah satu laptop, atau pastikan kode berisi IP kabel. Bila kode berisi IP WiFi padahal kabel tersedia, NeVa memperingatkanmu. Pengaturan `lan.prefer` (`kabel` bawaan, atau `auto`) menentukan urutan IP di layar laptop 2.
8. Tekan **Uji kecepatan**: kabel Gigabit biasanya ratusan Mbps ("≈ 940 Mbps"). Di bawah 100 Mbps NeVa memperingatkan "mungkin lewat WiFi atau kabel 100 Mbps".

Jaringan kabel langsung sering bertipe **Public**. NeVa menampilkan perintah `Set-NetConnectionProfile ... -NetworkCategory Private` bila mendeteksinya.

## Menyiapkan laptop 2 dari laptop utama

Kartu **Kesiapan laptop 2** menampilkan ✓/✗ untuk Python, Node.js, uv, Git, WSL, ruang kerja, ComfyUI, suara, llama.cpp, Ollama. Tombol **Pasang kelengkapan di laptop 2** menjalankan instalasi tahap 2 di sana (alat dasar wajib, suara/ComfyUI/ruang kerja bisa dipilih) dan progresnya terbaca di laptop utama; ada tombol Batalkan. Perintah agen di laptop 2 memakai PATH laptop 2, jadi alat dasar harus ada di sana.

## Mengirim model suara ke laptop 2 (tanpa unduh ulang)

Model F5-TTS (±1,3 GB) dan model pendengaran biasanya diunduh dari Hugging Face, yang bisa berjam-jam bila internet lambat. Kalau laptop utama sudah punya modelnya, kirim saja lewat LAN: kartu **Model suara (kirim lewat LAN)** di Pengaturan → Perangkat → *Kirim ke laptop 2*.

- Syarat: mesin suara sudah terpasang dan modelnya sudah selesai diunduh di laptop utama; di laptop 2 NeVa versi 2.5.2 atau lebih baru. Mesin F5-TTS tetap dipasang di laptop 2 (Pengaturan → Suara → Pasang mesin suara); yang tidak perlu diunduh hanya modelnya.
- Model dikirim per potongan 16 MB, diperiksa sha256 per berkas, dan hasilnya menetap di cache Hugging Face laptop 2. Putus di tengah jalan: tekan Kirim lagi, dilanjutkan dari bagian yang sudah masuk.
- Repo ditandai ada di laptop 2 hanya setelah semua berkasnya utuh, jadi sidecar suara tidak pernah memakai model yang setengah jadi.
- Hanya model suara (cache Hugging Face) yang bisa dikirim. Model bahasa (llama.cpp, Ollama) tetap di laptop utama.

## Batasan

- Lalu lintas **ditandatangani (HMAC) tetapi tidak dienkripsi**; env server MCP ikut terkirim lewat kabel. Aman untuk kabel langsung atau jaringan rumah sendiri; jangan dipakai di jaringan umum dan jangan port-forward.
- Server MCP yang menyentuh berkas atau perangkat laptop utama (filesystem, Cursor, Blender) tidak cocok dijalankan di laptop 2.
- Ruang kerja WSL di laptop 2 adalah pilihan sadar: repo hidup di tempat ia dibuat. Memindahkan sakelar tidak memindahkan data yang sudah ada.
- Pemasangan otomatis Node.js, uv, Git, dan WSL hanya untuk Windows.

## Pemecahan masalah

| Gejala | Coba |
|---|---|
| Kode kosong / "Alamat LAN tidak ditemukan" | Pastikan kabel terpasang dan adaptor aktif; beri IP manual (langkah 3); tekan *Periksa ulang adaptor*. |
| "Laptop 2 tidak bisa dihubungi" | NeVa terbuka di laptop 2 dan layarnya "Mode pembantu"; IP dan port sama; firewall (langkah 5); jaringan kabel bertipe Private. |
| "Ditolak: kunci salah, jam kedua laptop beda jauh" | Salin kode baru dari laptop 2; samakan jam kedua laptop (selisih maksimal 10 menit). |
| Firewall: "manual" | Salin perintah di layar ke PowerShell Administrator. |
| Sambungan lewat WiFi walau ada kabel | Pakai IP berlabel Kabel di kode; matikan WiFi di salah satu laptop. |
| Uji kecepatan rendah | Cek kabel/port, pastikan tidak lewat WiFi, tutup unduhan besar di kedua laptop. |
| Laptop 2 pindah IP | Laptop utama mencari ulang lewat siaran UDP per adaptor (kabel dulu); bila gagal, isi kode baru. |


## Model suara F5-TTS di laptop 2 (v2.5.3)
Saat kamu mengunggah suara di laptop utama dan laptop 2 aktif (F5-TTS terpasang di sana), model dimuat atau diunduh di laptop 2 dan lognya tampil di layar laptop utama dengan awalan "[Laptop 2]". Contoh suara dibuat di laptop 2. Bila laptop 2 gagal, laptop utama mengerjakannya sendiri. Untuk mempercepat, kirim model lewat kartu "Model suara (kirim lewat LAN)" di Pengaturan → Perangkat.

## Versi 2.7.1

Perbarui **kedua** laptop ke 2.7.1; versi campuran tidak bisa tersambung. Bila aturan firewall lama belum terganti (butuh Administrator), jalankan perintah yang ditampilkan di layar.
