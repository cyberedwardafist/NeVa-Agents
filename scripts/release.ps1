<#
 Rilis versi baru:  .\scripts\release.ps1 2.0.0
 - menulis versi ke Cargo.toml, commit, buat tag vX.Y.Z, dan mendorongnya ke GitHub.
 - GitHub Actions (release.yml) lalu membangun installer + zip portabel dan menerbitkannya.
 Contoh pra-rilis: .\scripts\release.ps1 2.0.0-alpha.1   (otomatis ditandai "pre-release")
#>
param([Parameter(Mandatory = $true)][string]$Version)
$ErrorActionPreference = 'Stop'
if ($Version -notmatch '^\d+\.\d+\.\d+(-[0-9A-Za-z.]+)?$') { throw "Format versi tidak valid: $Version" }
if (git status --porcelain) { throw 'Ada perubahan yang belum di-commit. Commit dulu.' }
$tag = "v$Version"
if (git tag --list $tag) { throw "Tag $tag sudah ada." }
(Get-Content Cargo.toml) -replace '^version\s*=\s*".*"', "version = `"$Version`"" | Set-Content Cargo.toml -Encoding utf8
cargo check
git add Cargo.toml Cargo.lock
git commit -m "Rilis $tag"
git tag -a $tag -m "NeVa Agents $Version"
git push origin HEAD
git push origin $tag
Write-Host "Selesai. Pantau build di tab Actions; rilis muncul di Releases."
