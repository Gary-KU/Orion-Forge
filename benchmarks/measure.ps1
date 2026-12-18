param([Parameter(Mandatory)][string]$Exe)
$ErrorActionPreference = 'Stop'
$work = Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'Temp/eda_work'
[void][IO.Directory]::CreateDirectory($work)
$Exe = (Resolve-Path -LiteralPath $Exe).Path
$probe = Join-Path $work ('ft-probe-' + [guid]::NewGuid())
[void](New-Item -ItemType Directory -Path $probe)
$oldPath = $env:PATH
$oldTmp = $env:TMP
$oldTemp = $env:TEMP
try {
    $env:TMP = $env:TEMP = $probe
    $env:PATH = "$env:SystemRoot\System32;$env:SystemRoot"
    $p = Start-Process -WindowStyle Hidden -PassThru -WorkingDirectory $probe -FilePath $Exe -ArgumentList '--measure' -RedirectStandardOutput "$probe/result.log" -RedirectStandardError "$probe/error.log"
    Start-Sleep -Milliseconds 1650
    if ($p.HasExited) { throw "Early exit $($p.ExitCode) $(Get-Content "$probe/error.log" -Raw)" }
    $p.Refresh()
    $before = $p.TotalProcessorTime
    $timer = [Diagnostics.Stopwatch]::StartNew()
    Start-Sleep -Milliseconds 5000
    $p.Refresh()
    $delta = ($p.TotalProcessorTime - $before).TotalMilliseconds
    $duration = $timer.Elapsed.TotalMilliseconds
    $ws = $p.WorkingSet64
    $privateMem = $p.PrivateMemorySize64
    $peak = $p.PeakWorkingSet64
    if (!$p.WaitForExit(10000)) {throw 'Measurement timed out'}
    if ($p.ExitCode -ne 0) { throw "Exit $($p.ExitCode) $(Get-Content "$probe/error.log" -Raw)" }
    [pscustomobject]@{FirstFrameProbe=(Get-Content "$probe/result.log" -Raw); WorkingSetMiB=[Math]::Round($ws / 1MB,2); PeakWorkingSetMiB=[Math]::Round($peak / 1MB,2); PrivateBytesMiB=[Math]::Round($privateMem / 1MB,2); CpuMs=$delta; ElapsedMs=$duration; Exit=$p.ExitCode}
} finally {
    $env:PATH = $oldPath
    $env:TEMP = $oldTemp
    $env:TMP = $oldTmp
    Remove-Item -LiteralPath "$probe/result.log","$probe/error.log" -Force -ErrorAction SilentlyContinue
    if (!(Get-ChildItem $probe -Force)) {Remove-Item -LiteralPath $probe}
}
