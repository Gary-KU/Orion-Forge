# Dot-source this file in PowerShell 7.4+. Mirrors forge_remote::bundle.
# Checking and creating a manifest are intentionally separate operations.
function Get-ForgeToolInventory {
    [CmdletBinding()]
    param([Parameter(Mandatory)][string] $Directory,
          [Parameter(Mandatory)][ValidateSet('clangd','ctags','jdtls')][string] $Name,
          [Parameter(Mandatory)][string] $Version,
          [Parameter(Mandatory)][ValidateSet('x86_64','aarch64')][string] $Arch)
    $ErrorActionPreference = 'Stop'
    if ($Name -cnotin 'clangd','ctags','jdtls' -or $Arch -cnotin 'x86_64','aarch64' -or
        $Version -cnotmatch '^[0-9][A-Za-z0-9._+-]{0,63}\z' -or $Version -match '\.\.|\.\z') {
        throw 'Unsupported tool name, architecture or version'
    }
    $major = $Version.Split('.')[0]
    $java = $Name -ceq 'jdtls'
    $entry = if ($java) { 'jdk/bin/java' } else { "bin/$Name" }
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
            if ($relative -ceq $entry -or ($java -and $relative -cmatch '^jdk/(bin/javac|lib/(jspawnhelper|.*\.so))\z')) {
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
                if ($relative -ceq $entry) { $entryHash = $hash }
            } elseif ($java) {
                if ($relative -cnotmatch '^(SOURCES\.txt|jdtls/(LICENSE|NOTICE|config_linux/config\.ini|plugins/[^/]+\.jar)|jdk/(release|lib/.+|conf/.+|legal/.+))\z' -or
                    $relative -match '\.(cmd|bat|sh|bash|py|ps1|exe|dll)\z') { throw "Unexpected Java file: $relative" }
                if ($relative.EndsWith('.jar')) {
                    $stream = $item.OpenRead()
                    try {
                        $magic = [byte[]]::new(4)
                        if ($stream.Read($magic,0,4) -ne 4 -or ($magic -join ',') -ne '80,75,3,4') {
                            throw "Not a JAR: $relative"
                        }
                    } finally { $stream.Dispose() }
                }
            } elseif ($relative -ceq $license) {
                $hasNotice = $item.Length -gt 0
            } elseif ($Name -ceq 'ctags' -and $relative -ceq 'SOURCES.tar' -and $item.Length -gt 0) {
                # Opaque source archive (including distribution patches), never extracted by ForgeTerm.
            } elseif ($Name -ceq 'clangd' -and $major -cmatch '^[0-9]{1,3}$' -and
                      $relative.StartsWith("lib/clang/$major/include/", [StringComparison]::Ordinal)) {
                if ($relative.EndsWith('.h') -and $item.Length) { $hasHeader = $true }
            } else { throw "Unexpected file: $relative" }
            $files.Add([ordered]@{path=$relative;size=$item.Length;sha256=$hash})
        }
    }
    if ($java) {
        $entryHash = Get-ForgeJdtlsHash $files $Version $Arch $root.FullName
    } elseif (-not $entryHash -or -not $hasNotice -or ($Name -ceq 'clangd' -and -not $hasHeader)) {
        throw 'Missing binary, license or matching clang resource headers'
    }
    return [ordered]@{name=$Name;version=$Version;arch=$Arch;entry=$entry;sha256=$entryHash;files=$files.ToArray()}
}

# The trust prompt identifies the entire server + runtime, not just bin/java.
# Use the same ASCII, ordinal, locale-independent framing as bundle/java.rs.
function Get-ForgeJdtlsHash($Files, $Version, $Arch, $Root) {
    $table = @{}
    foreach ($member in $Files) { $table[$member.path] = $member }
    foreach ($name in @('SOURCES.txt','jdtls/LICENSE','jdtls/NOTICE','jdtls/config_linux/config.ini',
                        'jdk/bin/java','jdk/bin/javac','jdk/release','jdk/legal/java.base/LICENSE',
                        'jdk/lib/modules','jdk/lib/server/libjvm.so','jdk/lib/libjli.so',
                        'jdk/lib/jspawnhelper','jdk/conf/security/java.security')) {
        if (-not $table[$name] -or $table[$name].path -cne $name -or $table[$name].size -eq 0) {
            throw "Required Java file missing or empty: $name"
        }
    }
    $names = [string[]]$table.Keys
    [Array]::Sort($names, [StringComparer]::Ordinal)
    foreach ($plugin in @('org.eclipse.equinox.launcher','org.eclipse.jdt.ls.core','org.eclipse.osgi')) {
        $keys = @($names | Where-Object { $_.StartsWith("jdtls/plugins/$($plugin)_", [StringComparison]::Ordinal) })
        if ($keys.Count -ne 1 -or ($plugin -ceq 'org.eclipse.jdt.ls.core' -and
            -not $keys[0].StartsWith("jdtls/plugins/$($plugin)_$Version.", [StringComparison]::Ordinal))) {
            throw "Missing, conflicting or mismatched Eclipse plug-in: $plugin"
        }
    }
    if ($table['jdk/release'].size -gt 32768) { throw 'Invalid JDK release length' }
    $utf8 = [Text.UTF8Encoding]::new($false,$true)
    $release = $utf8.GetString([IO.File]::ReadAllBytes((Join-Path $Root 'jdk/release'))) -split '\r?\n'
    if (@($release -cmatch '^JAVA_VERSION=').Count -ne 1 -or
        @($release -cmatch '^OS_NAME=').Count -ne 1 -or
        @($release -cmatch '^OS_ARCH=').Count -ne 1 -or
        $release -cnotcontains 'OS_NAME="Linux"' -or
        ($release -cnotcontains "OS_ARCH=""$Arch""" -and -not ($Arch -ceq 'x86_64' -and $release -ccontains 'OS_ARCH="amd64"')) -or
        -not ($release -cmatch '^JAVA_VERSION="(21|25)(\.[0-9]+)*"$')) {
        throw "Expected a JDK 21 or 25 Linux release for $Arch"
    }
    $all = [Text.StringBuilder]::new()
    [void]$all.AppendLine("$Version $Arch")
    foreach ($key in $names) { [void]$all.AppendLine("$key $($table[$key].size) $($table[$key].sha256)") }
    $bytes = [Text.Encoding]::ASCII.GetBytes($all.ToString().Replace([string][char]13, ''))
    return [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($bytes)).ToLowerInvariant()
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
