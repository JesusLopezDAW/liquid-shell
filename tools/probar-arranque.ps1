# Prueba de arranque: abre liquid-shell con la barra de Windows a la vista, lo usa un poco (isla, menú,
# minimizar y restaurar desde el dock) y guarda capturas y el consumo. Falla si el programa se cierra.
#   .\tools\probar-arranque.ps1 -Salida capturas
# Pensada para GitHub Actions. En un PC, cierra antes la versión instalada: mueve el ratón y hace clics.
param([string]$Salida = 'capturas', [string]$Exe = 'target\release\liquid-shell.exe')
$ErrorActionPreference = 'Stop'
New-Item -ItemType Directory -Force $Salida | Out-Null
$Salida = (Resolve-Path $Salida).Path
$Exe = (Resolve-Path $Exe).Path
Add-Type -AssemblyName System.Drawing, System.Windows.Forms
Add-Type @"
using System; using System.Runtime.InteropServices; using System.Text;
public static class W {
  public struct R { public int L, T, Rr, B; }
  public delegate bool EnumProc(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern bool SystemParametersInfo(uint a, uint b, string c, uint d);
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, int x, int y, int d, IntPtr e);
  [DllImport("user32.dll")] static extern void keybd_event(byte vk, byte scan, uint f, IntPtr e);
  static uint Ext(byte k) { return k >= 0x21 && k <= 0x28 ? 1u : 0u; } // las flechas son teclas extendidas
  public static void Teclas(params byte[] v) { foreach (var k in v) keybd_event(k, 0, Ext(k), IntPtr.Zero); Array.Reverse(v); foreach (var k in v) keybd_event(k, 0, Ext(k) | 2, IntPtr.Zero); }
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out R r);
  [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr h);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int n);
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern short GetAsyncKeyState(int k);
  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc p, IntPtr l);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetClassName(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
}
"@
[W]::SetProcessDPIAware() | Out-Null

function Captura($nombre) {
    $b = [System.Windows.Forms.SystemInformation]::VirtualScreen
    $img = New-Object System.Drawing.Bitmap $b.Width, $b.Height
    $g = [System.Drawing.Graphics]::FromImage($img)
    $g.CopyFromScreen($b.Location, [System.Drawing.Point]::Empty, $b.Size)
    $img.Save((Join-Path $Salida "$nombre.png")); $g.Dispose(); $img.Dispose()
}
function Mover($x, $y) { [W]::SetCursorPos($x, $y) | Out-Null; [W]::mouse_event(1, 0, 0, 0, [IntPtr]::Zero); Start-Sleep -Milliseconds 60; [W]::mouse_event(1, 1, 0, 0, [IntPtr]::Zero) }
function Clic($abajo, $arriba) { [W]::mouse_event($abajo, 0, 0, 0, [IntPtr]::Zero); Start-Sleep -Milliseconds 60; [W]::mouse_event($arriba, 0, 0, 0, [IntPtr]::Zero) }
function Ventanas($procId) {
    $script:lista = @()
    [W]::EnumWindows({ param($h, $l) $q = 0; [W]::GetWindowThreadProcessId($h, [ref]$q) | Out-Null
        if ($q -eq $procId) { $s = New-Object System.Text.StringBuilder 200; [W]::GetClassName($h, $s, 200) | Out-Null; $r = New-Object W+R; [W]::GetWindowRect($h, [ref]$r) | Out-Null
            $script:lista += [pscustomobject]@{ H = $h; Clase = "$s"; Vis = [W]::IsWindowVisible($h); L = $r.L; T = $r.T; R = $r.Rr; B = $r.B } }
        $true }, [IntPtr]::Zero) | Out-Null
    $script:lista
}
# Una combinación por llamada: SendKeys da por no válidas dos seguidas con Ctrl ('^a^c').
function Teclas { foreach ($t in $args) { [System.Windows.Forms.SendKeys]::SendWait($t); Start-Sleep -Milliseconds 250 }; Start-Sleep -Milliseconds 450 }
function Comprobar($que, $espero) {
    $hay = Get-Clipboard
    if ($hay -cne $espero) { Captura 'fallo-buscador'; throw "Buscador, ${que}: se esperaba '$espero' y hay '$hay'" }
}
$p = $null
# RAM privada en cada paso, para ver cuál la hace crecer.
function Memoria($paso) { $p.Refresh(); "RAM privada, ${paso}: {0:N1} MB, {1} hilos, {2} identificadores" -f ($p.PrivateMemorySize64 / 1MB), $p.Threads.Count, $p.HandleCount | Tee-Object (Join-Path $Salida 'consumo.txt') -Append }
function Vivo($paso) { if ($p.HasExited) { throw "liquid-shell se cerró en: $paso (código $($p.ExitCode))" } }

