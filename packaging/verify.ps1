# Exercise the actual installer in extraction-only mode, including a Unicode path.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string] $Setup,
    [Parameter(Mandatory)][string] $Executable,
    [Parameter(Mandatory)][string] $WorkDir,
    [switch] $SmokeTest,
    [string] $ConPtyDir,
    [string] $ClangdBundleDir,
    [string] $CtagsBundleDir,
    [string] $JdtlsBundleDir
)

$ErrorActionPreference = 'Stop'
$Setup = (Get-Item -LiteralPath $Setup).FullName
$Executable = (Get-Item -LiteralPath $Executable).FullName
if ($ConPtyDir) {
    . "$PSScriptRoot/conpty.ps1"
    $ConPtyDir = Get-ForgeConPtyDirectory $ConPtyDir
    Assert-ForgeConPtyDirectory $ConPtyDir
}
$components = [ordered]@{}
if ($ClangdBundleDir -or $CtagsBundleDir -or $JdtlsBundleDir) {
    . "$PSScriptRoot/bundle.ps1"
    foreach ($entry in @{clangd=$ClangdBundleDir;ctags=$CtagsBundleDir;jdtls=$JdtlsBundleDir}.GetEnumerator()) {
        if (-not $entry.Value) { continue }
        $arch = Read-ForgeToolManifest -Directory $entry.Value -Name $entry.Key
        $components[$entry.Key] = @{
            Root=(Get-Item -LiteralPath $entry.Value).FullName
            Dest="tools/$($entry.Key)-linux-$arch"
        }
    }
}
$allowedRoot = Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'Temp\eda_work'
function Get-VerificationDirectory([string] $Path) {
    $dir = Get-Item -LiteralPath $Path -Force
    if ($dir -isnot [IO.DirectoryInfo]) { throw 'Expected a local work directory' }
    $full = $dir.FullName.TrimEnd('\')
    if ($full -ne $allowedRoot -and -not $full.StartsWith($allowedRoot + '\', [StringComparison]::OrdinalIgnoreCase)) {
        throw "Verification requires a directory under $allowedRoot"
    }
    for ($item = $dir; $null -ne $item; $item = $item.Parent) {
        if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) {
            throw "Linked work directory rejected: $($item.FullName)"
        }
    }
    return $full
}

function Assert-VerificationTree([IO.DirectoryInfo] $Directory) {
    foreach ($item in $Directory.GetFileSystemInfos()) {
        if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) {
            throw "Linked verification item rejected: $($item.FullName)"
        }
        if ($item -is [IO.DirectoryInfo]) { Assert-VerificationTree $item }
    }
}

$root = Get-VerificationDirectory $WorkDir
$scratch = Join-Path $root ("ft-verify-" + [guid]::NewGuid().ToString('N'))
$destination = Join-Path $scratch '预览 测试'
$registration = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\{90047B01-4CBC-412C-B064-5C50DD711708}_is1'
$shortcut = Join-Path ([Environment]::GetFolderPath('Programs')) 'ForgeTerm.lnk'
$secondKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\{28D8448F-FB11-4E2A-A13D-A78C2D7E88BD}_is1'
$secondLink = Join-Path ([Environment]::GetFolderPath('Programs')) 'ForgeTerm 2.lnk'
$otherRegistered = Test-Path -LiteralPath $secondKey
$otherLinked = Test-Path -LiteralPath $secondLink
$registered = Test-Path -LiteralPath $registration
$linked = Test-Path -LiteralPath $shortcut
$oldTemp = $env:TEMP
$oldTmp = $env:TMP
$oldProfile = $env:FORGETERM_CONFIG_DIR

function Invoke-Extraction([string] $LogName) {
    $log = Join-Path $scratch $LogName
    $options = @('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/EXTRACTONLY=1', '/VERIFYRUNTIME=1', '/LANG=zhcn',
        ('/DIR="{0}"' -f $destination), ('/LOG="{0}"' -f $log))
    if ($components.Count) {
        $options += "/COMPONENTS=main,$($components.Keys -join ',')"
    }
    $process = Start-Process -FilePath $Setup -WindowStyle Hidden -PassThru -WorkingDirectory $scratch -ArgumentList $options
    $timeout = if ($components.Count) { 240000 } else { 60000 }
    if (-not $process.WaitForExit($timeout)) { throw 'Installer timed out' }
    return $process.ExitCode
}

