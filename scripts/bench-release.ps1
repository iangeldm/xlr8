<#
.SYNOPSIS
    Measures a release build once, saves the figures to docs/bench/vX.Y.Z.json
    and compares them with the saved ones of the previous version.

.DESCRIPTION
    Runs `--bench perf`, `files` and `typing` (and `interact`, `scm` and
    `throughput` when -Kinds names them) in an empty profile and writes the
    median, minimum and maximum of every figure. The next version compares with
    that file, so the previous one is not measured again.

    -SaveAs names the file, and what it compares with, while Cargo.toml still
    has the previous version. -Extensions none measures with them off, and its
    figures are saved apart: `interact_none.…`.

    A figure is over the limit when its median is more than -LimitPct worse AND
    outside the range the previous version had. Only then is it worth measuring
    both builds again, on that bench alone: pass the previous xlr8.exe in
    -BaseExe. The runs alternate, so the load of the machine falls on both.
    That mode saves nothing.

    Run it with the machine idle. Requires a release build (cargo build --release).

.EXAMPLE
    .\scripts\bench-release.ps1
    .\scripts\bench-release.ps1 -Kinds typing -BaseExe C:\old\xlr8.exe
    .\scripts\bench-release.ps1 -Kinds interact -Extensions none -SaveAs 1.16.1
