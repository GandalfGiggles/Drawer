# Opens Drawer in a real window, but only if nobody has used this PC for 5 minutes, and closes it
# at once when somebody comes back. It never moves the mouse and presses no keys.
#   picture.ps1 -File picture.png                     take a picture of its window only
#   picture.ps1 -Options '--speed-test','report.txt'  let Drawer measure itself
# Exit code 3: somebody is using the PC, so nothing was opened or it was closed again.
param([string]$File, [int]$Seconds = 4, [string[]]$Options = @(), [int]$AwayMinutes = 5)

$ErrorActionPreference = 'Stop'
$drawerRoot = Split-Path (Split-Path $PSScriptRoot)

Add-Type -AssemblyName System.Drawing
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class DrawerWindow {
    [StructLayout(LayoutKind.Sequential)] public struct Rect { public int Left, Top, Right, Bottom; }
    [StructLayout(LayoutKind.Sequential)] public struct LastInput { public uint Size, Time; }
    [DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(IntPtr value);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr window, out Rect rect);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr window, IntPtr to, uint flags);
    [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr window, uint message, IntPtr a, IntPtr b);
    [DllImport("user32.dll")] static extern bool GetLastInputInfo(ref LastInput info);
    // Since somebody last touched the mouse or the keyboard.
    public static double AwaySeconds() {
        var info = new LastInput { Size = 8 };
        if (!GetLastInputInfo(ref info)) return 0;
        return unchecked((uint)Environment.TickCount - info.Time) / 1000.0;
    }
}
'@
[void][DrawerWindow]::SetProcessDpiAwarenessContext([IntPtr](-4))   # Real pixels on every screen.

$away = [DrawerWindow]::AwaySeconds()
if ($away -lt $AwayMinutes * 60) {
    Write-Output ('Not opened: somebody used this PC {0:N0} seconds ago.' -f $away)
    exit 3
}

# Waits, and leaves as soon as somebody is back.
function Wait-Quietly([scriptblock]$Until, [double]$Most) {
    $end = (Get-Date).AddSeconds($Most)
    while ((Get-Date) -lt $end -and -not (& $Until)) {
        if ([DrawerWindow]::AwaySeconds() -lt $AwayMinutes * 60) {
            if (-not $drawer.HasExited) { $drawer.Kill() }
            Write-Output 'Closed at once: somebody is back at the PC.'
            exit 3
        }
        Start-Sleep -Milliseconds 50
    }
}

$start = @{ FilePath = (Join-Path $drawerRoot 'app\Drawer.exe'); PassThru = $true }
if ($Options) { $start.ArgumentList = $Options }
$drawer = Start-Process @start
$null = $drawer.Handle   # Otherwise PowerShell forgets the exit code.
try {
    if (-not $File) {
        Wait-Quietly { $drawer.HasExited } 90
        if (-not $drawer.HasExited) { throw 'Drawer did not finish' }
        Write-Output "Drawer finished, exit code $($drawer.ExitCode)"
        exit $drawer.ExitCode
    }
    Wait-Quietly { $drawer.HasExited } $Seconds
    $drawer.Refresh()
    if ($drawer.HasExited) { throw "Drawer closed by itself, exit code $($drawer.ExitCode)" }
    $before = $drawer.TotalProcessorTime
    Wait-Quietly { $drawer.HasExited } 3
    $drawer.Refresh()
    Write-Output ('Resting: {0:N1}% of one core, {1:N0} MB' -f (($drawer.TotalProcessorTime - $before).TotalSeconds / 3 * 100), ($drawer.WorkingSet64 / 1MB))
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
    Wait-Quietly { $drawer.HasExited } 5
    if (-not $drawer.HasExited) { throw 'Drawer did not close when asked' }
    Write-Output "Closed by itself when asked, exit code $($drawer.ExitCode)"
}
finally {
    if (-not $drawer.HasExited) { $drawer.Kill() }
}
