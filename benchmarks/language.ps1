# Run only with a trusted server and SDK. Each run creates a new GPUI window,
# private fixture and language process. The desktop test verifies the jumps.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Exe,
    [Parameter(Mandatory)][string]$Server,
    [Parameter(Mandatory)][string]$Tsserver,
    [Parameter(Mandatory)][string]$Node,
    [ValidateRange(1, 50)][int]$Count = 5
)
$ErrorActionPreference = 'Stop'
$Exe = (Resolve-Path -LiteralPath $Exe).Path
$settings = @{
    FORGETERM_TS_SERVER = (Resolve-Path -LiteralPath $Server).Path
    FORGETERM_TSSERVER_PATH = (Resolve-Path -LiteralPath $Tsserver).Path
    FORGETERM_NODE = (Resolve-Path -LiteralPath $Node).Path
    FORGETERM_LSP_SMOKE = '1'
}
$work = Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'Temp/eda_work'
$case = Join-Path $work ('ft-language-' + [guid]::NewGuid())
$settings.FORGETERM_CONFIG_DIR = Join-Path $case 'state'
$settings.TEMP = $settings.TMP = $case
$previous = @{}
$cold = @()
$warm = @()
[void](New-Item -ItemType Directory -Path $case)
try {
    foreach ($key in $settings.Keys) {
        $previous[$key] = [Environment]::GetEnvironmentVariable($key, 'Process')
        [Environment]::SetEnvironmentVariable($key, $settings[$key], 'Process')
    }
    for ($i=1; $i -le $Count; $i++) {
        $log = Join-Path $case "sample-$i.log"
        $p = Start-Process -FilePath $Exe -ArgumentList '--smoke-lsp' -WindowStyle Hidden -PassThru -WorkingDirectory $case -RedirectStandardError $log
        if (!$p.WaitForExit(30000)) { throw "Timed out on sample $i" }
        $text = Get-Content -Raw -LiteralPath $log -Encoding utf8
        $text.TrimEnd()
        if ($p.ExitCode -ne 0 -or $text -notmatch 'refresh_revoked=true') { throw "Sample $i failed with exit $($p.ExitCode)" }
        if ($text -notmatch 'cold_definition_ms=(\d+)') { throw 'No definition timing' }
        $cold += [int]$Matches[1]
        if ($text -notmatch 'warm_references_ms=(\d+)') { throw 'No references timing' }
        $warm += [int]$Matches[1]
    }
    $median = [int][Math]::Ceiling($Count/2) - 1
    "typescript n=$Count cold_definition_p50_ms=$(@($cold | Sort-Object)[$median]) warm_references_p50_ms=$(@($warm | Sort-Object)[$median])"
} finally {
    foreach ($key in $previous.Keys) {
        [Environment]::SetEnvironmentVariable($key, $previous[$key], 'Process')
    }
    $resolved = (Resolve-Path -LiteralPath $case).Path
    if ((Split-Path -Parent $resolved) -eq (Resolve-Path -LiteralPath $work).Path -and
        (Split-Path -Leaf $resolved) -match '^ft-language-[a-f0-9-]{36}$') {
        Remove-Item -LiteralPath $resolved -Recurse -Force
    }
}
