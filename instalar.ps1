# Instalar liquid-shell desde el código fuente (by JESUS LOPEZ DEV).
#
# Lo normal es descargar liquid-shell-setup.exe de la página de Releases de GitHub y abrirlo.
# Este script es para quien tiene el código: lo compila y abre ese mismo instalador.
#   powershell -ExecutionPolicy Bypass -File instalar.ps1
$ErrorActionPreference = 'Stop'
$repo = $PSScriptRoot
Write-Host ''
Write-Host '  liquid-shell  ·  by JESUS LOPEZ DEV' -ForegroundColor Cyan
Write-Host ''
if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    Write-Host 'Para compilar desde el código hace falta Rust y las herramientas de Visual Studio.' -ForegroundColor Yellow
    $r = Read-Host 'Instalarlas con winget? [S/n]'
    if ($r -and -not $r.Trim().ToLower().StartsWith('s')) { return }
    winget install --id Rustlang.Rustup -e --accept-package-agreements --accept-source-agreements
    winget install --id Microsoft.VisualStudio.2022.BuildTools -e --accept-package-agreements --accept-source-agreements `
        --override '--quiet --wait --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended'
    $env:Path += ';' + (Join-Path $env:USERPROFILE '.cargo\bin')
}
& (Join-Path $repo 'tools\empaquetar.ps1')
$setup = Join-Path $repo 'dist\liquid-shell-setup.exe'
if (Test-Path $setup) { Start-Process $setup } else { throw 'No se pudo crear el instalador.' }
