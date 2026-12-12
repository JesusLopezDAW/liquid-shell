Get-ChildItem (Join-Path $env:LOCALAPPDATA 'Programs\liquid-shell') -Recurse -Name -ErrorAction SilentlyContinue
Get-ScheduledTask -TaskPath '\liquid-shell\' | Format-Table TaskName, State
Get-Process liquid-shell, vidrio, pythonw -ErrorAction SilentlyContinue | Format-Table Id, ProcessName
