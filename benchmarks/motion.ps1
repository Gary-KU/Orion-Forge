#requires -Version 7.4
# Run binaries carrying the same --motion probe. Action uses nanoseconds,
# GPUI scene recording and total time use microseconds. Export only full runs.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidateNotNullOrEmpty()][string]$Exe,
    [ValidateNotNullOrEmpty()][string]$Baseline,
    [ValidateRange(1, 20)][int]$Rounds = 3
)
$ErrorActionPreference = 'Stop'

function ConvertFrom-MotionProbe {
    param([string[]]$Lines, [string]$Variant, [int]$Round)

    $name = "$Variant round $Round"
    $views = @($Lines -cmatch '^motion: viewport=')
    $idle = @($Lines -cmatch '^motion: idle_ms=')
    $rows = @($Lines -cmatch '^motion: mode=')
    if ($views.Count -ne 1 -or $idle.Count -ne 1 -or $rows.Count -ne 4) {
        throw "$name requires one viewport, one idle sample and four measurements"
    }
    $jumps = @($Lines -cmatch '^marker: ')
    if ($jumps.Count -ne 2 -or @($jumps -cmatch '^marker: from=0 to=99 ').Count -ne 1 -or
        @($jumps -cmatch '^marker: from=99 to=0 ').Count -ne 1) {
        throw "Missing forward/reverse first-frame checks for $name"
    }
    $visible = @($jumps -cmatch ' visible=true$').Count
    if ($Variant -eq 'candidate' -and $visible -ne 2) { throw "Active marker clipped in $name" }
    $decimal = '([0-9]+(?:\.[0-9]+)?)'
    if ($views[0] -cnotmatch "^motion: viewport=(Size \{ $($decimal)px × $($decimal)px \} scale=$decimal)$") {
        throw "Invalid viewport in $name"
    }
    $viewport = $Matches[1]
    foreach ($i in 2..4) {
        $value = [double]::Parse($Matches[$i], [cultureinfo]::InvariantCulture)
        if ($value -le 0 -or ![double]::IsFinite($value)) { throw "Invalid dimensions in $name" }
    }
    if ($idle[0] -cnotmatch '^motion: idle_ms=([0-9]+) callbacks=([0-9]+) pending=false$') {
        throw "Missing idle counters or pending work in $name"
    }
    $duration = [long]$Matches[1]
    $callbacks = [long]$Matches[2]
    if ($duration -lt 480) { throw "Short idle observation in $name" }

    $pattern = '^motion: mode=(select|scroll) bg=(plain|forest) tabs=([0-9]+) samples=([0-9]+)' +
        ' action_p50_ns=([0-9]+) action_p95_ns=([0-9]+) action_p99_ns=([0-9]+)' +
        ' draw_p50_us=([0-9]+) draw_p95_us=([0-9]+) draw_p99_us=([0-9]+)' +
        ' total_p50_us=([0-9]+) total_p95_us=([0-9]+) total_p99_us=([0-9]+)$'
    $seen = @{}
    foreach ($row in $rows) {
        if ($row -cnotmatch $pattern) { throw "Invalid measurement in $name ($row)" }
        $mode = $Matches[1]
        $bg = $Matches[2]
        $group = "$mode/$bg"
        if ($seen.ContainsKey($group)) { throw "Duplicate $group in $name" }
        $seen[$group] = $true
        $tabs = [int]$Matches[3]
        $samples = [int]$Matches[4]
        if ($tabs -ne 100 -or $samples -ne 640) { throw "Unexpected workload for $group in $name" }
        $p = foreach ($i in 5..13) { [long]$Matches[$i] }
        foreach ($i in 0, 3, 6) {
            if ($p[$i] -le 0 -or $p[$i] -gt $p[$i+1] -or $p[$i+1] -gt $p[$i+2]) {
                throw "Invalid percentiles for $group in $name"
            }
        }
        # Percentiles are not additive. Compare each component individually.
        foreach ($i in 0..2) {
            if ($p[$i+6] -lt $p[$i+3] -or $p[$i+6] -lt [math]::Floor($p[$i] / 1000)) {
                throw "Invalid total duration for $group in $name"
            }
        }
        [pscustomobject]@{
            Variant = $Variant
            Round = $Round
            Mode = $mode
            Bg = $bg
            Tabs = $tabs
            Samples = $samples
            ActionP50_ns = $p[0]
            ActionP95_ns = $p[1]
            ActionP99_ns = $p[2]
            DrawP50_us = $p[3]
            DrawP95_us = $p[4]
            DrawP99_us = $p[5]
            TotalP50_us = $p[6]
            TotalP95_us = $p[7]
            TotalP99_us = $p[8]
            Idle_ms = $duration
            Callbacks = $callbacks
            VisibleJumps = $visible
            Viewport = $viewport
        }
    }
}

