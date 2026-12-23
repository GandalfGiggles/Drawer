# Lets the tablets tell Windows how hard the pen is pressed.
#
# OpenTabletDriver needs two things for that: its Windows Ink plugin, and VMulti, a small driver
# that Microsoft has signed. Both were downloaded to tools\pen-pressure.
# The present tablet settings are copied first and are not changed.
#
#   pen-pressure.ps1            sets it up. Windows asks for permission once, for the driver
#   pen-pressure.ps1 -Undo      takes the driver, the plugin and the preset away again
param(
    [switch]$Undo,
    # Only for trying this script.
    [string]$Tablet = "$env:LOCALAPPDATA\OpenTabletDriver",
    [switch]$WithoutDriver
)
$ErrorActionPreference = 'Stop'
$from = Join-Path (Split-Path (Split-Path $PSScriptRoot)) 'tools\pen-pressure'
$plugin = "$Tablet\Plugins\Windows Ink"
$preset = "$Tablet\Presets\Drawing.json"

function Invoke-Devcon([string]$What) {
    $run = @{
        FilePath = "$from\vmulti\devcon.exe"; ArgumentList = $What
        Verb = 'RunAs'; Wait = $true; PassThru = $true; WindowStyle = 'Hidden'
    }
    try { (Start-Process @run).ExitCode } catch { -1 }
}

if (-not (Test-Path "$Tablet\settings.json")) { throw "OpenTabletDriver has no settings in $Tablet" }

if ($Undo) {
    if (Get-Process 'OpenTabletDriver*' -ErrorAction SilentlyContinue) {
        if (-not $WithoutDriver) { throw 'Choose your old preset, close OpenTabletDriver completely, then run this again.' }
    }
    if (Test-Path $preset) { Remove-Item $preset }
    foreach ($file in 'WindowsInk.dll', 'VMulti.dll', 'VoiD.dll', 'metadata.json') {
        if (Test-Path "$plugin\$file") { Remove-Item "$plugin\$file" }
    }
    if ((Test-Path $plugin) -and -not (Get-ChildItem $plugin)) { Remove-Item $plugin }
    if (-not $WithoutDriver) { "Driver removed, answer $(Invoke-Devcon 'remove pentablet\hid')" }
    'The plugin and the preset are gone.'
    exit 0
}

# Exactly the files that were checked.
$known = @{
    'VMulti.Driver.zip' = 'CC34F74A6BEE7F3D1FDC3C10AAE27118A359F56A51DE2F5965B7D0D3E353D3A1'
    'WindowsInk.zip'    = 'BF4253ABE5807D8454784AB261EC8B72F2472D6DA87644E959EC6816E4F08CE4'
}
foreach ($file in $known.Keys) {
    if ((Get-FileHash "$from\$file").Hash -ne $known[$file]) { throw "$file is not the file that was checked" }
}

# 1. A copy of everything that is set now.
$copy = "$Tablet\Before Drawing $(Get-Date -Format 'yyyy-MM-dd HHmmss')"
New-Item -ItemType Directory $copy | Out-Null
Copy-Item "$Tablet\settings.json" $copy
Copy-Item "$Tablet\Presets" $copy -Recurse
"1. Your tablet settings are copied to $copy"

# 2. The plugin.
New-Item -ItemType Directory -Force $plugin | Out-Null
# OpenTabletDriver may be using the files right now, so equal ones are left alone.
$same = 'WindowsInk.dll', 'VMulti.dll', 'VoiD.dll' | Where-Object {
    (Test-Path "$plugin\$_") -and
    (Get-FileHash "$plugin\$_").Hash -eq (Get-FileHash "$from\windows-ink\$_").Hash
}
if (@($same).Count -ne 3) { Expand-Archive "$from\WindowsInk.zip" $plugin -Force }
$about = [ordered]@{
    Name = 'Windows Ink'; Owner = 'Kuuuube'; Description = 'Windows Ink Output Mode'
    PluginVersion = '0.5.5'; SupportedDriverVersion = '0.6.8.0'
    RepositoryUrl = 'https://github.com/Kuuuube/VoiDPlugins'
    DownloadUrl = 'https://github.com/Kuuuube/VoiDPlugins/releases/download/0.5.5/WindowsInk.zip'
    CompressionFormat = 'zip'; SHA256 = $known['WindowsInk.zip'].ToLower()
    WikiUrl = 'https://github.com/Kuuuube/VoiDPlugins/wiki/WindowsInk'; LicenseIdentifier = 'GPL-3.0-only'
}
$plain = New-Object Text.UTF8Encoding $false
[IO.File]::WriteAllText("$plugin\metadata.json", ($about | ConvertTo-Json), $plain)
'2. The Windows Ink plugin is in its place'

