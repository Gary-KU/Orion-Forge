# Dot-source this file in PowerShell 7.4+. Mirrors forge_remote::bundle.
# Checking and creating a manifest are intentionally separate operations.
function Get-ForgeToolInventory {
    [CmdletBinding()]
    param([Parameter(Mandatory)][string] $Directory,
          [Parameter(Mandatory)][ValidateSet('clangd','ctags')][string] $Name,
          [Parameter(Mandatory)][string] $Version,
          [Parameter(Mandatory)][ValidateSet('x86_64','aarch64')][string] $Arch)
    $ErrorActionPreference = 'Stop'
    if ($Name -cnotin 'clangd','ctags' -or $Arch -cnotin 'x86_64','aarch64' -or
        $Version -cnotmatch '^[0-9][A-Za-z0-9._+-]{0,63}\z' -or $Version -match '\.\.|\.\z') {
        throw 'Unsupported tool name, architecture or version'
    }
    $major = $Version.Split('.')[0]
    $license = if ($Name -ceq 'clangd') { 'LICENSE.TXT' } else { 'COPYING' }
    $root = Get-Item -LiteralPath $Directory -Force
    if (-not $root.PSIsContainer -or $root.FullName.StartsWith('\\') -or $Directory -match '(^|[/\\])\.\.([/\\]|$)') {
        throw 'Use a local directory without parent traversal'
    }
    for ($p = $root; $p; $p = $p.Parent) {
        if ($p.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw "Link in tool path: $p" }
    }
    $stack = [Collections.Generic.Stack[IO.DirectoryInfo]]::new()
    $stack.Push($root)
    $files = [Collections.Generic.List[object]]::new()
    $seen = @{}
    $entryHash = $null
    $hasNotice = $hasHeader = $false
    $total = 0L
    while ($stack.Count) {
        foreach ($item in (Get-ChildItem -LiteralPath $stack.Pop().FullName -Force | Sort-Object Name)) {
            $relative = [IO.Path]::GetRelativePath($root.FullName, $item.FullName).Replace('\','/')
            if (($item.Attributes -band ([IO.FileAttributes]::ReparsePoint -bor [IO.FileAttributes]::Hidden)) -or
                $relative.Length -gt 300 -or $relative.Split('/').Count -gt 12 -or
                $item.Name -cnotmatch '^[A-Za-z0-9_+-][A-Za-z0-9_+.-]{0,119}\z' -or
                $item.Name -match '\.\z|^(CON|PRN|NUL|AUX|COM[1-9]|LPT[1-9])(\.|$)' -or $seen.ContainsKey($relative)) {
                throw "Unsafe or duplicate bundle path: $relative"
            }
            $seen[$relative] = $true
            if ($item.PSIsContainer) {
                $stack.Push($item)
                continue
            }
            if ($relative -ceq 'manifest.json') { continue }
            $total += $item.Length
            if ($files.Count -ge 4096 -or $total -gt 512MB) { throw 'Bundle exceeds 4096 files or 512 MiB' }
            $hash = (Get-FileHash -LiteralPath $item.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
            if ($relative -ceq "bin/$Name") {
                $stream = $item.OpenRead()
                try {
                    $header = [byte[]]::new(64)
                    $machine = if ($Arch -ceq 'x86_64') { 62 } else { 183 }
                    if ($stream.Read($header, 0, 64) -ne 64 -or
                        ($header[0..6] -join ',') -ne '127,69,76,70,2,1,1' -or $header[7] -notin 0,3 -or
                        [BitConverter]::ToUInt16($header,16) -notin 2,3 -or [BitConverter]::ToUInt16($header,18) -ne $machine) {
                        throw "Expected a Linux ELF64 executable for $Arch"
                    }
                } finally { $stream.Dispose() }
                $entryHash = $hash
            } elseif ($relative -ceq $license) {
                $hasNotice = $item.Length -gt 0
            } elseif ($Name -ceq 'clangd' -and $major -cmatch '^[0-9]{1,3}$' -and
                      $relative.StartsWith("lib/clang/$major/include/", [StringComparison]::Ordinal)) {
                if ($relative.EndsWith('.h') -and $item.Length) { $hasHeader = $true }
            } else { throw "Unexpected file: $relative" }
            $files.Add([ordered]@{path=$relative;size=$item.Length;sha256=$hash})
        }
    }
    if (-not $entryHash -or -not $hasNotice -or ($Name -ceq 'clangd' -and -not $hasHeader)) {
        throw 'Missing binary, license or matching clang resource headers'
    }
    return [ordered]@{name=$Name;version=$Version;arch=$Arch;entry="bin/$Name";sha256=$entryHash;files=$files.ToArray()}
}

function New-ForgeToolManifest {
    [CmdletBinding()]
    param([Parameter(Mandatory)][string] $Directory,
          [Parameter(Mandatory)][string] $Name,
          [Parameter(Mandatory)][string] $Version,
          [Parameter(Mandatory)][string] $Arch)
    $ErrorActionPreference = 'Stop'
    $inventory = Get-ForgeToolInventory @PSBoundParameters
    $bytes = [Text.Encoding]::UTF8.GetBytes(($inventory | ConvertTo-Json -Depth 5 -Compress))
    if ($bytes.Length -gt 1MB) { throw 'Manifest exceeds 1 MiB' }
    $target = Join-Path (Get-Item -LiteralPath $Directory).FullName 'manifest.json'
    $stream = [IO.File]::Open($target, 'CreateNew', 'Write', 'None')
    try { $stream.Write($bytes,0,$bytes.Length) } finally { $stream.Dispose() }
    Write-Output "$target $($inventory.sha256)"
}

function Read-ForgeToolManifest {
    [CmdletBinding()]
    param([Parameter(Mandatory)][string] $Directory, [Parameter(Mandatory)][string] $Name)
    $ErrorActionPreference = 'Stop'
    $path = Get-Item -LiteralPath (Join-Path $Directory 'manifest.json') -Force
    if ($path.PSIsContainer -or ($path.Attributes -band [IO.FileAttributes]::ReparsePoint) -or $path.Length -gt 1MB) {
        throw 'Invalid tool manifest'
    }
    $json = [Text.UTF8Encoding]::new($false,$true).GetString([IO.File]::ReadAllBytes($path.FullName))
    # A loose ConvertFrom-Json conversion could accept comments, duplicate keys,
    # or strings in place of byte counts that the runtime would then reject.
    $doc = [System.Text.Json.JsonDocument]::Parse($json)
    try {
        $m = $doc.RootElement
        $members = $m.GetProperty('files')
        $actual = Get-ForgeToolInventory -Directory $Directory -Name $Name -Version $m.GetProperty('version').GetString() -Arch $m.GetProperty('arch').GetString()
        if (@($m.EnumerateObject()).Count -ne 6 -or $m.GetProperty('name').GetString() -cne $Name -or
            $m.GetProperty('sha256').GetString() -ne $actual.sha256 -or
            $m.GetProperty('entry').GetString() -cne $actual.entry -or $members.GetArrayLength() -ne $actual.files.Count) {
            throw 'Tool manifest does not match the bundle'
        }
        $expected = @{}
        foreach ($member in $actual.files) { $expected[$member.path] = $member }
        foreach ($member in $members.EnumerateArray()) {
            $relative = $member.GetProperty('path').GetString()
            $file = $expected[$relative]
            if (-not $file -or @($member.EnumerateObject()).Count -ne 3 -or $file.path -cne $relative -or
                $file.size -ne $member.GetProperty('size').GetUInt64() -or $file.sha256 -ne $member.GetProperty('sha256').GetString()) {
                throw "Manifest/SHA-256 mismatch: $relative"
            }
            $expected.Remove($relative)
        }
        return $actual.arch
    } finally { $doc.Dispose() }
}
