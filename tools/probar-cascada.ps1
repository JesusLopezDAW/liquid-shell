# Prueba las carpetas en cascada arrastrando archivos de verdad: uno del escritorio y otro dentro de
# una ventana del Explorador. La usa GitHub; crea y borra sus propios archivos.
param([string]$Exe = 'target\release\liquid-shell.exe', [string]$Salida = 'capturas')
$ErrorActionPreference = 'Stop'
New-Item -ItemType Directory -Force $Salida | Out-Null
$Salida = (Resolve-Path $Salida).Path
$Exe = (Resolve-Path $Exe).Path
Add-Type -AssemblyName System.Windows.Forms, System.Drawing, UIAutomationClient, UIAutomationTypes
Add-Type @"
using System; using System.Drawing; using System.Text; using System.Collections.Generic; using System.Runtime.InteropServices;
// Lo justo de IAccessible, en el orden de su tabla (los huecos son funciones que no se usan).
[ComImport, Guid("618736E0-3C3D-11CF-810C-00AA00389B71"), InterfaceType(ComInterfaceType.InterfaceIsDual)]
public interface IAcc {
  void H0(); int accChildCount { get; } void H1();
  [return: MarshalAs(UnmanagedType.BStr)] string accName([In, MarshalAs(UnmanagedType.Struct)] object hijo);
  void H2(); void H3(); void H4(); void H5(); void H6(); void H7(); void H8(); void H9(); void H10(); void H11(); void H12();
  void accLocation(out int x, out int y, out int w, out int h, [In, MarshalAs(UnmanagedType.Struct)] object hijo);
}
public class C {
  [DllImport("oleacc.dll")] static extern int AccessibleObjectFromWindow(IntPtr h, uint id, ref Guid g, [MarshalAs(UnmanagedType.Interface)] out IAcc a);
  // Iconos del escritorio. Los elementos de una lista clásica no salen por la automatización de .NET.
  public static Dictionary<string, Rectangle> Escritorio() { var v = new Dictionary<string, Rectangle>(); var g = typeof(IAcc).GUID; IAcc a;
    if (AccessibleObjectFromWindow(Iconos(), 0xFFFFFFFC, ref g, out a) != 0 || a == null) return v;
    for (int i = 1; i <= a.accChildCount; i++) { int x, y, w, h; a.accLocation(out x, out y, out w, out h, i); v[a.accName(i) ?? ""] = new Rectangle(x, y, w, h); }
    return v; }
  [StructLayout(LayoutKind.Sequential)] public struct R { public int L, T, Rr, B; }
  public delegate bool P(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, int x, int y, uint d, IntPtr e);
  [DllImport("user32.dll")] public static extern bool EnumWindows(P p, IntPtr l);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out R r);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetClassName(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int n);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowEx(IntPtr p, IntPtr d, string c, string t);
  static string Clase(IntPtr h) { var s = new StringBuilder(100); GetClassName(h, s, 100); return s.ToString(); }
  // Lista de iconos del escritorio: cuelga de Progman o de una WorkerW, según la versión de Windows.
  public static IntPtr Iconos() { IntPtr v = IntPtr.Zero; EnumWindows((h, l) => { var c = Clase(h); if (c != "Progman" && c != "WorkerW") return true;
      var d = FindWindowEx(h, IntPtr.Zero, "SHELLDLL_DefView", null); if (d != IntPtr.Zero) v = FindWindowEx(d, IntPtr.Zero, "SysListView32", null); return v == IntPtr.Zero; }, IntPtr.Zero); return v; }
  [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr h);
  public static R Dock() { R r; GetWindowRect(FindWindowEx(IntPtr.Zero, IntPtr.Zero, "LiquidShellDock", null), out r); return r; }
  public static IntPtr Explorador() { return FindWindowEx(IntPtr.Zero, IntPtr.Zero, "CabinetWClass", null); }
  // Menús abiertos, del primero al último (los nuevos salen encima).
  public static List<R> Menus() { var v = new List<R>(); EnumWindows((h, l) => { var s = new StringBuilder(100); GetClassName(h, s, 100);
      if (s.ToString() == "LiquidShellCascada" && IsWindowVisible(h)) { R r; GetWindowRect(h, out r); v.Insert(0, r); } return true; }, IntPtr.Zero); return v; }
}
"@
[C]::SetProcessDPIAware() | Out-Null

