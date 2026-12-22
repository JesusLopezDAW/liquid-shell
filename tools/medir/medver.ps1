# Abre y cierra los paneles, pasa el ratón por el dock y apunta la memoria tras cada paso.
# Mueve el ratón de verdad: usarlo con el PC libre (se corta si alguien lo toca) y sin otro liquid-shell abierto.
# Las X son píxeles desde el borde izquierdo de la ventana del dock, con escala 100 %. Para saberlas:
# lanzarlo primero con -Corta, que guarda dock-<Tag>.png.
# Ejemplo:  .\medver.ps1 -Exe ..\..\target\release\liquid-shell.exe -Tag nueva -Iconos 122,166,210 -Reloj 586 -Sep 94
# Versión adaptada: comprobada solo la sintaxis, sin probar en marcha.
param([Parameter(Mandatory)][string]$Exe,[Parameter(Mandatory)][string]$Tag,[string]$Salida=(Join-Path $PSScriptRoot 'medidas'),
 [int[]]$Iconos=@(),[int]$Inicio=66,[int]$Reloj=0,[int]$Sep=0,[int]$Veces=10,[int]$Reposo=600,[int]$Extra=0,
 [switch]$SinInicio,[switch]$ConEscape,[switch]$Paneles,[switch]$Corta)
