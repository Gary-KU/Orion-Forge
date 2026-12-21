#requires -Version 7.4
# Compare two release binaries containing the same --smoke-appearance --density probe.
# Running without -Baseline also checks that the active session survives a section change.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Exe,
    [string]$Baseline,
    [ValidateRange(1,20)][int]$Rounds = 3
)
$ErrorActionPreference = 'Stop'
$work = Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'Temp/eda_work'
$root = (Get-Item -LiteralPath $work -Force).FullName
$case = Join-Path $root ('ft-density-' + [guid]::NewGuid())
$programs = @{candidate=(Get-Item -LiteralPath $Exe).FullName}
if ($Baseline) { $programs.baseline = (Get-Item -LiteralPath $Baseline).FullName }
$prev = $env:TEMP, $env:TMP, $env:FORGETERM_CONFIG_DIR
[void](New-Item -ItemType Directory -Path $case)
try {
    $env:TEMP = $env:TMP = $case
    for ($round=1; $round -le $Rounds; $round++) {
        $order = if ($round%2) { 'baseline','candidate' } else { 'candidate','baseline' }
        foreach ($label in $order) {
            if (!$programs.ContainsKey($label)) { continue }
            $log = Join-Path $case "$label-$round.log"
            $env:FORGETERM_CONFIG_DIR = Join-Path $case "$label-$round"
            $proc = Start-Process -FilePath $programs[$label] -ArgumentList '--smoke-appearance --density' -WorkingDirectory $case -WindowStyle Hidden -PassThru -RedirectStandardError $log
            if (!$proc.WaitForExit(30000)) { throw "$label still running after 30s" }
            $lines = Get-Content -LiteralPath $log
            $measurements = @($lines -match '^density: tabs=')
            $views = @($lines -match '^density: session=100')
            if ($proc.ExitCode -ne 0 -or $measurements.Count -ne 2 -or $views.Count -ne 2) {
                $lines | Select-Object -Last 14 | Write-Warning
                throw "Missing or failed density test in $label"
            }
            if ($label -eq 'candidate' -and @($views -match 'active_visible=true').Count -ne 2) {
                throw 'Active session is outside the sidebar'
            }
            foreach ($row in $measurements) {
                if ($row -notmatch 'tabs=(\d+) samples=(\d+) p50_us=(\d+) p95_us=(\d+) p99_us=(\d+)') { throw "Unknown result $row" }
                [pscustomobject]@{
                    Variant=$label; Round=$round; Tabs=[int]$Matches[1]; Samples=[int]$Matches[2]
                    P50_us=[int]$Matches[3]; P95_us=[int]$Matches[4]; P99_us=[int]$Matches[5]
                    Session100VisibleAfterReturn=($views[-1] -match 'active_visible=true')
                    Viewport=($lines -match '^density: viewport=')[0]
                }
            }
        }
    }
} finally {
    $env:TEMP, $env:TMP, $env:FORGETERM_CONFIG_DIR = $prev
    $dir = Get-Item -LiteralPath $case -Force
    if ($dir.Parent.FullName -ne $root -or $dir.FullName -ne $case -or $dir.LinkType -or $dir.Name -notmatch '^ft-density-[0-9a-f-]{36}$') {
        throw 'Unexpected scratch path'
    }
    Remove-Item -LiteralPath $dir.FullName -Recurse -Force
}
