# Pinned x64 payload of Microsoft.Windows.Console.ConPTY 1.24.261001001.
# Paths below are relative to ForgeTerm.exe. No globs or DLL search paths.
function Get-ForgeConPtyHashes([switch] $BinariesOnly) {
    $hashes = [ordered]@{
        'conpty.dll' = '5AFEA6C9480E2C7DFD195376DD10996B0AE25CDC6F014E6247FD8AEDC8C34852'
        'OpenConsole.exe' = '6F8E68DEC4E8E5E15A54ECC8AFA127B0E62139EDC004FFBB4892125FF01D5737'
    }
    if (!$BinariesOnly) {
        $hashes['docs/licenses/conpty/LICENSE.txt'] = 'AD0CF28F3381CA9BB0BF101D127402D44C17BFA0991E1A00BFF7AE6679E9DADA'
        $hashes['docs/licenses/conpty/ThirdPartyNotices.md'] = 'EDA68713A323CE866F46DD7309505450E9489780F9599C10718BE42D8A2E3419'
    }
    return $hashes
}

function Get-ForgeConPtyDirectory([string] $Directory) {
    $dir = Get-Item -LiteralPath $Directory -Force -ErrorAction Stop
    if ($dir -isnot [IO.DirectoryInfo] -or $dir.FullName -notmatch '^[A-Za-z]:\\') {
        throw "Expected local directory: $Directory"
    }
    for ($item = $dir; $null -ne $item; $item = $item.Parent) {
        if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) {
            throw "Linked directory rejected: $($item.FullName)"
        }
    }
    return $dir.FullName
}

function Assert-ForgeConPtyFile([string] $Path, [string] $Hash) {
    $file = Get-Item -LiteralPath $Path -Force -ErrorAction Stop
    if ($file -isnot [IO.FileInfo] -or ($file.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
        $file.Length -gt 4MB -or (Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash -ne $Hash) {
        throw "Unexpected ConPTY file: $Path"
    }
}

function Assert-ForgeConPtyDirectory([string] $Directory, [switch] $BinariesOnly) {
    $base = Get-ForgeConPtyDirectory $Directory
    if (!$BinariesOnly) { [void](Get-ForgeConPtyDirectory "$base/docs/licenses/conpty") }
    $hashes = Get-ForgeConPtyHashes -BinariesOnly:$BinariesOnly
    foreach ($file in $hashes.Keys) {
        Assert-ForgeConPtyFile (Join-Path $base $file) $hashes[$file]
    }
}