function Captura($nombre) {
    $b = [System.Windows.Forms.SystemInformation]::VirtualScreen
    $img = New-Object System.Drawing.Bitmap $b.Width, $b.Height
    $g = [System.Drawing.Graphics]::FromImage($img)
    $g.CopyFromScreen($b.Location, [System.Drawing.Point]::Empty, $b.Size)
    $img.Save((Join-Path $Salida "$nombre.png")); $g.Dispose(); $img.Dispose()
}
function Raton($que) { [C]::mouse_event($que, 0, 0, 0, [IntPtr]::Zero); Start-Sleep -Milliseconds 120 }
# Mueve el ratón poco a poco, como una mano: un arrastre no empieza con un salto.
$script:x = 0; $script:y = 0
function Ir($x, $y) {
    $x = [int]$x; $y = [int]$y
    foreach ($k in 1..20) {
        [C]::SetCursorPos($script:x + ($x - $script:x) * $k / 20, $script:y + ($y - $script:y) * $k / 20) | Out-Null
        [C]::mouse_event(1, 0, 0, 0, [IntPtr]::Zero); Start-Sleep -Milliseconds 15
    }
    $script:x = $x; $script:y = $y
}
$UIA = [System.Windows.Automation.AutomationElement]
# Caja de un elemento del escritorio o de la ventana del Explorador, con o sin su extensión.
function Elemento($donde, $nombre) {
    foreach ($i in 1..20) {
        $todos = & $donde
        foreach ($n in $nombre, "$nombre.txt") { if ($todos.ContainsKey($n)) { return $todos[$n] } }
        Start-Sleep -Milliseconds 500
    }
    Captura "fallo-$nombre"
    throw "no se ve '$nombre'; hay: $($todos.Keys -join ', ')"
}
$escritorio = { , [C]::Escritorio() }
$explorador = {
    $v = @{}; $h = [C]::Explorador()
    if ($h -ne [IntPtr]::Zero) {
        $c = New-Object System.Windows.Automation.PropertyCondition $UIA::ControlTypeProperty, ([System.Windows.Automation.ControlType]::ListItem)
        foreach ($e in $UIA::FromHandle($h).FindAll('Descendants', $c)) { $v[$e.Current.Name] = $e.Current.BoundingRectangle }
    }
    $v
}
function Menus($cuantos, $paso) {
    foreach ($i in 1..30) { $m = [C]::Menus(); if ($m.Count -eq $cuantos) { Start-Sleep -Milliseconds 400; return $m }; Start-Sleep -Milliseconds 100 }
    Captura "fallo-$paso"; Get-Process liquid-shell -ErrorAction SilentlyContinue | Format-Table Id, StartTime | Out-String | Write-Host
    [C]::mouse_event(4, 0, 0, 0, [IntPtr]::Zero)
    throw "${paso}: hay $($m.Count) menús y tenía que haber $cuantos"
}
# Centro de la fila n (desde 0) de un menú, a escala 100 %.
function Fila($m, $n) { Ir (($m.L + $m.Rr) / 2) ($m.T + 6 + 32 * ($n + 0.5)) }
function Coger($r) { Ir ($r.X + $r.Width / 2) ($r.Y + 20); Start-Sleep -Milliseconds 300; Raton 2; Ir ($script:x + 12) ($script:y + 12) }
function Llega($ruta, $origen) {
    foreach ($i in 1..30) { if ((Test-Path $ruta) -and -not (Test-Path $origen)) { return }; Start-Sleep -Milliseconds 200 }
    Captura 'fallo-soltar'; throw "no se movió a $ruta"
}