$pant = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
$cx = $pant.Width / 2
Captura '0-antes'
# El atajo Alt+Espacio viene apagado: en GitHub se enciende para probarlo.
$ajustes = Join-Path $env:APPDATA 'liquid-shell\ajustes.txt'
if ($env:GITHUB_ACTIONS) { New-Item -ItemType Directory -Force (Split-Path $ajustes) | Out-Null; Set-Content $ajustes "atajo_inicio=si`nidioma=es" }
$bloc = Start-Process charmap.exe -PassThru
Start-Sleep 3
$p = Start-Process $Exe -ArgumentList '--keep-taskbar' -PassThru
Start-Sleep 8
Vivo 'arranque'
Ventanas $p.Id | Format-Table -AutoSize | Out-String -Width 200 | Tee-Object (Join-Path $Salida 'ventanas.txt')
Mover ($pant.Width - 40) ($pant.Height / 3)
Start-Sleep 1
Captura '1-reposo'

# Consumo en reposo durante 20 s
$p.Refresh(); $c0 = $p.TotalProcessorTime.TotalMilliseconds
Start-Sleep 20
$p.Refresh(); $cpu = ($p.TotalProcessorTime.TotalMilliseconds - $c0) / 200
"RAM privada {0:N1} MB | CPU en reposo {1:N2} % de un núcleo" -f ($p.PrivateMemorySize64 / 1MB), $cpu | Tee-Object (Join-Path $Salida 'consumo.txt')

# Isla abierta al pasar el ratón
Mover $cx 12; Start-Sleep 2; Captura '2-isla'
Mover ($pant.Width - 40) ($pant.Height / 3); Start-Sleep 2
Vivo 'isla'

# El diario del cursor apunta en segundo plano lo que pasa durante los clics.
$diario = Start-Process $Exe -ArgumentList '--cursor', (Join-Path $Salida 'cursor.txt') -PassThru

