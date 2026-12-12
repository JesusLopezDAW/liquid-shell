# Crea el instalador liquid-shell-setup.exe (lleva dentro el programa y los cursores).
#   powershell -ExecutionPolicy Bypass -File tools\empaquetar.ps1
# Resultado: dist\liquid-shell-setup.exe (para subirlo a una release de GitHub).
$ErrorActionPreference = 'Continue'
$raiz = Split-Path $PSScriptRoot -Parent
Push-Location $raiz
try {
    Write-Host 'Compilando liquid-shell...' -ForegroundColor Cyan
    cargo build --release --quiet
    if ($LASTEXITCODE -ne 0) { throw 'Falló la compilación de liquid-shell.' }
    Write-Host 'Compilando el instalador...' -ForegroundColor Cyan
    cargo build --release --quiet --manifest-path instalador\Cargo.toml
    if ($LASTEXITCODE -ne 0) { throw 'Falló la compilación del instalador.' }
    New-Item -ItemType Directory -Force dist | Out-Null
    Copy-Item instalador\target\release\liquid-shell-setup.exe dist\liquid-shell-setup.exe -Force
    $mb = [math]::Round((Get-Item dist\liquid-shell-setup.exe).Length / 1MB, 1)
    Write-Host "Listo: dist\liquid-shell-setup.exe ($mb MB)" -ForegroundColor Green
} finally { Pop-Location }
