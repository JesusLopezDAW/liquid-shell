# Dos ventanas de una misma app, para que el dock enseñe vistas previas. Se cierra sola.
# Versión adaptada: comprobada solo la sintaxis, sin probar en marcha.
param([int]$Minutos=120)
Add-Type -AssemblyName System.Windows.Forms
$f=1..2 | % { $w=New-Object Windows.Forms.Form; $w.Text="Prueba $_"; $w.Width=420; $w.Height=260; $w.StartPosition='Manual'; $w.Left=100+460*$_; $w.Top=150; $w.Show(); $w.Hide(); $w.Show(); $w }
$t=New-Object Windows.Forms.Timer; $t.Interval=60000*$Minutos; $t.add_Tick({ [Windows.Forms.Application]::Exit() }); $t.Start()
[Windows.Forms.Application]::Run()
