# Instalador guiado de liquid-shell (liquid-shell).
#
#   Clic derecho -> "Ejecutar con PowerShell", o en una terminal:
#   powershell -ExecutionPolicy Bypass -File instalar.ps1
#
# Deja todo configurado: dock e isla al iniciar sesión, servicio de uso de Claude, inicio de
# sesión de Claude Code y, si quieres, los cursores estilo Mac. Se puede repetir sin problema
# (sirve también para actualizar). Para quitarlo: desinstalar.ps1.

param([switch]$SinPreguntas)

$ErrorActionPreference = 'Stop'
$repo = $PSScriptRoot
$destino = Join-Path $env:LOCALAPPDATA 'Programs\liquid-shell'

# --- Permisos de administrador (para que liquid-shell arranque elevado sin aviso de UAC) ------------
$admin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole(
    [Security.Principal.WindowsBuiltInRole]::Administrator)
if (-not $admin) {
    Write-Host 'liquid-shell necesita permisos de administrador una sola vez para registrarse al inicio.' -ForegroundColor Yellow
    Write-Host 'Acepta el aviso de Windows que va a aparecer.'
    $extra = if ($SinPreguntas) { ' -SinPreguntas' } else { '' }
    Start-Process powershell -Verb RunAs -ArgumentList "-NoExit -ExecutionPolicy Bypass -File `"$PSCommandPath`"$extra"
    return
}

function Paso($n, $texto) { Write-Host ''; Write-Host "[$n/7] $texto" -ForegroundColor Cyan }
function Ok($texto) { Write-Host "   OK  $texto" -ForegroundColor Green }
function Aviso($texto) { Write-Host "   !   $texto" -ForegroundColor Yellow }
function Pregunta($texto, $porDefecto = $true) {
    if ($SinPreguntas) { return $porDefecto }
    $sufijo = if ($porDefecto) { '[S/n]' } else { '[s/N]' }
    $r = Read-Host "   ?   $texto $sufijo"
    if ([string]::IsNullOrWhiteSpace($r)) { return $porDefecto }
    return $r.Trim().ToLower().StartsWith('s')
}
function Tiene($cmd) { return [bool](Get-Command $cmd -ErrorAction SilentlyContinue) }
function RefrescarPath {
    $env:Path = [Environment]::GetEnvironmentVariable('Path', 'Machine') + ';' + [Environment]::GetEnvironmentVariable('Path', 'User')
}

Clear-Host
$banner = @(
    '     _  _____ ____  _   _ ____    _     ___  ____  _____ _____   ____  _______     __'
    '    | || ____/ ___|| | | / ___|  | |   / _ \|  _ \| ____|__  /  |  _ \| ____\ \   / /'
    ' _  | ||  _| \___ \| | | \___ \  | |  | | | | |_) |  _|   / /   | | | |  _|  \ \ / / '
    '| |_| || |___ ___) | |_| |___) | | |__| |_| |  __/| |___ / /_   | |_| | |___  \ V /  '
    ' \___/ |_____|____/ \___/|____/  |_____\___/|_|   |_____/____|  |____/|_____|  \_/   '
)
Write-Host ''
$banner | ForEach-Object { Write-Host $_ -ForegroundColor Cyan }
Write-Host ''
Write-Host '   liquid-shell  ·  dock de cristal, Dynamic Island y centro de control' -ForegroundColor White
Write-Host '   by JESUS LOPEZ DEV  ·  github.com/JesusLopezDAW/liquid-shell' -ForegroundColor DarkGray
Write-Host ''
Write-Host 'Se instalará en:' $destino

# --- 1. Windows ------------------------------------------------------------------------------
Paso 1 'Comprobando Windows'
$build = [Environment]::OSVersion.Version.Build
if ($build -lt 22000) { throw "liquid-shell necesita Windows 11 (este equipo tiene la compilación $build)." }
Ok "Windows 11 (compilación $build)"

# --- 2. Programa (liquid-shell.exe) ----------------------------------------------------------------
Paso 2 'Preparando el programa'
$exe = @((Join-Path $repo 'liquid-shell.exe'), (Join-Path $repo 'target\release\liquid-shell.exe')) | Where-Object { Test-Path $_ } | Select-Object -First 1
$fuentes = Test-Path (Join-Path $repo 'Cargo.toml')
if ($fuentes) {
    if (-not (Tiene 'cargo')) {
        Aviso 'Para compilar liquid-shell hace falta Rust (y las herramientas de compilación de Visual Studio).'
        if (Pregunta 'Instalar Rust y las herramientas con winget (unos minutos)?') {
            winget install --id Rustlang.Rustup -e --accept-package-agreements --accept-source-agreements
            winget install --id Microsoft.VisualStudio.2022.BuildTools -e --accept-package-agreements --accept-source-agreements `
                --override '--quiet --wait --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended'
            RefrescarPath
            $env:Path += ';' + (Join-Path $env:USERPROFILE '.cargo\bin')
        }
    }
    if (Tiene 'cargo') {
        Write-Host '   ... compilando (la primera vez tarda unos minutos)'
        Push-Location $repo
        # PowerShell 5.1 trata como error cualquier texto de cargo en stderr (también los avisos):
        # se relaja solo aquí y se decide por el código de salida.
        $antes = $ErrorActionPreference
        $ErrorActionPreference = 'Continue'
        try { cargo build --release --quiet } finally { $ErrorActionPreference = $antes; Pop-Location }
        if ($LASTEXITCODE -ne 0) { throw 'La compilación falló (mira los mensajes de arriba).' }
        $exe = Join-Path $repo 'target\release\liquid-shell.exe'
    }
}
if (-not $exe -or -not (Test-Path $exe)) { throw 'No hay liquid-shell.exe ni forma de compilarlo. Instala Rust y repite.' }
Ok 'Programa listo'

