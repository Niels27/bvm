param([string]$Out, [string]$PreviewDir, [switch]$Tray, [switch]$Switch)
# Draws the SAM slider-stack logo at every icon size and writes a PNG-compressed .ico.
# -Tray draws the tray variant: no tile and bars edge to edge, so it is as big as other tray icons.
# -Switch draws the device-switcher tray icon: two opposing arrows.
Add-Type -AssemblyName System.Drawing
$sizes = if ($Tray -or $Switch) { 16, 20, 24, 32, 40, 48 } else { 16, 20, 24, 32, 40, 48, 64, 128, 256 }
$pngs = @()
foreach ($n in $sizes) {
    $bmp = New-Object System.Drawing.Bitmap $n, $n
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.SmoothingMode = 'AntiAlias'; $g.PixelOffsetMode = 'HighQuality'
    $k = $n / 96.0
    if ($Switch) {
        $w = [math]::Max(14 * $k, 2.2)
        foreach ($a in @(@(26, 10, 66, [System.Drawing.Color]::FromArgb(63, 169, 245)), @(70, 86, 30, [System.Drawing.Color]::White))) {
            $y = $a[0] * $k; $from = $a[1] * $k; $to = $a[2] * $k; $dir = [math]::Sign($to - $from)
            $pen = New-Object System.Drawing.Pen $a[3], $w; $pen.StartCap = 'Round'
            $g.DrawLine($pen, $from, $y, $to, $y)
            $head = 21 * $k
            $pts = [System.Drawing.PointF[]]@((New-Object System.Drawing.PointF ($to + $dir * $head), $y), (New-Object System.Drawing.PointF $to, ($y - $head)), (New-Object System.Drawing.PointF $to, ($y + $head)))
            $g.FillPolygon((New-Object System.Drawing.SolidBrush $a[3]), $pts)
        }
    } else {
    # Small sizes get a full-bleed tile and thicker bars so they stay readable.
    $pad = if ($n -le 24) { 0 } else { 2 * $k }
    $r = 22 * $k; $d = 2 * $r; $x0 = $pad; $x1 = $n - $pad
    $path = New-Object System.Drawing.Drawing2D.GraphicsPath
    $path.AddArc($x0, $x0, $d, $d, 180, 90); $path.AddArc($x1 - $d, $x0, $d, $d, 270, 90)
    $path.AddArc($x1 - $d, $x1 - $d, $d, $d, 0, 90); $path.AddArc($x0, $x1 - $d, $d, $d, 90, 90); $path.CloseFigure()
    if (-not $Tray) { $g.FillPath((New-Object System.Drawing.SolidBrush ([System.Drawing.Color]::FromArgb(28, 28, 32))), $path) }
    # [track start, track end, bar thickness, handle width, handle height, track colour] in 96-unit space
    $geo = if ($Tray) { @(12, 84, 12.6, 8.1, 27,[System.Drawing.Color]::FromArgb(150, 120, 120, 132)) } else { @(24, 72, 7, 5, 16, [System.Drawing.Color]::FromArgb(58, 58, 68)) }
    $bars = if ($Tray) { @(@(22.8, 40.8), @(48, 69.6), @(73.2, 55.2)) } else { @(@(32, 44), @(48, 64), @(64, 52)) }
    $w = [math]::Max($geo[2] * $k, $(if ($n -le 24) { 2.2 } else { 1.5 }))
    $penFor = { param($c) $p = New-Object System.Drawing.Pen $c, $w; $p.StartCap = 'Round'; $p.EndCap = 'Round'; $p }
    $track = & $penFor $geo[5]
    $fill = & $penFor ([System.Drawing.Color]::FromArgb(63, 169, 245))
    $white = New-Object System.Drawing.SolidBrush ([System.Drawing.Color]::White)
    foreach ($bar in $bars) {
        $y = $bar[0] * $k; $hx = $bar[1] * $k
        $g.DrawLine($track, $geo[0] * $k, $y, $geo[1] * $k, $y)
        $g.DrawLine($fill, $geo[0] * $k, $y, $hx, $y)
        $hw = [math]::Max($geo[3] * $k, 1.2); $hh = [math]::Max($geo[4] * $k, $w + 2)
        $g.FillRectangle($white, $hx - $hw / 2, $y - $hh / 2, $hw, $hh)
    }
    }
    $g.Dispose()
    $ms = New-Object System.IO.MemoryStream
    $bmp.Save($ms, [System.Drawing.Imaging.ImageFormat]::Png)
    if ($PreviewDir) { $bmp.Save((Join-Path $PreviewDir "$(if ($Switch) { "switch" } elseif ($Tray) { "tray" } else { "icon" })_$n.png")) }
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
