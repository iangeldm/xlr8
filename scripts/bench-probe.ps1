<#
.SYNOPSIS
    Runs inside each terminal that bench-compare.ps1 measures.

.DESCRIPTION
    Leaves `started.json` as soon as the shell runs it, waits for the file `go`,
    dumps -Dump to the terminal, leaves the seconds in `dump.json` and waits for
    the file `end`. `grid.txt` has the size of the grid while it waits.
#>
param(
    [Parameter(Mandatory)][string]$Dir,
    [Parameter(Mandatory)][string]$Dump
)
$ticks = [DateTime]::UtcNow.Ticks

# Written aside and renamed: whoever waits for it never reads half a file.
function Write-Report {
    param([string]$Name, [string]$Text)
    $file = Join-Path $Dir $Name
    [IO.File]::WriteAllText("$file.tmp", $Text)
    [IO.File]::Move("$file.tmp", $file, $true)
}

function Get-Grid { "$([Console]::WindowWidth)x$([Console]::WindowHeight)" }

$grid = Get-Grid
Write-Report "started.json" "{`"ticks`":$ticks,`"pid`":$PID,`"grid`":`"$grid`"}"
Write-Report "grid.txt" $grid

function Wait-Signal {
    param([string]$Name)
    $file = Join-Path $Dir $Name
    while (-not [IO.File]::Exists($file)) {
        # Without the folder there is nobody to wait for.
        if (-not [IO.Directory]::Exists($Dir)) { exit }
        Start-Sleep -Milliseconds 200
        $now = Get-Grid
        if ($now -ne $script:grid) {
            $script:grid = $now
            Write-Report "grid.txt" $now
        }
    }
}

Wait-Signal "go"
$clock = [Diagnostics.Stopwatch]::StartNew()
cmd.exe /c type $Dump
$code = $LASTEXITCODE
$clock.Stop()
$seconds = $clock.Elapsed.TotalSeconds.ToString("F3", [Globalization.CultureInfo]::InvariantCulture)
Write-Report "dump.json" "{`"seconds`":$seconds,`"code`":$code}"
Wait-Signal "end"
# The integrated terminal of an editor would keep the shell open.
exit 0
