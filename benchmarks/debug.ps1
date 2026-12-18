# Windows x64. Pass only trusted ForgeTerm and LLDB installations.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Exe,
    [Parameter(Mandatory)][string]$Adapter
)
$ErrorActionPreference = 'Stop'
$app = (Resolve-Path -LiteralPath $Exe).Path
$lldb = (Resolve-Path -LiteralPath $Adapter).Path
$source = (Resolve-Path -LiteralPath "$PSScriptRoot/debuggee.rs").Path
$work = Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'Temp/eda_work'
$case = Join-Path $work ('ft-debug-' + [guid]::NewGuid())
$target = Join-Path $case 'debuggee.exe'
$output = Join-Path $case 'debug.log'
$saved = @{}
foreach ($key in 'TEMP','TMP','PATH','FORGETERM_CONFIG_DIR','FORGETERM_LLDB_DAP','FORGETERM_TEST_DEBUGGEE','FORGETERM_TEST_SOURCE') {
    $saved[$key] = [Environment]::GetEnvironmentVariable($key, 'Process')
}
[void](New-Item -ItemType Directory -Path $case)
try {
    $env:TEMP = $env:TMP = $case
    $env:FORGETERM_CONFIG_DIR = $case
    $env:FORGETERM_LLDB_DAP = $lldb
    $env:FORGETERM_TEST_SOURCE = $source
    $env:FORGETERM_TEST_DEBUGGEE = $target
    & rustc --edition 2024 -g -C opt-level=0 -o $target $source
    if ($LASTEXITCODE -ne 0) { throw 'Failed to compile the Rust fixture' }
    $env:PATH = "$env:WINDIR;$env:WINDIR\System32"
    $p = Start-Process -FilePath $app -ArgumentList '--smoke-dap' -WorkingDirectory $case -PassThru -WindowStyle Hidden -RedirectStandardError $output
    if (!$p.WaitForExit(65000)) { throw 'Fixture timed out' }
    $lines = Get-Content -LiteralPath $output
    $lines
    if ($p.ExitCode -ne 0 -or
        $lines -notcontains 'DAP UI: relaunch=true shift_f5=true stopped=true' -or
        $lines -notcontains 'DAP UI: multiple=true shift_f9=true cleared=true') {
        throw "Debugger test incomplete, exit $($p.ExitCode)"
    }
    'debugger_exit=0'
} finally {
    foreach ($key in $saved.Keys) {
        [Environment]::SetEnvironmentVariable($key, $saved[$key], 'Process')
    }
    foreach ($file in $output,$target,"$case/debuggee.pdb") {
        if (Test-Path -LiteralPath $file -PathType Leaf) { Remove-Item -LiteralPath $file }
    }
    if (!(Get-ChildItem -LiteralPath $case -Force)) { Remove-Item -LiteralPath $case }
}
