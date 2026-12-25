# Compile the per-user installer from a previously built Windows x64 binary.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string] $Executable,
    [Parameter(Mandatory)][string] $Iscc,
    [Parameter(Mandatory)][string] $ChineseFile,
    [Parameter(Mandatory)][string] $OutputDir,
    [Parameter(Mandatory)][string] $VcRedist,
    [string] $ClangdBundleDir,
    [string] $CtagsBundleDir,
    [string] $ConPtyDir,
    [string] $JdtlsBundleDir
)

$ErrorActionPreference = 'Stop'
$Executable = (Get-Item -LiteralPath $Executable).FullName
$Iscc = (Get-Item -LiteralPath $Iscc).FullName
$ChineseFile = (Get-Item -LiteralPath $ChineseFile).FullName
$OutputDir = (Resolve-Path -LiteralPath $OutputDir).ProviderPath
if (-not (Test-Path -LiteralPath $OutputDir -PathType Container)) {
    throw "Output directory missing: $OutputDir"
}

$manifest = Get-Content -LiteralPath "$PSScriptRoot/../crates/app/Cargo.toml" -Raw
if ($manifest -notmatch '(?m)^version\s*=\s*"(\d+\.\d+\.\d+)"') {
    throw 'Expected a numeric version in crates/app/Cargo.toml'
}
$version = $Matches[1]
$installer = Join-Path $OutputDir "ForgeTerm-Setup-$version-x64.exe"

$payloadHash = (Get-FileHash -LiteralPath $Executable -Algorithm SHA256).Hash
# Pin the complete offline x64 redistributable, not the small cached uninstaller.
# Never fetch or execute a prerequisite on the machine building ForgeTerm.
$vc = Get-Item -LiteralPath $VcRedist
$vcHash = '843068991DAAA1F73AD9F6239BCE4D0F6A07A51F18C37EA2A867E9BECA71295C'
if ($vc -isnot [IO.FileInfo] -or ($vc.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
    (Get-FileHash -LiteralPath $vc.FullName -Algorithm SHA256).Hash -ne $vcHash) {
    throw 'Expected Microsoft Visual C++ v14 Redistributable (x64) 14.51.36247 offline installer'
}
$signature = Get-AuthenticodeSignature -LiteralPath $vc.FullName
if ($signature.Status -ne 'Valid' -or
    $signature.SignerCertificate.GetNameInfo([Security.Cryptography.X509Certificates.X509NameType]::SimpleName, $false) -ne 'Microsoft Corporation') {
    throw 'Untrusted Microsoft Visual C++ Redistributable signature'
}
Write-Output "vc_redist_x64=$($vc.VersionInfo.FileVersion) signer=Microsoft sha256=$vcHash"
$bundleArgs = @("/DVcRedist=$($vc.FullName)", "/DVcSHA256=$vcHash")
if ($ConPtyDir) {
    . "$PSScriptRoot/conpty.ps1"
    $ConPtyDir = Get-ForgeConPtyDirectory $ConPtyDir
    Assert-ForgeConPtyDirectory $ConPtyDir
    $bundleArgs += "/DConPtyDir=$ConPtyDir"
}
if ($ClangdBundleDir -or $CtagsBundleDir -or $JdtlsBundleDir) {
    . "$PSScriptRoot/bundle.ps1"
    $bundleArgs += '/DWithTools=1'
    if ($ClangdBundleDir) {
        $arch = Read-ForgeToolManifest -Directory $ClangdBundleDir -Name clangd
        $bundleArgs += "/DClangdBundle=$((Get-Item -LiteralPath $ClangdBundleDir).FullName)", "/DClangdArch=$arch"
    }
    if ($CtagsBundleDir) {
        $arch = Read-ForgeToolManifest -Directory $CtagsBundleDir -Name ctags
        $bundleArgs += "/DCtagsBundle=$((Get-Item -LiteralPath $CtagsBundleDir).FullName)", "/DCtagsArch=$arch"
    }
    if ($JdtlsBundleDir) {
        $arch = Read-ForgeToolManifest -Directory $JdtlsBundleDir -Name jdtls
        $bundleArgs += "/DJdtlsBundle=$((Get-Item -LiteralPath $JdtlsBundleDir).FullName)", "/DJdtlsArch=$arch"
    }
}
& $Iscc "/DAppVersion=$version" "/DPayloadSHA256=$payloadHash" "/DPayload=$Executable" "/DOutputDir=$OutputDir" "/DChineseFile=$ChineseFile" @bundleArgs "$PSScriptRoot/installer.iss"
if ($LASTEXITCODE -ne 0) { throw "ISCC exited with $LASTEXITCODE" }

$setup = Get-Item -LiteralPath $installer
if ($setup.VersionInfo.FileVersion.Trim() -ne "$version.0") {
    throw "Version mismatch: $($setup.VersionInfo.FileVersion)"
}
Write-Output "setup=$installer bytes=$($setup.Length)"
Write-Output "sha256=$((Get-FileHash -LiteralPath $installer).Hash)"
