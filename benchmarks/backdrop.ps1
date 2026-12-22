#requires -Version 7.4
# Replays the real GPUI preview pipeline. Memory is for the entire smoke
# process including fixture generation, window initialization and GPUI.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Exe,
    [ValidateRange(1, 30)][int]$Rounds = 5
)
$ErrorActionPreference = 'Stop'
$bin = (Get-Item -LiteralPath $Exe).FullName
$work = Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'Temp/eda_work'
$root = Get-Item -LiteralPath $work -Force
if (!$root.PSIsContainer -or $root.LinkType) { throw 'Unexpected work directory' }
$case = Join-Path $root.FullName ('ft-backdrop-' + [guid]::NewGuid())
$previous = $env:TEMP, $env:TMP, $env:FORGETERM_CONFIG_DIR
[void](New-Item -ItemType Directory -Path $case)
try {
    $env:TEMP = $env:TMP = $case
    for ($round = 1; $round -le $Rounds; $round++) {
        $env:FORGETERM_CONFIG_DIR = Join-Path $case ('hosts-probe-' + [guid]::NewGuid())
        $log = Join-Path $case "$round.log"
        $process = Start-Process -FilePath $bin -ArgumentList '--smoke-backdrop' -WindowStyle Hidden -PassThru -WorkingDirectory $case -RedirectStandardError $log
        $timer = [Diagnostics.Stopwatch]::StartNew()
        [long]$peak = 0
        [long]$private = 0
        while (!$process.WaitForExit(40)) {
            if ($timer.Elapsed.TotalSeconds -gt 60) { throw 'Backdrop smoke still running after 60 seconds' }
            try {
                $process.Refresh()
                $peak = [Math]::Max($peak, $process.PeakWorkingSet64)
                $private = [Math]::Max($private, $process.PrivateMemorySize64)
            } catch {
                if (!$process.HasExited) { throw }
            }
        }
        $process.WaitForExit()
        $lines = Get-Content -LiteralPath $log
        $jpeg = @($lines -match '^backdrop: JPEG ')
        if ($process.ExitCode -ne 0 -or $peak -le 0 -or $private -le 0 -or
            !($lines -match '^backdrop: stop_preserves_edits=true close_cancels_decode=true .*invalid_kept=true themes=14 .*cleanup=true$') -or
            (Test-Path -LiteralPath $env:FORGETERM_CONFIG_DIR) -or $jpeg.Count -ne 1 -or
            $jpeg[0] -notmatch '^backdrop: JPEG 3840x2160 -> 2560x1440 request_to_idle=([0-9.]+) ms ') {
            $lines | Select-Object -Last 12 | Write-Warning
            throw "Invalid backdrop result in round $round"
        }
        [pscustomobject]@{
            Round = $round
            RequestToIdle_ms = [double]::Parse($Matches[1], [cultureinfo]::InvariantCulture)
            ObservedPeakWorkingSet_MiB = [math]::Round($peak / 1MB, 2)
            SampledPrivateMax_MiB = [math]::Round($private / 1MB, 2)
            ExitCode = $process.ExitCode
        }
        $process.Dispose()
        $process = $null
        Remove-Item -LiteralPath $log -Force
    }
} finally {
    $env:TEMP, $env:TMP, $env:FORGETERM_CONFIG_DIR = $previous
    $dir = Get-Item -LiteralPath $case -Force
    if ($dir.Parent.FullName -ne $root.FullName -or $dir.LinkType -or $dir.Name -notmatch '^ft-backdrop-[0-9a-f-]{36}$') {
        throw 'Unexpected scratch path'
    }
    # Leave a failed case for diagnosis. Never remove an active or foreign file.
    if (!$process -and !(Get-ChildItem -LiteralPath $case -Force)) {
        [IO.Directory]::Delete($dir.FullName, $false)
    }
}
