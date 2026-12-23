# Repeats the trial of stage 1: brush marks on the processor against on the graphics chip.
# Opens no window and takes about a minute.
#   trial.ps1                          with the graphics chip that Windows suggests
#   trial.ps1 --software --frames 60   as on a PC without any graphics chip
. (Join-Path $PSScriptRoot 'build-tools.ps1')
Push-Location (Join-Path $drawerRoot 'code')
try {
    Wait-Memory
    Invoke-Cargo build --release --locked -p marks
    & (Join-Path $env:CARGO_TARGET_DIR 'release\marks.exe') $args
}
finally { Pop-Location }
