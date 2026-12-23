# What the other scripts share: the session's settings, waiting for memory, and calling cargo.
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'env.ps1')

function Get-FreeGB { (Get-CimInstance Win32_OperatingSystem).FreePhysicalMemory / 1MB }

# Other work runs on this PC too, so a build starts only when enough memory is free.
function Wait-Memory([double]$FreeGB = 2, [int]$WaitMinutes = 5) {
    $until = (Get-Date).AddMinutes($WaitMinutes)
    while ((Get-FreeGB) -lt $FreeGB) {
        if ((Get-Date) -ge $until) {
            Write-Output ('Not built: only {0:N1} GB of memory is free, {1} GB is needed.' -f (Get-FreeGB), $FreeGB)
            exit 2
        }
        Start-Sleep -Seconds 5
    }
    Write-Output ('Free memory: {0:N1} GB' -f (Get-FreeGB))
}

function Invoke-Cargo {
    # cmd joins the two outputs. PowerShell 5.1 would take progress messages for errors.
    cmd /c "cargo $args 2>&1"
    if ($LASTEXITCODE -ne 0) { Write-Output "Failed: cargo $args"; exit 1 }
}

# Below normal, so the PC stays usable. Programs that are started from here get the same.
(Get-Process -Id $PID).PriorityClass = 'BelowNormal'
