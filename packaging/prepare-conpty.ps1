# Extract only the two approved x64 files from a local, pinned NuGet package.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string] $Package,
    [Parameter(Mandatory)][string] $OutputDir
)
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot/conpty.ps1"
Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.IO.Compression.FileSystem

$entries = @{
    'conpty.dll' = 'runtimes/win-x64/native/conpty.dll'
    'OpenConsole.exe' = 'build/native/runtimes/x64/OpenConsole.exe'
}
$hashes = Get-ForgeConPtyHashes
$source = Get-Item -LiteralPath $Package -Force
if ($source -isnot [IO.FileInfo] -or ($source.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
    throw 'Expected an ordinary NuGet package file'
}
[void](Get-ForgeConPtyDirectory $source.DirectoryName)
$stream = $source.OpenRead()
try {
    if ((Get-FileHash -InputStream $stream -Algorithm SHA256).Hash -ne '4D6AADDC1D2385C9F5897DF28F33879F699F8F2783315D5204CF3D8C3616AC5F') {
        throw 'Expected Microsoft.Windows.Console.ConPTY 1.24.261001001 from NuGet.org'
    }
    $stream.Position = 0
    $archive = [IO.Compression.ZipArchive]::new($stream, [IO.Compression.ZipArchiveMode]::Read, $true)
    try {
        $OutputDir = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutputDir)
        if (!(Test-Path -LiteralPath $OutputDir)) {
            [void](Get-ForgeConPtyDirectory ([IO.Path]::GetDirectoryName($OutputDir.TrimEnd('\'))))
            [void][IO.Directory]::CreateDirectory($OutputDir)
        }
        $base = Get-ForgeConPtyDirectory $OutputDir
        $next = $base
        foreach ($part in 'docs','licenses','conpty') {
            $next = Join-Path $next $part
            if (!(Test-Path -LiteralPath $next)) { [void][IO.Directory]::CreateDirectory($next) }
            [void](Get-ForgeConPtyDirectory $next)
        }
        # Reject mismatched existing files before adding anything. Neither
        # extraction nor copying may overwrite another file or follow a link.
        $notices = @{}
        foreach ($file in $hashes.Keys) {
            $path = Join-Path $base $file
            if (Test-Path -LiteralPath $path) { Assert-ForgeConPtyFile $path $hashes[$file] }
            if (!$entries.ContainsKey($file)) {
                $notices[$file] = Join-Path $PSScriptRoot ("conpty/" + [IO.Path]::GetFileName($file))
                Assert-ForgeConPtyFile $notices[$file] $hashes[$file]
            }
        }
        foreach ($file in $hashes.Keys) {
            $path = Join-Path $base $file
            if (Test-Path -LiteralPath $path) { continue }
            if ($entries.ContainsKey($file)) {
                [IO.Compression.ZipFileExtensions]::ExtractToFile($archive.GetEntry($entries[$file]), $path)
            } else {
                [IO.File]::Copy($notices[$file], $path)
            }
        }
        Assert-ForgeConPtyDirectory $base
        Write-Output "conpty=1.24.261001001 arch=x64 directory=$base verified_files=$($hashes.Count)"
    } finally {
        $archive.Dispose()
    }
} finally {
    $stream.Dispose()
}