# Recorre el dock buscando el icono de la app abierta: un clic la minimiza y otro la restaura.
$dock = Ventanas $p.Id | Where-Object { $_.Clase -eq 'LiquidShellDock' } | Select-Object -First 1
$app = (Get-Process -Id $bloc.Id).MainWindowHandle
$resultado = 'no se encontró el dock'
if ($dock) {
    $y = $dock.B - 28
    $resultado = 'no se encontró el icono'
    # El primer icono es el botón de inicio: abre nuestro menú, se busca, se lista todo y Escape lo cierra.
    Mover ($dock.L + 66) $y; Start-Sleep -Milliseconds 700; Captura '3-dock-raton'
    Clic 2 4; Start-Sleep 4; Captura '3b-inicio'
    $menu = Ventanas $p.Id | Where-Object { $_.Clase -eq 'LiquidShellPanel' }
    if (-not $menu.Vis) { throw 'el botón de inicio no abrió el menú' }
    Teclas '{DOWN}{RIGHT}'; Captura '3c-flechas'
    # El buscador es un cuadro de texto: seleccionar, copiar, cortar, pegar y deshacer.
    Teclas 'hola que tal'
    Teclas '^a' '^c'; Captura '3d-seleccion'
    Comprobar 'Ctrl+A y Ctrl+C' 'hola que tal'
    Teclas '{END}' '^+{LEFT}' '^x'; Comprobar 'Ctrl+Mayús+izquierda y Ctrl+X' 'tal'
    Teclas '^z' '^a' '^c'; Comprobar 'Ctrl+Z' 'hola que tal'
    Teclas '{HOME}' '^{DEL}' '^v' '^a' '^c'; Comprobar 'Ctrl+Supr y Ctrl+V' 'hola que talque tal'
    Mover ($menu.L + 66) ($menu.T + 40); Clic 2 4; Clic 2 4; Start-Sleep -Milliseconds 300
    Teclas '^c'; Comprobar 'doble clic' 'hola'
    Teclas '^a' '12*3'; Captura '3e-cuenta'
    Teclas '^a' 'pa'; Captura '3f-buscar'
    # Escape borra lo escrito y el siguiente cierra.
    Teclas '{ESC}'
    Mover ($menu.R - 78) ($menu.T + 88); Start-Sleep -Milliseconds 300; Clic 2 4; Start-Sleep 2; Captura '3g-todas'
    if (-not (Ventanas $p.Id | Where-Object { $_.Clase -eq 'LiquidShellPanel' }).Vis) { throw 'Escape cerró el menú con texto escrito' }
    Teclas '{ESC}'; Start-Sleep 1
    if ((Ventanas $p.Id | Where-Object { $_.Clase -eq 'LiquidShellPanel' }).Vis) { throw 'Escape no cerró el menú de inicio' }
    if ($env:GITHUB_ACTIONS) {
        foreach ($abierto in $true, $false) {
            Teclas '% '; Start-Sleep 1
            if ((Ventanas $p.Id | Where-Object { $_.Clase -eq 'LiquidShellPanel' }).Vis -ne $abierto) { Captura 'fallo-atajo'; throw "Alt+Espacio: el menú tenía que quedar abierto = $abierto" }
        }
        # La tecla Windows sola abre y cierra el nuestro (y se puede escribir en él); Win + E sigue siendo del Explorador.
        foreach ($abierto in $true, $false) {
            [W]::Teclas(0x5B); Start-Sleep 1
            if ($abierto) { Teclas '12*4'; Captura '3h-tecla-windows' }
            if ((Ventanas $p.Id | Where-Object { $_.Clase -eq 'LiquidShellPanel' }).Vis -ne $abierto) { Captura 'fallo-tecla-windows'; throw "tecla Windows: el menú tenía que quedar abierto = $abierto" }
            if ($abierto) { Teclas '^a' '^c'; Comprobar 'escribir tras la tecla Windows' '12*4' }
        }
        $antes = (New-Object -ComObject Shell.Application).Windows().Count
        # La primera ventana del Explorador tarda lo suyo en un Windows recién creado: se espera hasta 20 s.
        [W]::Teclas(0x5B, 0x45); $reloj = [Diagnostics.Stopwatch]::StartNew()
        do { Start-Sleep 1; $luego = (New-Object -ComObject Shell.Application).Windows() } while ($luego.Count -le $antes -and $reloj.Elapsed.TotalSeconds -lt 20)
        "Win + E: $($luego.Count - $antes) ventana(s) nueva(s) a los {0:N0} s" -f $reloj.Elapsed.TotalSeconds
        if ((Ventanas $p.Id | Where-Object { $_.Clase -eq 'LiquidShellPanel' }).Vis -or $luego.Count -le $antes) { Captura 'fallo-win-e'; throw 'Win + E ya no abre el Explorador' }
        $luego | ForEach-Object { $_.Quit() }; Start-Sleep 1
        # Win + 3: la tercera app del dock es la de prueba (tras el Explorador y Edge). Si no está
        # delante la trae; si lo está, la minimiza.
        foreach ($minimizada in $true, $false) {
            foreach ($vez in 1..2) {
                [W]::Teclas(0x5B, 0x33); Start-Sleep 2
                if ([W]::IsIconic($app) -eq $minimizada) { break }
            }
            "Win + 3: minimizada = $([W]::IsIconic($app))"
            if ([W]::IsIconic($app) -ne $minimizada) { Captura 'fallo-win-numero'; throw "Win + número: la app tenía que quedar minimizada = $minimizada" }
        }
        [W]::SetForegroundWindow($app) | Out-Null
        if ([W]::GetAsyncKeyState(0x5B) -lt 0) { throw 'la tecla Windows se ha quedado pulsada' }
    }
    Vivo 'menú de inicio'; Start-Sleep 5; Memoria 'tras el menú de inicio'
    [W]::ShowWindow($app, 6) | Out-Null; Start-Sleep 1
    # Las apps empiezan después del botón de inicio y su línea.
    for ($x = $dock.L + 121; $x -lt $cx + 40; $x += 44) {
        Mover $x $y; Start-Sleep -Milliseconds 700
        Clic 2 4; Start-Sleep -Milliseconds 1500
        if (-not [W]::IsIconic($app)) {
            $resultado = "restaurada desde el dock; delante: $([W]::GetForegroundWindow() -eq $app)"
            Captura '4-restaurada'
            Mover $x $y; Start-Sleep -Milliseconds 500
            Clic 8 16; Start-Sleep -Milliseconds 1200; Captura '5-menu'
            [System.Windows.Forms.SendKeys]::SendWait('{ESC}'); Start-Sleep -Milliseconds 500
            break
        }
    }
}
# Calendario del reloj, el último del dock: se abre, la rueda pasa de mes y Escape lo cierra.
if ($dock) {
    $dock = Ventanas $p.Id | Where-Object { $_.Clase -eq 'LiquidShellDock' } | Select-Object -First 1
    Mover ($dock.R - 66) ($dock.B - 28); Start-Sleep -Milliseconds 700; Clic 2 4; Start-Sleep -Milliseconds 1200; Captura '5a-calendario'
    $cal = Ventanas $p.Id | Where-Object { $_.Clase -eq 'LiquidShellPanel' }
    if (-not $cal.Vis) { throw 'el reloj no abrió el calendario' }
    Mover (($cal.L + $cal.R) / 2) (($cal.T + $cal.B) / 2); [W]::mouse_event(0x800, 0, 0, -120, [IntPtr]::Zero); Start-Sleep -Milliseconds 700; Captura '5a-calendario-mes'
    Teclas '{ESC}'; Vivo 'calendario'
}
# Escritorios virtuales: con dos sale su botón, y pulsarlo pasa del segundo al primero.
if ($env:GITHUB_ACTIONS) {
    $clave = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\VirtualDesktops'
    function Escritorio { $v = Get-ItemProperty $clave; ,@(($v.VirtualDesktopIDs.Length / 16), [Convert]::ToHexString($v.CurrentVirtualDesktop)) }
    [W]::Teclas(0x5B, 0x11, 0x44); Start-Sleep 3
    $antes = Escritorio
    # Contando desde la derecha: reloj, bandeja, CPU y RAM, escritorios.
    $dock = Ventanas $p.Id | Where-Object { $_.Clase -eq 'LiquidShellDock' } | Select-Object -First 1
    Mover ($dock.R - 66 - 44 * 3) ($dock.B - 28); Start-Sleep 1; Captura '5b-escritorios'
    Clic 2 4; Start-Sleep 2
    $luego = Escritorio
    "Escritorios: $($antes[0]); en uso $($antes[1]) y, tras pulsar, $($luego[1])"
    if ($antes[0] -ne 2 -or $antes[1] -eq $luego[1]) { Captura 'fallo-escritorios'; throw 'el botón de escritorios no cambió de escritorio' }
    # El menú, después del clic: al cerrarlo, la barra de Windows (aquí a la vista) queda sobre el dock.
    Clic 8 16; Start-Sleep -Milliseconds 1200; Captura '5c-escritorios-menu'
    [System.Windows.Forms.SendKeys]::SendWait('{ESC}'); Start-Sleep -Milliseconds 500
    [W]::Teclas(0x5B, 0x11, 0x27); Start-Sleep 1; [W]::Teclas(0x5B, 0x11, 0x73); Start-Sleep 2
    Vivo 'escritorios'
}
"Minimizar y restaurar: $resultado" | Tee-Object (Join-Path $Salida 'restaurar.txt')
Vivo 'dock'; Memoria 'tras el dock, el calendario y los menús'

