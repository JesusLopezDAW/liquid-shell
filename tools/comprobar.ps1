Get-ChildItem (Join-Path $env:LOCALAPPDATA 'Programs\liquid-shell') -Recurse -Name -ErrorAction SilentlyContinue
Get-ScheduledTask -TaskPath '\liquid-shell\', '\Vidrio\' -ErrorAction SilentlyContinue | Format-Table TaskPath, TaskName, State
Get-Process liquid-shell, vidrio, pythonw -ErrorAction SilentlyContinue | Format-Table Id, ProcessName, Path
Get-ChildItem (Join-Path $env:APPDATA 'liquid-shell') -Name -ErrorAction SilentlyContinue
