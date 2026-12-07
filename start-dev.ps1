$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot
cargo run --locked --manifest-path src-tauri/Cargo.toml --bin dia4-overlay
exit $LASTEXITCODE