# Configuración
Start-Process $Exe -ArgumentList '--ajustes'; Start-Sleep 3; Captura '6-configuracion'
Vivo 'configuración'
# Con el panel cerrado, la memoria de su dibujo se suelta en la siguiente vuelta del reloj.
$p.Refresh(); $abierto = $p.PrivateMemorySize64 / 1MB
Teclas '{ESC}'; Start-Sleep 6; $p.Refresh()
"RAM privada con Configuración abierta {0:N1} MB | cerrada {1:N1} MB" -f $abierto, ($p.PrivateMemorySize64 / 1MB) | Tee-Object (Join-Path $Salida 'consumo.txt') -Append
# Los apartados de la barra lateral (36 px cada uno).
function Apartado($n) {
    $panel = Ventanas $p.Id | Where-Object { $_.Clase -eq 'LiquidShellPanel' -and $_.Vis } | Select-Object -First 1
    if (-not $panel) { Captura 'fallo-configuracion'; throw 'la Configuración no está abierta' }
    Mover ($panel.L + 90) ($panel.T + 18 + 36 + 36 * $n + 18); Clic 2 4; Start-Sleep 1
}
Start-Process $Exe -ArgumentList '--ajustes'; Start-Sleep 3
foreach ($n in 1..6) { Apartado $n; Captura "6-configuracion-$n" }
Apartado 0; Vivo 'configuración otra vez'

