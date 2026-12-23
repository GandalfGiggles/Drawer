# Builds Drawer and puts it in Drawer\app.
#   build.ps1          build the optimised app
#   build.ps1 -Check   check the style, look for mistakes and run the tests first
#   build.ps1 -Run     open it afterwards
# Waits until enough memory is free, because other work runs on this PC too.
param([switch]$Check, [switch]$Run, [double]$FreeGB = 2, [int]$WaitMinutes = 5)

$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'env.ps1')

function Get-FreeGB { (Get-CimInstance Win32_OperatingSystem).FreePhysicalMemory / 1MB }

function Wait-Memory {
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

$drawerRoot = Split-Path (Split-Path $PSScriptRoot)
Push-Location (Join-Path $drawerRoot 'code')
try {
    if ($Check) {
        Invoke-Cargo fmt --all --check
        Wait-Memory
        Invoke-Cargo clippy --release --workspace --all-targets --locked '--' -D warnings
        Wait-Memory
        Invoke-Cargo test --release --workspace --locked
    }
    Wait-Memory
    Invoke-Cargo build --release --locked
    $app = Join-Path $drawerRoot 'app\Drawer.exe'
    Copy-Item (Join-Path $env:CARGO_TARGET_DIR 'release\Drawer.exe') $app -Force
    Write-Output ('Built {0} ({1:N1} MB)' -f $app, ((Get-Item $app).Length / 1MB))
    if ($Run) { Start-Process $app }
}
finally { Pop-Location }
