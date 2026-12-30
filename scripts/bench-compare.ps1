<#
.SYNOPSIS
    Measures xlr8, Windows Terminal, Alacritty, WezTerm, Warp and VS Code in the
    same way, and saves the figures to docs/bench/compare-vX.Y.Z.json.

.DESCRIPTION
    Every program opens one window with PowerShell 7 running bench-probe.ps1.
    What is measured comes from outside, the same for all: the time until the
    probe runs, and the memory, CPU and GPU of the tree of processes of the
    program, at rest and while it prints 100 MB. The probe and its children are
    left out. Nothing of the profile of the user is read or changed, except for
    Warp, which has no portable mode: it gets a tab config and opens without the
    tabs of the last time, and both are undone at the end. Warp opens an empty
    tab of its own at every launch, and runs the probe inside the shell of the
    second one: both shells count, since that is how it works.

    Programs, in -Apps (Warp is the one installed):

        windows-terminal\   Microsoft.WindowsTerminal_…_x64.zip
        alacritty\          Alacritty-…-portable.exe
        wezterm\            WezTerm-windows-….zip
        vscode\             VSCode-win32-x64-….zip

    Each one opens once before the rounds, not measured, so that all of them
    find their profile written and their files in the disk cache.

    -Quick tries the programs: one round, 10 MB, 5 s at rest, nothing saved.
    Keep the machine idle, plugged in and in its performance mode, and do not
    touch the windows. The long run takes one to two hours. Windows can empty
    %TEMP% halfway: another folder in -Apps is safer.

.EXAMPLE
    .\scripts\bench-compare.ps1 -Quick
    .\scripts\bench-compare.ps1 -Quick -Only xlr8,alacritty
    .\scripts\bench-compare.ps1
