# Instala los cursores de liquid-shell (estilo macOS) como esquema de Windows.
#   powershell -ExecutionPolicy Bypass -File tools\instalar-cursor.ps1            # instalar
#   powershell -ExecutionPolicy Bypass -File tools\instalar-cursor.ps1 -Restaurar # volver a los de antes
# La primera vez guarda los cursores actuales en assets\cursores\respaldo.json.
param([switch]$Restaurar, [string]$Dir)

$ErrorActionPreference = 'Stop'
if (-not $Dir) { $Dir = Join-Path $PSScriptRoot '..\assets\cursores' }
$dir = (Resolve-Path $Dir).Path
$key = 'HKCU:\Control Panel\Cursors'
$respaldo = Join-Path $dir 'respaldo.json'
$nombres = 'Arrow', 'Hand', 'IBeam', 'Wait', 'AppStarting'

if (-not ('LiquidShell.Win' -as [type])) { Add-Type -Namespace LiquidShell -Name Win -MemberDefinition @'
[DllImport("user32.dll", SetLastError = true)]
public static extern bool SystemParametersInfo(uint action, uint param, System.IntPtr vparam, uint winIni);
'@ }

if ($Restaurar) {
    if (-not (Test-Path $respaldo)) { throw "No hay respaldo en $respaldo" }
    $antes = Get-Content $respaldo -Raw | ConvertFrom-Json
    foreach ($n in $nombres) { Set-ItemProperty $key -Name $n -Value $antes.$n }
    Set-ItemProperty $key -Name '(default)' -Value $antes.Esquema
    [LiquidShell.Win]::SystemParametersInfo(0x57, 0, [IntPtr]::Zero, 3) | Out-Null
    'Cursores restaurados.'
    return
}

# El respaldo guarda los cursores de antes de liquid-shell (no los de liquid-shell si ya estaban puestos).
if (-not (Test-Path $respaldo) -and -not ((Get-ItemProperty $key).Arrow -like '*flecha.cur')) {
    $p = Get-ItemProperty $key
    $antes = [ordered]@{ Esquema = $p.'(default)' }
    foreach ($n in $nombres) { $antes[$n] = $p.$n }
    $antes | ConvertTo-Json | Set-Content $respaldo -Encoding UTF8
}

$archivos = @{
    Arrow       = 'flecha.cur'
    Hand        = 'mano.cur'
    IBeam       = 'texto.cur'
    Wait        = 'espera.ani'
    AppStarting = 'segundo-plano.ani'
}
foreach ($n in $nombres) {
    $ruta = Join-Path $dir $archivos[$n]
    if (-not (Test-Path $ruta)) { throw "Falta $ruta (ejecuta python tools\cursores.py)" }
    Set-ItemProperty $key -Name $n -Value $ruta
}
Set-ItemProperty $key -Name '(default)' -Value 'liquid-shell (estilo Mac)'
[LiquidShell.Win]::SystemParametersInfo(0x57, 0, [IntPtr]::Zero, 3) | Out-Null  # SPI_SETCURSORS
'Cursores de liquid-shell instalados.'
