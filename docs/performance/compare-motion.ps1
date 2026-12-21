# Run after cargo build --locked --offline --release -p forgeterm.
# Requires a new output directory. No access to a user's GUI or settings.
param(
    [Parameter(Mandatory)][string] $Executable,
    [Parameter(Mandatory)][string] $Results
)
$ErrorActionPreference = 'Stop'
if (!$IsWindows) { throw "Windows ConPTY and GPU Engine counters required" }
$binary = (Resolve-Path -LiteralPath $Executable).Path
if (!(Test-Path -LiteralPath $binary -PathType Leaf) -or
    ![IO.Path]::IsPathFullyQualified($Results) -or (Test-Path -LiteralPath $Results)) {
    throw "Expected ForgeTerm.exe and a new absolute results directory"
}
$tmp = [IO.Directory]::CreateDirectory($Results).FullName
function Invoke-ForgeMetrics([string]$cfg,[string]$mode,[int]$rep){
    $env:FORGETERM_MOTION_AB=$mode
    $env:FORGETERM_CONFIG_DIR="$tmp/perf-$cfg-$mode-$rep"
    $log="$tmp/ab-$cfg-$mode-$rep.log"
    $exe=$binary
    $p=Start-Process -FilePath $exe -ArgumentList '--smoke-appearance --motion-compare' -WorkingDirectory $tmp -PassThru -WindowStyle Hidden -RedirectStandardError $log
    $summary="IDLE valid=False"
    $clock=[Diagnostics.Stopwatch]::StartNew()
    while(!$p.HasExited -and $clock.Elapsed.TotalSeconds -lt 18 -and !(Select-String -SimpleMatch 'IDLE_BEGIN' -LiteralPath $log -Quiet)) {Start-Sleep -Milliseconds 60}
    if(!$p.HasExited){
        $category=[Diagnostics.PerformanceCounterCategory]::new('GPU Engine')
        $name=$category.GetInstanceNames() | Where-Object {$_ -like "pid_$($p.Id)_*engtype_3d"}|Select-Object -First 1
        $gpu='n/a'
        if($name){$counter=[Diagnostics.PerformanceCounter]::new('GPU Engine','Running Time',$name,$true);$first=$counter.NextSample()}
        $p.Refresh()
        $a=$p.TotalProcessorTime.TotalMilliseconds
        $start=$clock.Elapsed.TotalMilliseconds
        Start-Sleep -Milliseconds 2750
        $p.Refresh()
        $dt=$clock.Elapsed.TotalMilliseconds-$start
        $ticks=$p.TotalProcessorTime.TotalMilliseconds-$a
        $ws=$p.WorkingSet64
        $private=$p.PrivateMemorySize64
        if($name){$last=$counter.NextSample();$counter.Dispose();if($last.RawValue -ge $first.RawValue -and $last.TimeStamp100nSec -gt $first.TimeStamp100nSec){$gpu=[math]::Round(100.0*($last.RawValue-$first.RawValue)/($last.TimeStamp100nSec-$first.TimeStamp100nSec),5)}}
        $valid=$name -and !(Select-String -SimpleMatch 'IDLE_END' -LiteralPath $log -Quiet)
        $summary="IDLE engine=$name elapsed_ms=$([math]::Round($clock.Elapsed.TotalMilliseconds)) valid=$valid sample_ms=$([math]::Round($dt,2)) cpu_ms=$ticks cpu_pct_one_core=$([math]::Round($ticks*100.0/$dt,5)) gpu3D_pct=$gpu ws_mb=$([math]::Round($ws/1MB,2)) private_mb=$([math]::Round($private/1MB,2))"
    }
    if(!$p.WaitForExit(45000)){throw "timeout $mode"}
    if ($p.ExitCode -ne 0 -or !(Select-String -SimpleMatch 'MOTION_AB_END' -LiteralPath $log -Quiet)){Get-Content $log -TotalCount 35;throw "$mode failed $($p.ExitCode)"}
    Add-Content $log $summary; Add-Content $log "exit=$($p.ExitCode)"
    Write-Output "$mode/$rep $summary"
    Get-Content $log|Select-String 'phase=PTY.*metric='|ForEach-Object Line
}

$prior = $env:FORGETERM_CONFIG_DIR, $env:FORGETERM_MOTION_AB, $env:TEMP, $env:TMP
try {
    $env:TEMP = $env:TMP = $tmp
    foreach ($mode in 'off','on','trial') { Invoke-ForgeMetrics release $mode 1 }
    foreach ($mode in 'trial','on','off') { Invoke-ForgeMetrics release $mode 2 }
} finally {
    $env:FORGETERM_CONFIG_DIR,$env:FORGETERM_MOTION_AB,$env:TEMP,$env:TMP = $prior
}