# 3. A preset of its own: the settings of now, but with pressure and without SteadyClick.
# A pen button that changes the preset would switch the pressure off by accident. Such a button
# becomes an ordinary one, only in this preset.
function Set-PlainButtons($Settings) {
    $changed = 0
    foreach ($each in $Settings.Profiles) {
        $buttons = $each.Bindings.PenButtons
        for ($i = 0; $i -lt $buttons.Count; $i++) {
            if ($buttons[$i].Path -eq 'OpenTabletDriver.Desktop.Binding.PresetBinding') {
                $buttons[$i] = [pscustomobject]@{
                    Path = 'OpenTabletDriver.Desktop.Binding.AdaptiveBinding'
                    Settings = @([pscustomobject]@{ Property = 'Binding'; Value = "Button $($i + 1)" })
                    Enable = $true
                }
                $changed++
            }
        }
    }
    $changed
}
if (Test-Path $preset) {
    $settings = Get-Content $preset -Raw -Encoding UTF8 | ConvertFrom-Json
    if (Set-PlainButtons $settings) {
        [IO.File]::WriteAllText($preset, ($settings | ConvertTo-Json -Depth 30), $plain)
        '3. The preset "Drawing" is there already. Its pen buttons no longer switch the preset'
    } else {
        '3. The preset "Drawing" is there already and stays as it is'
    }
} else {
    $settings = Get-Content "$Tablet\settings.json" -Raw -Encoding UTF8 | ConvertFrom-Json
    foreach ($each in $settings.Profiles) {
        $each.OutputMode = [pscustomobject]@{
            Path = 'VoiDPlugins.OutputMode.WinInkAbsoluteMode'
            Settings = @(
                [pscustomobject]@{ Property = 'Sync'; Value = $true }
                [pscustomobject]@{ Property = 'ForcedSync'; Value = $false }
            )
            Enable = $true
        }
        foreach ($filter in $each.Filters) {
            if ($filter.Path -eq 'SteadyClick.SteadyClickFilter') { $filter.Enable = $false }
        }
    }
    $null = Set-PlainButtons $settings
    [IO.File]::WriteAllText($preset, ($settings | ConvertTo-Json -Depth 30), $plain)
    '3. The preset "Drawing" is made'
}

# 4. The driver. Without /r, so that it never restarts the computer by itself.
if (-not $WithoutDriver) {
    $there = Get-PnpDevice -ErrorAction SilentlyContinue | Where-Object { $_.HardwareID -contains 'pentablet\hid' }
    if ($there) {
        '4. The driver is there already'
    } else {
        '4. Windows asks for permission now, for devcon.exe from Microsoft. Say yes.'
        switch (Invoke-Devcon "install `"$from\vmulti\vmulti.inf`" pentablet\hid") {
            0 { '   The driver is installed' }
            1 { '   The driver is installed. Restart the computer before you draw' }
            -1 { '   You said no, so there is no pressure yet. Run this again for it'; exit 1 }
            default { "   Windows did not take the driver (answer $_). Tell Claude"; exit 1 }
        }
    }
}
# Whether Windows also lets it run. Its protection "Memory integrity" can refuse old drivers.
if (-not $WithoutDriver) {
    Start-Sleep -Seconds 2
    $now = Get-PnpDevice -ErrorAction SilentlyContinue | Where-Object { $_.HardwareID -contains 'pentablet\hid' }
    if (-not $now -or $now.Status -ne 'OK') {
        "   But it does not run: $($now.Status) $($now.Problem). Tell Claude, there is another way."
        '   Do not turn off any protection of Windows for it.'
        exit 1
    }
    '   The driver runs'
}
''
'Now close OpenTabletDriver completely and start it again.'
'Then choose File > Presets > Drawing in it. Your old presets bring everything back as it was.'
