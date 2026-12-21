# Copies the built exe to %LOCALAPPDATA%\Programs\BVM (a stable path for "Start with Windows") and starts it.
param([string]$Exe = (Join-Path $PSScriptRoot 'target\release\bvm.exe'))
$ErrorActionPreference = 'Stop'
if (-not (Test-Path $Exe)) { throw "Build first: $Exe not found" }
$dest = Join-Path $env:LOCALAPPDATA 'Programs\BVM'
New-Item -ItemType Directory -Force $dest | Out-Null
# "sam" is BVM's old name; stop it too so the two never run side by side.
$running = Get-Process bvm, sam -ErrorAction SilentlyContinue
$running | Stop-Process
# Windows keeps the exe locked until the process has fully exited.
$running | Wait-Process -Timeout 10 -ErrorAction SilentlyContinue
# The exe can stay locked for a moment after the process exits (virus scanners), so retry.
for ($try = 1; ; $try++) {
    try { Copy-Item $Exe (Join-Path $dest 'bvm.exe') -Force; break }
    catch [System.IO.IOException] { if ($try -ge 20) { throw }; Start-Sleep -Milliseconds 500 }
}
Start-Process (Join-Path $dest 'bvm.exe')
"Installed and started: $dest\bvm.exe"
