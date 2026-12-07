param([switch]$PortableOnly, [switch]$Offline)

$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot
$targetDir = if ($env:CARGO_TARGET_DIR) { [IO.Path]::GetFullPath($env:CARGO_TARGET_DIR) } else { Join-Path $PSScriptRoot 'src-tauri\target' }
cargo build --locked --release --target x86_64-pc-windows-msvc --target-dir $targetDir --manifest-path src-tauri/Cargo.toml --bin dia4-overlay
if ($LASTEXITCODE -ne 0) { throw "Native build failed ($LASTEXITCODE)." }
$outputDir = New-Item -ItemType Directory -Force -Path (Join-Path $PSScriptRoot 'release')
$output = Join-Path $outputDir.FullName 'dia4-overlay.exe'
$built = Join-Path $targetDir 'x86_64-pc-windows-msvc\release\dia4-overlay.exe'
if ((Test-Path -LiteralPath $output) -and ((Get-FileHash -LiteralPath $built).Hash -eq (Get-FileHash -LiteralPath $output).Hash)) {
    Write-Host "Portable Windows x64 executable: $output" -ForegroundColor Green
    return
}
$staged = "$output.$([Guid]::NewGuid()).tmp"
try {
    Copy-Item -LiteralPath $built -Destination $staged
    if (Test-Path -LiteralPath $output) {
        # Windows may retain a running EXE's mapped image. Keep that backup
        # on the same volume, outside the directory people distribute.
        $cache = New-Item -ItemType Directory -Force -Path (Join-Path $PSScriptRoot 'src-tauri\target\publish')
        $backup = Join-Path $cache.FullName "previous-$([Guid]::NewGuid()).exe"
        [IO.File]::Replace($staged, $output, $backup)
        Remove-Item -LiteralPath $backup -ErrorAction SilentlyContinue
    } else {
        [IO.File]::Move($staged, $output)
    }
} finally {
    if (Test-Path -LiteralPath $staged) { Remove-Item -LiteralPath $staged }
}
Write-Host "Portable Windows x64 executable: $output" -ForegroundColor Green
