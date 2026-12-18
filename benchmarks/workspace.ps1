# Run the actual GPUI save, close, restore, edit and merge flow in a new profile.
param([Parameter(Mandatory)][string]$Exe)
$ErrorActionPreference = 'Stop'
$Exe = (Resolve-Path -LiteralPath $Exe).Path
$work = Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'Temp/eda_work'
$case = Join-Path $work ('ft-layout-' + [guid]::NewGuid())
$profilePath = Join-Path $case 'state'
$oldProfile, $oldTemp, $oldTmp = $env:FORGETERM_CONFIG_DIR, $env:TEMP, $env:TMP
[void](New-Item -ItemType Directory -Path $case)
try {
    $env:TEMP = $env:TMP = $work
    $env:FORGETERM_CONFIG_DIR = $profilePath
    @('/*', 'inside', '*/', 'fn main() {}') | Set-Content -LiteralPath "$case/open.rs" -Encoding utf8NoBOM
    @('.demo {', '  color: red;', '}') | Set-Content -LiteralPath "$case/theme.css" -Encoding utf8NoBOM
    $p = Start-Process -FilePath $Exe -WorkingDirectory $case -WindowStyle Hidden -PassThru -ArgumentList '--smoke-workspace' -RedirectStandardError "$case/output.log"
    if (!$p.WaitForExit(30000)) { throw 'Workspace probe timed out' }
    Get-Content -LiteralPath "$case/output.log"
    if ($p.ExitCode -ne 0) { throw "Workspace probe exit $($p.ExitCode)" }
    $state = Get-Content -LiteralPath "$profilePath/workspace.layout" -Raw
    if ($state -match 'inside|color: red' -or (Get-Content -LiteralPath "$case/open.rs")[1] -ne 'inside') { throw 'Unexpected file content' }
    'workspace_exit=0'
} finally {
    $env:FORGETERM_CONFIG_DIR, $env:TEMP, $env:TMP = $oldProfile, $oldTemp, $oldTmp
    Remove-Item -LiteralPath "$case/open.rs","$case/theme.css","$case/output.log","$profilePath/workspace.layout","$profilePath/workspace.lock" -ErrorAction SilentlyContinue
    if ((Test-Path -LiteralPath $profilePath) -and !(Get-ChildItem -LiteralPath $profilePath -Force)) { Remove-Item -LiteralPath $profilePath }
    if (!(Get-ChildItem -LiteralPath $case -Force)) { Remove-Item -LiteralPath $case }
}
