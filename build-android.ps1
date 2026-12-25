param(
    [switch]$Release,
    [switch]$Install,
    [string]$PushTo = "",
    [string]$Abi = "arm64-v8a",
    [int]$Platform = 26
)

$ErrorActionPreference = "Stop"
Set-Location $PSScriptRoot

# 1. Verify prerequisites
$target = switch ($Abi) {
    "arm64-v8a"   { "aarch64-linux-android" }
    "armeabi-v7a" { "armv7-linux-androideabi" }
    "x86_64"      { "x86_64-linux-android" }
    default       { throw "Unsupported ABI: $Abi" }
}

$installedTargets = rustup target list --installed
if (-not ($installedTargets -contains $target)) {
    Write-Host "Installing Rust target $target..." -ForegroundColor Cyan
    rustup target add $target
}

if (-not (Get-Command cargo-ndk -ErrorAction SilentlyContinue)) {
    throw "cargo-ndk is not installed. Run: cargo install cargo-ndk"
}

if (-not $env:ANDROID_HOME -and -not $env:ANDROID_SDK_ROOT) {
    $defaultSdk = Join-Path $env:LOCALAPPDATA "Android\Sdk"
    if (Test-Path $defaultSdk) {
        $env:ANDROID_HOME = $defaultSdk
    } else {
        throw "ANDROID_HOME is not set and $defaultSdk does not exist. Install the Android SDK and NDK first."
    }
}
$sdkRoot = if ($env:ANDROID_HOME) { $env:ANDROID_HOME } else { $env:ANDROID_SDK_ROOT }
if (-not $env:ANDROID_NDK_HOME) {
    $ndkRoot = Join-Path $sdkRoot "ndk"
    if (Test-Path $ndkRoot) {
        $latestNdk = Get-ChildItem $ndkRoot -Directory | Sort-Object Name -Descending | Select-Object -First 1
        if ($latestNdk) {
            $env:ANDROID_NDK_HOME = $latestNdk.FullName
        }
    }
}

# 2. Build Rust cdylib into android/app/src/main/jniLibs/<abi>/libviv_player.so
$jniLibs = Join-Path $PSScriptRoot "android\app\src\main\jniLibs"
$ndkArgs = @("ndk", "-t", $Abi, "-P", "$Platform", "-o", $jniLibs, "build", "--lib")
if ($Release) {
    $ndkArgs += "--release"
}
Write-Host "Building Rust library for $Abi (API $Platform)..." -ForegroundColor Cyan
& cargo @ndkArgs
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

# 3. Locate the Cargo-fetched gpui-mobile crate so Gradle compiles its Java helpers
$metaJson = cargo metadata --format-version 1 --filter-platform $target | ConvertFrom-Json
$gpuiMobilePkg = $metaJson.packages | Where-Object { $_.name -eq "gpui-mobile" } | Select-Object -First 1
$gpuiMobileDir = if ($gpuiMobilePkg) { Split-Path -Parent $gpuiMobilePkg.manifest_path } else { "" }

# 4. Assemble the APK
$gradleTask = if ($Release) { ":app:assembleRelease" } else { ":app:assembleDebug" }
$gradlew = Join-Path $PSScriptRoot "android\gradlew.bat"
$gradleArgs = @($gradleTask, "-PabiFilter=$Abi")
if ($gpuiMobileDir) {
    $gradleArgs += "-PgpuiMobileDir=$gpuiMobileDir"
}
Write-Host "Assembling Android APK ($gradleTask)..." -ForegroundColor Cyan
Push-Location (Join-Path $PSScriptRoot "android")
try {
    & $gradlew @gradleArgs
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
} finally {
    Pop-Location
}

$apkRel = if ($Release) {
    "android\app\build\outputs\apk\release\app-release.apk"
} else {
    "android\app\build\outputs\apk\debug\app-debug.apk"
}
$apkPath = Join-Path $PSScriptRoot $apkRel
Write-Host "APK built: $apkPath" -ForegroundColor Green

if ($PushTo) {
    $destName = if ($Release) { "viv-player.apk" } else { "viv-player-debug.apk" }
    $destPath = Join-Path $PushTo $destName
    Copy-Item $apkPath $destPath -Force
    $item = Get-Item $destPath
    Write-Host ("Pushed APK: {0} ({1:N1} MB)" -f $item.FullName, ($item.Length / 1MB)) -ForegroundColor Green
}

if ($Install) {
    $adb = Join-Path $sdkRoot "platform-tools\adb.exe"
    if (-not (Test-Path $adb)) { $adb = "adb" }
    Write-Host "Installing APK via adb..." -ForegroundColor Cyan
    & $adb install -r $apkPath
    & $adb shell am start -n "systems.alkaline.vivplayer/dev.gpui.mobile.GpuiActivity"
}
