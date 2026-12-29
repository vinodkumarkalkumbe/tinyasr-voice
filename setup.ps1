# TinyASR Voice setup script for Windows (PowerShell)
$ErrorActionPreference = "Stop"

$ScriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$TinyAsrDir = Join-Path $ScriptDir "..\tinyasr"

if (-not (Get-Command git -ErrorAction SilentlyContinue)) {
    Write-Error "git is not installed. Install Git for Windows from https://git-scm.com/download/win"
}
if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    Write-Error "Rust/cargo is not installed. Install rustup (with MSVC Build Tools) from https://rustup.rs"
}

if (-not (Test-Path $TinyAsrDir)) {
    Write-Host "Cloning dkaraush/tinyasr source (skipping all 1.3 GB of models)..." -ForegroundColor Cyan
    git clone --depth=1 --filter=blob:none --no-checkout https://github.com/dkaraush/tinyasr.git $TinyAsrDir
    git -C $TinyAsrDir sparse-checkout init --cone
    git -C $TinyAsrDir sparse-checkout set src include
    git -C $TinyAsrDir checkout
} else {
    Write-Host "Found existing tinyasr source at $TinyAsrDir" -ForegroundColor DarkGray
}

Write-Host "Building tinyasr-voice (release)..." -ForegroundColor Cyan
cargo build --release --manifest-path (Join-Path $ScriptDir "Cargo.toml")

$Exe = Join-Path $ScriptDir "target\release\tinyasr-voice.exe"
Write-Host ""
Write-Host "Done! Run the app with:" -ForegroundColor Green
Write-Host "  `"$Exe`""
Write-Host "On first launch, click 'Download Models' (~69 MB download, 100% offline afterwards)."
