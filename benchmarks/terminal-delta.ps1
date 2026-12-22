#requires -Version 7.2
# Read-only. Relative paths are resolved beside this script.
[CmdletBinding()]
param(
    [string]$BaseSolo = 'baseSolo',
    [string]$BaseFour = 'baseFour',
    [string]$PostSolo = 'postSolo',
    [string]$PostFour = 'postFour',
    [switch]$BaselineOnly
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$names = [ordered]@{ ft='ForgeTerm'; wt='Windows Terminal'; wez='WezTerm'; wind='WindTerm' }
$inv = [Globalization.CultureInfo]::InvariantCulture

function Find-RunDirectory([string]$Path) {
    if (![IO.Path]::IsPathFullyQualified($Path)) { $Path = Join-Path $PSScriptRoot $Path }
    if (Test-Path -LiteralPath (Join-Path $Path 'ft-a.csv')) { return $Path }
    $runs = @(Get-ChildItem -LiteralPath (Join-Path $Path 'eda_work') -Filter 'ftc-*' -Directory)
    if ($runs.Count -ne 1) { throw "Expected one ftc-* directory under $Path/eda_work. Pass a specific ftc-* folder for a repeated run." }
    return $runs[0].FullName
}

function Read-Combined([string]$Folder,[string]$Key,[string]$Mode,[string]$Stage) {
    $series = @{}
    foreach ($k in 'paint','dsr','ascii','ansi','asciiTail','ansiTail') {
        $series[$k] = [Collections.Generic.List[double]]::new()
    }
    $grids = @()
    foreach ($pass in 'a','b') {
        $file = Join-Path $Folder "$Key-$pass.csv"
        $lines = @(Get-Content -LiteralPath $file)
        if (!$lines.Count -or $lines[-1] -cne 'done' -or $lines[0] -cnotmatch '^grid,(\d+),(\d+)$') {
            throw "Invalid or incomplete probe $file"
        }
        $grids += "$($Matches[1])×$($Matches[2])"
        foreach ($line in $lines) {
            $fields = $line.Split(',')
            $kind = $fields[0]
            if ($kind -cin 'paint','dsr') {
                $series[$kind].Add([double]$fields[2] / 1000)
            } elseif ($kind -cin 'ascii','ansi') {
                if (!$line.EndsWith(',true') -or [long]$fields[3] -le 0) { continue }
                if ([long]$fields[4] -ne 1MB -or [long]$fields[2] -le 0) { throw "Invalid 1 MiB sample $file $line" }
                $series[$kind].Add([double]$fields[4] / 1MB * 1e6 / [double]$fields[2])
                $series["$($kind)Tail"].Add([double]$fields[3] / 1000)
            }
        }
    }
    $stats = @{}
    foreach ($entry in $series.GetEnumerator()) {
        $values = $entry.Value
        $values.Sort()
        $n = $values.Count
        $stats[$entry.Key] = @{
            N = $n
            P50 = if ($n) { $values[[math]::Ceiling($n * 0.5) - 1] }
            P95 = if ($n) { $values[[math]::Ceiling($n * 0.95) - 1] }
        }
    }
    [pscustomobject]@{
        Mode = $Mode
        Stage = $Stage
        Terminal = $names[$Key]
        Grid = ($grids | Select-Object -Unique) -join ' / '
        Stats = $stats
    }
}

function Format-Pair($Metric) {
    if (!$Metric.N) { return '—' }
    $Metric.P50.ToString('F3',$inv) + ' / ' + $Metric.P95.ToString('F3',$inv)
}

function Format-Delta($Before,$After,[string]$Metric,[string]$Rank) {
    $old = $Before[$Metric][$Rank]
    $new = $After[$Metric][$Rank]
    if ($null -eq $old -or $null -eq $new -or $old -eq 0) { return '—' }
    $gain = ($new - $old) / $old
    if ($Metric -notin 'ascii','ansi') { $gain = -$gain }
    $gain.ToString('+0.0%;-0.0%;0.0%',$inv)
}

$sets = @(
    @{Mode='单窗'; Stage='前'; Folder=$BaseSolo; Keys=@('ft')}
    @{Mode='四窗'; Stage='前'; Folder=$BaseFour; Keys=$names.Keys}
    if (!$BaselineOnly) {
        @{Mode='单窗'; Stage='后'; Folder=$PostSolo; Keys=@('ft')}
        @{Mode='四窗'; Stage='后'; Folder=$PostFour; Keys=$names.Keys}
    }
)
$rows = @(foreach ($set in $sets) {
    $dir = Find-RunDirectory $set.Folder
    foreach ($id in $set.Keys) { Read-Combined $dir $id $set.Mode $set.Stage }
})
$rows = @($rows | Sort-Object @{Expression={if ($_.Mode -eq '单窗') { 0 } else { 1 }}},
    @{Expression={[array]::IndexOf(@($names.Values),$_.Terminal)}},
    @{Expression={if ($_.Stage -eq '前') { 0 } else { 1 }}})

'### 色标可见延迟与光标位置查询'
''
'单窗和四窗分别统计。前、后表示 ForgeTerm 优化前后的两次测量，其他终端使用相同版本。将各自 A、B 两轮有效样本合并排序，按 nearest rank 取 P50 和 P95，等于第 ⌈样本数 × 分位⌉ 个值。缺少有效样本时标为「—」。网格不同时按 A / B 列出。'
''
'| 场景 | 终端 | 测量 | 列×行 | 色标有效数 | 色标 P50 / P95（ms） | DSR 有效数 | DSR P50 / P95（ms） |'
'| --- | --- | --- | --- | ---: | ---: | ---: | ---: |'
foreach ($r in $rows) {
    $s = $r.Stats
    "| $($r.Mode) | $($r.Terminal) | $($r.Stage) | $($r.Grid) | $($s.paint.N)/48 | $(Format-Pair $s.paint) | $($s.dsr.N)/62 | $(Format-Pair $s.dsr) |"
}
''
'色标延迟含桌面合成和像素轮询。DSR 测量控制台应答，不能推算物理按键到屏幕发光的时间。样本分母为计划上限，探针在遮挡或未收到有效应答时可提前结束。'
''
'### 1 MiB 突发写入与尾标'
''
'仅计入网格稳定且尾标可见的样本。写入速率按每个样本的 1 MiB 除以写入耗时计算，尾标耗时从开始写入到末尾色块首次可见。每类最多 8 次，P95 为本次样本中的最大值。'
''
'| 场景 | 终端 | 测量 | 负载 | 有效数 | 写入 P50 / P95（MiB/s） | 尾标 P50 / P95（ms） |'
'| --- | --- | --- | --- | ---: | ---: | ---: |'
foreach ($r in $rows) {
    foreach ($k in 'ascii','ansi') {
        $rate = $r.Stats[$k]
        $tail = $r.Stats["$($k)Tail"]
        "| $($r.Mode) | $($r.Terminal) | $($r.Stage) | $($k.ToUpperInvariant()) | $($rate.N)/8 | $(Format-Pair $rate) | $(Format-Pair $tail) |"
    }
}
if ($BaselineOnly) { return }
''
'### ForgeTerm 前后变化'
''
'正数表示改善，负数表示退化。吞吐率取增幅，耗时取降幅，均用未四舍五入的分位值相对优化前计算。各终端实际网格和后台负载可能不同，结果只适用于本次环境。'
''
'| 场景 | 分位 | 色标耗时 | DSR 耗时 | ASCII 吞吐率 | ANSI 吞吐率 | ASCII 尾标耗时 | ANSI 尾标耗时 |'
'| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |'
foreach ($mode in '单窗','四窗') {
    $ft = @($rows | Where-Object { $_.Mode -eq $mode -and $_.Terminal -eq 'ForgeTerm' })
    if ($ft.Count -ne 2 -or $ft[0].Stage -ne '前' -or $ft[1].Stage -ne '后') { throw "Missing ForgeTerm data for $mode" }
    foreach ($p in 'P50','P95') {
        $cells = @(foreach ($k in 'paint','dsr','ascii','ansi','asciiTail','ansiTail') {
            Format-Delta $ft[0].Stats $ft[1].Stats $k $p
        })
        "| $mode | $p | $($cells -join ' | ') |"
    }
}
