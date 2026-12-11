# Ruang kerja neva-box dan repo

## Ringkas
- Distro WSL2 bernama `neva-box`, dipasang dari tab Ekstensi → Repo. Data distro di `<folder NeVa>/box/`.
- Terkunci lewat `/etc/wsl.conf`: `automount=false`, `interop=false`, `appendWindowsPath=false`. Setelah pemasangan NeVa memeriksa: `/mnt/c` kosong, PATH tanpa `/mnt/`, `cmd.exe` tidak ada. Gagal = ruang kerja tidak ditandai siap.
- Agen memakai `box_exec` (bash sebagai root di dalam VM, folder kerja `/work`). Repo di `/work/repos/<nama>`.
- Pindah berkas: `box_import` (Windows → box) dan `box_export` (box → `<workspace>/hasil-box/<nama>`), keduanya meminta persetujuan. Hanya berkas biasa dan folder yang dipindah (tautan simbolik dilewati; jalur `..` di arsip diabaikan).

## Cadangan
- Tombol **Cadangkan sekarang** (Ekstensi → Repo) menjalankan `wsl --export neva-box` ke `<folder NeVa>/box/backup/neva-box-<tanggal-jam>.tar`. VM dihentikan sebentar supaya berkas konsisten (server repo yang sedang jalan ikut berhenti).
- Hanya 3 cadangan terbaru disimpan; ukurannya bisa beberapa GB.
- **Hapus ruang kerja** menawarkan tiga pilihan: batal, hapus saja, atau cadangkan lalu hapus. Bila cadangan gagal, ruang kerja tidak dihapus. Folder `backup/` tidak ikut terhapus.
- **Pulihkan** mengganti ruang kerja dengan isi cadangan (`wsl --unregister` lalu `--import`), lalu penguncian dan pemeriksaan isolasi diulang. Daftar repo ikut dipulihkan.
- Endpoint: `GET /api/box/backups`, `POST /api/box/backup`, `POST /api/box/restore {name}`, `POST /api/box/remove {backup:true}`.
- **Pulihkan** mencadangkan isi ruang kerja yang sekarang secara otomatis dulu (gagal = pemulihan dibatalkan, tidak ada yang berubah), baru menghapusnya (`--unregister`) dan mengimpor cadangan yang dipilih. Cadangan yang dipilih tidak ikut terbuang oleh rotasi 3 terbaru. Daftar repo diganti dengan salinan pendamping cadangan itu.
- **Lokasi:** kartu ruang kerja menampilkan lokasi disk, cadangan, daftar repo, dan log. Jangan ganti lokasi penyimpanan NeVa setelah terpasang. Bila terlanjur, kartu menampilkan "Tidak dikenali" dan tombol **Pakai ruang kerja yang ada** (disk virtualnya tetap di lokasi lama).
- Cadangan berada di disk yang sama dengan datanya, jadi bukan pengganti salinan di drive lain. Salin berkas .tar itu sendiri bila datanya penting.

## Alur repo
1. Tambah repo (alamat https, folder, atau zip) → diambil ke `/work/_incoming/<token>` (git dengan hook dimatikan, tanpa submodul, protokol selain https ditolak).
2. `vet.py` membaca (tidak menjalankan) isi repo dan mengeluarkan temuan `danger`/`warn`.
3. Bersih → langsung terdaftar. Ada temuan → dialog keamanan (Lanjutkan/Batal). Batal membuang area transit.
4. Setelah terdaftar pengguna cukup meminta lewat chat; agen membaca README, memasang dependensi dan menjalankan di dalam box.

## Batas yang perlu diketahui
- Isolasi VM WSL2 (kernel bersama). Kuat untuk berkas dan proses Windows, bukan jaminan mutlak terhadap eksploit kernel/hypervisor.
- Jaringan box terbuka (agar git/pip/npm/nmap jalan). Repo jahat tetap bisa mengirim data yang ada DI DALAM box ke luar, jadi jangan memasukkan rahasia ke box. WSL2 memakai NAT, jadi memindai LAN rumah butuh *mirrored networking* (Windows 11 22H2+).
- Pemindai statis berbasis pola: lolos bukan jaminan, tidak lolos bukan vonis.
- Server yang berjalan di box bisa dibuka di `http://localhost:<port>` (forwarding bawaan WSL2).
- `~/.wslconfig` berlaku untuk semua distro; NeVa hanya menulisnya bila belum ada.
- Belum dijalankan di Windows asli: perintah `wsl --install -d <basis> --no-launch --web-download`, `--export`, `--import`. Bila basis gagal, pakai berkas rootfs sendiri (kolom "rootfs" di kartu pemasangan).
- Tes cadangan/pulihkan ada di `tests/bagian5_box.rs` (skrip pengganti `wsl.exe` mendukung `--export`/`--import`; berkas `fail-export` di folder state mensimulasikan cadangan gagal).
- Uji di Linux: `NEVA_WSL=<skrip pengganti wsl.exe>` (lihat `tests/bagian5_box.rs`); `NEVA_BOX_SKIP_APT` dan `NEVA_BOX_CONF` hanya untuk uji.
