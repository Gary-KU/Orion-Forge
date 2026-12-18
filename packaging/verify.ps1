# Exercise the actual installer in extraction-only mode, including a Unicode path.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string] $Setup,
    [Parameter(Mandatory)][string] $Executable,
    [Parameter(Mandatory)][string] $WorkDir,
    [switch] $SmokeTest
)

$ErrorActionPreference = 'Stop'
$Setup = (Get-Item -LiteralPath $Setup).FullName
$Executable = (Get-Item -LiteralPath $Executable).FullName
$root = (Resolve-Path -LiteralPath $WorkDir).ProviderPath
$scratch = Join-Path $root ("ft-verify-" + [guid]::NewGuid().ToString('N'))
$destination = Join-Path $scratch '预览 测试'
$registration = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\{90047B01-4CBC-412C-B064-5C50DD711708}_is1'
$shortcut = Join-Path ([Environment]::GetFolderPath('Programs')) 'ForgeTerm.lnk'
$registered = Test-Path -LiteralPath $registration
$linked = Test-Path -LiteralPath $shortcut
$oldTemp = $env:TEMP
$oldTmp = $env:TMP

function Invoke-Extraction([string] $LogName) {
    $log = Join-Path $scratch $LogName
    $options = @('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/EXTRACTONLY=1', '/LANG=zhcn',
        ('/DIR="{0}"' -f $destination), ('/LOG="{0}"' -f $log))
    $process = Start-Process -FilePath $Setup -WindowStyle Hidden -PassThru -WorkingDirectory $scratch -ArgumentList $options
    if (-not $process.WaitForExit(60000)) { throw 'Installer timed out' }
    return $process.ExitCode
}

New-Item -ItemType Directory -Path $scratch | Out-Null
try {
    $env:TEMP = $env:TMP = $scratch
    $exit = Invoke-Extraction 'extract.log'
    if ($exit -ne 0) { throw "Extraction failed with code $exit" }
    Write-Output "extract_exit=$exit"
    $retry = Invoke-Extraction 'retry.log'
    $retryLog = Get-Content -LiteralPath "$scratch/retry.log" -Encoding UTF8 -Raw
    if ($retry -eq 0 -or $retryLog -notmatch '请选用空的本地文件夹') {
        throw "Non-empty directory guard failed, code $retry"
    }
    Write-Output "nonempty_dir_rejected=true exit=$retry"

    $expected = @{ 'ForgeTerm.exe' = $Executable }
    foreach ($file in 'notices.zip', 'packages.csv', 'files.csv', 'README.md') {
        $expected["docs/licenses/$file"] = "$PSScriptRoot/../docs/licenses/$file"
    }
    $actual = @(Get-ChildItem -LiteralPath $destination -Recurse -File -Force)
    if ($actual.Count -ne $expected.Count) { throw "Unexpected file count $($actual.Count)" }
    foreach ($file in $expected.Keys) {
        $hash = (Get-FileHash -LiteralPath "$destination/$file").Hash
        if ($hash -ne (Get-FileHash -LiteralPath $expected[$file]).Hash) {
            throw "Hash mismatch: $file"
        }
    }
    if ($registered -ne (Test-Path -LiteralPath $registration) -or $linked -ne (Test-Path -LiteralPath $shortcut)) {
        throw 'Extraction changed installation or shortcut presence'
    }
    Write-Output "verified_files=$($actual.Count) registry_presence_unchanged=true shortcut_presence_unchanged=true"

    if ($SmokeTest) {
        $proc = Start-Process -FilePath "$destination/ForgeTerm.exe" -ArgumentList '--smoke-test' -WorkingDirectory $scratch -WindowStyle Hidden -PassThru
        if (-not $proc.WaitForExit(60000)) { throw 'Smoke test timed out' }
        if ($proc.ExitCode -ne 0) { throw "Smoke test failed with code $($proc.ExitCode)" }
        Write-Output "smoke_exit=$($proc.ExitCode)"
    }
} finally {
    $env:TEMP = $oldTemp
    $env:TMP = $oldTmp
    $actualPath = (Resolve-Path -LiteralPath $scratch).ProviderPath
    if ($actualPath -eq $scratch -and (Split-Path -Path $actualPath -Parent) -eq $root) {
        Remove-Item -LiteralPath $actualPath -Recurse -Force
    }
}