# Cierre limpio
Stop-Process -Id $diario.Id -Force -ErrorAction SilentlyContinue
Start-Process $Exe -ArgumentList '--quit' -Wait
if (-not $p.WaitForExit(8000)) { $p.Kill(); throw 'liquid-shell no se cerró con --quit' }
# Widgets del escritorio: salen los tres, debajo de las ventanas, y se mueven arrastrándolos.
if ($env:GITHUB_ACTIONS) {
    Set-Content $ajustes "widgets=si`nacento=1`nidioma=en"
    $p = Start-Process $Exe -ArgumentList '--keep-taskbar' -PassThru; Start-Sleep 8
    Memoria 'con los tres widgets, al arrancar'
    # Edge (lo ha abierto la prueba) no se deja minimizar en su primera vez.
    Get-Process msedge -ErrorAction SilentlyContinue | Stop-Process -Force
    # «Mostrar escritorio» sube el escritorio por encima de todo: los widgets tienen que seguir a la vista.
    [W]::Teclas(0x5B, 0x44); Start-Sleep 4
    Captura '8-widgets'
    function Widgets { Ventanas $p.Id | Where-Object { $_.Clase -eq 'LiquidShellWidget' -and $_.Vis } }
    $w = @(Widgets)
    if ($w.Count -ne 3) { throw "widgets: hay $($w.Count) y tenían que ser 3" }
    $uno = $w | Sort-Object T | Select-Object -First 1
    Mover ($uno.L + 60) ($uno.T + 60); [W]::mouse_event(2, 0, 0, 0, [IntPtr]::Zero)
    foreach ($d in 80, 160, 240, 320) { Mover ($uno.L + 60 - $d) ($uno.T + 60 + $d / 4); Start-Sleep -Milliseconds 100 }
    [W]::mouse_event(4, 0, 0, 0, [IntPtr]::Zero); Start-Sleep 1
    $luego = Widgets | Where-Object { $_.H -eq $uno.H }
    "Widget: de $($uno.L),$($uno.T) a $($luego.L),$($luego.T)"
    Clic 8 16; Start-Sleep 1; Captura '8b-widgets-menu'
    if ($luego.L -gt $uno.L - 200) { throw 'el widget no se ha movido al arrastrarlo' }
    Teclas '{ESC}'
    # Tirando de la esquina crece, siempre cuadrado.
    Mover ($luego.R - 6) ($luego.B - 6); [W]::mouse_event(2, 0, 0, 0, [IntPtr]::Zero)
    foreach ($d in 20, 40, 64) { Mover ($luego.R - 6 + $d) ($luego.B - 6 + $d); Start-Sleep -Milliseconds 150 }
    [W]::mouse_event(4, 0, 0, 0, [IntPtr]::Zero); Start-Sleep 1
    $crecido = Widgets | Where-Object { $_.H -eq $uno.H }
    "Widget: de $($luego.R - $luego.L) a $($crecido.R - $crecido.L) x $($crecido.B - $crecido.T)"
    Captura '8b-widget-grande'
    if ($crecido.R - $crecido.L -ne 232 -or $crecido.B - $crecido.T -ne 232) { throw 'el widget no ha tomado el tamaño al tirar de su esquina' }
    # Con un fondo claro, las letras pasan a negro.
    $claro = Join-Path $Salida 'fondo-claro.bmp'
    $img = New-Object System.Drawing.Bitmap 64, 48; $g = [System.Drawing.Graphics]::FromImage($img); $g.Clear([System.Drawing.Color]::FromArgb(236, 226, 210)); $img.Save($claro, [System.Drawing.Imaging.ImageFormat]::Bmp); $g.Dispose(); $img.Dispose()
    $fondo = (Get-ItemProperty 'HKCU:\Control Panel\Desktop').WallPaper
    [W]::SystemParametersInfo(0x14, 0, $claro, 3) | Out-Null; Start-Sleep 4; Captura '8b-widgets-fondo-claro'
    [W]::SystemParametersInfo(0x14, 0, $fondo, 3) | Out-Null; Start-Sleep 3
    # Una ventana traída delante los tapa.
    [W]::ShowWindow($app, 9) | Out-Null; [W]::SetForegroundWindow($app) | Out-Null; Start-Sleep 3; Captura '8c-widgets-debajo'
    Start-Process $Exe -ArgumentList '--ajustes'; Start-Sleep 3; Captura '8d-acento-ingles'
    Apartado 4; Captura '8d-ajustes-widgets'
    # El reloj, pequeño, y otro cristal: se ve al momento detrás del panel.
    $panel = Ventanas $p.Id | Where-Object { $_.Clase -eq 'LiquidShellPanel' -and $_.Vis } | Select-Object -First 1
    foreach ($f in 0, 1, 2) { Mover ($panel.R - 18 - 235) ($panel.T + 18 + 36 + 48 + 10 + 24 + 40 * $f); Clic 2 4; Start-Sleep -Milliseconds 700 }
    Captura '8d-widgets-pequenos'
    if (@(Widgets | Where-Object { $_.R - $_.L -eq 120 }).Count -ne 3) { throw 'los widgets no han pasado a pequeños desde la Configuración' }
    Get-Content (Join-Path (Split-Path $ajustes) 'widgets.txt')
    Teclas '{ESC}'; Start-Sleep 1
    [W]::Teclas(0x5B); Start-Sleep 3; Captura '8e-inicio-ingles'; Teclas '{ESC}'
    $dock = Ventanas $p.Id | Where-Object { $_.Clase -eq 'LiquidShellDock' } | Select-Object -First 1
    Mover ($dock.R - 66) ($dock.B - 48); Start-Sleep 1; Clic 2 4; Start-Sleep 1; Captura '8f-calendario-ingles'; Teclas '{ESC}'
    Vivo 'widgets'
    Get-Content (Join-Path (Split-Path $ajustes) 'widgets.txt')
    Start-Process $Exe -ArgumentList '--quit' -Wait
    if (-not $p.WaitForExit(8000)) { $p.Kill(); throw 'liquid-shell no se cerró con --quit (widgets)' }
    Remove-Item $ajustes, (Join-Path (Split-Path $ajustes) 'widgets.txt') -ErrorAction SilentlyContinue
}
Stop-Process -Id $bloc.Id -Force -ErrorAction SilentlyContinue
Get-Content (Join-Path $Salida 'cursor.txt') -ErrorAction SilentlyContinue
'Todo bien'
