# Collects the licences of everything that is inside of Drawer.exe.
#   licences.ps1          writes crates\app\licences.txt, which the app shows under "About"
#   licences.ps1 -Check   only says whether that file is still right
param([switch]$Check)

. (Join-Path $PSScriptRoot 'env.ps1')
$ErrorActionPreference = 'Stop'
$file = Join-Path $drawerRoot 'code\crates\app\licences.txt'
$utf8 = New-Object Text.UTF8Encoding $false

Push-Location (Join-Path $drawerRoot 'code')
try {
    $old = [Console]::OutputEncoding
    [Console]::OutputEncoding = $utf8
    $about = cmd /c 'cargo metadata --format-version 1 --locked --filter-platform x86_64-pc-windows-gnu 2>nul' | ConvertFrom-Json
    [Console]::OutputEncoding = $old
    if (-not $about) { throw 'cargo did not say which libraries there are' }
}
finally { Pop-Location }

$packages = @{}; $about.packages | ForEach-Object { $packages[$_.id] = $_ }
$nodes = @{}; $about.resolve.nodes | ForEach-Object { $nodes[$_.id] = $_ }
# Everything that the app needs, but not what only helps to build it.
$found = @{}
$next = New-Object Collections.Stack
$next.Push(($about.packages | Where-Object { $_.name -eq 'app' -and -not $_.source }).id)
while ($next.Count) {
    $id = $next.Pop()
    if ($found[$id] -or $packages[$id].targets[0].kind -contains 'proc-macro') { continue }
    $found[$id] = $true
    foreach ($needs in $nodes[$id].deps) {
        if ($needs.dep_kinds | Where-Object { -not $_.kind }) { $next.Push($needs.pkg) }
    }
}
$libraries = $found.Keys | ForEach-Object { $packages[$_] } | Where-Object source | Sort-Object name, version

function Read-Text([string]$path) {
    $text = [IO.File]::ReadAllText($path, $utf8) -replace "`r", '' -replace "`t", '    ' -replace "$([char]0xfeff)|$([char]12)", ''
    $lines = foreach ($line in $text -split "`n") {
        $line = $line.TrimEnd()
        # Some have a whole paragraph in one line.
        while ($line.Length -gt 100) {
            $cut = $line.LastIndexOf(' ', 100)
            if ($cut -le 0) { break }
            $line.Substring(0, $cut); $line = $line.Substring($cut + 1)
        }
        $line
    }
    ($lines -join "`n").Trim("`n")
}

$mit = @'
Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
'@ -replace "`r", ''

$folder = @{}
foreach ($library in $about.packages) { $folder[$library.name] = Split-Path $library.manifest_path }
$parts = New-Object Collections.ArrayList
function Add-Part([string]$who, [string]$text) { $null = $parts.Add([pscustomobject]@{ Who = $who; Text = $text }) }

foreach ($library in $libraries) {
    $who = "$($library.name) $($library.version)"
    $there = Split-Path $library.manifest_path
    $files = @(Get-ChildItem $there -File | Where-Object Name -match '^(licen[sc]e|copying|notice)' | Sort-Object Name)
    $plain = @($files | Where-Object Name -match 'mit')
    $allowed = @($files | Where-Object Name -notmatch 'apache|gpl|unlicense')
    # Where one can choose, the short one. Where several count, all of them.
    $take = if ($library.license -match ' AND ' -and $files) { @($files | Where-Object { -not $plain -or $_.Name -notmatch 'apache' }) }
        elseif ($plain) { $plain[0] } elseif ($allowed) { $allowed[0] } else { $files | Where-Object Name -match 'apache' | Select-Object -First 1 }
    foreach ($one in $take) { Add-Part $who (Read-Text $one.FullName) }
    if (-not $take) {
        # These say which licence they have, but forgot its text.
        $names = ($library.authors | ForEach-Object { $_ -replace ' <.*' }) -join ', '
        if ($library.license -match 'MIT') { Add-Part $who "Copyright (c) $names`n`n$mit" }
        elseif ($library.license -match 'BSL-1.0') { Add-Part $who (Read-Text (Join-Path $folder['error-code'] 'LICENSE')) }
        elseif ($library.license -match 'Apache-2.0') { Add-Part $who (Read-Text (Join-Path $folder['winit'] 'LICENSE')) }
        else { throw "No licence for $who, which has $($library.license)" }
    }
}

