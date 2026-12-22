# Prueba del cursor congelado: tira invisible de 1 px arriba de una pantalla (lo que hoy hace src/linea.rs).
# Uso:  .\tira.ps1 -Pantalla 2     (se cierra sola a las 3 h)
# Versión adaptada: comprobada solo la sintaxis, sin probar en marcha.
param([int]$Pantalla=2,[int]$Alto=1)
Add-Type -ReferencedAssemblies System.Windows.Forms,System.Drawing -TypeDefinition @"
using System; using System.Drawing; using System.Windows.Forms; using System.Runtime.InteropServices;
public class Tira : Form {
 [DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(IntPtr c);
 [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr c);
 [DllImport("user32.dll")] static extern bool SetLayeredWindowAttributes(IntPtr h, uint k, byte a, uint f);
 [DllImport("user32.dll")] static extern bool SetWindowPos(IntPtr h, IntPtr d, int x, int y, int w, int t, uint f);
 Rectangle sitio; Timer fin;
 public Tira(Rectangle s){ sitio=s; FormBorderStyle=FormBorderStyle.None; AutoScaleMode=AutoScaleMode.None; ShowInTaskbar=false; StartPosition=FormStartPosition.Manual; BackColor=Color.Black; Bounds=s; }
 protected override bool ShowWithoutActivation { get { return true; } }
 protected override CreateParams CreateParams { get { var c=base.CreateParams; c.Style=unchecked((int)0x80000000); c.ExStyle=0x80000|0x20|0x80|0x08000000|0x8; return c; } }
 protected override void OnHandleCreated(EventArgs e){ base.OnHandleCreated(e); SetLayeredWindowAttributes(Handle,0,1,2); }
 protected override void OnShown(EventArgs e){ base.OnShown(e); SetWindowPos(Handle,(IntPtr)(-1),sitio.X,sitio.Y,sitio.Width,sitio.Height,0x10); fin=new Timer(); fin.Interval=10800000; fin.Tick+=delegate{ fin.Stop(); Close(); }; fin.Start(); }
}
"@
[void][Tira]::SetProcessDpiAwarenessContext([IntPtr](-4)); [void][Tira]::SetThreadDpiAwarenessContext([IntPtr](-4))
$todas=[Windows.Forms.Screen]::AllScreens | Sort-Object { -not $_.Primary }, DeviceName   # la 1 es la principal
if($Pantalla -lt 1 -or $Pantalla -gt @($todas).Count){ throw "Solo hay $(@($todas).Count) pantalla(s)" }
$b=@($todas)[$Pantalla-1].Bounds
[Windows.Forms.Application]::Run((New-Object Tira (New-Object Drawing.Rectangle $b.X,$b.Y,$b.Width,$Alto)))
