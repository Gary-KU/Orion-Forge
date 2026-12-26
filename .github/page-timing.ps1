$ErrorActionPreference = 'Stop'
$env:FORGETERM_CONFIG_DIR = Join-Path ([IO.Path]::GetTempPath()) ('hosts-probe-' + [guid]::NewGuid())
$log = Join-Path ([IO.Path]::GetTempPath()) ('page-timing-' + [guid]::NewGuid() + '.log')
$app = (Resolve-Path 'target/release/forgeterm.exe').Path
$process = Start-Process -FilePath $app -ArgumentList '--smoke-settings --page-timing' -WindowStyle Hidden -PassThru -RedirectStandardError $log
if (!$process.WaitForExit(90000)) {
    $process.Kill()
    throw 'Settings timing probe timed out'
}
$output = Get-Content -Raw -LiteralPath $log
Write-Output $output
if ($process.ExitCode -ne 0 -or !$output -or $output -notmatch 'frames=(\d+) median=(\d+)us p95=(\d+)us') {
    throw 'Settings timing probe failed or returned no measurements'
}
# Release CPU layout + paint only. Allow headroom for slower hosted runners.
if ([int]$Matches[1] -lt 90 -or [int]$Matches[2] -gt 10000 -or [int]$Matches[3] -gt 16667) {
    throw 'Expected >=90 frames, median <=10 ms and p95 <=16.667 ms'
}