# --- 3. Copiar archivos ----------------------------------------------------------------------
Paso 3 'Copiando archivos'
# Cerrar la versión que esté en marcha (también la antigua, "Vidrio") de forma ordenada, para
# que devuelva la barra de tareas antes de sustituirla.
foreach ($n in 'liquid-shell', 'vidrio') {
    Get-Process $n -ErrorAction SilentlyContinue | ForEach-Object { if ($_.Path) { Start-Process $_.Path -ArgumentList '--quit' -Wait } }
}
Start-Sleep 2
Get-Process liquid-shell, vidrio -ErrorAction SilentlyContinue | Stop-Process -Force
foreach ($ruta in '\liquid-shell\', '\Vidrio\') {
    Get-ScheduledTask -TaskPath $ruta -ErrorAction SilentlyContinue | Stop-ScheduledTask -ErrorAction SilentlyContinue
}
# Las tareas de la versión antigua se sustituyen por las nuevas.
Get-ScheduledTask -TaskPath '\Vidrio\' -ErrorAction SilentlyContinue | Unregister-ScheduledTask -Confirm:$false
Get-CimInstance Win32_Process | Where-Object { $_.CommandLine -like '*usage_server.py*' } | ForEach-Object { Stop-Process -Id $_.ProcessId -Force }
New-Item -ItemType Directory -Force $destino, (Join-Path $destino 'servicio-claude'), (Join-Path $destino 'cursores') | Out-Null
Copy-Item $exe (Join-Path $destino 'liquid-shell.exe') -Force
Copy-Item (Join-Path $repo 'servicio-claude\usage_server.py') (Join-Path $destino 'servicio-claude') -Force
# Últimos límites guardados por una instalación anterior (así se ven desde el primer momento).
$viejo = Join-Path $env:USERPROFILE '.claude\seelen-claude-usage\ultimos_limites.json'
$nuevo = Join-Path $destino 'servicio-claude\ultimos_limites.json'
if ((Test-Path $viejo) -and -not (Test-Path $nuevo)) { Copy-Item $viejo $nuevo }
Copy-Item (Join-Path $repo 'assets\cursores\*') (Join-Path $destino 'cursores') -Exclude 'respaldo.json' -Force
# Si ya había un respaldo de los cursores originales, se conserva.
$resp = Join-Path $repo 'assets\cursores\respaldo.json'
if ((Test-Path $resp) -and -not (Test-Path (Join-Path $destino 'cursores\respaldo.json'))) { Copy-Item $resp (Join-Path $destino 'cursores') }
Copy-Item (Join-Path $repo 'tools\instalar-cursor.ps1') $destino -Force
Copy-Item (Join-Path $repo 'desinstalar.ps1') $destino -Force
Ok "Copiado en $destino"

