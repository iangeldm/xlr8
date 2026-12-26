<#
.SYNOPSIS
    Measures what each extension costs just by being on: `--bench perf` with
    none, with all and with each one alone.

.DESCRIPTION
    Every round runs the eleven variants, and each round starts at a different
    one, so what the machine does meanwhile does not always fall on the same.
    Prints the medians of the first frame, memory, threads and CPU, and writes
    the reports of the runs to -OutJson.

    The user's configuration is not used: every run gets an empty profile.
    Requires a release build (cargo build --release).

.EXAMPLE
    .\scripts\bench-extensions.ps1
    .\scripts\bench-extensions.ps1 -Rounds 1 -Variants none,all
#>
[CmdletBinding()]
param(
    [string]$Xlr8Exe = ".\target\release\xlr8.exe",
    [int]$Rounds = 5,
    [string[]]$Variants = @(
        "none", "all", "api", "sql", "browser", "remote", "ssh",
        "language_servers", "linters", "ai_commit", "utilities"
    ),
    [int]$TimeoutSecs = 180,
    [string]$OutJson = ""
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

function Get-Median {
    param([double[]]$Values)
    $sorted = @($Values | Sort-Object)
    $middle = [math]::Floor($sorted.Count / 2)
    if ($sorted.Count % 2) { return $sorted[$middle] }
    return ($sorted[$middle - 1] + $sorted[$middle]) / 2
}

# One run in its own folder, where it leaves its report.
function Invoke-Perf {
    param([string]$Exe, [string]$Extensions, [string]$Dir)

    foreach ($name in "roaming", "local") {
        New-Item -ItemType Directory -Force (Join-Path $Dir $name) | Out-Null
    }
    $info = [Diagnostics.ProcessStartInfo]::new($Exe)
    $info.Arguments = "--bench perf --extensions $Extensions"
    $info.WorkingDirectory = $Dir
    $info.UseShellExecute = $false
    $info.EnvironmentVariables["APPDATA"] = Join-Path $Dir "roaming"
    $info.EnvironmentVariables["LOCALAPPDATA"] = Join-Path $Dir "local"
    $info.EnvironmentVariables["RUST_LOG"] = "off"
    $process = [Diagnostics.Process]::Start($info)
    if (-not $process.WaitForExit($TimeoutSecs * 1000)) {
        $process.Kill()
        throw "--bench perf --extensions $Extensions did not end in $TimeoutSecs s"
    }
    $report = Get-ChildItem -Path $Dir -Filter "xlr8-bench-*.json" | Select-Object -First 1
    if (-not $report) { throw "--bench perf --extensions $Extensions left no report" }
    return (Get-Content -Raw $report.FullName | ConvertFrom-Json).perf
}

$exe = (Resolve-Path $Xlr8Exe).Path
$root = Join-Path ([IO.Path]::GetTempPath()) ("xlr8-bench-extensions-" + [guid]::NewGuid().ToString("N"))
$runs = @()
try {
    for ($round = 0; $round -lt $Rounds; $round++) {
        for ($i = 0; $i -lt $Variants.Count; $i++) {
            $variant = $Variants[($i + $round) % $Variants.Count]
            Write-Host "Round $($round + 1) of ${Rounds}: $variant"
            $perf = Invoke-Perf -Exe $exe -Extensions $variant -Dir (Join-Path $root "$round-$variant")
            $runs += [PSCustomObject]@{ Round = $round + 1; Extensions = $variant; Perf = $perf }
        }
    }
}
finally {
    Remove-Item -Recurse -Force $root -ErrorAction SilentlyContinue
}

$table = foreach ($variant in $Variants) {
    $of = @($runs | Where-Object Extensions -EQ $variant | ForEach-Object Perf)
    [PSCustomObject]@{
        Extensions   = $variant
        FirstFrameMs = [math]::Round((Get-Median $of.first_frame_ms), 1)
        RssMB        = [math]::Round((Get-Median $of.idle_rss_bytes) / 1e6, 1)
        Threads      = Get-Median $of.idle_threads
        CpuPct       = [math]::Round((Get-Median $of.idle_cpu_pct), 2)
        Redraws      = Get-Median $of.idle_redraws
    }
}
$table | Format-Table -AutoSize
if ($OutJson) {
    @{ medians = $table; runs = $runs } | ConvertTo-Json -Depth 6 | Set-Content -Encoding utf8 $OutJson
}