New-Item -ItemType Directory -Path $scratch | Out-Null
try {
    if ((Get-VerificationDirectory $scratch) -ne $scratch) { throw 'Unexpected scratch path' }
    $env:TEMP = $env:TMP = $scratch
    $env:FORGETERM_CONFIG_DIR = Join-Path $scratch 'profile'
    $exit = Invoke-Extraction 'extract.log'
    if ($exit -ne 0) { throw "Extraction failed with code $exit" }
    Write-Output "extract_exit=$exit"
    $extractLog = Get-Content -LiteralPath "$scratch/extract.log" -Encoding UTF8 -Raw
    if ($extractLog -notmatch 'Verified bundled VC_redist.x64.exe SHA256=([0-9A-F]{64})' -or
        $extractLog -match 'Launching bundled VC_redist') { throw 'Runtime verification failed' }
    Write-Output "verified_vc_redist_x64=$($Matches[1]) executed=false"
    $retry = Invoke-Extraction 'retry.log'
    $retryLog = Get-Content -LiteralPath "$scratch/retry.log" -Encoding UTF8 -Raw
    if ($retry -eq 0 -or $retryLog -notmatch '请选用空的本地文件夹') {
        throw "Non-empty directory guard failed, code $retry"
    }
    Write-Output "nonempty_dir_rejected=true exit=$retry"

    $expected = @{ 'ForgeTerm.exe' = $Executable }
    foreach ($file in 'forgeterm.bash', 'README.md') {
        $expected["integrations/$file"] = "$PSScriptRoot/../integrations/$file"
    }
    foreach ($file in 'notices.zip', 'packages.csv', 'files.csv', 'README.md') {
        $expected["docs/licenses/$file"] = "$PSScriptRoot/../docs/licenses/$file"
    }
    Assert-VerificationTree (Get-Item -LiteralPath (Get-VerificationDirectory $destination))
    foreach ($name in $components.Keys) {
        $component = $components[$name]
        $extracted = Join-Path $destination $component.Dest
        $null = Read-ForgeToolManifest -Directory $extracted -Name $name
        foreach ($member in (Get-ChildItem -LiteralPath $component.Root -Recurse -File -Force)) {
            $relative = [IO.Path]::GetRelativePath($component.Root, $member.FullName).Replace('\','/')
            $expected["$($component.Dest)/$relative"] = $member.FullName
        }
        Write-Output "verified_tool_manifest=$name"
    }
    if ($ConPtyDir) {
        Assert-ForgeConPtyDirectory $destination
        foreach ($file in (Get-ForgeConPtyHashes).Keys) {
            $expected[$file] = Join-Path $ConPtyDir $file
        }
        Write-Output 'verified_conpty=1.24.261001001 arch=x64 licenses=2'
    }
    $actual = @(Get-ChildItem -LiteralPath $destination -Recurse -File -Force)
    if ($actual.Count -ne $expected.Count) { throw "Unexpected file count $($actual.Count)" }
    foreach ($file in $expected.Keys) {
        $hash = (Get-FileHash -Algorithm SHA256 -LiteralPath "$destination/$file").Hash
        if ($hash -ne (Get-FileHash -Algorithm SHA256 -LiteralPath $expected[$file]).Hash) {
            throw "Hash mismatch: $file"
        }
        if ($file -like 'integrations/*') { Write-Output "verified=$file sha256=$hash" }
    }
    if ($registered -ne (Test-Path -LiteralPath $registration) -or $linked -ne (Test-Path -LiteralPath $shortcut) -or
        $otherRegistered -ne (Test-Path -LiteralPath $secondKey) -or $otherLinked -ne (Test-Path -LiteralPath $secondLink)) {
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
    $env:FORGETERM_CONFIG_DIR = $oldProfile
    $actualPath = Get-VerificationDirectory $scratch
    if ($actualPath -ne $scratch -or [IO.Path]::GetDirectoryName($actualPath) -ne $root) {
        throw 'Unexpected cleanup path'
    }
    Assert-VerificationTree (Get-Item -LiteralPath $actualPath)
    Remove-Item -LiteralPath $actualPath -Recurse -Force
}