#>
#Requires -Version 7
[CmdletBinding()]
param(
    [string]$Xlr8Exe = ".\target\release\xlr8.exe",
    [string]$BaseExe = "",
    [string[]]$Kinds = @("perf", "files", "typing"),
    # 0: what each bench needs for a steady median.
    [int]$Rounds = 0,
    [double]$LimitPct = 5,
    # A version, such as 1.16.1. Empty: the one of the build.
    [ValidatePattern("^(\d+\.\d+\.\d+)?$")]
    [string]$SaveAs = "",
    [ValidateSet("all", "none")]
    [string]$Extensions = "all",
    [string]$Dir = "",
    [int]$TimeoutSecs = 1800
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

$defaultRounds = @{ perf = 5; files = 5; typing = 3; interact = 3; scm = 1; throughput = 3 }
# They say how the run went, not how fast it is.
$ignored = "(^|\.)(bytes|seconds|frames|grid|arrivals|startup_pty_resizes|snippet_eval_us|lsp_local_filter_us|raster_builtin_us|refresh_hz|runs)$|^scm\.(files|changed|commits)$"
# More is better, and only `throughput` measures it.
$speed = "^throughput\w*\.mb_per_s$"

function Get-Median {
    param([double[]]$Values)
    $sorted = @($Values | Sort-Object)
    $middle = [math]::Floor($sorted.Count / 2)
    if ($sorted.Count % 2) { return $sorted[$middle] }
    return ($sorted[$middle - 1] + $sorted[$middle]) / 2
}

# The numbers of a report by their path, such as "code.idle_cpu_pct".
function Get-Figures {
    param($Report, [string]$Prefix)
    $figures = @{}
    foreach ($property in $Report.PSObject.Properties) {
        # `files.files.x` is `files.x`, and `interact_none.interact.x` is `interact_none.x`.
        $path = if ($property.Name -eq $Prefix.Split("_")[0]) { $Prefix } else { "$Prefix.$($property.Name)" }
        $value = $property.Value
        if ($value -is [System.Management.Automation.PSCustomObject]) {
            $inner = Get-Figures -Report $value -Prefix $path
            foreach ($key in $inner.Keys) { $figures[$key] = $inner[$key] }
        }
        elseif (($value -is [double] -or $value -is [long] -or $value -is [int]) -and $path -notmatch $ignored -and ($path -match $speed -or $path -notmatch "\.mb_per_s$")) {
            $figures[$path] = [double]$value
        }
    }
    # It counts the files written before the window opens.
    $figures.Remove("files.first_frame_ms")
    return $figures
}

function Invoke-Bench {
    param([string]$Exe, [string]$Kind, [string]$RunDir)

    foreach ($name in "roaming", "local") {
        New-Item -ItemType Directory -Force (Join-Path $RunDir $name) | Out-Null
    }
    $info = [Diagnostics.ProcessStartInfo]::new($Exe)
    # The one of the output has no name.
    $name = if ($Kind -eq "throughput") { "" } else { $Kind }
    $info.Arguments = "--bench $name --extensions $Extensions"
    $info.WorkingDirectory = $RunDir
    $info.UseShellExecute = $false
    $info.EnvironmentVariables["APPDATA"] = Join-Path $RunDir "roaming"
    $info.EnvironmentVariables["LOCALAPPDATA"] = Join-Path $RunDir "local"
    $info.EnvironmentVariables["RUST_LOG"] = "off"
    $info.EnvironmentVariables["XLR8_BENCH_FILES_REPO"] = Join-Path $root "files-repo"
    $process = [Diagnostics.Process]::Start($info)
    if (-not $process.WaitForExit($TimeoutSecs * 1000)) {
        $process.Kill()
        throw "--bench $Kind did not end in $TimeoutSecs s"
    }
    $file = Get-ChildItem -Path $RunDir -Filter "xlr8-bench-*.json" | Select-Object -First 1
    if (-not $file) { throw "--bench $Kind left no report" }
    return Get-Content -Raw $file.FullName | ConvertFrom-Json
}

# { figure -> @{ median; min; max } } of the runs of one build.
function Get-Summary {
    param($Runs)
    $summary = [ordered]@{}
    $names = @($Runs | ForEach-Object { $_.Keys } | Sort-Object -Unique)
    foreach ($name in $names) {
        $values = @($Runs | Where-Object { $_.ContainsKey($name) } | ForEach-Object { $_[$name] })
        $range = $values | Measure-Object -Minimum -Maximum
        $summary[$name] = [ordered]@{
            median = [math]::Round((Get-Median $values), 3)
            min    = [math]::Round($range.Minimum, 3)
            max    = [math]::Round($range.Maximum, 3)
            runs   = $values.Count
        }
    }
    return $summary
}

function Compare-Summary {
    param($Old, $New)
    foreach ($name in $New.Keys) {
        if (-not $Old.Contains($name)) { continue }
        $before = $Old[$name]
        $after = $New[$name]
        $change = if ($before.median) { 100 * ($after.median / $before.median - 1) } else { 0 }
        $faster = $name -match $speed
        $worse = if ($faster) { $change -lt -$LimitPct }
        else { $change -gt $LimitPct -or ($before.median -eq 0 -and $after.median -gt 0) }
        $outside = if ($faster) { $after.median -lt $before.min } else { $after.median -gt $before.max }
        [PSCustomObject]@{
            Figure = $name
            Before = $before.median
            Range  = "$($before.min) - $($before.max)"
            After  = $after.median
            Change = "{0:+0.0;-0.0;0.0} %" -f $change
            Over   = if ($worse -and $outside) { "OVER" } else { "" }
        }
    }
}

$exe = (Resolve-Path $Xlr8Exe).Path
$builds = [ordered]@{ new = $exe }
if ($BaseExe) { $builds["base"] = (Resolve-Path $BaseExe).Path }
if (-not $Dir) { $Dir = Join-Path $PSScriptRoot "../docs/bench" }

$root = Join-Path ([IO.Path]::GetTempPath()) ("xlr8-bench-release-" + [guid]::NewGuid().ToString("N"))
$runs = @{ new = @(); base = @() }
$version = ""
$adapter = ""
$clock = [Diagnostics.Stopwatch]::StartNew()
try {
    foreach ($kind in $Kinds) {
        $count = if ($Rounds) { $Rounds } else { $defaultRounds[$kind] }
        if (-not $count) { $count = 3 }
        $prefix = if ($Extensions -eq "all") { $kind } else { "${kind}_$Extensions" }
        if ($kind -eq "files") {
            Write-Host "files: writing the repository, not measured"
            Invoke-Bench -Exe $exe -Kind $kind -RunDir (Join-Path $root "files-warm") | Out-Null
        }
        for ($round = 0; $round -lt $count; $round++) {
            $order = @($builds.Keys)
            if ($round % 2) { [array]::Reverse($order) }
            foreach ($build in $order) {
                Write-Host "${kind}: round $($round + 1) of $count, $build"
                $report = Invoke-Bench -Exe $builds[$build] -Kind $kind -RunDir (Join-Path $root "$kind-$build-$round")
                if ($build -eq "new") { $version = $report.version; $adapter = $report.adapter }
                $runs[$build] += , (Get-Figures -Report $report -Prefix $prefix)
            }
        }
    }
}
finally {
    Remove-Item -Recurse -Force $root -ErrorAction SilentlyContinue
}

if ($SaveAs) { $version = $SaveAs }
$new = Get-Summary $runs.new
$against = ""
$old = $null
if ($BaseExe) {
    $old = Get-Summary $runs.base
    $against = $BaseExe
}
else {
    New-Item -ItemType Directory -Force $Dir | Out-Null
    $previous = Get-ChildItem -Path $Dir -Filter "v*.json" |
        Where-Object { [version]$_.BaseName.Substring(1) -lt [version]$version } |
        Sort-Object { [version]$_.BaseName.Substring(1) } | Select-Object -Last 1
    if ($previous) {
        $old = (Get-Content -Raw $previous.FullName | ConvertFrom-Json -AsHashtable).figures
        $against = $previous.BaseName
    }
    $file = Join-Path $Dir "v$version.json"
    # A run of some benches keeps the figures of the others.
    if (Test-Path $file) {
        $saved = (Get-Content -Raw $file | ConvertFrom-Json -AsHashtable).figures
        foreach ($name in $saved.Keys) { if (-not $new.Contains($name)) { $new[$name] = $saved[$name] } }
    }
    $sorted = [ordered]@{}
    foreach ($name in ($new.Keys | Sort-Object)) { $sorted[$name] = $new[$name] }
    [ordered]@{
        version = $version
        date    = (Get-Date -Format "yyyy-MM-dd")
        adapter = $adapter
        figures = $sorted
    } | ConvertTo-Json -Depth 5 | Set-Content -Encoding utf8 $file
    Write-Host "Saved $file"
}

Write-Host ("Took {0:N0} min" -f $clock.Elapsed.TotalMinutes)
if (-not $old) {
    Write-Host "Nothing to compare with yet."
    exit 0
}
$table = @(Compare-Summary -Old $old -New $new)
Write-Host "v$version against $against"
$table | Format-Table -AutoSize | Out-String -Width 160 | Write-Host
$over = @($table | Where-Object Over)
if ($over.Count) {
    $again = @($over | ForEach-Object { $_.Figure.Split(".")[0] } | Sort-Object -Unique) -join ","
    Write-Host "$($over.Count) over the limit."
    if ($again -and -not $BaseExe) { Write-Host "Measure again both builds: -Kinds $again -BaseExe <previous xlr8.exe>" }
    exit 1
}
Write-Host "Nothing over the limit."
