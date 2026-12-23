# Lets Drawer draw by itself without a window, and measures. Takes about a minute.
#   speed.ps1             with 4 cores
#   speed.ps1 -Fps 0      as many pictures as possible, to see how much room is left
#   speed.ps1 -Kind soft   another brush: ink, soft, textured or pencil
#   speed.ps1 -Kind own -Own file.brush   one that somebody made. Without -Own a new one
#   speed.ps1 -Weaker     with 2 cores and 2 painting threads, to see what a weaker PC would do
#   speed.ps1 -Layers 20    with so many layers, all of them full
#   speed.ps1 -Move       moves the layer instead of drawing on it
#   speed.ps1 -Adjust     changes brightness and colors of the layer all the time
# Other programs that are busy make the numbers worse.
param([int[]]$Brushes = @(10, 50, 200, 500, 1000), [string]$Picture = '3840x2160',
      [string]$Canvas = '4000x4000', [int]$Seconds = 4, [int]$Fps = 180, [switch]$Weaker,
      [ValidateSet('ink', 'soft', 'textured', 'pencil', 'own')][string]$Kind = 'ink',
      [string]$Own, [string]$Program, [int]$Layers = 1, [switch]$Move, [switch]$Adjust)

$ErrorActionPreference = 'Stop'
$drawerRoot = Split-Path (Split-Path $PSScriptRoot)
# Not the one in Drawer\app: somebody could be drawing in it.
if (-not $Program) { $Program = Join-Path $drawerRoot 'build\gnu\release\Drawer.exe' }
$report = Join-Path ([IO.Path]::GetTempPath()) "drawer-speed-$PID.txt"
$busy = (Get-CimInstance Win32_Processor | Measure-Object LoadPercentage -Average).Average
Write-Output ('Brush: ' + $(if ($Move) { 'none, a layer is moved' } elseif ($Adjust) { 'none, colors are changed' } else { $Kind }) + ', layers: ' + $Layers)
Write-Output ('Canvas {0}, picture {1}, {2} fps wanted, processor already {3:N0}% busy, {4}' -f $Canvas, $Picture, $Fps, $busy, $(if ($Weaker) { '2 cores' } else { '4 cores' }))
Write-Output 'brush | fps | 99% gap | slowest | brush avg/99%/slowest | picture avg/99%/slowest | hand to picture avg/99%/slowest | finished on the graphics chip avg/99%/slowest'
foreach ($brush in $Brushes) {
    $words = '--no-window', $Picture, '--speed-test', "`"$report`"", '--seconds', $Seconds, '--brush', $brush, '--canvas', $Canvas, '--kind', $Kind, '--layers', $Layers
    if ($Move) { $words += '--move' }
    if ($Adjust) { $words += '--adjust' }
    if ($Own) { $words += '--own', "`"$Own`"" }
    if ($Fps) { $words += '--fps', $Fps } else { $words += '--unlimited' }
    if ($Weaker) { $words += '--threads', 2 }
    $drawer = Start-Process $program -ArgumentList $words -PassThru -WindowStyle Hidden
    $null = $drawer.Handle
    # Two threads for each core, so this is 4 or 2 cores and never more.
    $drawer.ProcessorAffinity = [IntPtr]$(if ($Weaker) { 0x0f } else { 0xff })
    if (-not $drawer.WaitForExit(($Seconds + 20) * 1000)) { $drawer.Kill(); throw "Stuck with brush $brush" }
    if ($drawer.ExitCode -ne 0) { throw "Failed with brush $brush" }
    $lines = @{}
    Get-Content $report | ForEach-Object { $name, $value = $_ -split ': ', 2; $lines[$name] = $value -replace ' ms$' }
    $times = ' average / 99% / slowest'
    Write-Output (('{0,5} | {1,5} | {2,5} | {3,5} | {4} | {5} | {6} | {7}' -f $brush, $lines['fps'], $lines['between frames, 99%'], $lines['between frames, slowest'],
        $lines["brush,$times"], $lines["picture,$times"], $lines["lag,$times"], $lines["graphics chip done after,$times"]))
    $about = $lines['graphics']
}
Write-Output "Graphics: $about"
Remove-Item $report
