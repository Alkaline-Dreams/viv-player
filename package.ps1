# Build V.IV Player, fully optimized, and package it as a portable zip.
#   powershell -ExecutionPolicy Bypass -File package.ps1
# Output: dist\V.IV-Player-<version>-windows-x64.zip

$ErrorActionPreference = "Stop"
Set-Location $PSScriptRoot

$version = (Select-String -Path Cargo.toml -Pattern '^version\s*=\s*"(.+)"').Matches[0].Groups[1].Value
# Panic messages name source files. Keep this computer's folders out of them.
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE ".cargo" }
$remaps = foreach ($pair in "$env:USERPROFILE=~", "$cargoHome=cargo", "$PSScriptRoot=viv-player") { "'--remap-path-prefix=$pair'" }
# Added to the flags in .cargo\config.toml. RUSTFLAGS would replace them.
cargo build --profile dist --config "target.x86_64-pc-windows-msvc.rustflags=[$($remaps -join ',')]"
if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }

$targetDir = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { "target" }
$exe = Join-Path $targetDir "dist\viv-player.exe"

$stage = "dist\V.IV Player"
if (Test-Path $stage) { Remove-Item $stage -Recurse -Force }
New-Item -ItemType Directory -Force $stage | Out-Null
Copy-Item $exe (Join-Path $stage "V.IV Player.exe")
Copy-Item packaging\README.txt (Join-Path $stage "README.txt")
foreach ($file in "LICENSE", "THIRD-PARTY-NOTICES.md") {
    Copy-Item $file (Join-Path $stage $file)
}

$zip = "dist\V.IV-Player-$version-windows-x64.zip"
if (Test-Path $zip) { Remove-Item $zip -Force }
Compress-Archive -Path $stage -DestinationPath $zip
"Packaged $zip ($([math]::Round((Get-Item $zip).Length / 1MB, 1)) MB)"