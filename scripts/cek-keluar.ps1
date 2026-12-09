# Cek apakah NeVa menulis sesuatu di luar foldernya. Jalankan SESUDAH memakai NeVa (muat model, suara, dll).
# Menampilkan folder pihak-ketiga di profil pengguna yang berubah dalam 2 hari terakhir. Hasil kosong/kecil = bersih.
$cands = @(
  "$env:USERPROFILE\.ollama", "$env:LOCALAPPDATA\Ollama", "$env:USERPROFILE\.cache", "$env:USERPROFILE\.neva-lokasi.json",
  "$env:APPDATA\npm", "$env:APPDATA\npm-cache", "$env:LOCALAPPDATA\npm-cache", "$env:LOCALAPPDATA\pip\Cache",
  "$env:APPDATA\NVIDIA\ComputeCache", "$env:LOCALAPPDATA\NVIDIA\ComputeCache", "$env:LOCALAPPDATA\llama.cpp",
  "$env:LOCALAPPDATA\uv", "$env:LOCALAPPDATA\Temp\neva-*", "$env:LOCALAPPDATA\neva-agents.exe.WebView2",
  "$env:LOCALAPPDATA\NeVa Agents", "$env:APPDATA\NeVa Agents", "$env:APPDATA\neva-agents"
)
$since = (Get-Date).AddDays(-2)
foreach ($c in $cands) {
  Get-Item -Path $c -ErrorAction SilentlyContinue | ForEach-Object {
    $files = if ($_.PSIsContainer) { Get-ChildItem $_.FullName -Recurse -File -ErrorAction SilentlyContinue } else { $_ }
    $recent = $files | Where-Object { $_.LastWriteTime -gt $since }
    $mb = [math]::Round((($recent | Measure-Object Length -Sum).Sum) / 1MB, 1)
    "{0,-70} {1,6} file baru, {2} MB" -f $_.FullName, @($recent).Count, $mb
  }
}
Write-Host "`nSelesai. Baris dengan file baru = ada yang menulis di luar folder NeVa." -ForegroundColor Cyan
