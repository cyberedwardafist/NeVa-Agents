# Bangun + simpan log lengkap ke build-log.txt (kirim isinya bila ada error).
$ErrorActionPreference = 'Continue'
cargo build 2>&1 | Tee-Object -FilePath build-log.txt
if ($LASTEXITCODE -eq 0) { Write-Host "`nBUILD BERHASIL. Jalankan: cargo run" -ForegroundColor Green }
else { Write-Host "`nBUILD GAGAL. Kirim isi build-log.txt." -ForegroundColor Red }
