# Desinstala liquid-shell: quita el arranque automático, devuelve la barra de tareas y los cursores
# originales y borra los archivos instalados. Tu configuración (%APPDATA%\liquid-shell) se conserva
# salvo que añadas -BorrarConfiguracion.
#   powershell -ExecutionPolicy Bypass -File desinstalar.ps1
param([switch]$BorrarConfiguracion)

$ErrorActionPreference = 'Continue'
$admin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole(
    [Security.Principal.WindowsBuiltInRole]::Administrator)
if (-not $admin) {
    $extra = if ($BorrarConfiguracion) { ' -BorrarConfiguracion' } else { '' }
    Start-Process powershell -Verb RunAs -ArgumentList "-NoExit -ExecutionPolicy Bypass -File `"$PSCommandPath`"$extra"
    return
}
$destino = Join-Path $env:LOCALAPPDATA 'Programs\liquid-shell'

Write-Host ''
Write-Host '  liquid-shell  ·  by JESUS LOPEZ DEV' -ForegroundColor Cyan
Write-Host ''
Write-Host 'Cerrando liquid-shell...'
$exe = Join-Path $destino 'liquid-shell.exe'
if (Test-Path $exe) { & $exe --quit }
Start-Sleep 2
Get-Process liquid-shell -ErrorAction SilentlyContinue | Stop-Process -Force
Get-CimInstance Win32_Process | Where-Object { $_.CommandLine -like '*usage_server.py*' } | ForEach-Object { Stop-Process -Id $_.ProcessId -Force }

Write-Host 'Quitando el arranque automático...'
Get-ScheduledTask -TaskPath '\liquid-shell\' -ErrorAction SilentlyContinue | Unregister-ScheduledTask -Confirm:$false

$cursores = Join-Path $destino 'cursores'
if ((Test-Path (Join-Path $cursores 'respaldo.json')) -and (Test-Path (Join-Path $destino 'instalar-cursor.ps1'))) {
    Write-Host 'Devolviendo los cursores originales...'
    & (Join-Path $destino 'instalar-cursor.ps1') -Restaurar -Dir $cursores
}

Write-Host 'Borrando archivos...'
Set-Location $env:USERPROFILE
Remove-Item $destino -Recurse -Force -ErrorAction SilentlyContinue
if ($BorrarConfiguracion) { Remove-Item (Join-Path $env:APPDATA 'liquid-shell') -Recurse -Force -ErrorAction SilentlyContinue }
Write-Host 'liquid-shell desinstalado. La barra de tareas de Windows vuelve a estar como antes.' -ForegroundColor Green