# -SinInicio y -ConEscape: para la 0.2.8 y anteriores (sin menú propio; WM_CLOSE destruía el panel).
$Exe=(Resolve-Path $Exe).Path; $null=New-Item -ItemType Directory -Force $Salida; $Salida=(Resolve-Path $Salida).Path
. "$PSScriptRoot\snap.ps1"
Add-Type -AssemblyName System.Drawing
Add-Type -TypeDefinition @"
using System; using System.Text; using System.Collections.Generic; using System.Runtime.InteropServices;
public class U { public delegate bool EP(IntPtr h, IntPtr l);
 [StructLayout(LayoutKind.Sequential)] public struct R { public int L,T,Rr,B; } [StructLayout(LayoutKind.Sequential)] public struct P { public int X,Y; } [StructLayout(LayoutKind.Sequential)] public struct LI{public uint cb;public uint t;}
 [DllImport("user32.dll")] static extern bool EnumWindows(EP p, IntPtr l);
 [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
 [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out R r);
 [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint p);
 [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder s, int n);
 [DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(IntPtr c);
 [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr c);
 [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr h,uint m,IntPtr w,IntPtr l);
 [DllImport("user32.dll")] public static extern bool SetCursorPos(int x,int y);
 [DllImport("user32.dll")] public static extern bool GetCursorPos(out P p);
 [DllImport("user32.dll")] static extern bool GetLastInputInfo(ref LI l);
 [DllImport("kernel32.dll")] public static extern uint SetThreadExecutionState(uint f);
 [StructLayout(LayoutKind.Sequential)] public struct IN{ public uint t,pad; public int dx,dy; public uint d,f,tm; public uint p2; public IntPtr ex; }
 [DllImport("user32.dll")] static extern uint SendInput(uint n,IN[] i,int s); [DllImport("user32.dll")] static extern int GetSystemMetrics(int i); [DllImport("user32.dll")] static extern IntPtr WindowFromPoint(P p);
 static void M(uint f,int x,int y){ var i=new IN[1]; i[0].dx=(int)((x-GetSystemMetrics(76))*65536L/GetSystemMetrics(78))+1; i[0].dy=(int)((y-GetSystemMetrics(77))*65536L/GetSystemMetrics(79))+1; i[0].f=f|0xC001; SendInput(1,i,Marshal.SizeOf(typeof(IN))); }
 public static void Mueve(int x,int y){ M(0,x,y); }
 public static bool Clic(int pid,int x,int y,bool der){ P q; q.X=x; q.Y=y; uint w; GetWindowThreadProcessId(WindowFromPoint(q),out w); if(w!=pid) return false; M(der?8u:2u,x,y); System.Threading.Thread.Sleep(60); M(der?16u:4u,x,y); return true; }
 public static uint Entrada(){ var l=new LI(); l.cb=8; GetLastInputInfo(ref l); return l.t; }
 public static uint Inactivo(){ return unchecked((uint)Environment.TickCount-Entrada())/1000; }
 public static IntPtr Busca(int pid,string cl){ IntPtr f=IntPtr.Zero; EnumWindows((h,l)=>{ uint q; GetWindowThreadProcessId(h,out q); if(q==pid){ var s=new StringBuilder(64); GetClassName(h,s,64); if(s.ToString()==cl){ f=h; return false; } } return true; },IntPtr.Zero); return f; }
 public static bool Ver(int pid,string cl){ var h=Busca(pid,cl); return h!=IntPtr.Zero&&IsWindowVisible(h); }
}
"@
[void][U]::SetThreadDpiAwarenessContext([IntPtr](-4)); [void][U]::SetThreadExecutionState(0x80000003L)
$sal="$Salida\medida-$Tag.txt"; Set-Content $sal "== $Tag $(Get-Date)" -Encoding utf8
function Di($t){ Add-Content $sal "$(Get-Date -Format 'HH:mm:ss') $t" -Encoding utf8 }
$cfg="$env:APPDATA\liquid-shell"; $huellas=@{}; Get-ChildItem $cfg -File -ErrorAction SilentlyContinue | % { $huellas[$_.Name]=(Get-FileHash $_.FullName).Hash }
$ent0=[U]::Entrada(); $script:dedo=0
function Vigila{ $e=[U]::Entrada(); if($e -ne $script:ent0){ $script:ent0=$e; $script:dedo++; if($script:dedo -eq 1){ Di "AVISO: hubo teclado o ratón de verdad" }; if($script:dedo -gt 25){ throw "el usuario está usando el PC" } } }
function Pausa([int]$ms){ $f=(Get-Date).AddMilliseconds($ms); do{ Start-Sleep -Milliseconds ([Math]::Min(500,[Math]::Max(1,($f-(Get-Date)).TotalMilliseconds))); Vigila }while((Get-Date) -lt $f) }
function Env($h,$m,[long]$w=0,[long]$l=0){ [void][U]::PostMessageW($h,[uint32]$m,[IntPtr]$w,[IntPtr]$l) }
function XY($x,$y){ [long](($y -shl 16) -bor ($x -band 0xFFFF)) }
function Mia{ Start-Sleep -Milliseconds 30; $script:ent0=[U]::Entrada() }
function Cierra($h){ if($ConEscape){ Env $h 0x100 0x1B 1; Env $h 0x101 0x1B 1 } else { Env $h 0x10 0 0 } }
function Donde{ [void][U]::GetWindowRect($dock,[ref]$r) }
function Mover($x,$y){ [U]::Mueve($x,$y); Start-Sleep -Milliseconds 40; [U]::Mueve($x+1,$y); Mia }
function Clic($x,[bool]$der){ Donde; Mover ($r.L+$x) ($r.B-27); Pausa 700; $b=[U]::Clic($script:pid2,$r.L+$x,$r.B-27,$der); Mia; if(-not $b){ Di "clic no dado: otra ventana encima" } }
$script:ant=@()
function Foto($n){ $t=[Snap]::Tomar($script:pid2,$true); $g=Get-CimInstance Win32_PerfFormattedData_GPUPerformanceCounters_GPUProcessMemory -ErrorAction SilentlyContinue | ? { $_.Name -like "pid_$($script:pid2)_*" }
 $nv=@([Snap]::Modulos | ? { $_ -notin $script:ant }); $script:ant=@($script:ant)+$nv; Di "### $n`n$t gpu dedicada=$([math]::Round(($g|Measure-Object DedicatedUsage -Sum).Sum/1MB,1)) compartida=$([math]::Round(($g|Measure-Object SharedUsage -Sum).Sum/1MB,1))`n modulos nuevos: $($nv -join ' ')" }
# «Todas las apps», bajar por la lista, volver y buscar. No pulsa nada más.
function Abre-Inicio([int]$n,$foto){ $ok=0; for($i=0;$i -lt $n;$i++){ Clic $Inicio $false; Pausa 1000; $pn=[U]::Busca($q.Id,'LiquidShellPanel'); if([U]::IsWindowVisible($pn)){ $ok++; $z=New-Object U+R; [void][U]::GetWindowRect($pn,[ref]$z); $l=XY ($z.Rr-$z.L-78) 88; Env $pn 0x201 1 $l; Env $pn 0x202 0 $l; Pausa 900; 1..15|%{ Env $pn 0x20A (-120*65536) 0; Pausa 60 }; Env $pn 0x201 1 $l; Env $pn 0x202 0 $l; Pausa 400; foreach($ch in 'config'.ToCharArray()){ Env $pn 0x102 ([int]$ch) 0; Pausa 60 }; Pausa 900; Cierra $pn }; Pausa 700 }
 Di "menú de inicio abierto $ok de $n"; Pausa 15000; Foto $foto }
Add-Type -AssemblyName System.Windows.Forms; $pr=[Windows.Forms.Screen]::PrimaryScreen.Bounds; $aparte=@{X=[int]($pr.Width/2);Y=[int]($pr.Height*0.45)}
$raton=New-Object U+P; [void][U]::GetCursorPos([ref]$raton)
try{
 if(@(Get-Process liquid-shell,([IO.Path]::GetFileNameWithoutExtension($Exe)) -ErrorAction SilentlyContinue).Count){ throw "ya hay un liquid-shell en marcha" }
 $w=New-Object -ComObject WScript.Shell; $k=$w.CreateShortcut("$Salida\lanzar-$Tag.lnk"); $k.TargetPath=$Exe; $k.Arguments='--medir'; $k.WorkingDirectory=(Split-Path $Exe); $k.Save()
 # Con el Explorador: así no hereda los permisos ni la copia privada de AppData de quien lo lanza.
 explorer.exe "$Salida\lanzar-$Tag.lnk"
 $q=$null; 1..20 | % { if(-not $q){ Start-Sleep 1; $q=Get-Process ([IO.Path]::GetFileNameWithoutExtension($Exe)) -ErrorAction SilentlyContinue | Select-Object -First 1 } }; if(-not $q){ throw "no arrancó" }
 $script:pid2=$q.Id; Di "arrancado pid $($q.Id) $($q.StartTime)"; $s=60-((Get-Date)-$q.StartTime).TotalSeconds; Pausa ([int](1000*$s)); Foto "1 min tras arrancar"
 $dock=[U]::Busca($q.Id,'LiquidShellDock'); $r=New-Object U+R; [void][U]::GetWindowRect($dock,[ref]$r); Di "dock $($r.L),$($r.T),$($r.Rr),$($r.B)"
 # captura solo del dock, con el ratón en el borde para que salga
 [void][U]::SetCursorPos($r.L+120,$r.B+6); Pausa 1500; [void][U]::GetWindowRect($dock,[ref]$r); $b=New-Object Drawing.Bitmap ($r.Rr-$r.L),($r.B-$r.T); $g=[Drawing.Graphics]::FromImage($b); $g.CopyFromScreen($r.L,$r.T,0,0,$b.Size); $g.Dispose(); $b.Save("$Salida\dock-$Tag.png"); $b.Dispose()
 if($Corta){ return }
 $tiene=-not $SinInicio
 if($tiene){ Abre-Inicio $Veces "tras el menú de inicio x$Veces" } else { Di "esta versión no tiene menú de inicio" }
 $ok=0; for($i=0;$i -lt $Veces;$i++){ Clic $Sep $true; Env $dock 0x8009 0 0; Pausa 1300; $pn=[U]::Busca($q.Id,'LiquidShellPanel'); if([U]::IsWindowVisible($pn)){ $ok++; Cierra $pn }; Pausa 700 }; Di "Configuración abierta $ok de $Veces"; Pausa 15000; Foto "tras Configuración x$Veces"
 if($tiene -and $Reloj){ $ok=0; for($i=0;$i -lt $Veces;$i++){ Clic $Reloj $false; Pausa 1300; $pn=[U]::Busca($q.Id,'LiquidShellPanel'); if([U]::IsWindowVisible($pn)){ $ok++; Cierra $pn }; Pausa 700 }; Di "calendario abierto $ok de $Veces"; Pausa 15000; Foto "tras el calendario x$Veces" }
 if($Paneles){ Pausa (1000*$Reposo); Foto "tras $Reposo s de reposo"; return }
 if(-not $Iconos.Count){ Di "sin -Iconos: no se mide el ratón ni el clic derecho" }
 $xs=$Iconos; $vp=0; $tp=0
 if($xs.Count){ for($i=0;$i -lt 2*$Veces;$i++){ foreach($x in $xs){ Mover ($r.L+$x) ($r.B-27); Pausa 650; if([U]::Ver($q.Id,'LiquidShellPreview')){$vp++}; if([U]::Ver($q.Id,'LiquidShellTip')){$tp++} } }; Di "pasadas del ratón: vistas previas vistas $vp, rótulos $tp"; Mover $aparte.X $aparte.Y; Pausa 15000; Foto "tras el ratón por el dock x$(2*$Veces)"
 $ok=0; for($i=0;$i -lt $Veces;$i++){ $x=$xs[$i % [Math]::Min(5,$xs.Count)]; Clic $x $true; Pausa 1100; $mn=[U]::Busca($q.Id,'LiquidShellMenu'); if([U]::IsWindowVisible($mn)){ $ok++; Cierra $mn }; Pausa 600 }; Di "menú de clic derecho abierto $ok de $Veces"; Mover $aparte.X $aparte.Y; Pausa 15000; Foto "tras el clic derecho x$Veces" }
 $z=Get-Process -Id $q.Id; $c0=$z.TotalProcessorTime; $h0=Get-Date; Pausa (1000*$Reposo); $z.Refresh(); Di "CPU en reposo: $([math]::Round(100*($z.TotalProcessorTime-$c0).TotalSeconds/((Get-Date)-$h0).TotalSeconds,2)) % de un núcleo"; Foto "tras $([int]($Reposo/60)) min de reposo"
 if($Extra -and $tiene){ Abre-Inicio $Extra "tras otras $Extra aperturas de Inicio" }
}catch{ Di "CORTADO: $($_.Exception.Message)" }
finally{
 if($script:pid2){ $dk=[U]::Busca($script:pid2,'LiquidShellDock'); if($dk -ne [IntPtr]::Zero){ Env $dk 0x10 0 0 }; Start-Sleep 5; $v=Get-Process -Id $script:pid2 -ErrorAction SilentlyContinue; Di "cerrado: $(-not $v)"; if($v){ Stop-Process -Id $script:pid2 -Force } }
 [void][U]::SetCursorPos($raton.X,$raton.Y); [void][U]::SetThreadExecutionState(0x80000000L)
 # avisa si cambiaron los ajustes (los límites de Claude se actualizan solos: no cuentan)
 foreach($f in Get-ChildItem $cfg -File -ErrorAction SilentlyContinue){ $h=$huellas[$f.Name]; if(-not $h){ Di "AJUSTES: archivo nuevo $($f.Name)" } elseif($f.Name -ne 'ultimos_limites.json' -and (Get-FileHash $f.FullName).Hash -ne $h){ Di "AJUSTES: cambió $($f.Name)" } }
 Di "FIN $Tag (entradas reales: $script:dedo)"
}
