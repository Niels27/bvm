param([string]$Out, [string]$PreviewDir)
# Draws the Earshot slider-stack logo at every icon size and writes a PNG-compressed .ico.
Add-Type -AssemblyName System.Drawing
$sizes = 16, 20, 24, 32, 40, 48, 64, 128, 256
$pngs = @()
foreach ($n in $sizes) {
    $bmp = New-Object System.Drawing.Bitmap $n, $n
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.SmoothingMode = 'AntiAlias'; $g.PixelOffsetMode = 'HighQuality'
    $k = $n / 96.0
    # Small sizes get a full-bleed tile and thicker bars so they stay readable.
    $pad = if ($n -le 24) { 0 } else { 2 * $k }
    $r = 22 * $k; $d = 2 * $r; $x0 = $pad; $x1 = $n - $pad
    $path = New-Object System.Drawing.Drawing2D.GraphicsPath
    $path.AddArc($x0, $x0, $d, $d, 180, 90); $path.AddArc($x1 - $d, $x0, $d, $d, 270, 90)
    $path.AddArc($x1 - $d, $x1 - $d, $d, $d, 0, 90); $path.AddArc($x0, $x1 - $d, $d, $d, 90, 90); $path.CloseFigure()
    $g.FillPath((New-Object System.Drawing.SolidBrush ([System.Drawing.Color]::FromArgb(28, 28, 32))), $path)
    $w = [math]::Max(7 * $k, $(if ($n -le 24) { 2.2 } else { 1.5 }))
    $penFor = { param($c) $p = New-Object System.Drawing.Pen $c, $w; $p.StartCap = 'Round'; $p.EndCap = 'Round'; $p }
    $track = & $penFor ([System.Drawing.Color]::FromArgb(58, 58, 68))
    $fill = & $penFor ([System.Drawing.Color]::FromArgb(63, 169, 245))
    $white = New-Object System.Drawing.SolidBrush ([System.Drawing.Color]::White)
    foreach ($bar in @(@(32, 44), @(48, 64), @(64, 52))) {
        $y = $bar[0] * $k; $hx = $bar[1] * $k
        $g.DrawLine($track, 24 * $k, $y, 72 * $k, $y)
        $g.DrawLine($fill, 24 * $k, $y, $hx, $y)
        $hw = [math]::Max(5 * $k, 1.2); $hh = [math]::Max(16 * $k, $w + 2)
        $g.FillRectangle($white, $hx - $hw / 2, $y - $hh / 2, $hw, $hh)
    }
    $g.Dispose()
    $ms = New-Object System.IO.MemoryStream
    $bmp.Save($ms, [System.Drawing.Imaging.ImageFormat]::Png)
    if ($PreviewDir) { $bmp.Save((Join-Path $PreviewDir "icon_$n.png")) }
    $bmp.Dispose()
    $pngs += , @($n, $ms.ToArray())
}
$fs = [System.IO.File]::Create($Out); $bw = New-Object System.IO.BinaryWriter $fs
$bw.Write([uint16]0); $bw.Write([uint16]1); $bw.Write([uint16]$pngs.Count)
$offset = 6 + 16 * $pngs.Count
foreach ($e in $pngs) {
    $n = $e[0]; $b = if ($n -ge 256) { 0 } else { $n }
    $bw.Write([byte]$b); $bw.Write([byte]$b); $bw.Write([byte]0); $bw.Write([byte]0)
    $bw.Write([uint16]1); $bw.Write([uint16]32); $bw.Write([uint32]$e[1].Length); $bw.Write([uint32]$offset)
    $offset += $e[1].Length
}
foreach ($e in $pngs) { $bw.Write($e[1]) }
$bw.Close()
"wrote $Out ($((Get-Item $Out).Length) bytes, $($pngs.Count) sizes)"
