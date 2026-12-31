# Installer for the GTA VI avatar mod: a window that checks this PC, installs, undoes, and packs a report.
# Nothing is downloaded and nothing is sent. Without the window: setup.ps1 -Do check | install | undo | report
param(
    [ValidateSet('window', 'check', 'install', 'undo', 'report')][string]$Do = 'window',
    [string]$Game = '',
    [string]$Viper = (Join-Path $env:LOCALAPPDATA 'VIper'),
    [string]$Roaming = $env:APPDATA,
    [string]$Library = (Join-Path $env:USERPROFILE 'Stand-In library'),
    [string]$Running = 'vodka|vodka-znver.*|tequila|viper.*|game_scarlett_master|(darner|larp|victory|clancy).*',
    [string]$Out = '',
    [string]$Picture = ''
)
$ErrorActionPreference = 'Stop'
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$utf8 = New-Object Text.UTF8Encoding($false)
$DLL = 'viper_model_replacement.dll'; $TOML = 'viper_model_replacement.toml'; $LOG = 'viper-model-replacement.log'
$NEEDS = '1.0.2.1'
$store = Join-Path $Viper 'avatar-mod'      # backups and notes of this installer
$history = Join-Path $store 'history.json'
$mark = Join-Path $store 'installed.json'   # Stand-In reads the version here

function Find-Files($root, $pattern) { if ($root -and (Test-Path -LiteralPath $root)) { Get-ChildItem -Path (Join-Path ([Management.Automation.WildcardPattern]::Escape($root)) $pattern) -ErrorAction SilentlyContinue } }
function Join-And($l) { $l = @($l | Select-Object -Unique); if ($l.Count -gt 1) { "$($l[0..($l.Count - 2)] -join ', ') and $($l[-1])" } else { "$l" } }
function Get-Sha($p) {
    if (-not (Test-Path -LiteralPath $p -PathType Leaf)) { return '' }
    $hash = [Security.Cryptography.SHA256]::Create()
    try {
        $stream = [IO.File]::OpenRead($p)
        try { [BitConverter]::ToString($hash.ComputeHash($stream)).Replace('-', '').ToLowerInvariant() }
        finally { $stream.Dispose() }
    }
    finally { $hash.Dispose() }
}
function Read-Text($p) { [IO.File]::ReadAllText($p, $utf8) }
function Write-Bytes($p, [byte[]]$b) {
    # to a file next to it first, so a stop halfway never leaves half a file
    $t = "$p.setup-new"
    [IO.File]::WriteAllBytes($t, $b)
    if (Test-Path -LiteralPath $p) { [IO.File]::Replace($t, $p, [NullString]::Value) } else { [IO.File]::Move($t, $p) }
}
function Read-History { if (Test-Path -LiteralPath $history) { $h = Read-Text $history | ConvertFrom-Json; @($h) } else { @() } }
function Write-History($list) {
    New-Item -ItemType Directory -Force -Path $store | Out-Null
    $list = @($list)
    if ($list.Count) {
        Write-Bytes $history $utf8.GetBytes((ConvertTo-Json -InputObject $list -Depth 5))
        $top = $list[-1]
        Write-Bytes $mark $utf8.GetBytes((ConvertTo-Json -InputObject ([pscustomobject]@{ version = $top.version; sha256 = $top.sha256; game = $top.game })))
    }
    else { foreach ($f in $history, $mark) { if (Test-Path -LiteralPath $f) { Remove-Item -LiteralPath $f -Force } } }
}

