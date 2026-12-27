# Make the key that Android releases are signed with. Only needed once: a phone
# takes an update only if it's signed with the same key as what's installed.
#   powershell -ExecutionPolicy Bypass -File new-signing-key.ps1
# Asks for a new password. Keep a copy of viv-player.p12 and the password
# somewhere else too: without them, there can't be updates anymore.

param(
    [string]$Folder = (Join-Path $env:USERPROFILE ".android"),
    [SecureString]$Password
)

$ErrorActionPreference = "Stop"

$key = Join-Path $Folder "viv-player.p12"
if (Test-Path $key) { throw "There's a key already: $key" }
$java = if ($env:JAVA_HOME) { Join-Path $env:JAVA_HOME "bin\keytool.exe" } else { "keytool" }

function Read-Plain([SecureString]$Secret) {
    $at = [Runtime.InteropServices.Marshal]::SecureStringToBSTR($Secret)
    try { [Runtime.InteropServices.Marshal]::PtrToStringBSTR($at) }
    finally { [Runtime.InteropServices.Marshal]::ZeroFreeBSTR($at) }
}

while (-not $Password) {
    $first = Read-Host "New password, at least 6 characters" -AsSecureString
    $again = Read-Host "Once more" -AsSecureString
    if ($first.Length -lt 6) {
        Write-Host "That's too short." -ForegroundColor Yellow
    } elseif ((Read-Plain $first) -cne (Read-Plain $again)) {
        Write-Host "Those aren't the same." -ForegroundColor Yellow
    } else {
        $Password = $first
    }
}

New-Item -ItemType Directory -Force $Folder | Out-Null
try {
    # Not as an argument, which other programs could see.
    $env:VIV_KEY_PASSWORD = Read-Plain $Password
    & $java -genkeypair -keystore $key -storetype PKCS12 -alias viv-player -keyalg RSA -keysize 4096 `
        -validity 10950 -dname "CN=V.IV Player" -storepass:env VIV_KEY_PASSWORD
    if ($LASTEXITCODE -ne 0) { throw "keytool failed" }
} finally {
    $env:VIV_KEY_PASSWORD = $null
}

# So that build-android.ps1 needn't ask. Windows encrypts it, and only this account
# on this computer can read it.
ConvertFrom-SecureString $Password | Set-Content (Join-Path $Folder "viv-player.password") -Encoding ascii

Write-Host "Made $key" -ForegroundColor Green
Write-Host "Keep a copy of it and the password somewhere else too."