$mesa = [Environment]::GetFolderPath('Desktop')
$casa = Join-Path $env:TEMP 'cascada-prueba'
foreach ($d in "$mesa\Clientes\2025", "$mesa\Clientes\2026\Facturas", "$mesa\Clientes\2026\Fotos", "$mesa\Clientes\Archivo", "$casa\Destino\Dentro") { New-Item -ItemType Directory -Force $d | Out-Null }
Set-Content "$mesa\Factura.txt" 'prueba'; Set-Content "$casa\nota.txt" 'prueba'
$p = Start-Process $Exe -ArgumentList '--keep-taskbar' -PassThru
try {
    Start-Sleep 5
    # En GitHub quedan ventanas de la prueba anterior encima del escritorio: fuera.
    if ($env:GITHUB_ACTIONS) {
        (New-Object -ComObject Shell.Application).Windows() | ForEach-Object { $_.Quit() }
        Get-Process msedge, charmap -ErrorAction SilentlyContinue | Stop-Process -Force
    }
    foreach ($v in Get-Process | Where-Object { $_.MainWindowHandle -ne 0 -and $_.Name -notin 'explorer', 'liquid-shell' }) { [C]::ShowWindow($v.MainWindowHandle, 6) | Out-Null }
    (New-Object -ComObject Shell.Application).MinimizeAll(); Start-Sleep 2
    Captura '7-escritorio'

    # Escritorio: Factura.txt > Clientes > 2026 > Facturas
    $destino = Elemento $escritorio 'Clientes'
    $archivo = Elemento $escritorio 'Factura'
    Coger $archivo
    Ir ($destino.X + $destino.Width / 2) ($destino.Y + 20)
    $m = Menus 1 'escritorio-1'; Captura '7-cascada-escritorio'
    Fila $m[0] 1
    $m = Menus 2 'escritorio-2'
    Fila $m[1] 0; Start-Sleep -Milliseconds 500; Captura '7b-cascada-dos-niveles'
    Raton 4
    Llega "$mesa\Clientes\2026\Facturas\Factura.txt" "$mesa\Factura.txt"
    Menus 0 'escritorio-cerrar' | Out-Null

    # Ventana del Explorador: nota.txt > Destino > Dentro
    Start-Process explorer.exe $casa; Start-Sleep 4
    $destino = Elemento $explorador 'Destino'
    $archivo = Elemento $explorador 'nota'
    Ir ($archivo.X + 40) ($archivo.Y + $archivo.Height / 2); Start-Sleep -Milliseconds 300; Raton 2
    Ir ($script:x + 12) $script:y
    Ir ($destino.X + 60) ($destino.Y + $destino.Height / 2)
    $m = Menus 1 'explorador-1'
    Fila $m[0] 0; Start-Sleep -Milliseconds 500; Captura '7c-cascada-explorador'
    Raton 4
    Llega "$casa\Destino\Dentro\nota.txt" "$casa\nota.txt"

    # Sobre un icono del dock: parado encima del Explorador (minimizado), sale su ventana.
    $h = [C]::Explorador(); [C]::ShowWindow($h, 6) | Out-Null; Start-Sleep 1
    Coger (Elemento $escritorio 'Clientes')
    $d = [C]::Dock(); Ir ($d.L + 121) ($d.B - 28); Start-Sleep 2; Captura '7d-arrastre-dock'
    $sale = -not [C]::IsIconic($h)
    Raton 4
    if (-not $sale) { throw 'al parar el arrastre sobre el dock no salió la ventana del Explorador' }

    # El ayudante se cierra solo y el dock sigue en pie.
    Start-Sleep 2
    $quedan = @(Get-Process liquid-shell -ErrorAction SilentlyContinue)
    if ($quedan.Count -ne 1 -or $quedan[0].Id -ne $p.Id) { throw "quedan $($quedan.Count) procesos de liquid-shell" }
    'Carpetas en cascada: bien en el escritorio y en el Explorador'
} finally {
    [C]::mouse_event(4, 0, 0, 0, [IntPtr]::Zero)
    Start-Process $Exe -ArgumentList '--quit' -Wait
    if (-not $p.WaitForExit(8000)) { $p.Kill() }
    Remove-Item "$mesa\Clientes", "$mesa\Factura.txt", $casa -Recurse -Force -ErrorAction SilentlyContinue
}
