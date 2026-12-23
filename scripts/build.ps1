# Builds Drawer and puts it in Drawer\app.
#   build.ps1          build the optimised app
#   build.ps1 -Check   check the style, look for mistakes and run the tests first
#   build.ps1 -Run     open it afterwards
param([switch]$Check, [switch]$Run)

. (Join-Path $PSScriptRoot 'build-tools.ps1')

Push-Location (Join-Path $drawerRoot 'code')
try {
    if ($Check) {
        Invoke-Cargo fmt --all --check
        powershell -NoProfile -ExecutionPolicy Bypass -File (Join-Path $PSScriptRoot 'licences.ps1') -Check
        if ($LASTEXITCODE -ne 0) { exit 1 }
        Wait-Memory
        Invoke-Cargo clippy --release --workspace --all-targets --locked '--' -D warnings
        Wait-Memory
        Invoke-Cargo test --release --workspace --locked
    }
    Wait-Memory
    Invoke-Cargo build --release --locked -p app
    $app = Join-Path $drawerRoot 'app\Drawer.exe'
    try { Copy-Item (Join-Path $env:CARGO_TARGET_DIR 'release\Drawer.exe') $app -Force }
    catch [IO.IOException] {
        # Somebody could be drawing in it, so it is never closed from here.
        Write-Output "Built, but not put into $app, because Drawer is open. Close it and run this again."
        exit 4
    }
    Write-Output ('Built {0} ({1:N1} MB)' -f $app, ((Get-Item $app).Length / 1MB))
    if ($Run) { Start-Process $app }
}
finally { Pop-Location }
