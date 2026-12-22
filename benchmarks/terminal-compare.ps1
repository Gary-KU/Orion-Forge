#requires -Version 7.2
# Interactive Windows desktop only. Run from pwsh, not a terminal under test.
[CmdletBinding()]
param(
    [string]$ForgeTerm,
    [string]$WindowsTerminalZip,
    [string]$WezTermZip,
    [string]$WindTermZip,
    [switch]$ExpandStockWindDock,
    [string]$Summarize
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

function Get-Percentile($Values,[double]$Fraction) {
    $sorted = @($Values | Sort-Object)
    if (!$sorted.Count) { return $null }
    return [math]::Round($sorted[[math]::Ceiling($sorted.Count * $Fraction) - 1],3)
}
function Read-ProbeResult([string]$File) {
    $lines = @(Get-Content -LiteralPath $File)
    if ($lines[-1] -ne 'done') { throw "Incomplete run $File" }
    $metrics = [ordered]@{ Run = [IO.Path]::GetFileNameWithoutExtension($File); Grid = ($lines[0] -replace '^grid,','' -replace ',','x') }
    foreach ($name in 'dsr','paint','ascii','ansi') {
        $rows = @($lines | Where-Object { $_.StartsWith("$name,") })
        $burst = $name -in 'ascii','ansi'
        if ($burst) {
            $rows = @($rows | Where-Object { $_.EndsWith(',true') -and [int]($_.Split(',')[3]) -gt 0 })
            $rate = @($rows | ForEach-Object { $cells=$_.Split(','); [double]$cells[4] / 1MB * 1e6 / [double]$cells[2] })
            $metrics["$name-MiBs"] = Get-Percentile $rate 0.5
            $metrics["$name-MiBs95"] = Get-Percentile $rate 0.95
        }
        $ms = @($rows | ForEach-Object { [double]($_.Split(',')[2+[int]$burst]) / 1000 })
        $metrics["$name-N"] = $rows.Count
        $metrics["$name-ms50"] = Get-Percentile $ms 0.5
        $metrics["$name-ms95"] = Get-Percentile $ms 0.95
    }
    [pscustomobject]$metrics
}
if ($Summarize) {
    Get-ChildItem -LiteralPath $Summarize -Filter '*.csv' | Where-Object Name -Match '^(ft|wt|wind|wez)-[ab]\.csv$' | ForEach-Object { Read-ProbeResult $_.FullName }
    return
}

function Expand-ProbePackage($Zip,$Expected,$Subfolder,$Filename) {
    if ((Get-FileHash -LiteralPath $Zip).Hash -ne $Expected) { throw "Unexpected SHA256 for $Zip" }
    $destination = Join-Path $root $Subfolder
    Expand-Archive -LiteralPath $Zip -DestinationPath $destination
    $entries = @(Get-ChildItem -LiteralPath $destination -Filter $Filename -Recurse -File)
    if ($entries.Count -ne 1) { throw "Expected one $Filename" }
    return $entries[0].FullName
}

function Copy-ProbeForgeTerm([string]$Executable) {
    # Stage only this EXE and its exact adjacent pair. In particular, never
    # recurse into the extracted Windows Terminal or WezTerm directories.
    $exe = Get-Item -LiteralPath $Executable
    $source = Get-ForgeConPtyDirectory $exe.DirectoryName
    $files = Get-ForgeConPtyHashes -BinariesOnly
    $present = @($files.Keys | Where-Object { Test-Path -LiteralPath (Join-Path $source $_) })
    if ($present.Count) { Assert-ForgeConPtyDirectory $source -BinariesOnly }
    $dir = (New-Item -ItemType Directory -Path (Join-Path $root 'ft')).FullName
    $target = Join-Path $dir 'ForgeTerm.exe'
    [IO.File]::Copy($exe.FullName, $target)
    foreach ($file in $present) {
        [IO.File]::Copy((Join-Path $source $file), (Join-Path $dir $file))
    }
    if ($present.Count) { Assert-ForgeConPtyDirectory $dir -BinariesOnly }
    return $target
}

function Assert-ProbeForgeHost($Process) {
    # A successful LoadLibrary alone does not prove CreatePseudoConsole used
    # this host. A policy failure can legitimately fall back to system ConPTY.
    $dir = Split-Path -LiteralPath $Process.Path
    $dll = Join-Path $dir 'conpty.dll'
    $hostExe = Join-Path $dir 'OpenConsole.exe'
    $modules = @($Process.Modules | Where-Object ModuleName -EQ 'conpty.dll')
    $hosts = @(Get-CimInstance Win32_Process -Filter "ParentProcessId=$($Process.Id) AND Name='OpenConsole.exe'")
    if (Test-Path -LiteralPath $dll) {
        if ($modules.Count -ne 1 -or $modules[0].FileName -ne $dll -or
            $hosts.Count -ne 1 -or $hosts[0].ExecutablePath -ne $hostExe) {
            throw 'Bundled ConPTY is not running from the private ForgeTerm folder'
        }
        Write-Host "ForgeTerm ConPTY=1.24.261001001 host=$hostExe"
    } else {
        if ($hosts.Count -or @($modules | Where-Object FileName -NE "$env:SystemRoot\System32\conpty.dll").Count) {
            throw 'Unexpected private ConPTY in system run'
        }
        Write-Host 'ForgeTerm ConPTY=system'
    }
}

function Start-ProbeWindow([string]$Name,[string]$Exe,[string[]]$Arguments) {
    $launch = @{FilePath=$Exe; WorkingDirectory=$root; PassThru=$true}
    if ($Arguments) { $launch.ArgumentList = $Arguments }
    if ($Name -in 'wind','ft') { $launch.WorkingDirectory = Split-Path $Exe }
    if ($Name -eq 'ft' -and $env:FORGETERM_FRAME_TIMING -eq '1') {
        # Separate diagnostic run only. Never intermix it with the latency samples.
        $launch.RedirectStandardError = Join-Path $root 'ft-frame-us.log'
    }
    $proc = Start-Process @launch
    $owned.Add($proc)
    for ($i=0; $i -lt 120; $i++) {
        $proc.Refresh()
        if ($proc.HasExited) { throw "$Name did not start a private window" }
        if ($proc.MainWindowHandle -ne 0) { break }
        Start-Sleep -Milliseconds 100
    }
    Start-Sleep -Milliseconds 900
    if ($proc.Path -ne $Exe -or !$proc.MainWindowHandle) { throw "Unexpected process for $Name" }
    if ($Name -eq 'ft') { Assert-ProbeForgeHost $proc }
    if ($Name -eq 'wind') {
        if ($ExpandStockWindDock) {
            # Only for unmodified 2.7.0, 100% display scaling. Target this new HWND only.
            Add-Type 'using System;using System.Runtime.InteropServices;public class WindDock { [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h,IntPtr a,int x,int y,int w,int height,uint f); [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h,uint m,IntPtr w,IntPtr l); }'
            $handle = $proc.MainWindowHandle
            [void][WindDock]::SetWindowPos($handle,0,100,70,1120,680,20)
            Start-Sleep -Milliseconds 600
            $point = (413 -shl 16) + 1055
            [void][WindDock]::PostMessage($handle,513,1,$point)
            [void][WindDock]::PostMessage($handle,514,0,$point)
            Start-Sleep -Milliseconds 600
        } else {
            [void](Read-Host 'Maximize the bottom Shell pane in the NEW WindTerm window, then hit Enter here')
        }
    }
    return [pscustomobject]@{ Name=$Name; Process=$proc }
}

function Invoke-ProbeWindow($Window,$Pass) {
    $proc = $Window.Process
    $proc.Refresh()
    if ($proc.HasExited -or !$proc.MainWindowHandle) { throw 'Private test window is gone' }
    $parent = $proc.Id
    if ($Window.Name -eq 'wind') {
        $agents = @(Get-CimInstance Win32_Process -Filter "ParentProcessId=$parent AND Name='winpty-agent.exe'")
        if ($agents.Count -ne 1 -or $agents[0].ExecutablePath -ne (Join-Path (Split-Path $proc.Path) 'winpty-agent.exe')) { throw 'Missing private WinPTY agent' }
        $parent = $agents[0].ProcessId
    }
    $shells = @(Get-CimInstance Win32_Process -Filter "ParentProcessId=$parent AND Name='cmd.exe'")
    if ($shells.Count -ne 1 -or $shells[0].ExecutablePath -ne "$env:SystemRoot\System32\cmd.exe") { throw 'Expected one private local CMD' }
    $label = "$($Window.Name)-$Pass"
    $argv = @('dispatch',$shells[0].ProcessId,$proc.Id,$proc.MainWindowHandle.ToInt64(),$label)
    if ($Window.Name -eq 'wind') { $argv += $parent }
    & $probe @argv
    if ($LASTEXITCODE -ne 0) { throw "Dispatch failed: $label" }
    $result = Join-Path $root "$label.csv"
    for ($i=0; $i -lt 800; $i++) {
        Start-Sleep -Milliseconds 150
        if ((Test-Path -LiteralPath $result) -and (Get-Content -LiteralPath $result -Tail 1) -match '^(done|failed)') {
            Read-ProbeResult $result
            Start-Sleep -Milliseconds 500
            return
        }
    }
    throw "Timed out. Check the private test window for $label"
}

if (!$ForgeTerm -and !$WindTermZip -and !$WezTermZip -and !$WindowsTerminalZip) { throw 'Provide at least one executable or ZIP' }
$root = Join-Path $env:TEMP ("eda_work\ftc-" + [guid]::NewGuid().ToString('N').Substring(0,12))
$probe = Join-Path $root 'compare.exe'
$owned = [Collections.Generic.List[Diagnostics.Process]]::new()
$windows = [Collections.Generic.List[object]]::new()
$previous = @{}
foreach ($key in 'TEMP','TMP','FORGETERM_CONFIG_DIR','FORGETERM_CONFIG_FILE','HOME','USERPROFILE','APPDATA','LOCALAPPDATA') { $previous[$key] = [Environment]::GetEnvironmentVariable($key) }
try {
    [void](New-Item -ItemType Directory -Path $root)
    Write-Host "Isolated runs: $root"
    $env:TEMP=$root
    $env:TMP=$root
    & rustc --edition 2024 -O (Join-Path $PSScriptRoot 'terminal-compare.rs') -o $probe
    if ($LASTEXITCODE -ne 0) { throw 'rustc failed' }
    if ($WindowsTerminalZip) {
        $wt=Expand-ProbePackage $WindowsTerminalZip '8531822D3BF87625874DBFFEE632260D2390CA3B8CF67B0D2176957376C794CF' 'wt' 'WindowsTerminal.exe'
        [void](New-Item -ItemType File -Path (Join-Path (Split-Path $wt) '.portable') -Force)
    }
    if ($WezTermZip) {
        $wez=Expand-ProbePackage $WezTermZip '57e5d03b585303d81e8b8e96d1230362852eb39aca92b3b29c7a42cfb82f9ac4' 'wez' 'wezterm-gui.exe'
    }
    if ($WindTermZip) {
        $wind=Expand-ProbePackage $WindTermZip 'C6D4CDEB252A6BA5CABF34BA0F29A5AC5ADD0808C75BF8254FD626AE588B102E' 'wind' 'WindTerm.exe'
        $windConfig = Join-Path (Split-Path $wind) 'profiles.config'
        @{path=(Join-Path $root 'wind-profile')} | ConvertTo-Json | Set-Content -LiteralPath $windConfig -Encoding utf8NoBOM
    }
    $env:FORGETERM_CONFIG_DIR=Join-Path $root 'ft-profile'
    $env:FORGETERM_CONFIG_FILE=$null
    $env:USERPROFILE=$root
    $env:HOME=$root
    $env:APPDATA=Join-Path $root 'AppData'
    $env:LOCALAPPDATA=Join-Path $root 'Local'
    [void](New-Item -ItemType Directory -Path $env:APPDATA,$env:LOCALAPPDATA,$env:FORGETERM_CONFIG_DIR,(Join-Path $root 'wind-profile'))
    if ($ForgeTerm) {
        . "$PSScriptRoot/../packaging/conpty.ps1"
        $ft = Copy-ProbeForgeTerm $ForgeTerm
        $windows.Add((Start-ProbeWindow 'ft' $ft @('--bench-cmd')))
    }
    if ($WindowsTerminalZip) { $windows.Add((Start-ProbeWindow 'wt' $wt @('-w','new','new-tab','cmd.exe','/D'))) }
    if ($WezTermZip) { $windows.Add((Start-ProbeWindow 'wez' $wez @('--skip-config','start','--always-new-process','--','cmd.exe','/D'))) }
    if ($WindTermZip) { $windows.Add((Start-ProbeWindow 'wind' $wind @())) }
    foreach ($pass in 'a','b') {
        foreach ($window in $windows) { Invoke-ProbeWindow $window $pass }
        $windows.Reverse()
    }
} finally {
    foreach ($proc in $owned) { if (!$proc.HasExited) { [void]$proc.CloseMainWindow() } }
    foreach ($key in $previous.Keys) { [Environment]::SetEnvironmentVariable($key,$previous[$key]) }
}
