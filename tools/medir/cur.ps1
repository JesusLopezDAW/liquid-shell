# Estado del cursor y de las ventanas de una pantalla (sin títulos), para el cursor congelado.
# Uso:  .\cur.ps1 -Pantalla 2     (solo lee)
# Versión adaptada: probada.
param([int]$Pantalla=2)
Add-Type -TypeDefinition @'
using System; using System.Text; using System.Collections.Generic; using System.Runtime.InteropServices;
public class C { public delegate bool EP(IntPtr h, IntPtr l); public delegate bool MP(IntPtr m, IntPtr d, IntPtr r, IntPtr l);
 [StructLayout(LayoutKind.Sequential)] public struct R { public int L,T,Rr,B; public override string ToString(){ return L+","+T+","+Rr+","+B; } }
 [StructLayout(LayoutKind.Sequential)] public struct P { public int X,Y; }
 [StructLayout(LayoutKind.Sequential)] public struct CI { public int cb; public int f; public IntPtr h; public P p; }
 [StructLayout(LayoutKind.Sequential)] public struct MI { public int cb; public R m; public R w; public uint f; }
 [StructLayout(LayoutKind.Sequential)] public struct AB { public int cb; public IntPtr h; public uint m; public uint e; public R r; public IntPtr l; }
 [DllImport("user32.dll")] static extern bool EnumWindows(EP p, IntPtr l);
 [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
 [DllImport("user32.dll")] static extern bool IsZoomed(IntPtr h);
 [DllImport("user32.dll")] static extern bool IsIconic(IntPtr h);
 [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h, out R r);
 [DllImport("user32.dll")] static extern int GetWindowLong(IntPtr h, int i);
 [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint p);
 [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder s, int n);
 [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr c);
 [DllImport("user32.dll")] static extern bool GetCursorInfo(ref CI c);
 [DllImport("user32.dll")] static extern IntPtr WindowFromPoint(P p);
 [DllImport("user32.dll")] static extern IntPtr GetAncestor(IntPtr h, uint f);
 [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
 [DllImport("user32.dll")] static extern bool EnumDisplayMonitors(IntPtr d, IntPtr r, MP p, IntPtr l);
 [DllImport("user32.dll")] static extern bool GetMonitorInfo(IntPtr m, ref MI i);
 [DllImport("user32.dll")] static extern IntPtr LoadCursor(IntPtr h, IntPtr n);
 [DllImport("dwmapi.dll")] static extern int DwmGetWindowAttribute(IntPtr h, int a, out int v, int s);
 [DllImport("dwmapi.dll")] static extern int DwmGetWindowAttribute(IntPtr h, int a, out R v, int s);
 [DllImport("shell32.dll")] static extern IntPtr SHAppBarMessage(uint m, ref AB a);
 [DllImport("kernel32.dll")] static extern IntPtr OpenProcess(uint a, bool i, uint p);
 [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr h);
 [DllImport("kernel32.dll", CharSet=CharSet.Unicode)] static extern bool QueryFullProcessImageName(IntPtr h, uint f, StringBuilder s, ref int n);
 static string Exe(uint p){ IntPtr h=OpenProcess(0x1000,false,p); if(h==IntPtr.Zero) return "?"; var b=new StringBuilder(1024); int n=1024; QueryFullProcessImageName(h,0,b,ref n); CloseHandle(h); return System.IO.Path.GetFileName(b.ToString()); }
 static string D(IntPtr h){ if(h==IntPtr.Zero) return "(ninguna)"; uint p; GetWindowThreadProcessId(h,out p); R r,e; GetWindowRect(h,out r); DwmGetWindowAttribute(h,9,out e,16); int k; DwmGetWindowAttribute(h,14,out k,4); int x=GetWindowLong(h,-20), st=GetWindowLong(h,-16); var s=new StringBuilder(128); GetClassName(h,s,128);
  return h+" "+Exe(p)+" "+s+" rect=["+r+"] marco=["+e+"] max="+IsZoomed(h)+" min="+IsIconic(h)+" topmost="+((x&8)!=0)+" layered="+((x&0x80000)!=0)+" transparent="+((x&0x20)!=0)+" noredir="+((x&0x200000)!=0)+" ex=0x"+x.ToString("X")+" st=0x"+st.ToString("X")+" cloaked="+k; }
 static void Cur(StringBuilder o){ var c=new CI(); c.cb=Marshal.SizeOf(c); GetCursorInfo(ref c); var w=WindowFromPoint(c.p); o.AppendLine(DateTime.Now.ToString("HH:mm:ss.fff")+" flags="+c.f+" hCursor=0x"+c.h.ToString("X")+" pos="+c.p.X+","+c.p.Y+"\n   bajo: "+D(GetAncestor(w,2))+"\n   foco: "+D(GetForegroundWindow())); }
 public static string All(int L,int T,int X,int Y,int n){ SetThreadDpiAwarenessContext((IntPtr)(-4)); var o=new StringBuilder(); o.AppendLine("== cursor"); Cur(o);
  o.AppendLine("sistema: flecha=0x"+LoadCursor(IntPtr.Zero,(IntPtr)32512).ToString("X")+" texto=0x"+LoadCursor(IntPtr.Zero,(IntPtr)32513).ToString("X")+" mano=0x"+LoadCursor(IntPtr.Zero,(IntPtr)32649).ToString("X"));
  o.AppendLine("== ventanas pantalla "+n+" (de arriba abajo)"); int z=0; EnumWindows((h,l)=>{ z++; if(!IsWindowVisible(h)) return true; R r; GetWindowRect(h,out r); if(r.L<X&&r.Rr>L&&r.T<Y&&r.B>T&&r.Rr>r.L&&r.B>r.T) o.AppendLine("z"+z+" "+D(h)); return true; },IntPtr.Zero);
  o.AppendLine("== ventanas de liquid-shell y barras"); z=0; EnumWindows((h,l)=>{ z++; var s=new StringBuilder(128); GetClassName(h,s,128); string c=s.ToString(); if((c.StartsWith("LiquidShell")||c.StartsWith("Shell_"))&&(IsWindowVisible(h)||c.StartsWith("Shell_"))) o.AppendLine("z"+z+" visible="+IsWindowVisible(h)+" "+D(h)); return true; },IntPtr.Zero);
  o.AppendLine("== monitores"); EnumDisplayMonitors(IntPtr.Zero,IntPtr.Zero,(m,d,r,l)=>{ var i=new MI(); i.cb=Marshal.SizeOf(i); GetMonitorInfo(m,ref i); o.AppendLine("rcMonitor=["+i.m+"] rcWork=["+i.w+"] primario="+(i.f&1)); return true; },IntPtr.Zero);
  var a=new AB(); a.cb=Marshal.SizeOf(a); o.AppendLine("ABM_GETSTATE="+SHAppBarMessage(4,ref a)+" (1=autoocultar, 2=siempre visible)");
  o.AppendLine("== cursor, 6 muestras cada 0,5 s"); for(int i=0;i<6;i++){ System.Threading.Thread.Sleep(500); Cur(o);} return o.ToString(); } }
'@
[void][C]::SetThreadDpiAwarenessContext([IntPtr](-4)); Add-Type -AssemblyName System.Windows.Forms
$todas=@([Windows.Forms.Screen]::AllScreens | Sort-Object { -not $_.Primary }, DeviceName)   # la 1 es la principal
if($Pantalla -lt 1 -or $Pantalla -gt $todas.Count){ throw "Solo hay $($todas.Count) pantalla(s)" }
$b=$todas[$Pantalla-1].Bounds
[C]::All($b.Left,$b.Top,$b.Right,$b.Bottom,$Pantalla)
"== ajustes"; (Get-Content "$env:APPDATA\liquid-shell\ajustes.txt" -Encoding utf8) -match '^(isla|dock)_pantallas='
"== registro"
$dw=Get-Item 'HKLM:\SOFTWARE\Microsoft\Windows\Dwm'; $gd=Get-Item 'HKLM:\SYSTEM\CurrentControlSet\Control\GraphicsDrivers'
foreach($v in 'OverlayTestMode','OverlayMinFPS','DisableMPO'){ "Dwm\$v = $(if($null -eq $dw.GetValue($v)){'(no existe)'}else{$dw.GetValue($v)})" }
foreach($v in 'DisableMPO','DisableOverlays','HwSchMode'){ "GraphicsDrivers\$v = $(if($null -eq $gd.GetValue($v)){'(no existe)'}else{$gd.GetValue($v)})" }
"MouseTrails = $((Get-ItemProperty 'HKCU:\Control Panel\Mouse').MouseTrails)"
Get-CimInstance Win32_VideoController | % { "$($_.Name) $($_.DriverVersion) $($_.DriverDate)" }
