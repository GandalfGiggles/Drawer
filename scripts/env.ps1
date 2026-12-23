# Points this PowerShell session at the Rust inside Drawer\tools.
# Run it first in every session:  . H:\Hardikc\Drawer\code\scripts\env.ps1
# Nothing permanent is changed in Windows.

# 'gnu' or 'msvc'. Change it to 'msvc' once the Microsoft C++ Build Tools are installed.
# Nothing in the code depends on which one it is.
$drawerCompiler = 'gnu'

$drawerRoot = Split-Path (Split-Path $PSScriptRoot)   # H:\Hardikc\Drawer

$env:RUSTUP_HOME = Join-Path $drawerRoot 'tools\rustup'
$env:CARGO_HOME = Join-Path $drawerRoot 'tools\cargo'
$env:RUSTUP_TOOLCHAIN = "1.100.1-x86_64-pc-windows-$drawerCompiler"
# One folder for each, so that changing over never mixes their files.
$env:CARGO_TARGET_DIR = Join-Path $drawerRoot "build\$drawerCompiler"

$cargoBin = Join-Path $env:CARGO_HOME 'bin'
if (($env:Path -split ';') -notcontains $cargoBin) {
    $env:Path = "$cargoBin;$env:Path"
}

# The C compiler of MSYS2, only used and never changed. Last, so its other programs hide nothing.
$gnuBin = 'C:\msys64\ucrt64\bin'
if ($drawerCompiler -eq 'gnu' -and ($env:Path -split ';') -notcontains $gnuBin) {
    $env:Path = "$env:Path;$gnuBin"
}

# Windows names another C compiler here for other projects. Drawer looks for the right one itself.
foreach ($name in 'CC', 'CXX', 'AR') { Remove-Item "Env:$name" -ErrorAction Ignore }
