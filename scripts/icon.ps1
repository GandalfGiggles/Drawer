# Draws the icon of Drawer, the letters "Dih", in every size that Windows asks for.
# The letters are drawn from circles and lines, so no font and no licence is needed.
#   icon.ps1                      writes crates\app\icon.ico
#   icon.ps1 -Look picture.png    also shows all sizes in one picture
param([string]$Look)

$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
$file = Join-Path (Split-Path $PSScriptRoot) 'crates\app\icon.ico'
$paper = [Drawing.Color]::FromArgb(250, 248, 243)
$ink = [Drawing.Color]::FromArgb(24, 24, 28)
$line = [Drawing.Color]::FromArgb(120, 118, 114)

# All in whole pixels, or small letters get blurred: how thick lines are, how wide D and h are,
# the space between letters, how high capitals and small letters are.
$sizes = @(
    @(16, 2, 5, 5, 1, 9, 6), @(20, 2, 7, 6, 1, 11, 8), @(24, 2, 8, 7, 2, 13, 9), @(32, 3, 11, 10, 2, 17, 12),
    @(40, 4, 14, 12, 2, 21, 15), @(48, 5, 17, 14, 3, 25, 17), @(64, 7, 22, 19, 4, 33, 23),
    @(128, 14, 44, 38, 7, 66, 46), @(256, 28, 88, 76, 14, 132, 92)
)

# A wide arch that is open below, or a bowl that is open to the left.
function Add-Round($path, [double]$x, [double]$y, [double]$wide, [double]$high, [double]$thick, [switch]$Arch) {
    $inside = New-Object Drawing.Drawing2D.GraphicsPath
    if ($Arch) {
        $path.AddArc($x, $y, $wide, $wide, 180, 180)
        $path.AddLine($x + $wide, $y + $high, $x, $y + $high)
        $path.CloseFigure()
        $hole = $wide - 2 * $thick
        $path.AddArc($x + $thick, $y + $thick, $hole, $hole, 180, 180)
        $path.AddLine($x + $wide - $thick, $y + $high, $x + $thick, $y + $high)
        $path.CloseFigure()
    } else {
        $round = [Math]::Min($high, 2 * ($wide - $thick))
        $path.AddArc($x + $wide - $round, $y, $round, $high, -90, 180)
        $path.AddLine($x, $y + $high, $x, $y)
        $path.CloseFigure()
        $hole = $round - 2 * $thick
        $path.AddArc($x + $wide - $thick - $hole, $y + $thick, $hole, $high - 2 * $thick, -90, 180)
        $path.AddLine($x + $thick, $y + $high - $thick, $x + $thick, $y + $thick)
        $path.CloseFigure()
    }
}

function New-Picture($about) {
    $side, $thick, $wideD, $wideH, $gap, $capital, $small = $about
    $picture = New-Object Drawing.Bitmap $side, $side
    $to = [Drawing.Graphics]::FromImage($picture)
    $to.SmoothingMode = 'AntiAlias'
    $to.PixelOffsetMode = 'Half'
    # A sheet of paper with round corners and a thin line around it.
    $round = [Math]::Round($side * 0.36)
    $sheet = New-Object Drawing.Drawing2D.GraphicsPath
    foreach ($corner in @(0, 0, 180), @(1, 0, 270), @(1, 1, 0), @(0, 1, 90)) {
        $sheet.AddArc($corner[0] * ($side - $round), $corner[1] * ($side - $round), $round, $round, $corner[2], 90)
    }
    $sheet.CloseFigure()
    $to.FillPath((New-Object Drawing.SolidBrush $line), $sheet)
    $edge = [Math]::Max(0.5, $side / 64)
    $inner = New-Object Drawing.Drawing2D.Matrix
    $inner.Translate($edge, $edge)
    $inner.Scale(($side - 2 * $edge) / $side, ($side - 2 * $edge) / $side)
    $sheet.Transform($inner)
    $to.FillPath((New-Object Drawing.SolidBrush $paper), $sheet)

    $left = [Math]::Floor(($side - ($wideD + $wideH + $thick + 2 * $gap)) / 2)
    $top = [Math]::Floor(($side - $capital) / 2)
    $bottom = $top + $capital
    $fill = New-Object Drawing.SolidBrush $ink
    $letters = New-Object Drawing.Drawing2D.GraphicsPath 'Alternate'
    Add-Round $letters $left $top $wideD $capital $thick
    $to.FillPath($fill, $letters)
    $left += $wideD + $gap
    $to.FillRectangle($fill, $left, $bottom - $small, $thick, $small)
    if ($side -lt 48) { $to.FillRectangle($fill, $left, $top, $thick, $thick) }
    else { $to.FillEllipse($fill, [single]($left - $thick * 0.08), [single]$top, [single]($thick * 1.16), [single]($thick * 1.16)) }
    $left += $thick + $gap
    $letters = New-Object Drawing.Drawing2D.GraphicsPath 'Alternate'
    Add-Round $letters $left ($bottom - $small) $wideH $small $thick -Arch
    $to.FillPath($fill, $letters)
    $to.FillRectangle($fill, $left, $top, $thick, $capital)
    $to.Dispose()
    $picture
}

$pictures = foreach ($about in $sizes) { New-Picture $about }
$packed = foreach ($picture in $pictures) {
    $stream = New-Object IO.MemoryStream
    $picture.Save($stream, [Drawing.Imaging.ImageFormat]::Png)
    , $stream.ToArray()
}
$out = New-Object IO.MemoryStream
$writer = New-Object IO.BinaryWriter $out
foreach ($number in 0, 1, $pictures.Count) { $writer.Write([uint16]$number) }
$place = 6 + 16 * $pictures.Count
for ($i = 0; $i -lt $pictures.Count; $i++) {
    $side = [byte]($pictures[$i].Width % 256)
    foreach ($byte in $side, $side, 0, 0) { $writer.Write([byte]$byte) }
    $writer.Write([uint16]1); $writer.Write([uint16]32)
    $writer.Write([uint32]$packed[$i].Length); $writer.Write([uint32]$place)
    $place += $packed[$i].Length
}
foreach ($bytes in $packed) { $writer.Write([byte[]]$bytes) }
[IO.File]::WriteAllBytes($file, $out.ToArray())
Write-Output "Wrote $file"

if ($Look) {
    # As they are on a dark and on a light taskbar, then the small ones much bigger.
    $sheet = New-Object Drawing.Bitmap 1000, 720
    $to = [Drawing.Graphics]::FromImage($sheet)
    $to.Clear([Drawing.Color]::FromArgb(32, 32, 34))
    $to.FillRectangle((New-Object Drawing.SolidBrush ([Drawing.Color]::FromArgb(238, 238, 240))), 0, 280, 1000, 280)
    foreach ($row in 0, 280) {
        $x = 10
        foreach ($picture in $pictures) { $to.DrawImage($picture, $x, $row + 10, $picture.Width, $picture.Height); $x += $picture.Width + 14 }
    }
    $to.InterpolationMode = 'NearestNeighbor'; $to.PixelOffsetMode = 'Half'
    $x = 10
    foreach ($picture in $pictures[0..4]) { $to.DrawImage($picture, $x, 566, 144, 144); $x += 160 }
    $sheet.Save($Look)
}
