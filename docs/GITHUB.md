# Kirim ke GitHub, pasang, dan terima pembaruan

## 1. Sekali saja: buat repo dan dorong kode
1. Di github.com buat repo baru, **Public** (wajib publik agar installer dan pembaruan bisa diunduh tanpa login). Jangan centang README/.gitignore.
2. Di folder proyek (PowerShell):
```
git init -b main
git add .
git commit -m "NeVa Agents 2: fase 1"
git remote add origin https://github.com/<akun>/<repo>.git
git push -u origin main
```
3. Di GitHub: **Settings → Actions → General → Workflow permissions → Read and write permissions** (supaya rilis bisa dibuat).
4. Buka tab **Actions**: workflow **CI** harus hijau. Bila merah, kirim lognya ke Claude.
5. Commit `Cargo.lock` yang dibuat build pertama (`git add Cargo.lock && git commit && git push`).

## 2. Menerbitkan versi (tiap kali)
```
.\scripts\release.ps1 2.0.0-alpha.1
```
Skrip mengubah versi, membuat tag `v2.0.0-alpha.1`, dan mendorongnya. Workflow **Release** lalu membangun dan menerbitkan di **Releases**:
- `NeVa-Agents-Setup-<versi>.exe` (installer, llama.cpp sudah di dalamnya)
- `NeVa-Agents-<versi>-portable-win-x64.zip`
- `SHA256SUMS.txt`

Tag ber-tanda `-` (alpha/beta/rc) menjadi **pre-release**. Versi tanpa `-` (mis. `2.0.0`) menjadi rilis biasa.

## 3. Memasang
Unduh `NeVa-Agents-Setup-*.exe` dari halaman Releases dan jalankan. Terpasang per pengguna (tanpa admin) di
`%LOCALAPPDATA%\Programs\NeVa Agents`. WebView2 dipasang otomatis bila belum ada.
Windows SmartScreen bisa memperingatkan karena installer belum ditandatangani; pilih **More info → Run anyway**.

## 4. Pembaruan otomatis
Saat aplikasi dibuka, ia memeriksa Releases repo ini. Bila ada versi lebih baru, muncul spanduk **Perbarui sekarang**:
aplikasi mengunduh installer, mencocokkan SHA256 dengan `SHA256SUMS.txt`, memasang senyap di atas versi lama, lalu terbuka lagi.
Data dan pengaturan tidak tersentuh (ada di folder penyimpanan pilihanmu). Build pra-rilis hanya melihat pra-rilis dan rilis baru; build rilis biasa hanya melihat rilis biasa.
Pembaruan hanya aktif pada build dari workflow Release (repo diketahui lewat `NEVA_REPO`); `cargo run` lokal tidak memeriksa pembaruan.

## Catatan keamanan
Checksum menjaga dari unduhan rusak, bukan dari repo yang dibajak. Aktifkan 2FA di akun GitHub dan batasi siapa yang boleh mendorong tag.
Penandatanganan kode (Authenticode) bisa ditambahkan nanti di workflow.
