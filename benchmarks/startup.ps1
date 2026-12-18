# Same GPUI executable and smoke workload in both modes. Skip only the
# eight-second idle measurement after the first frame probe.
param(
    [Parameter(Mandatory)][string]$Exe,
    [ValidateRange(1, 25)][int]$Rounds = 3
)
$ErrorActionPreference = 'Stop'
$Exe = (Resolve-Path -LiteralPath $Exe).Path
$work = Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'Temp/eda_work'
$probe = Join-Path $work ('ft-startup-' + [guid]::NewGuid())
[void][IO.Directory]::CreateDirectory($probe)
$originalPath, $originalTemp, $originalTmp = $env:PATH, $env:TEMP, $env:TMP
try {
    $env:PATH = "$env:SystemRoot\System32;$env:SystemRoot"
    $env:TEMP = $env:TMP = $probe
    for ($i = 0; $i -lt $Rounds; $i++) {
        foreach ($mode in @('serial', 'parallel', 'parallel', 'serial')) {
            $flag = if ($mode -eq 'serial') { '--measure-serial' } else { '--measure' }
            $p = Start-Process -FilePath $Exe -ArgumentList "$flag --brief" -WindowStyle Hidden -WorkingDirectory $probe -PassThru -RedirectStandardOutput "$probe/times.log" -RedirectStandardError "$probe/errors.log"
            if (!$p.WaitForExit(20000)) { throw 'Startup test timed out' }
            if ($p.ExitCode -ne 0) { throw "Exit $($p.ExitCode) $(Get-Content "$probe/errors.log" -Raw)" }
            $raw = Get-Content -LiteralPath "$probe/times.log" -Raw
            $values = [ordered]@{ Round = $i + 1; Mode = $mode }
            foreach ($m in [regex]::Matches($raw, '([a-z_]+_us)=(\d+)')) {
                $values[$m.Groups[1].Value] = [long]$m.Groups[2].Value
            }
            if ($values.Count -ne 11 -or $values.pty_ready_us -lt $values.pty_begin_us -or $values.first_result_us -lt $values.result_us) { throw "Invalid timing record $raw" }
            [pscustomobject]$values
        }
    }
} finally {
    $env:PATH, $env:TEMP, $env:TMP = $originalPath, $originalTemp, $originalTmp
    Remove-Item -LiteralPath "$probe/times.log","$probe/errors.log" -ErrorAction SilentlyContinue
    if (!(Get-ChildItem -LiteralPath $probe -Force)) { Remove-Item -LiteralPath $probe }
}