$programs = @{ candidate = (Get-Item -LiteralPath $Exe).FullName }
if ($Baseline) { $programs.baseline = (Get-Item -LiteralPath $Baseline).FullName }
$work = Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'Temp/eda_work'
$root = Get-Item -LiteralPath $work -Force
if (!$root.PSIsContainer -or $root.LinkType) { throw 'Unexpected work directory' }
$case = Join-Path $root.FullName ('ft-motion-' + [guid]::NewGuid())
$previous = $env:TEMP, $env:TMP, $env:FORGETERM_CONFIG_DIR
$results = [Collections.Generic.List[object]]::new()
$viewport = $null
$process = $null
[void](New-Item -ItemType Directory -Path $case)
try {
    $env:TEMP = $env:TMP = $case
    for ($round = 1; $round -le $Rounds; $round++) {
        $order = if ($round % 2) { 'baseline', 'candidate' } else { 'candidate', 'baseline' }
        foreach ($label in $order) {
            if (!$programs.ContainsKey($label)) { continue }
            $env:FORGETERM_CONFIG_DIR = Join-Path $case ('hosts-probe-' + [guid]::NewGuid())
            $log = Join-Path $case "$label-$round.log"
            $process = Start-Process -FilePath $programs[$label] -ArgumentList '--smoke-appearance --motion' -WindowStyle Hidden -PassThru -WorkingDirectory $case -RedirectStandardError $log
            if (!$process.WaitForExit(90000)) {
                throw "$label round $round still running after 90s (PID $($process.Id), log $log)"
            }
            $process.WaitForExit()
            $code = $process.ExitCode
            $process.Dispose()
            $process = $null
            $lines = @(Get-Content -LiteralPath $log -Encoding utf8)
            try {
                if ($code -ne 0) { throw "$label round $round exited with code $code" }
                $batch = @(ConvertFrom-MotionProbe -Lines $lines -Variant $label -Round $round)
                foreach ($row in $batch) {
                    if ($null -eq $viewport) { $viewport = $row.Viewport }
                    if ($row.Viewport -cne $viewport) {
                        throw "Viewport mismatch in $label round $round ($($row.Viewport) vs $viewport)"
                    }
                    $results.Add($row)
                }
            } catch {
                $lines | Select-Object -Last 12 | Write-Warning
                throw
            } finally {
                $dir = Get-Item -LiteralPath $case -Force
                $file = Get-Item -LiteralPath $log -Force
                if ($dir.Parent.FullName -ne $root.FullName -or $dir.LinkType -or
                    $file.DirectoryName -ne $case -or $file.PSIsContainer -or $file.LinkType) {
                    throw 'Unexpected motion log path'
                }
                Remove-Item -LiteralPath $file.FullName -Force
            }
        }
    }
} finally {
    $env:TEMP, $env:TMP, $env:FORGETERM_CONFIG_DIR = $previous
    $dir = Get-Item -LiteralPath $case -Force
    if ($dir.Parent.FullName -ne $root.FullName -or $dir.LinkType -or $dir.Name -notmatch '^ft-motion-[0-9a-f-]{36}$') {
        throw 'Unexpected scratch path'
    }
    # A timed-out process keeps ownership of its log and working directory.
    if (!$process -and !(Get-ChildItem -LiteralPath $case -Force)) {
        [IO.Directory]::Delete($dir.FullName, $false)
    }
}
$results
