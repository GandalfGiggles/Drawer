# Opens Drawer, takes a picture of its window only, and closes it again.
#   picture.ps1 picture.png
param([Parameter(Mandatory)][string]$File, [int]$Seconds = 4, [string[]]$Options = @())

$ErrorActionPreference = 'Stop'
$drawerRoot = Split-Path (Split-Path $PSScriptRoot)

Add-Type -AssemblyName System.Drawing
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class DrawerWindow {
    [StructLayout(LayoutKind.Sequential)] public struct Rect { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(IntPtr value);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr window, out Rect rect);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr window, IntPtr to, uint flags);
    [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr window, uint message, IntPtr a, IntPtr b);
}
'@
[void][DrawerWindow]::SetProcessDpiAwarenessContext([IntPtr](-4))   # Real pixels on every screen.

$start = @{ FilePath = (Join-Path $drawerRoot 'app\Drawer.exe'); PassThru = $true }
if ($Options) { $start.ArgumentList = $Options }
$drawer = Start-Process @start
try {
    Start-Sleep -Seconds $Seconds
    $drawer.Refresh()
    if ($drawer.HasExited) { throw "Drawer closed by itself, exit code $($drawer.ExitCode)" }
    $window = $drawer.MainWindowHandle
    if ($window -eq [IntPtr]::Zero) { throw 'Drawer runs, but has no window' }
    $rect = New-Object DrawerWindow+Rect
    [void][DrawerWindow]::GetWindowRect($window, [ref]$rect)
    $picture = New-Object Drawing.Bitmap ($rect.Right - $rect.Left), ($rect.Bottom - $rect.Top)
    $canvas = [Drawing.Graphics]::FromImage($picture)
    $to = $canvas.GetHdc()
    $worked = [DrawerWindow]::PrintWindow($window, $to, 2)   # 2: also what the graphics chip drew.
    $canvas.ReleaseHdc($to)
    $canvas.Dispose()
    if (-not $worked) { throw 'Windows gave no picture of the window' }
    $picture.Save($File, [Drawing.Imaging.ImageFormat]::Png)
    Write-Output ('{0}: {1}x{2}, "{3}"' -f $File, $picture.Width, $picture.Height, $drawer.MainWindowTitle)
    $picture.Dispose()
    [void][DrawerWindow]::PostMessage($window, 0x10, [IntPtr]::Zero, [IntPtr]::Zero)   # WM_CLOSE
    if (-not $drawer.WaitForExit(5000)) { throw 'Drawer did not close when asked' }
    Write-Output "Closed by itself when asked, exit code $($drawer.ExitCode)"
}
finally {
    if (-not $drawer.HasExited) { $drawer.Kill() }
}
