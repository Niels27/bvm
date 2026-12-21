# Copies the built exe to %LOCALAPPDATA%\Programs\Earshot (a stable path for "Start with Windows") and starts it.
param([string]$Exe = (Join-Path $PSScriptRoot 'target\release\earshot.exe'))

if (-not (Test-Path $Exe)) { throw "Build first (cargo build --release); $Exe not found." }
$dest = Join-Path $env:LOCALAPPDATA 'Programs\Earshot'
New-Item -ItemType Directory -Force $dest | Out-Null
Get-Process earshot -ErrorAction SilentlyContinue | Stop-Process
Start-Sleep -Milliseconds 500
Copy-Item $Exe $dest -Force
Start-Process (Join-Path $dest 'earshot.exe')
"Installed and started: $dest\earshot.exe"