#>
#Requires -Version 7
[CmdletBinding()]
param(
    [string]$Apps = (Join-Path ([IO.Path]::GetTempPath()) "xlr8-compare\apps"),
    [string]$Xlr8Exe = (Join-Path $env:ProgramFiles "xlr8\xlr8.exe"),
    [int]$Rounds = 3,
    [switch]$Quick,
    [ValidateSet("xlr8", "windows-terminal", "alacritty", "wezterm", "warp", "vscode")]
    [string[]]$Only = @("xlr8", "windows-terminal", "alacritty", "wezterm", "warp", "vscode"),
    [string]$OutJson = ""
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

$startSecs = 60
$dumpSecs = 600
$calmSecs = 10
$idleSecs = 30
# A figure that varies more than this between rounds is measured again. Below
# these points of difference a percentage is noise.
$spreadPct = 25
$noisePoints = 0.5
$columns = 120
$lines = 30
if ($Quick) { $Rounds = 1; $calmSecs = 3; $idleSecs = 5 }

$metrics = @(
    "startup_ms", "idle_memory_bytes", "idle_cpu_pct", "idle_gpu_pct",
    "dump_seconds", "dump_cpu_seconds", "dump_gpu_pct", "dump_memory_peak_bytes", "install_bytes"
)

Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;

namespace Xlr8Bench {
    public class Proc { public long Pid, Parent, Created, Cpu, Private; }

    // The tree of processes of a program, its CPU, memory and GPU.
    public class Tree : IDisposable {
        [DllImport("ntdll.dll")]
        static extern int NtQuerySystemInformation(int what, IntPtr buffer, int size, out int needed);
        [DllImport("pdh.dll", CharSet = CharSet.Unicode)]
        static extern int PdhOpenQueryW(string source, IntPtr data, out IntPtr query);
        [DllImport("pdh.dll", CharSet = CharSet.Unicode)]
        static extern int PdhAddEnglishCounterW(IntPtr query, string path, IntPtr data, out IntPtr counter);
        [DllImport("pdh.dll")]
        static extern int PdhCollectQueryData(IntPtr query);
        [DllImport("pdh.dll", CharSet = CharSet.Unicode)]
        static extern int PdhGetFormattedCounterArrayW(IntPtr counter, int format, ref int size, out int count, IntPtr items);
        [DllImport("pdh.dll")]
        static extern int PdhCloseQuery(IntPtr query);

        readonly long root, since;
        readonly long probe;
        // By process id, those seen in the tree: when each was created.
        readonly Dictionary<long, long> known = new Dictionary<long, long>();
        readonly Dictionary<long, long> excluded = new Dictionary<long, long>();
        // CPU of each process, now and when the count started.
        readonly Dictionary<string, long> cpu = new Dictionary<string, long>();
        readonly Dictionary<string, long> cpuBase = new Dictionary<string, long>();
        IntPtr query, counter;
        double gpuSum, gpuTime;
        DateTime gpuAt;
        public bool HasGpu;
        public long Memory, MemoryPeak;

        public Tree(long root, long since, long probe) {
            this.root = root; this.since = since; this.probe = probe;
            if (PdhOpenQueryW(null, IntPtr.Zero, out query) == 0
                && PdhAddEnglishCounterW(query, "\\GPU Engine(*)\\Utilization Percentage", IntPtr.Zero, out counter) != 0) {
                PdhCloseQuery(query);
                query = IntPtr.Zero;
            }
        }

        public static List<Proc> All() {
            int size = 1 << 20, needed;
            while (true) {
                IntPtr buffer = Marshal.AllocHGlobal(size);
                try {
                    int status = NtQuerySystemInformation(5, buffer, size, out needed);
                    if (status == unchecked((int)0xC0000004)) { size = needed + (1 << 16); continue; }
                    if (status != 0) throw new InvalidOperationException("NtQuerySystemInformation: " + status.ToString("x"));
                    var list = new List<Proc>();
                    // SYSTEM_PROCESS_INFORMATION, 64 bits.
                    for (long at = buffer.ToInt64(); ; ) {
                        var p = new IntPtr(at);
                        list.Add(new Proc {
                            Private = Marshal.ReadInt64(p, 8),
                            Created = Marshal.ReadInt64(p, 32),
                            Cpu = Marshal.ReadInt64(p, 40) + Marshal.ReadInt64(p, 48),
                            Pid = Marshal.ReadInt64(p, 80),
                            Parent = Marshal.ReadInt64(p, 88)
                        });
                        int next = Marshal.ReadInt32(p, 0);
                        if (next == 0) return list;
                        at += next;
                    }
                } finally { Marshal.FreeHGlobal(buffer); }
            }
        }

        // The processes of the tree now. A child is newer than its parent, or
        // its parent's id belongs to another process.
        public List<Proc> Read() {
            var all = All();
            var alive = new Dictionary<long, long>();
            foreach (var p in all) alive[p.Pid] = p.Created;
            Forget(known, alive);
            Forget(excluded, alive);
            long created;
            if (!known.ContainsKey(root) && alive.TryGetValue(root, out created) && created >= since) known[root] = created;
            if (probe != 0 && alive.TryGetValue(probe, out created) && created >= since) excluded[probe] = created;
            for (bool more = true; more; ) {
                more = false;
                foreach (var p in all) {
                    if (known.ContainsKey(p.Pid) || excluded.ContainsKey(p.Pid)) continue;
                    if (excluded.TryGetValue(p.Parent, out created) && created <= p.Created) { excluded[p.Pid] = p.Created; more = true; }
                    else if (known.TryGetValue(p.Parent, out created) && created <= p.Created) { known[p.Pid] = p.Created; more = true; }
                }
            }
            var tree = new List<Proc>();
            foreach (var p in all) if (known.ContainsKey(p.Pid) && !excluded.ContainsKey(p.Pid)) tree.Add(p);
            return tree;
        }

        static void Forget(Dictionary<long, long> seen, Dictionary<long, long> alive) {
            foreach (var pid in new List<long>(seen.Keys)) {
                long created;
                if (!alive.TryGetValue(pid, out created) || created != seen[pid]) seen.Remove(pid);
            }
        }

        // Ids of the tree and of the probe: everything this run started.
        public long[] Started() {
            Read();
            var pids = new List<long>(known.Keys);
            pids.AddRange(excluded.Keys);
            return pids.ToArray();
        }

        public void Start() {
            cpu.Clear(); cpuBase.Clear();
            MemoryPeak = 0; gpuSum = 0; gpuTime = 0; HasGpu = false;
            foreach (var p in Read()) cpuBase[p.Pid + "." + p.Created] = p.Cpu;
            if (query != IntPtr.Zero) PdhCollectQueryData(query);
            gpuAt = DateTime.UtcNow;
            Sample(false);
        }

        public void Sample(bool gpu) {
            var tree = Read();
            Memory = 0;
            var pids = new HashSet<long>();
            foreach (var p in tree) {
                Memory += p.Private;
                pids.Add(p.Pid);
                // The last figure of a process that ends stays.
                cpu[p.Pid + "." + p.Created] = p.Cpu;
            }
            MemoryPeak = Math.Max(MemoryPeak, Memory);
            if (gpu && query != IntPtr.Zero) SampleGpu(pids);
        }

        void SampleGpu(HashSet<long> pids) {
            if (PdhCollectQueryData(query) != 0) return;
            DateTime now = DateTime.UtcNow;
            int size = 0, count;
            PdhGetFormattedCounterArrayW(counter, 0x200, ref size, out count, IntPtr.Zero);
            if (size == 0) return;
            IntPtr buffer = Marshal.AllocHGlobal(size);
            try {
                if (PdhGetFormattedCounterArrayW(counter, 0x200, ref size, out count, buffer) != 0) return;
                double sum = 0;
                for (int i = 0; i < count; i++) {
                    // PDH_FMT_COUNTERVALUE_ITEM_W: name, status, value.
                    IntPtr item = IntPtr.Add(buffer, i * 24);
                    string name = Marshal.PtrToStringUni(Marshal.ReadIntPtr(item));
                    if (!name.StartsWith("pid_") || !name.EndsWith("engtype_3D")) continue;
                    if (!pids.Contains(long.Parse(name.Substring(4, name.IndexOf('_', 4) - 4)))) continue;
                    HasGpu = true;
                    int status = Marshal.ReadInt32(item, 8);
                    if (status == 0 || status == 1) sum += BitConverter.Int64BitsToDouble(Marshal.ReadInt64(item, 16));
                }
                double seconds = (now - gpuAt).TotalSeconds;
                gpuSum += sum * seconds;
                gpuTime += seconds;
                gpuAt = now;
            } finally { Marshal.FreeHGlobal(buffer); }
        }

        public double CpuSeconds() {
            long total = 0;
            foreach (var one in cpu) {
                long from;
                cpuBase.TryGetValue(one.Key, out from);
                total += one.Value - from;
            }
            return total / 1e7;
        }

        public double GpuPct() { return gpuTime > 0 ? gpuSum / gpuTime : 0; }

        public void Dispose() {
            if (query != IntPtr.Zero) PdhCloseQuery(query);
            query = IntPtr.Zero;
        }
    }

    public static class Win {
        delegate bool Each(IntPtr window, IntPtr data);
        [StructLayout(LayoutKind.Sequential)]
        public struct Rect { public int Left, Top, Right, Bottom; }
        [DllImport("user32.dll")] static extern bool EnumWindows(Each each, IntPtr data);
        [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr window);
        [DllImport("user32.dll")] static extern int GetWindowThreadProcessId(IntPtr window, out int pid);
        [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr window, out Rect rect);
        [DllImport("user32.dll")] static extern IntPtr MonitorFromWindow(IntPtr window, int flags);
        [DllImport("user32.dll")] static extern IntPtr MonitorFromPoint(long point, int flags);
        [DllImport("user32.dll")] static extern bool SetWindowPos(IntPtr window, IntPtr after, int x, int y, int w, int h, int flags);
        [DllImport("user32.dll")] static extern bool SetForegroundWindow(IntPtr window);
        [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
        [DllImport("user32.dll")] static extern void keybd_event(byte key, byte scan, int flags, IntPtr extra);
        [DllImport("user32.dll")] static extern bool PostMessageW(IntPtr window, int message, IntPtr w, IntPtr l);
        [DllImport("user32.dll")] static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);

        // The biggest visible window of those processes.
        public static IntPtr Find(long[] pids) {
            SetThreadDpiAwarenessContext(new IntPtr(-4));
            var mine = new HashSet<long>(pids);
            IntPtr best = IntPtr.Zero;
            long area = 0;
            EnumWindows((window, data) => {
                int pid; Rect r;
                GetWindowThreadProcessId(window, out pid);
                if (mine.Contains(pid) && IsWindowVisible(window) && GetWindowRect(window, out r)) {
                    long size = (long)(r.Right - r.Left) * (r.Bottom - r.Top);
                    if (size > area) { area = size; best = window; }
                }
                return true;
            }, IntPtr.Zero);
            return best;
        }

        public static int[] Size(IntPtr window) {
            SetThreadDpiAwarenessContext(new IntPtr(-4));
            Rect r; GetWindowRect(window, out r);
            return new[] { r.Right - r.Left, r.Bottom - r.Top };
        }

        // On the primary screen and with the focus; its size changes if asked.
        public static bool Place(IntPtr window, int width, int height) {
            SetThreadDpiAwarenessContext(new IntPtr(-4));
            bool away = MonitorFromWindow(window, 2) != MonitorFromPoint(0, 1);
            if (away || width > 0) SetWindowPos(window, IntPtr.Zero, 40, 40, width, height, 0x14 | (width > 0 ? 0 : 1));
            // Windows only gives the focus to who had the last input: a key
            // without a meaning is one.
            if (GetForegroundWindow() != window) {
                keybd_event(0xE8, 0, 0, IntPtr.Zero);
                keybd_event(0xE8, 0, 2, IntPtr.Zero);
                SetForegroundWindow(window);
            }
            return HasFocus(window);
        }

        [DllImport("kernel32.dll")] static extern uint SetThreadExecutionState(uint flags);

        // Neither the computer nor the screen sleep while this process lives.
        public static void StayAwake() { SetThreadExecutionState(0x80000003); }

        public static bool HasFocus(IntPtr window) { return GetForegroundWindow() == window; }

        public static void Close(IntPtr window) { PostMessageW(window, 0x10, IntPtr.Zero, IntPtr.Zero); }
    }
}
'@

$pwshExe = (Get-Process -Id $PID).Path
$probeScript = Join-Path $PSScriptRoot "bench-probe.ps1"
$work = Join-Path ([IO.Path]::GetTempPath()) ("xlr8-compare-" + [guid]::NewGuid().ToString("N"))
$profiles = Join-Path $work "profiles"
$warpConfig = Join-Path $env:APPDATA "warp\Warp\data\tab_configs\xlr8_bench.toml"
$warpSettings = Join-Path $env:LOCALAPPDATA "warp\Warp\config\settings.toml"
$warpSaved = $null

# --- The programs ------------------------------------------------------------

function Find-Exe {
    param([string]$Folder, [string]$Name)
    if (-not (Test-Path $Folder)) { return "" }
    $file = Get-ChildItem -Path $Folder -Filter $Name -Recurse -Depth 2 -File | Select-Object -First 1
    if ($file) { return $file.FullName }
    return ""
}

# The folder of the program, without the profile a portable one writes in it.
function Get-InstallBytes {
    param([string]$Folder, [string[]]$Skip)
    $total = 0L
    foreach ($item in Get-ChildItem -Path $Folder -Force) {
        if ($item.Name -in $Skip) { continue }
        if ($item.PSIsContainer) {
            $sum = Get-ChildItem -Path $item.FullName -Recurse -Force -File | Measure-Object Length -Sum
            if ($sum.Count) { $total += [long]$sum.Sum }
        }
        else { $total += $item.Length }
    }
    return $total
}

function Write-Json {
    param([string]$Path, $Value)
    New-Item -ItemType Directory -Force (Split-Path $Path) | Out-Null
    $Value | ConvertTo-Json -Depth 8 | Set-Content -Encoding utf8NoBOM $Path
}

function Get-ProbeArgs {
    param([string]$Dir, [string]$Dump)
    return @("-NoLogo", "-NoProfile", "-File", $probeScript, "-Dir", $Dir, "-Dump", $Dump)
}

# Exe, folder, version, what the folder has that is not the program, and how to
# launch it: Args and Env come from Prepare, which runs before each launch.
function Get-Programs {
    $programs = [ordered]@{}

    $programs["xlr8"] = @{
        Exe = if (Test-Path $Xlr8Exe) { (Resolve-Path $Xlr8Exe).Path } else { "" }
        Skip = @()
        Resize = $true
        Prepare = {
            param($Dir, $Dump)
            $own = Join-Path $profiles "xlr8"
            Write-Json (Join-Path $own "roaming\xlr8\config.json") @{
                version  = 1
                session  = @{ restore = $false }
                profiles = @(@{
                        name = "Bench"; command = $pwshExe; args = (Get-ProbeArgs $Dir $Dump); integration = "off"
                        # The shell keeps the folders every other one has.
                        env = @{ APPDATA = $env:APPDATA; LOCALAPPDATA = $env:LOCALAPPDATA }
                    })
            }
            New-Item -ItemType Directory -Force (Join-Path $own "local") | Out-Null
            @{
                Args = @("--profile", "Bench")
                Env  = @{ APPDATA = (Join-Path $own "roaming"); LOCALAPPDATA = (Join-Path $own "local") }
            }
        }
    }
    $programs["windows-terminal"] = @{
        Exe = Find-Exe (Join-Path $Apps "windows-terminal") "WindowsTerminal.exe"
        Skip = @("settings", ".portable")
        Prepare = {
            param($Dir, $Dump)
            $folder = Split-Path $programs["windows-terminal"].Exe
            New-Item -ItemType File -Force (Join-Path $folder ".portable") | Out-Null
            Write-Json (Join-Path $folder "settings\settings.json") @{ initialCols = $columns; initialRows = $lines }
            @{ Args = @("-w", "new", $pwshExe) + (Get-ProbeArgs $Dir $Dump) }
        }
    }
    $programs["alacritty"] = @{
        Exe = Find-Exe (Join-Path $Apps "alacritty") "alacritty*.exe"
        Skip = @()
        Prepare = {
            param($Dir, $Dump)
            $file = Join-Path $profiles "alacritty.toml"
            New-Item -ItemType Directory -Force $profiles | Out-Null
            "[window]`ndimensions = { columns = $columns, lines = $lines }" | Set-Content -Encoding utf8NoBOM $file
            @{ Args = @("--config-file", $file, "-e", $pwshExe) + (Get-ProbeArgs $Dir $Dump) }
        }
    }
    $programs["wezterm"] = @{
        Exe = Find-Exe (Join-Path $Apps "wezterm") "wezterm-gui.exe"
        Skip = @()
        Prepare = {
            param($Dir, $Dump)
            $file = Join-Path $profiles "wezterm.lua"
            New-Item -ItemType Directory -Force $profiles | Out-Null
            "return { initial_cols = $columns, initial_rows = $lines }" | Set-Content -Encoding utf8NoBOM $file
            @{ Args = @("--config-file", $file, "start", "--always-new-process", "--", $pwshExe) + (Get-ProbeArgs $Dir $Dump) }
        }
    }
    $programs["warp"] = @{
        Exe = @(
            (Join-Path $env:LOCALAPPDATA "Programs\Warp\warp.exe"), (Join-Path $env:ProgramFiles "Warp\warp.exe")
        ) | Where-Object { Test-Path $_ } | Select-Object -First 1
        Skip = @()
        Prepare = {
            param($Dir, $Dump)
            $line = "& '$pwshExe' " + ((Get-ProbeArgs $Dir $Dump | ForEach-Object { "'$_'" }) -join " ")
            New-Item -ItemType Directory -Force (Split-Path $warpConfig) | Out-Null
            @(
                'name = "xlr8 bench"', '', '[[panes]]', 'id = "main"', 'type = "terminal"', 'shell = "pwsh"',
                'is_focused = true', "commands = [$($line | ConvertTo-Json)]"
            ) | Set-Content -Encoding utf8NoBOM $warpConfig
            # Or the tabs of the launch before open too.
            if ((Test-Path $warpSettings) -and $null -eq $script:warpSaved) {
                $script:warpSaved = [IO.File]::ReadAllText($warpSettings)
                $off = $script:warpSaved -replace "(?m)^restore_session\s*=.*\r?\n", ""
                $off = if ($off -match "(?m)^\[general\]") { $off -replace "(?m)^\[general\]", "[general]`nrestore_session = false" }
                else { "[general]`nrestore_session = false`n$off" }
                [IO.File]::WriteAllText($warpSettings, $off)
            }
            @{ Args = @("warp://tab_config/xlr8_bench?new_window=true") }
        }
    }
    $programs["vscode"] = @{
        Exe = Find-Exe (Join-Path $Apps "vscode") "Code.exe"
        Skip = @("data")
        Prepare = {
            param($Dir, $Dump)
            $data = Join-Path (Split-Path $programs["vscode"].Exe) "data"
            Write-Json (Join-Path $data "user-data\User\settings.json") @{
                "task.allowAutomaticTasks" = "on"; "security.workspace.trust.enabled" = $false
                # Or it opens a second terminal beside the one of the task.
                "terminal.integrated.hideOnStartup" = "always"; "terminal.integrated.enablePersistentSessions" = $false
            }
            $folder = Join-Path $profiles "vscode-folder"
            Write-Json (Join-Path $folder ".vscode\tasks.json") @{
                version = "2.0.0"
                tasks   = @(@{
                        label = "bench"; type = "process"; command = $pwshExe; args = (Get-ProbeArgs $Dir $Dump)
                        presentation = @{ reveal = "always"; focus = $true; panel = "dedicated" }
                        runOptions = @{ runOn = "folderOpen" }
                        problemMatcher = @()
                    })
            }
            @{ Args = @($folder) }
        }
    }

    foreach ($id in @($programs.Keys)) {
        $one = $programs[$id]
        if (-not $one.Exe) { $one.Exe = ""; $one.Version = ""; $one.Install = $null; continue }
        $one.Install = Get-InstallBytes (Split-Path $one.Exe) $one.Skip
        $info = (Get-Item $one.Exe).VersionInfo
        $one.Version = switch ($id) {
            # Their files say another number, or none.
            "windows-terminal" { (Split-Path -Leaf (Split-Path $one.Exe)) -replace "^terminal-", "" }
            "alacritty" { ((& $one.Exe --version | Out-String).Trim() -split " ")[1] }
            "wezterm" { ((& (Join-Path (Split-Path $one.Exe) "wezterm.exe") --version | Out-String).Trim() -split " ")[1] }
            "warp" { $info.ProductVersion -replace "^v|\.stable_\d+$", "" }
            default { "$($info.ProductVersion)".Trim() }
        }
    }
    return $programs
}

# --- One launch --------------------------------------------------------------

function Wait-File {
    param([string]$Path, [double]$Seconds, [scriptblock]$Each = {})
    $clock = [Diagnostics.Stopwatch]::StartNew()
    while (-not (Test-Path $Path)) {
        if ($clock.Elapsed.TotalSeconds -gt $Seconds) { return $false }
        & $Each
    }
    return $true
}

function Stop-Tree {
    param($Tree, [IntPtr]$Window)
    if ($Window -ne [IntPtr]::Zero) { [Xlr8Bench.Win]::Close($Window) }
    for ($i = 0; $i -lt 25 -and $Tree.Started().Count; $i++) { Start-Sleep -Milliseconds 200 }
    foreach ($id in $Tree.Started()) { Stop-Process -Id $id -Force -ErrorAction SilentlyContinue }
}

function Get-Grid {
    param([string]$Dir)
    return (Get-Content -Raw (Join-Path $Dir "grid.txt")).Trim()
}

# Looks for the size of the window that gives the grid the others start with.
function Set-Grid {
    param($Program, [IntPtr]$Window, [string]$Dir)
    if ($Program.ContainsKey("Size")) {
        [void][Xlr8Bench.Win]::Place($Window, $Program.Size[0], $Program.Size[1])
        return
    }
    $cell = @(10.0, 22.0)
    for ($try = 0; $try -lt 6; $try++) {
        $grid = (Get-Grid $Dir) -split "x"
        $size = [Xlr8Bench.Win]::Size($Window)
        if ([int]$grid[0] -eq $columns -and [int]$grid[1] -eq $lines) { break }
        $next = @(
            [int]($size[0] + ($columns - [int]$grid[0]) * $cell[0]),
            [int]($size[1] + ($lines - [int]$grid[1]) * $cell[1])
        )
        [void][Xlr8Bench.Win]::Place($Window, $next[0], $next[1])
        Start-Sleep -Milliseconds 1200
        $after = (Get-Grid $Dir) -split "x"
        # What a cell measures, from what the grid grew.
        for ($i = 0; $i -lt 2; $i++) {
            $grew = [int]$after[$i] - [int]$grid[$i]
            if ($grew) { $cell[$i] = ($next[$i] - $size[$i]) / $grew }
        }
    }
    $Program.Size = [Xlr8Bench.Win]::Size($Window)
}

# Percentage of the base speed. A laptop that saves power goes down to half of
# it, and the rounds before and after cannot be compared: it is in the log.
function Get-CpuSpeed {
    $all = Get-CimInstance Win32_PerfFormattedData_Counters_ProcessorInformation -Filter "Name='_Total'" -ErrorAction SilentlyContinue
    if ($all) { return [int]$all.PercentProcessorPerformance }
}

# Opens the program once. Returns its figures, the grid and what went wrong.
function Invoke-Program {
    param([string]$Id, $Program, [string]$Dump, [switch]$WarmUp)

    $dir = Join-Path $work ("run-" + [guid]::NewGuid().ToString("N"))
    New-Item -ItemType Directory -Force $dir | Out-Null
    $result = @{ Figures = @{}; Grid = ""; Note = ""; CpuSpeed = $null }
    $launch = & $Program.Prepare $dir $Dump

    $info = [Diagnostics.ProcessStartInfo]::new($Program.Exe)
    foreach ($arg in $launch.Args) { $info.ArgumentList.Add($arg) }
    $info.WorkingDirectory = $work
    $info.UseShellExecute = $false
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    # What the terminal or the editor this runs in leaves to its children.
    foreach ($name in @($info.Environment.Keys)) {
        if ($name -match "^(VSCODE_|ELECTRON_|XLR8|WT_|WEZTERM_|ALACRITTY_|WARP_|TERM|COLORTERM|CLAUDE)") {
            [void]$info.Environment.Remove($name)
        }
    }
    # Two of them write their log to this console.
    $info.Environment["RUST_LOG"] = "off"
    if ($launch.ContainsKey("Env")) {
        foreach ($name in $launch.Env.Keys) { $info.Environment[$name] = $launch.Env[$name] }
    }

    $since = [DateTime]::UtcNow
    try { $process = [Diagnostics.Process]::Start($info) }
    catch { $result.Note = "could not be opened"; return $result }
    # Read and dropped: some write their log there.
    $process.BeginOutputReadLine()
    $process.BeginErrorReadLine()
    $tree = [Xlr8Bench.Tree]::new($process.Id, $since.AddSeconds(-1).ToFileTimeUtc(), 0)
    $window = [IntPtr]::Zero
    try {
        # The tree is read meanwhile: a launcher may leave before its children.
        $started = Wait-File (Join-Path $dir "started.json") $startSecs { [void]$tree.Read(); Start-Sleep -Milliseconds 50 }
        if (-not $started) { $result.Note = "did not run the shell in $startSecs s"; return $result }
        $probe = Get-Content -Raw (Join-Path $dir "started.json") | ConvertFrom-Json
        $result.Figures.startup_ms = ($probe.ticks - $since.Ticks) / 1e4
        $old = $tree
        $tree = [Xlr8Bench.Tree]::new($process.Id, $since.AddSeconds(-1).ToFileTimeUtc(), $probe.pid)
        $old.Dispose()

        $window = [Xlr8Bench.Win]::Find([long[]]@($tree.Read().Pid))
        if ($window -eq [IntPtr]::Zero) { $result.Note = "its window was not found"; return $result }
        [void][Xlr8Bench.Win]::Place($window, 0, 0)
        if ($Program.ContainsKey("Resize")) { Set-Grid $Program $window $dir }
        if ($WarmUp) { Start-Sleep -Seconds 5; $result.Grid = Get-Grid $dir; return $result }

        Start-Sleep -Seconds $calmSecs
        if (-not [Xlr8Bench.Win]::HasFocus($window)) {
            [void][Xlr8Bench.Win]::Place($window, 0, 0)
            Start-Sleep -Milliseconds 300
            if (-not [Xlr8Bench.Win]::HasFocus($window)) { Write-Warning "${Id}: another window has the focus" }
        }
        $clock = [Diagnostics.Stopwatch]::StartNew()
        $tree.Start()
        $result.Figures.idle_memory_bytes = $tree.Memory
        while ($clock.Elapsed.TotalSeconds -lt $idleSecs) { Start-Sleep -Milliseconds 500; $tree.Sample($true) }
        $result.Figures.idle_cpu_pct = 100 * $tree.CpuSeconds() / $clock.Elapsed.TotalSeconds
        if ($tree.HasGpu) { $result.Figures.idle_gpu_pct = $tree.GpuPct() }
        else { $result.Note = "Windows has no GPU counter for it" }
        $result.Tree = @($tree.Read() | ForEach-Object {
                "$((Get-Process -Id $_.Pid -ErrorAction SilentlyContinue).Name) $([int]($_.Private / 1MB)) MiB"
            }) -join ", "

        $result.Grid = Get-Grid $dir
        $tree.Start()
        [IO.File]::WriteAllText((Join-Path $dir "go"), "")
        $clock.Restart()
        $done = Wait-File (Join-Path $dir "dump.json") $dumpSecs {
            Start-Sleep -Milliseconds 500
            $tree.Sample($true)
            if (-not $result.CpuSpeed -and $clock.Elapsed.TotalSeconds -gt 5) { $result.CpuSpeed = Get-CpuSpeed }
        }
        if (-not $done) { $result.Note = "more than $dumpSecs s to print the file"; return $result }
        $tree.Sample($true)
        $report = Get-Content -Raw (Join-Path $dir "dump.json") | ConvertFrom-Json
        if ($report.code) { $result.Note = "the shell could not print the file"; return $result }
        $result.Figures.dump_seconds = $report.seconds
        $result.Figures.dump_cpu_seconds = $tree.CpuSeconds()
        if ($tree.HasGpu) { $result.Figures.dump_gpu_pct = $tree.GpuPct() }
        else { $result.Note = "Windows has no GPU counter for it" }
        $result.Figures.dump_memory_peak_bytes = $tree.MemoryPeak
        return $result
    }
    finally {
        [IO.File]::WriteAllText((Join-Path $dir "go"), "")
        [IO.File]::WriteAllText((Join-Path $dir "end"), "")
        Stop-Tree $tree $window
        $tree.Dispose()
        $process.Dispose()
        Remove-Item -Recurse -Force $dir -ErrorAction SilentlyContinue
    }
}

# --- The report --------------------------------------------------------------

function Get-Median {
    param([double[]]$Values)
    $sorted = @($Values | Sort-Object)
    $middle = [math]::Floor($sorted.Count / 2)
    if ($sorted.Count % 2) { return $sorted[$middle] }
    return ($sorted[$middle - 1] + $sorted[$middle]) / 2
}

function Format-Figure {
    param([string]$Metric, [double]$Value)
    if ($Metric -like "*_bytes") { return [long]$Value }
    $digits = if ($Metric -eq "startup_ms") { 0 } else { 2 }
    return [math]::Round($Value, $digits)
}

# Null when a round lacks it: a median of the good rounds would hide the bad one.
function Get-Figure {
    param([string]$Metric, $Runs)
    $values = @($Runs | Where-Object { $_.Figures.ContainsKey($Metric) } | ForEach-Object { [double]$_.Figures[$Metric] })
    if (-not $values.Count -or $values.Count -lt @($Runs).Count) { return $null }
    $range = $values | Measure-Object -Minimum -Maximum
    return [ordered]@{
        median = Format-Figure $Metric (Get-Median $values)
        min    = Format-Figure $Metric $range.Minimum
        max    = Format-Figure $Metric $range.Maximum
        runs   = $values.Count
    }
}

# The metrics that change too much from one round to another.
function Get-Unsteady {
    param($Runs)
    foreach ($metric in $metrics) {
        $figure = Get-Figure $metric $Runs
        if (-not $figure -or -not $figure.median) { continue }
        $spread = $figure.max - $figure.min
        if ($metric -like "*_pct" -and $spread -lt $noisePoints) { continue }
        if (100 * $spread / $figure.median -gt $spreadPct) { $metric }
    }
}

function Get-Machine {
    $cpu = Get-CimInstance Win32_Processor | Select-Object -First 1
    # A virtual screen is not on the PCI bus.
    $gpu = Get-CimInstance Win32_VideoController | Where-Object PNPDeviceID -Like "PCI*" | Select-Object -First 1
    $os = Get-CimInstance Win32_OperatingSystem
    $memory = Get-CimInstance Win32_PhysicalMemory | Measure-Object Capacity -Sum
    return [ordered]@{
        cpu     = $cpu.Name.Trim()
        ram_gb  = [int]($memory.Sum / 1GB)
        gpu     = $gpu.Name
        driver  = $gpu.DriverVersion
        display = "$($gpu.CurrentHorizontalResolution)x$($gpu.CurrentVerticalResolution), $($gpu.CurrentRefreshRate) Hz"
        os      = "$($os.Caption -replace '^Microsoft ', '') $($os.Version)"
    }
}

# --- Run ---------------------------------------------------------------------

$names = @{ alacritty = "Alacritty"; wezterm = "WezTerm"; "wezterm-gui" = "WezTerm"; warp = "Warp"; Code = "VS Code" }
$open = @(Get-Process -Name (@($names.Keys) + "Alacritty-*") -ErrorAction SilentlyContinue |
        ForEach-Object { if ($_.Name -like "Alacritty-*") { "Alacritty" } else { $names[$_.Name] } } | Sort-Object -Unique)
if ($open.Count) { throw "Close $($open -join ', ') first: this script does not close what it did not open." }

[Xlr8Bench.Win]::StayAwake()
$clock = [Diagnostics.Stopwatch]::StartNew()
New-Item -ItemType Directory -Force $work | Out-Null
try {
    $dump = Join-Path ([IO.Path]::GetTempPath()) "xlr8-bench-100mb.txt"
    if (-not (Test-Path $dump) -or (Get-Item $dump).Length -ne 100000000) {
        Write-Host "Writing the file of 100 MB"
        $bench = Start-Process -FilePath $Xlr8Exe -ArgumentList "--bench" -WorkingDirectory $work -PassThru
        if (-not $bench.WaitForExit(1800000)) { $bench.Kill(); throw "xlr8 --bench did not end" }
    }
    if ($Quick) {
        $small = Join-Path $work "dump-10mb.txt"
        $bytes = [byte[]]::new(10000000)
        $file = [IO.File]::OpenRead($dump)
        $file.ReadExactly($bytes)
        $file.Dispose()
        $cut = [Array]::LastIndexOf($bytes, [byte]10) + 1
        [IO.File]::WriteAllBytes($small, $bytes[0..($cut - 1)])
        $dump = $small
    }

    $programs = Get-Programs
    $runs = @{}
    $ready = @()
    foreach ($id in $Only) {
        $runs[$id] = @()
        if (-not $programs[$id].Exe) {
            Write-Warning "${id}: not found"
            $runs[$id] = @(@{ Figures = @{}; Grid = ""; Note = "not found on this machine" })
            continue
        }
        Write-Host "${id} $($programs[$id].Version): opening it once, not measured"
        $warm = Invoke-Program $id $programs[$id] $dump -WarmUp
        if ($warm.Note) { Write-Warning "${id}: $($warm.Note)"; $runs[$id] = @($warm); continue }
        $ready += $id
    }

    function Invoke-Round {
        param([string]$Id, [string]$Label)
        Write-Host ("[{0:N0} min] {1}: {2}" -f $clock.Elapsed.TotalMinutes, $Id, $Label)
        $run = Invoke-Program $Id $programs[$Id] $dump
        $run.Figures.install_bytes = $programs[$Id].Install
        if ($run.ContainsKey("Tree")) { Write-Host "    $($run.Grid): $($run.Tree)" }
        if ($run.Note) { Write-Warning "${Id}: $($run.Note)" }
        $shown = $metrics | Where-Object { $run.Figures.ContainsKey($_) } | ForEach-Object {
            "$_ $(Format-Figure $_ $run.Figures[$_])"
        }
        Write-Host "    $($shown -join ', ')"
        if ($run.CpuSpeed) { Write-Host "    the processor ran at $($run.CpuSpeed) % of its base speed" }
        return $run
    }

    # Each round starts with the next program, so that a change in the speed of
    # the machine does not fall on the same one every time.
    function Invoke-Rounds {
        param([string[]]$Ids, [string]$Label)
        for ($round = 0; $round -lt $Rounds; $round++) {
            for ($i = 0; $i -lt $Ids.Count; $i++) {
                $id = $Ids[($i + $round) % $Ids.Count]
                $runs[$id] += Invoke-Round $id "$Label $($round + 1) of $Rounds"
            }
        }
    }

    Invoke-Rounds $ready "round"
    if ($Rounds -gt 1) {
        $again = @(foreach ($id in $ready) {
                $unsteady = @(Get-Unsteady $runs[$id])
                if (-not $unsteady.Count) { continue }
                Write-Host "${id}: again, $($unsteady -join ', ') changed more than $spreadPct %"
                $id
            })
        foreach ($id in $again) { $runs[$id] = @() }
        Invoke-Rounds $again "again, round"
    }

    $report = [ordered]@{
        date    = Get-Date -Format "yyyy-MM-dd"
        machine = Get-Machine
        rounds  = $Rounds
        apps    = [ordered]@{}
    }
    foreach ($id in $Only) {
        $figures = [ordered]@{}
        foreach ($metric in $metrics) { $figures[$metric] = Get-Figure $metric $runs[$id] }
        $notes = @($runs[$id] | ForEach-Object { $_.Note } | Where-Object { $_ } | Sort-Object -Unique)
        $report.apps[$id] = [ordered]@{
            version = $programs[$id].Version
            grid    = @($runs[$id])[-1].Grid
            figures = $figures
            note    = if ($notes.Count) { $notes -join "; " } else { $null }
        }
    }

    $report.apps.Keys | ForEach-Object {
        $row = [ordered]@{ Program = $_ }
        foreach ($metric in $metrics) {
            $figure = $report.apps[$_].figures[$metric]
            $row[($metric -replace "_bytes$", "_mib")] = if (-not $figure) { "-" }
            elseif ($metric -like "*_bytes") { [math]::Round($figure.median / 1MB, 1) }
            else { $figure.median }
        }
        [PSCustomObject]$row
    } | Format-Table -AutoSize | Out-String -Width 220 | Write-Host

    if (-not $Quick) {
        if (-not $OutJson -and $Only.Count -lt $programs.Count) {
            Write-Host "Not saved: it does not have every program. Pass -OutJson to keep it."
        }
        else {
            if (-not $OutJson) {
                $OutJson = Join-Path $PSScriptRoot "../docs/bench/compare-v$((Get-Item $Xlr8Exe).VersionInfo.ProductVersion).json"
            }
            $report | ConvertTo-Json -Depth 6 | Set-Content -Encoding utf8NoBOM $OutJson
            Write-Host "Saved $OutJson"
        }
    }
}
finally {
    Remove-Item -Force $warpConfig -ErrorAction SilentlyContinue
    if ($null -ne $warpSaved) { [IO.File]::WriteAllText($warpSettings, $warpSaved) }
    Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
    Write-Host ("Took {0:N0} min" -f $clock.Elapsed.TotalMinutes)
}