# ---------------------------------------------------------------- looking
function Get-Package {
    $j = Read-Text (Join-Path $here 'mod.json') | ConvertFrom-Json
    foreach ($f in $j.files.PSObject.Properties) {
        if ((Get-Sha (Join-Path $here $f.Name)) -ne $f.Value) { throw "$($f.Name) is missing or damaged. Unpack the whole zip again. If it happens again, your antivirus may have removed the file: say so on the project's GitHub page." }
    }
    $j
}
function Get-Launchers {
    foreach ($f in Find-Files $Roaming 'app.*\launcher-config.json' | Sort-Object LastWriteTime -Descending) {
        try {
            $p = (Read-Text $f.FullName | ConvertFrom-Json).paths
            if (-not $p.larpExe -or -not (Test-Path -LiteralPath $p.larpExe)) { continue }
            $root = Split-Path -Parent $p.larpExe
            $mods = if ($p.modsDir) { $p.modsDir } else { Join-Path $root 'mods' }
            [pscustomobject]@{ name = if ($f.Directory.Name -match 'rdna') { 'vodka-rdna' } elseif ($f.Directory.Name -match 'vodka') { 'VODKA' } else { Split-Path -Leaf $root }
                root = $root; game = $p.gameDir; data = $p.dataDir; log = Join-Path $f.DirectoryName 'logs\launcher.log'; config = $f.FullName
                loader = Test-Path -LiteralPath (Join-Path $mods 'viper_asi.dll') }
        }
        catch { }
    }
}
function Test-Game($g) { $g -and (Test-Path -LiteralPath (Join-Path $g 'game_scarlett_master.exe')) -and (Test-Path -LiteralPath (Join-Path $g 'MicrosoftGame.Config')) }
function Find-Game($launchers) {
    $try = @($launchers | ForEach-Object { $_.game })
    $f = Join-Path $Viper '.viper-update-state.toml'
    if (Test-Path -LiteralPath $f) { $m = [regex]::Match((Read-Text $f), "(?m)^game_exe\s*=\s*(['""])(.+?)\1"); if ($m.Success) { $try += Split-Path -Parent ($m.Groups[2].Value -replace '\\\\', '\') } }
    $h = @(Read-History); if ($h) { $try = @($h[-1].game) + $try }   # the folder from the last install, which may have been picked by hand
    foreach ($g in $try) { if (Test-Game $g) { return (Get-Item -LiteralPath $g).FullName } }
    ''
}
function Get-Version($g) { $m = [regex]::Match((Read-Text (Join-Path $g 'MicrosoftGame.Config')), '<Identity[^>]*\sVersion="([^"]+)"'); if ($m.Success) { $m.Groups[1].Value } else { 'unknown' } }
function Get-Keys($p) {
    # the live lines of a settings file: "table.key" -> value
    $h = @{}; $t = ''
    foreach ($l in [IO.File]::ReadAllLines($p, $utf8)) {
        if ($l -match '^\s*\[([^\]]+)\]') { $t = $Matches[1].Trim() }
        elseif ($l -match '^\s*([A-Za-z_][\w.]*)\s*=\s*(.*?)\s*$') { $h["$t.$($Matches[1])"] = $Matches[2].Trim('"') }
    }
    $h
}
function Get-SettingsKind($p) {
    if (-not (Test-Path -LiteralPath $p)) { return 'none' }
    $k = Get-Keys $p
    if ($k['mod.to'] -match '^glb:' -and $k['mod.jason_to'] -match '^glb:' -and $k['mod.native_two_swaps'] -eq 'true') { 'ours' } else { 'other' }
}
function Test-Start($p) {
    if (-not (Test-Path -LiteralPath $p)) { return $false }
    $k = Get-Keys $p
    $k['keys.toggle'] -eq 'F2' -and $k['keys.menu'] -eq 'F5' -and $k['mod.enabled'] -eq 'false' -and $k['mod.remember'] -eq 'false'
}
function Get-Open { @(Get-Process | Where-Object { $_.ProcessName -match "^($Running)$" } | ForEach-Object { $_.ProcessName } | Sort-Object -Unique) }

function Get-Fur($root) {
    # what the fur coat finds in a launcher's folder. VISE runs the plugin that draws it; Stand-In adds it where there is none
    $ini = Join-Path $root 'vise.ini'; $dir = 'plugins'
    if (Test-Path -LiteralPath $ini) { $m = [regex]::Match((Read-Text $ini), '(?mi)^\s*plugins_dir\s*=\s*"?([^"\r\n]+?)"?\s*$'); if ($m.Success) { $dir = $m.Groups[1].Value } }
    $dir = if ([IO.Path]::IsPathRooted($dir)) { $dir } else { Join-Path $root ($dir -replace '/', '\') }
    $proxy = Test-Path -LiteralPath (Join-Path $root 'xinput1_4.dll'); $core = Test-Path -LiteralPath (Join-Path $root 'vise_core.dll')
    $version = ''
    if ($core) { try { $version = [string](Read-Text (Join-Path $root 'vise-bundle.json') | ConvertFrom-Json).version } catch { } }
    $old = $false; if ($version -match '^\d+(\.\d+){1,3}') { $old = [version]$Matches[0] -lt [version]'1.2.1' }
    [pscustomobject]@{ plugins = $dir; version = $version
        state = if (Test-Path -LiteralPath (Join-Path $root 'xinput1_4.dll.off')) { 'off' } elseif ($proxy -and -not $core) { 'other' } elseif (-not $core) { 'none' } elseif ($old) { 'old' } else { 'ok' }
        coats = @(Find-Files (Join-Path $dir 'modmee_conv\kit\ingame') 'standin-fur-*' | Where-Object { $_.PSIsContainer }).Count }
}
function Get-Look([string]$chosen) {
    $r = [ordered]@{ lines = New-Object Collections.ArrayList; stop = ''; done = $false; undo = $false; game = ''; package = $null; launchers = @(); open = @() }
    function Say($kind, $text) { [void]$r.lines.Add([pscustomobject]@{ kind = $kind; text = $text }); if ($kind -eq 'no' -and -not $r.stop) { $r.stop = $text } }
    try { $r.package = Get-Package } catch { Say 'no' $_.Exception.Message; return [pscustomobject]$r }
    $r.launchers = @(Get-Launchers)
    $names = @($r.launchers | ForEach-Object { $_.name } | Select-Object -Unique)
    if ($names) { Say 'yes' "$(Join-And $names) found" } else { Say 'warn' "VODKA was not found. You can go on with another launcher, but the mod is only tested with VODKA and vodka-rdna. If you do use VODKA, start the game with it once, then press Look again." }

    if ($chosen) {
        # also right when the mods folder in it was picked, or the folder around it
        $near = @($chosen, (Split-Path -Parent $chosen)) + @(Get-ChildItem -LiteralPath $chosen -Directory -ErrorAction SilentlyContinue | ForEach-Object { $_.FullName })
        foreach ($g in $near) { if (Test-Game $g) { $r.game = (Get-Item -LiteralPath $g).FullName; break } }
    }
    else { $r.game = Find-Game $r.launchers }
    if (-not $r.game) { Say 'no' $(if ($chosen) { "That isn't the game folder: $chosen. Press Choose game folder and pick the one that has game_scarlett_master.exe in it." } else { 'The game folder was not found. Press Choose game folder and pick the one that has game_scarlett_master.exe in it.' }) }
    else {
        $v = Get-Version $r.game
        if ($v -eq $NEEDS) { Say 'yes' "Game version $v in $($r.game)" } else { Say 'no' "Your game is version $v. The mod only works with $NEEDS." }
    }
    # since 0.3.12 the program is viper-mod-manager.exe, before that viper.exe; the bare framework has only the core
    $exe = @('viper-mod-manager.exe', 'viper.exe', 'core\viper_core.dll' | ForEach-Object { Join-Path $Viper $_ } | Where-Object { Test-Path -LiteralPath $_ })[0]
    if (-not $exe -or -not (Test-Path -LiteralPath (Join-Path $Viper 'mods'))) { Say 'no' 'VIper was not found. It loads the mod: get it from viper-mods.com, open it once, then press Look again.' }
    else {
        $v = (Get-Item -LiteralPath $exe).VersionInfo.ProductVersion
        Say 'yes' (("VIper $v").Trim() + ' found')
        $with = @($r.launchers | Where-Object { $_.loader }); $without = @($r.launchers | Where-Object { -not $_.loader })
        if ($r.launchers -and -not $with) { Say 'warn' "VIper isn't connected to $(Join-And $names) yet, so the mod wouldn't start. Open VIper and turn it on for VODKA. You can install before or after that." }
        elseif (-not $r.launchers) { Say 'warn' "I can't see whether VIper is turned on for your launcher. Check it in VIper, on the Launcher page under Your runtimes. Without that the mod doesn't start." }
        elseif ($without) { Say 'warn' "VIper is connected to $(Join-And $with.name) but not to $(Join-And $without.name). Avatars only work where it is connected." }
    }
    foreach ($x in @($r.launchers | Sort-Object root -Unique)) {
        $f = Get-Fur $x.root
        switch ($f.state) {
            'ok' { Say 'yes' "VISE $($f.version) is in $($x.name). Avatars with fur use it as it is" }
            'none' { Say 'info' "Fur: Stand-In adds what it needs to $($x.name) when you install an avatar with fur" }
            'old' { Say 'warn' "VISE in $($x.name) is version $($f.version). Avatars with fur need 1.2.1 or newer, so update VISE first. Avatars without fur work as they are." }
            'off' { Say 'warn' "VISE is switched off in $($x.name) (xinput1_4.dll.off). Avatars with fur need it. Avatars without fur work as they are." }
            'other' { Say 'warn' "Another mod loader (xinput1_4.dll) sits in the folder of $($x.name). It is left alone, so avatars with fur won't work there. Avatars without fur do." }
        }
    }
    $r.open = Get-Open
    if ($r.open) { Say 'no' "Close these first: $($r.open -join ', ')" }

    $now = Get-Sha (Join-Path $Viper "mods\$DLL"); $want = $r.package.files.$DLL; $hist = @(Read-History)
    $known = @{}; foreach ($h in $hist) { $known[$h.sha256] = $h.version }; $known[$want] = $r.package.version
    $r.undo = [bool]($hist -and -not $r.open -and $hist[-1].sha256 -eq $now)
    if ($r.game) {
        $kind = Get-SettingsKind (Join-Path $r.game "mods\$TOML")
        $r.done = $now -eq $want -and $kind -eq 'ours' -and (Test-Start (Join-Path $Viper "mods\$TOML")) -and (Test-Path -LiteralPath (Join-Path $r.game 'mods\models'))
    }
    if ($r.done) { Say 'yes' "This avatar mod ($($r.package.version)) is installed" }
    elseif (-not $now) { Say 'info' 'The avatar mod is not installed yet' }
    elseif ($known[$now]) { Say 'info' "Avatar mod $($known[$now]) is installed" }
    else { Say 'info' 'Another version of this mod is installed. It will be backed up' }
    [pscustomobject]$r
}

# ---------------------------------------------------------------- changing
function Restore-Entry($e, [switch]$KeepCurrent) {
    # puts every file of one install back the way it was before it
    foreach ($f in $e.files) {
        $bak = Join-Path $e.folder $f.backup
        if ($f.before -and (Get-Sha $bak) -ne $f.before) { throw "The backup $bak is missing or was changed. Nothing was put back." }
    }
    foreach ($f in $e.files) {
        if ($KeepCurrent -and $f.path -like '*.toml' -and (Test-Path -LiteralPath $f.path)) { Copy-Item -LiteralPath $f.path -Destination (Join-Path $e.folder "at-undo-$($f.backup)") -Force }
        if ($f.before) { Write-Bytes $f.path ([IO.File]::ReadAllBytes((Join-Path $e.folder $f.backup))) }
        elseif (Test-Path -LiteralPath $f.path) { Remove-Item -LiteralPath $f.path -Force }
        if ((Get-Sha $f.path) -ne $f.before) { throw "$($f.path) didn't go back correctly. Try again." }
    }
}
function Install-Mod([string]$chosen) {
    $l = Get-Look $chosen
    if ($l.stop) { throw $l.stop }
    if ($l.done) { return "Already installed. You can open Stand-In now." }
    $log = Join-Path $l.game "mods\$LOG"
    if (Test-Path -LiteralPath $log) {
        $s = 120 - ((Get-Date) - (Get-Item -LiteralPath $log).LastWriteTime).TotalSeconds
        if ($s -gt 0 -and $s -le 120) { throw "The game only just closed. Try again in $([int]$s + 1) seconds." }
    }
    $mods = Join-Path $l.game 'mods'
    New-Item -ItemType Directory -Force -Path (Join-Path $mods 'models') | Out-Null
    $folder = Join-Path $store (Get-Date -Format 'yyyyMMdd-HHmmss'); $n = 1
    while (Test-Path -LiteralPath $folder) { $n++; $folder = ($folder -replace '_\d+$', '') + "_$n" }
    New-Item -ItemType Directory -Force -Path $folder | Out-Null
    # the settings in the game folder stay when they are this mod's already: they name your avatars
    $todo = @()
    $p = Join-Path $mods $TOML
    if ((Get-SettingsKind $p) -ne 'ours') { $todo += , @($p, 'settings.toml', 'game-settings.toml') }
    $p = Join-Path $Viper "mods\$TOML"
    if (-not (Test-Start $p)) { $todo += , @($p, 'start.toml', 'viper-settings.toml') }
    $p = Join-Path $Viper "mods\$DLL"
    if ((Get-Sha $p) -ne $l.package.files.$DLL) { $todo += , @($p, $DLL, $DLL) }
    $files = foreach ($t in $todo) {
        $before = Get-Sha $t[0]
        if ($before) { Copy-Item -LiteralPath $t[0] -Destination (Join-Path $folder $t[2]); if ((Get-Sha (Join-Path $folder $t[2])) -ne $before) { throw 'The backup did not work, so nothing was changed.' } }
        [pscustomobject]@{ path = $t[0]; backup = $t[2]; before = $before }
    }
    $e = [pscustomobject]@{ version = $l.package.version; sha256 = $l.package.files.$DLL; at = Get-Date -Format 'yyyy-MM-dd HH:mm:ss'; game = $l.game; folder = $folder; files = @($files) }
    try {
        foreach ($t in $todo) {
            Write-Bytes $t[0] ([IO.File]::ReadAllBytes((Join-Path $here $t[1])))
            if ((Get-Sha $t[0]) -ne $l.package.files.($t[1])) { throw "$($t[0]) didn't copy correctly." }
        }
        Write-History (@(Read-History) + $e)
    }
    catch { $why = $_.Exception.Message; try { Restore-Entry $e } catch { $why += " And going back failed: $($_.Exception.Message)" }; throw "$why The files from before are back." }
    "Installed. Next: open Stand-In, add your avatar, convert it and install it."
}
function Undo-Mod {
    $on = Get-Open
    if ($on) { throw "Close these first: $($on -join ', ')" }
    $h = @(Read-History)
    if (-not $h) { throw 'There is nothing to undo.' }
    $e = $h[-1]
    if ((Get-Sha (Join-Path $Viper "mods\$DLL")) -ne $e.sha256) { throw 'The mod file was replaced by something else since, so it was left alone.' }
    # the fur hangs on this mod: it goes first, in Stand-In, which has the backups for it
    $bak = $e.files | Where-Object { $_.path -like "*$DLL" }; $keeps = -not $bak
    if ($bak -and $bak.before) { $keeps = [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes((Join-Path $e.folder $bak.backup))).Contains('fur coat:') }
    $left = @(Get-Launchers | Where-Object { (Get-Fur $_.root).coats })
    if (-not $keeps -and $left -and (Test-Path -LiteralPath (Join-Path $Library 'fur-installs.json'))) { throw 'An avatar with fur is still installed. Open Stand-In first, press Undo for Jason and for Lucia, then come back here.' }
    Restore-Entry $e -KeepCurrent
    Write-History @($h | Select-Object -SkipLast 1)
    if ($e.files | Where-Object { $_.path -like "*$DLL" -and $_.before }) { 'Undone. The version from before is back. Avatars you installed stay in the game folder (mods\models).' }
    else { 'Undone. The mod is out again. Avatars you installed stay in the game folder (mods\models).' }
}

# ---------------------------------------------------------------- the report
function Hide-Names([string]$t) {
    $t = [regex]::Replace($t, '(?i)([\\/]+Users[\\/]+)[^\\/"''\r\n:*?<>|]+', '$1<user>')
    if ($env:COMPUTERNAME) { $t = [regex]::Replace($t, "(?i)\b$([regex]::Escape($env:COMPUTERNAME))\b", '<pc>') }
    $t
}
function Read-Part($p, [int]$first, [int]$last) {
    # the start and the end of a log that may still be open
    $s = [IO.File]::Open($p, 'Open', 'Read', 'ReadWrite, Delete')
    try {
        if ($s.Length -le $first + $last) { $b = New-Object byte[] $s.Length; [void]$s.Read($b, 0, $b.Length); return [Text.Encoding]::UTF8.GetString($b) }
        $a = New-Object byte[] $first; [void]$s.Read($a, 0, $first); $b = New-Object byte[] $last; [void]$s.Seek(-$last, 'End'); [void]$s.Read($b, 0, $last)
        [Text.Encoding]::UTF8.GetString($a) + "`n`n[... left out ...]`n`n" + [Text.Encoding]::UTF8.GetString($b)
    }
    finally { $s.Dispose() }
}
function New-Report([string]$chosen) {
    $l = Get-Look $chosen
    $to = if ($Out) { $Out } else { [Environment]::GetFolderPath('Desktop') }
    $tmp = Join-Path ([IO.Path]::GetTempPath()) "avatar-report-$([guid]::NewGuid().ToString('N').Substring(0, 8))"
    New-Item -ItemType Directory -Force -Path $tmp | Out-Null
    try {
        $t = New-Object Text.StringBuilder; $say = { param($x) [void]$t.AppendLine($x) }
        & $say "Report of $(Get-Date -Format 'yyyy-MM-dd HH:mm')"; foreach ($x in $l.lines) { & $say "[$($x.kind)] $($x.text)" }
        try { $o = Get-CimInstance Win32_OperatingSystem; & $say "`nWindows $($o.Version), $([math]::Round($o.TotalVisibleMemorySize / 1MB)) GB memory"; & $say "Processor: $((Get-CimInstance Win32_Processor | Select-Object -First 1).Name)"; foreach ($g in Get-CimInstance Win32_VideoController) { & $say "Graphics: $($g.Name), driver $($g.DriverVersion)" } } catch { & $say 'Hardware could not be read.' }
        & $say "`nMod file: $(Get-Sha (Join-Path $Viper "mods\$DLL"))"
        foreach ($d in @((Join-Path $Viper 'mods')) + @($l.launchers | ForEach-Object { Join-Path $_.root 'mods'; Join-Path $_.root 'plugins' }) + $(if ($l.game) { Join-Path $l.game 'mods\models' })) {
            if ($d -and (Test-Path -LiteralPath $d)) { & $say "`n$d"; foreach ($f in Get-ChildItem -LiteralPath $d -File | Where-Object { $_.Name -match '\.(dll|asi|disabled|glb|bin|dds|tex|toml)$' }) { & $say ("  {0,12}  {1:yyyy-MM-dd HH:mm}  {2}" -f $f.Length, $f.LastWriteTime, $f.Name) } }
        }
        & $say "`nGraphics driver trouble Windows noted in the last 7 days:"
        $ev = @(Get-WinEvent -FilterHashtable @{ LogName = 'System'; StartTime = (Get-Date).AddDays(-7); ProviderName = 'Display', 'nvlddmkm', 'amdkmdag', 'amdwddmg', 'dxgkrnl' } -MaxEvents 30 -ErrorAction SilentlyContinue)
        if ($ev) { foreach ($x in $ev) { & $say "  $($x.TimeCreated.ToString('MM-dd HH:mm:ss')) $($x.ProviderName) $($x.Id)" } } else { & $say '  none' }
        [IO.File]::WriteAllText((Join-Path $tmp 'report.txt'), (Hide-Names $t.ToString()), $utf8)

        $take = New-Object Collections.ArrayList; $add = { param($p, $as, $a, $b) if ($p -and (Test-Path -LiteralPath $p -PathType Leaf)) { [void]$take.Add(@($p, $as, $a, $b)) } }
        if ($l.game) { & $add (Join-Path $l.game "mods\$LOG") 'avatar-mod.log' 3MB 3MB; & $add (Join-Path $l.game "mods\$TOML") 'settings-game.toml' 1MB 1MB }
        & $add (Join-Path $Viper "mods\$TOML") 'settings-viper.toml' 1MB 1MB; & $add (Join-Path $Viper 'runtimes.toml') 'viper-runtimes.toml' 100KB 100KB; & $add (Join-Path $Viper 'launcher.log') 'viper-launcher.log' 200KB 400KB; & $add (Join-Path $Viper 'logs\viper-core.log') 'viper-core.log' 1MB 1MB; & $add $history 'installs.json' 1MB 1MB
        foreach ($x in $l.launchers) {
            & $add $x.log "$($x.name)-launcher.log" 300KB 2MB; & $add (Join-Path $x.root 'vise.log') "$($x.name)-vise.log" 200KB 400KB
            $p = (Get-Fur $x.root).plugins
            & $add (Join-Path $p 'modmee.log') "$($x.name)-fur.log" 500KB 2MB; & $add (Join-Path $p 'modmee.ini') "$($x.name)-fur.ini" 50KB 50KB; & $add (Join-Path $x.root 'vise.ini') "$($x.name)-vise.ini" 50KB 50KB
            foreach ($f in Find-Files $p 'modmee_character*.txt') { & $add $f.FullName "$($x.name)-$($f.Name)" 50KB 50KB }
            foreach ($f in @(Find-Files $x.data '*\crashes.log') + @(Find-Files $x.data '*\settings.ini')) { & $add $f.FullName "$($x.name)-$($f.Name)" 50KB 300KB }
        }
        foreach ($lib in $Library, (Join-Path (Split-Path -Parent $here) 'Stand-In\library')) {
            & $add (Join-Path $lib 'errors.txt') 'standin-errors.txt' 200KB 200KB; & $add (Join-Path $lib 'installs.json') 'standin-installs.json' 1MB 1MB
            foreach ($f in Find-Files $lib '*\build\*\log.txt') { & $add $f.FullName "standin-$($f.Directory.Parent.Parent.Name)-$($f.Directory.Name).txt" 200KB 200KB }
        }
        foreach ($x in $take) { try { [IO.File]::WriteAllText((Join-Path $tmp $x[1]), (Hide-Names (Read-Part $x[0] $x[2] $x[3])), $utf8) } catch { [IO.File]::WriteAllText((Join-Path $tmp "$($x[1]).unreadable.txt"), (Hide-Names $_.Exception.Message), $utf8) } }
        $zip = Join-Path $to "avatar-report-$(Get-Date -Format 'yyyyMMdd-HHmmss').zip"
        Add-Type -AssemblyName System.IO.Compression.FileSystem
        [IO.Compression.ZipFile]::CreateFromDirectory($tmp, $zip)
        $zip
    }
    finally { Remove-Item -LiteralPath $tmp -Recurse -Force -ErrorAction SilentlyContinue }
}

# ---------------------------------------------------------------- without the window
if ($Do -ne 'window') {
    try {
        switch ($Do) {
            'check' { $l = Get-Look $Game; foreach ($x in $l.lines) { "[$($x.kind)] $($x.text)" }; if ($l.stop) { exit 1 } }
            'install' { Install-Mod $Game }
            'undo' { Undo-Mod }
            'report' { New-Report $Game }
        }
        exit 0
    }
    catch { "NOT DONE: $($_.Exception.Message)"; exit 1 }
}

# ---------------------------------------------------------------- the window
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
if (-not $Picture) { try { Add-Type -Name Dpi -Namespace Setup -MemberDefinition '[DllImport("user32.dll")] public static extern bool SetProcessDPIAware();'; [void][Setup.Dpi]::SetProcessDPIAware() } catch { } }
[Windows.Forms.Application]::EnableVisualStyles()
$C = @{ back = '#17191d'; card = '#21242a'; text = '#eceef1'; dim = '#a4abb6'; yes = '#6fcf97'; no = '#ff8a80'; warn = '#f2c14e'; info = '#a4abb6'; go = '#3d7bfd' }
function Get-Color($n) { [Drawing.ColorTranslator]::FromHtml($C[$n]) }
$form = New-Object Windows.Forms.Form -Property @{ Text = 'GTA VI avatar mod'; StartPosition = 'CenterScreen'; FormBorderStyle = 'FixedSingle'; MaximizeBox = $false; AutoScaleMode = 'Dpi'; Font = New-Object Drawing.Font('Segoe UI', 10); BackColor = (Get-Color 'back'); ForeColor = (Get-Color 'text'); AutoSize = $true; AutoSizeMode = 'GrowAndShrink'; Padding = New-Object Windows.Forms.Padding(20) }
$scale = $form.CreateGraphics().DpiX / 96
$wide = [int](600 * $scale)
$stack = New-Object Windows.Forms.FlowLayoutPanel -Property @{ FlowDirection = 'TopDown'; WrapContents = $false; AutoSize = $true; AutoSizeMode = 'GrowAndShrink'; Location = New-Object Drawing.Point([int](20 * $scale), [int](16 * $scale)) }
$form.Controls.Add($stack)
function Add-Label($text, $size, $color, $bottom, [switch]$Bold) {
    $x = New-Object Windows.Forms.Label -Property @{ Text = $text; AutoSize = $true; MaximumSize = New-Object Drawing.Size($wide, 0); ForeColor = (Get-Color $color); UseMnemonic = $false; Margin = New-Object Windows.Forms.Padding(0, 0, 0, [int]($bottom * $scale)) }
    $x.Font = New-Object Drawing.Font('Segoe UI', $size, $(if ($Bold) { [Drawing.FontStyle]::Bold } else { [Drawing.FontStyle]::Regular }))
    $stack.Controls.Add($x); $x
}
$title = Add-Label 'Avatar mod' 16 'text' 2 -Bold
$under = Add-Label 'Lets Jason and Lucia wear avatars made with Stand-In, with fur if you like.' 10 'dim' 12
$list = New-Object Windows.Forms.TableLayoutPanel -Property @{ ColumnCount = 2; AutoSize = $true; AutoSizeMode = 'GrowAndShrink'; BackColor = (Get-Color 'card'); Padding = New-Object Windows.Forms.Padding([int](12 * $scale)); MinimumSize = New-Object Drawing.Size($wide, 0); MaximumSize = New-Object Drawing.Size($wide, 0); Margin = New-Object Windows.Forms.Padding(0, 0, 0, [int](12 * $scale)) }
$stack.Controls.Add($list)
$said = Add-Label ' ' 10 'text' 12
$row = New-Object Windows.Forms.FlowLayoutPanel -Property @{ AutoSize = $true; AutoSizeMode = 'GrowAndShrink'; Margin = New-Object Windows.Forms.Padding(0); WrapContents = $false }
$stack.Controls.Add($row)
function Add-Button($text, [switch]$Main) {
    $b = New-Object Windows.Forms.Button -Property @{ Text = $text; AutoSize = $true; FlatStyle = 'Flat'; Padding = New-Object Windows.Forms.Padding([int](8 * $scale), [int](4 * $scale), [int](8 * $scale), [int](4 * $scale)); Margin = New-Object Windows.Forms.Padding(0, 0, [int](8 * $scale), 0); BackColor = $(if ($Main) { Get-Color 'go' } else { Get-Color 'card' }); ForeColor = (Get-Color 'text'); UseMnemonic = $false }
    $b.FlatAppearance.BorderSize = 0; $row.Controls.Add($b); $b
}
$bGo = Add-Button 'Install' -Main; $bOpen = Add-Button 'Open Stand-In' -Main; $bUndo = Add-Button 'Undo'; $bFolder = Add-Button 'Choose game folder'; $bLook = Add-Button 'Look again'; $bReport = Add-Button 'Make a report'
$standin = Join-Path (Split-Path -Parent $here) 'Stand-In\Stand-In.cmd'
$script:chosen = $Game; $script:open = ''
function Show-Said($text, $color) { $said.Text = $text; $said.ForeColor = Get-Color $color }
function Update-Window {
    $l = Get-Look $script:chosen
    $script:open = (Get-Open) -join ','
    $list.SuspendLayout(); $list.Controls.Clear(); $list.RowCount = 0
    $sign = @{ yes = [string][char]0x2713; no = [string][char]0x2715; warn = '!'; info = [string][char]0x2022 }
    foreach ($x in $l.lines) {
        $a = New-Object Windows.Forms.Label -Property @{ Text = $sign[$x.kind]; AutoSize = $true; ForeColor = (Get-Color $x.kind); Font = New-Object Drawing.Font('Segoe UI Symbol', 10, [Drawing.FontStyle]::Bold); Margin = New-Object Windows.Forms.Padding(0, [int](3 * $scale), [int](6 * $scale), [int](3 * $scale)) }
        $b = New-Object Windows.Forms.Label -Property @{ Text = $x.text; AutoSize = $true; UseMnemonic = $false; MaximumSize = New-Object Drawing.Size([int]($wide - 60 * $scale), 0); ForeColor = $(if ($x.kind -in 'no', 'warn') { Get-Color $x.kind } else { Get-Color 'text' }); Margin = New-Object Windows.Forms.Padding(0, [int](3 * $scale), 0, [int](3 * $scale)) }
        $list.Controls.Add($a); $list.Controls.Add($b)
    }
    $list.ResumeLayout()
    $title.Text = if ($l.package) { "Avatar mod, $($l.package.version)" } else { 'Avatar mod' }
    $bGo.Visible = -not $l.stop -and -not $l.done
    $bOpen.Visible = $l.done -and (Test-Path -LiteralPath $standin); $bUndo.Visible = $l.undo; $bFolder.Visible = -not $l.done -or [bool]$script:chosen
    $l
}
function Invoke-Step($what) {
    $form.Cursor = 'WaitCursor'; Show-Said 'Working ...' 'dim'; $form.Refresh()
    try { $m = & $what; [void](Update-Window); Show-Said $m 'yes' } catch { $m = $_.Exception.Message; [void](Update-Window); Show-Said $m 'no' }
    $form.Cursor = 'Default'
}
$bGo.Add_Click({ Invoke-Step { Install-Mod $script:chosen } })
$bOpen.Add_Click({ Start-Process -FilePath $standin -WorkingDirectory (Split-Path -Parent $standin) -WindowStyle Hidden; Show-Said 'Stand-In is opening in a window of its own. You can close this one.' 'yes' })
$bUndo.Add_Click({ if ([Windows.Forms.MessageBox]::Show('Put everything back the way it was before this install? Your avatars stay.', 'Undo', 'YesNo', 'Question') -eq 'Yes') { Invoke-Step { Undo-Mod } } })
$bLook.Add_Click({ Invoke-Step { ' ' } })
$bFolder.Add_Click({
        $d = New-Object Windows.Forms.FolderBrowserDialog -Property @{ Description = 'Choose the folder that has game_scarlett_master.exe in it' }
        if ($d.ShowDialog() -eq 'OK') { $script:chosen = $d.SelectedPath; Invoke-Step { ' ' } }
    })
$bReport.Add_Click({
        Invoke-Step {
            $z = New-Report $script:chosen
            Start-Process explorer.exe "/select,`"$z`""
            "The report is on your desktop: $(Split-Path -Leaf $z). It has logs, settings and file names in it, with your Windows name taken out. Nothing was sent: look through it, then send it yourself."
        }
    })
$l = Update-Window
Show-Said $(if ($l.done) { 'All set. Open Stand-In to add an avatar.' } elseif ($l.stop) { 'Fix what is marked in red, then press Look again.' } else { 'Everything is ready. Your current files are backed up first.' }) $(if ($l.stop) { 'warn' } else { 'dim' })
if ($Picture) {
    $form.ShowInTaskbar = $false; $form.StartPosition = 'Manual'; $form.Location = New-Object Drawing.Point(-6000, -6000); $form.Show(); $form.Refresh()
    $b = New-Object Drawing.Bitmap($form.Width, $form.Height); $form.DrawToBitmap($b, (New-Object Drawing.Rectangle(0, 0, $form.Width, $form.Height))); $b.Save($Picture); $form.Close(); exit 0
}
# notices by itself when the game or VIper is closed or opened
$timer = New-Object Windows.Forms.Timer -Property @{ Interval = 2500 }
$timer.Add_Tick({ if (((Get-Open) -join ',') -ne $script:open) { $l = Update-Window; Show-Said $(if ($l.stop) { $l.stop } else { 'Ready.' }) $(if ($l.stop) { 'warn' } else { 'dim' }) } })
$timer.Start()
$form.Add_Shown({ $form.Activate() })
[void]$form.ShowDialog()
