# Copies the built exe to %LOCALAPPDATA%\Programs\SAM (a stable path for "Start with Windows") and starts it.
param([string]$Exe = (Join-Path $PSScriptRoot 'target\release\sam.exe'))
$ErrorActionPreference = 'Stop'
if (-not (Test-Path $Exe)) { throw "Build first: $Exe not found" }
$dest = Join-Path $env:LOCALAPPDATA 'Programs\SAM'
New-Item -ItemType Directory -Force $dest | Out-Null
# "earshot" is SAM's old name; stop it too so the two never run side by side.
Get-Process sam, earshot -ErrorAction SilentlyContinue | Stop-Process
Start-Sleep -Milliseconds 500
Copy-Item $Exe (Join-Path $dest 'sam.exe') -Force
Start-Process (Join-Path $dest 'sam.exe')
"Installed and started: $dest\sam.exe"