$fonts = Join-Path $folder['epaint_default_fonts'] 'fonts'
foreach ($font in @('Font: Ubuntu Light', 'UFL.txt'), @('Font: Noto Emoji', 'OFL.txt'), @('Font: Hack', 'Hack-Regular.txt'),
    @('Font: Emoji Icons', 'emoji-icon-font-mit-license.txt'), @('Font: egui icons', 'egui-icons.txt')) {
    Add-Part $font[0] (Read-Text (Join-Path $fonts $font[1]))
}

# What Rust itself puts into every program.
Add-Part 'The Rust Standard Library' "Copyright (c) The Rust Project Developers (see https://thanks.rust-lang.org)`n`n$mit"
$page = [IO.File]::ReadAllText((Join-Path $env:RUSTUP_HOME "toolchains\$env:RUSTUP_TOOLCHAIN\share\doc\rust\COPYRIGHT-library.html"), $utf8)
foreach ($section in ($page -split '<h3>' | Select-Object -Skip 1)) {
    if ($section -notmatch '^\W+((?:gimli|memchr|cfg-if|hashbrown|rustc-demangle|windows-link)-([\d.]+))</h3>') { continue }
    $who = $matches[1] -replace '-([\d.]+)$', ' $1'
    $text = [regex]::Match($section, '(?is)<code>[^<]*mit[^<]*</code></summary>\s*<pre>(.*?)</pre>')
    if (-not $text.Success) { throw "No licence for $who inside of Rust" }
    $text = [Net.WebUtility]::HtmlDecode($text.Groups[1].Value) -replace "`r", ''
    Add-Part "$who (in the Rust Standard Library)" ((($text -split "`n") | ForEach-Object TrimEnd) -join "`n").Trim("`n")
}
if ($drawerCompiler -eq 'gnu') {
    $gnu = 'C:\msys64\ucrt64\share\licenses'
    Add-Part 'The runtime of MinGW-w64' (Read-Text "$gnu\crt\COPYING.MinGW-w64-runtime.txt")
    Add-Part 'winpthreads of MinGW-w64' (Read-Text "$gnu\winpthreads\COPYING")
}

$all = New-Object Text.StringBuilder
$null = $all.Append((@"
Drawer is built with the work of many others, who allow everybody to use it. Thank you.
These are their names and their licences. SQLite is in the public domain and needs none.

"@ -replace "`r", ''))
# The same text only once, with everybody whom it belongs to.
foreach ($group in ($parts | Group-Object { $_.Text -replace '\s+', ' ' } -CaseSensitive | Sort-Object { $_.Group[0].Who })) {
    $line = ''
    $who = foreach ($name in ($group.Group.Who | Select-Object -Unique)) {
        if ($line.Length + $name.Length -gt 90) { "$line,"; $line = $name }
        else { $line = if ($line) { "$line, $name" } else { $name } }
    }
    $who = (@($who) + $line | Where-Object { $_ }) -join "`n"
    $null = $all.Append("`n$('=' * 80)`n$who`n$('=' * 80)`n`n$($group.Group[0].Text)`n")
}
$all = $all.ToString()

if ($Check) {
    if ([IO.File]::ReadAllText($file, $utf8).Replace("`r", '') -cne $all) { Write-Output 'Failed: the licences changed. Run scripts\licences.ps1.'; exit 1 }
    Write-Output "The licences of $($libraries.Count) libraries are up to date."
} else {
    [IO.File]::WriteAllText($file, $all, $utf8)
    Write-Output "Wrote $file for $($libraries.Count) libraries, $(($all -split "`n").Count) lines"
}