# --- 4. Python (servicio de uso de Claude) ---------------------------------------------------
Paso 4 'Servicio de uso de Claude (Python)'
$pyw = (Get-Command pythonw -ErrorAction SilentlyContinue).Source
if (-not $pyw) {
    Aviso 'Hace falta Python para leer el uso de Claude.'
    if (Pregunta 'Instalar Python 3 con winget?') {
        winget install --id Python.Python.3.13 -e --accept-package-agreements --accept-source-agreements
        RefrescarPath
        $pyw = (Get-Command pythonw -ErrorAction SilentlyContinue).Source
        if (-not $pyw) { $pyw = Get-ChildItem "$env:LOCALAPPDATA\Programs\Python\Python3*\pythonw.exe" -ErrorAction SilentlyContinue | Select-Object -First 1 -Expand FullName }
    }
}
$usuario = "$env:USERDOMAIN\$env:USERNAME"
if ($pyw) {
    $script = Join-Path $destino 'servicio-claude\usage_server.py'
    $accion = New-ScheduledTaskAction -Execute $pyw -Argument "`"$script`"" -WorkingDirectory (Split-Path $script)
    $disparo = New-ScheduledTaskTrigger -AtLogOn -User $usuario
    $quien = New-ScheduledTaskPrincipal -UserId $usuario -LogonType Interactive -RunLevel Limited
    $ajustes = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit ([TimeSpan]::Zero) -MultipleInstances IgnoreNew
    Register-ScheduledTask -TaskName 'Uso de Claude' -TaskPath '\liquid-shell\' -Action $accion -Trigger $disparo -Principal $quien -Settings $ajustes -Force | Out-Null
    # El arranque antiguo (carpeta Inicio) ya no hace falta.
    Get-ChildItem "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\Startup" -Filter 'Claude usage*' -ErrorAction SilentlyContinue | Remove-Item -Force
    Ok 'El servicio arrancará al iniciar sesión'
} else {
    Aviso 'Sin Python: el dock funcionará, pero sin los datos de Claude.'
}

# --- 5. Inicio de sesión de Claude Code ------------------------------------------------------
Paso 5 'Inicio de sesión de Claude Code'
$cred = Join-Path $env:USERPROFILE '.claude\.credentials.json'
if (Test-Path $cred) {
    Ok 'Ya has iniciado sesión en Claude Code'
} else {
    Write-Host '   Los límites de tu plan (sesión 5 h, semana, restablecimientos) se leen con tu inicio'
    Write-Host '   de sesión de Claude Code. Solo hay que hacerlo una vez.'
    if (-not (Tiene 'claude')) {
        if (-not (Tiene 'npm') -and (Pregunta 'Hace falta Node.js para instalar Claude Code. Instalarlo con winget?')) {
            winget install --id OpenJS.NodeJS.LTS -e --accept-package-agreements --accept-source-agreements
            RefrescarPath
        }
        if ((Tiene 'npm') -and (Pregunta 'Instalar Claude Code (npm install -g @anthropic-ai/claude-code)?')) {
            npm install -g @anthropic-ai/claude-code
            RefrescarPath
        }
    }
    if (Tiene 'claude') {
        Write-Host ''
        Write-Host '   Se abrirá Claude Code en otra ventana. Escribe /login, inicia sesión con tu cuenta' -ForegroundColor White
        Write-Host '   en el navegador y, cuando termine, escribe /exit.' -ForegroundColor White
        # Sin elevar: así el inicio de sesión queda en tu usuario normal.
        Start-Process explorer.exe -ArgumentList "`"$((Get-Command claude).Source)`""
        if (-not $SinPreguntas) { Read-Host '   Pulsa Intro cuando hayas iniciado sesión' | Out-Null }
        if (Test-Path $cred) { Ok 'Sesión iniciada' } else { Aviso 'Aún no hay sesión. Puedes hacerlo más tarde: claude -> /login' }
    } else {
        Aviso 'Sin Claude Code no habrá límites del plan. Instálalo más tarde y ejecuta: claude -> /login'
    }
}

