# Registra Vidrio para que arranque al iniciar sesión con permisos de administrador
# (sin aviso de UAC en cada inicio). Hay que ejecutarlo una vez como administrador.
#   powershell -ExecutionPolicy Bypass -File tools\instalar-inicio.ps1
# Para quitarlo:
#   Unregister-ScheduledTask -TaskName Vidrio -TaskPath '\Vidrio\' -Confirm:$false

$ErrorActionPreference = 'Stop'
$exe = (Resolve-Path (Join-Path $PSScriptRoot '..\dist\vidrio.exe')).Path
$user = "$env:USERDOMAIN\$env:USERNAME"

$action = New-ScheduledTaskAction -Execute $exe
$trigger = New-ScheduledTaskTrigger -AtLogOn -User $user
$principal = New-ScheduledTaskPrincipal -UserId $user -LogonType Interactive -RunLevel Highest
$settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries `
    -ExecutionTimeLimit ([TimeSpan]::Zero) -MultipleInstances IgnoreNew

Register-ScheduledTask -TaskName 'Vidrio' -TaskPath '\Vidrio\' -Action $action -Trigger $trigger `
    -Principal $principal -Settings $settings -Force | Out-Null
Start-ScheduledTask -TaskName 'Vidrio' -TaskPath '\Vidrio\'
"Tarea 'Vidrio' registrada para $user -> $exe" | Out-File -Encoding utf8 (Join-Path $PSScriptRoot 'instalar-inicio.log')
