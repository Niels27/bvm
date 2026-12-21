# Copies the built exe to %LOCALAPPDATA%\Programs\SAM (a stable path for "Start with Windows") and starts it.
param([string]$Exe = (Join-Path $PSScriptRoot 'target\release\sam.exe'))
$ErrorActionPreference = 'Stop'
if (-not (Test-Path $Exe)) { throw "Build first: $Exe not found" }
$dest = Join-Path $env:LOCALAPPDATA 'Programs\SAM'
New-Item -ItemType Directory -Force $dest | Out-Null
# "earshot" is SAM's old name; stop it too so the two never run side by side.
$running = Get-Process sam, earshot -ErrorAction SilentlyContinue
$running | Stop-Process
# Windows keeps the exe locked until the process has fully exited.
$running | Wait-Process -Timeout 10 -ErrorAction SilentlyContinue
Copy-Item $Exe (Join-Path $dest 'sam.exe') -Force
Start-Process (Join-Path $dest 'sam.exe')
"Installed and started: $dest\sam.exe"