# --- 6. Arranque de liquid-shell -------------------------------------------------------------------
Paso 6 'Arranque automático'
$accion = New-ScheduledTaskAction -Execute (Join-Path $destino 'liquid-shell.exe')
$disparo = New-ScheduledTaskTrigger -AtLogOn -User $usuario
$quien = New-ScheduledTaskPrincipal -UserId $usuario -LogonType Interactive -RunLevel Highest
$ajustes = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit ([TimeSpan]::Zero) -MultipleInstances IgnoreNew
Register-ScheduledTask -TaskName 'liquid-shell' -TaskPath '\liquid-shell\' -Action $accion -Trigger $disparo -Principal $quien -Settings $ajustes -Force | Out-Null
Ok 'liquid-shell arrancará al iniciar sesión (como administrador, sin avisos)'
$seelen = Get-ScheduledTask -TaskPath '\Seelen\' -ErrorAction SilentlyContinue | Where-Object State -ne 'Disabled'
if ($seelen -and (Pregunta 'Seelen UI está activo y chocaría con liquid-shell. Desactivar su arranque?')) {
    $seelen | Disable-ScheduledTask | Out-Null
    Get-Process 'seelen*' -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
    Ok 'Seelen UI desactivado (se puede volver a activar en el Programador de tareas)'
}

# --- 7. Extras --------------------------------------------------------------------------------
Paso 7 'Extras'
if (Pregunta 'Usar los cursores estilo Mac?') {
    & (Join-Path $repo 'tools\instalar-cursor.ps1') -Dir (Join-Path $destino 'cursores')
    Ok 'Cursores instalados (se quitan con desinstalar.ps1)'
}

# --- Arrancar todo ----------------------------------------------------------------------------
Start-ScheduledTask -TaskPath '\liquid-shell\' -TaskName 'Uso de Claude' -ErrorAction SilentlyContinue
Start-ScheduledTask -TaskPath '\liquid-shell\' -TaskName 'liquid-shell'
Write-Host ''
Write-Host '======================================================' -ForegroundColor DarkCyan
Write-Host ' Listo. liquid-shell ya está en marcha.' -ForegroundColor Green
Write-Host ''
Write-Host ' - Dock abajo: arrastra iconos para ordenarlos; clic derecho para fijar o cerrar.'
Write-Host ' - Isla arriba: pasa el ratón para ver música, Claude, portapapeles y captura.'
Write-Host ' - Elemento de Claude: Productividad y uso detallado.'
Write-Host ' - Casilla de la bandeja: centro de control.'
Write-Host ' - Para desinstalar: ' (Join-Path $destino 'desinstalar.ps1')
Write-Host ''
Write-Host ' ¿Te gusta liquid-shell? Dale una estrella en GitHub:' -ForegroundColor Yellow
Write-Host '   https://github.com/JesusLopezDAW/liquid-shell' -ForegroundColor White
Write-Host ' Ideas, mejoras o fallos: abre un issue o una pull request y la reviso.' -ForegroundColor Yellow
Write-Host '   https://github.com/JesusLopezDAW/liquid-shell/issues' -ForegroundColor White
Write-Host '======================================================' -ForegroundColor DarkCyan
if (-not $SinPreguntas -and (Pregunta 'Abrir la página del proyecto en GitHub?' $false)) {
    Start-Process 'https://github.com/JesusLopezDAW/liquid-shell'
}
