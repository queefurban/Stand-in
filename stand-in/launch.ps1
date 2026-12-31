# Finds Blender, then starts the app on the Python that comes with it.
param([switch]$NoWindow)
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
# Avatars and settings live outside the program's folder, so a new version can simply replace it. A library that already
# lies next to the program (first version of Stand-In) keeps being used.
$marker = Join-Path (Split-Path -Parent $here) 'LOCAL-TEST.json'
if (Test-Path -LiteralPath $marker) {
    $env:STANDIN_TEST_MODE='1'
    if (-not $env:STANDIN_COPY_SOURCE) { $env:STANDIN_COPY_SOURCE = Join-Path $env:USERPROFILE 'Stand-In library' }
    if (-not $env:STANDIN_LIBRARY) { $env:STANDIN_LIBRARY = Join-Path $env:LOCALAPPDATA 'Stand-In Test Libraries\2.3.0' }
}
$library = $env:STANDIN_LIBRARY
if (-not $library) {
    $library = Join-Path $here 'library'
    if (-not (Test-Path -Path (Join-Path $library '*\avatar.json'))) { $library = Join-Path $env:USERPROFILE 'Stand-In library' }
}
$found = @()

$config = Join-Path $library 'config.json'
if (Test-Path -LiteralPath $config) {
    try { $saved = (Get-Content -LiteralPath $config -Raw -Encoding UTF8 | ConvertFrom-Json).blender; if ($saved) { $found += $saved } } catch { }
}
$programs = @($env:ProgramFiles, ${env:ProgramFiles(x86)}) | Where-Object { $_ }
foreach ($p in $programs) {
    $found += Get-ChildItem -Path (Join-Path $p 'Blender Foundation\Blender *\blender.exe') -ErrorAction SilentlyContinue | Sort-Object { $_.Directory.Name } -Descending | ForEach-Object { $_.FullName }
    $found += Join-Path $p 'Steam\steamapps\common\Blender\blender.exe'
}
$steam = (Get-ItemProperty -Path 'HKCU:\Software\Valve\Steam' -ErrorAction SilentlyContinue).SteamPath
if ($steam) {
    $list = Join-Path $steam 'steamapps\libraryfolders.vdf'
    if (Test-Path -LiteralPath $list) {
        foreach ($m in [regex]::Matches((Get-Content -LiteralPath $list -Raw), '"path"\s+"([^"]+)"')) { $found += Join-Path ($m.Groups[1].Value -replace '\\\\', '\') 'steamapps\common\Blender\blender.exe' }
    }
}

# Blender 4.2 or newer: older ones write the model differently
$python = $null
foreach ($b in $found) {
    if (-not (Test-Path -LiteralPath $b)) { continue }
    $dir = Split-Path -Parent $b
    # updates can leave folders of other versions behind, so the program's own version comes first
    $own = (Get-Item -LiteralPath $b).VersionInfo
    $own = "$($own.ProductMajorPart).$($own.ProductMinorPart)"
    $versions = Get-ChildItem -LiteralPath $dir -Directory | Where-Object { $_.Name -match '^\d+\.\d+$' -and [version]$_.Name -ge [version]'4.2' } |
        Sort-Object @{ Expression = { $_.Name -eq $own }; Descending = $true }, @{ Expression = { [version]$_.Name }; Descending = $true }
    foreach ($v in $versions) {
        $p = Join-Path $v.FullName 'python\bin\python.exe'
        if (Test-Path -LiteralPath $p) { $python = $p; break }
    }
    if ($python) { break }
}
if (-not $python) {
    if ($NoWindow) { Write-Output 'Blender 4.2 or newer was not found.'; exit 1 }
    Add-Type -AssemblyName System.Windows.Forms
    $answer = [System.Windows.Forms.MessageBox]::Show("Stand-In needs Blender 4.2 or newer, which is free. Install it from blender.org or Steam, then start Stand-In again.`n`nOpen blender.org now?", 'Stand-In', 'YesNo', 'Information')
    if ($answer -eq 'Yes') { Start-Process 'https://www.blender.org/download/' }
    exit 1
}

New-Item -ItemType Directory -Force -Path $library | Out-Null
if ($env:STANDIN_TEST_MODE -eq '1' -and -not (Test-Path -LiteralPath (Join-Path $library 'config.json'))) { [IO.File]::WriteAllText((Join-Path $library 'config.json'), '{"check_updates":false}') }
$env:STANDIN_LIBRARY = $library
$arguments = @('-I', ('"' + (Join-Path $here 'server.py') + '"'))
if ($NoWindow) { $arguments += '--no-window' }
Start-Process -FilePath $python -ArgumentList $arguments -WorkingDirectory $here -WindowStyle Hidden -RedirectStandardError (Join-Path $library 'errors.txt') -RedirectStandardOutput (Join-Path $library 'output.txt')
