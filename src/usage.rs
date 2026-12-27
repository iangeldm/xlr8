//! Live process resource usage monitor (CPU, GPU, RAM) for the status bar.
//!
//! Disabled by default (`ui.show_app_usage = false`): when disabled, no
//! background thread is spawned and zero syscalls are made. When enabled, a
//! dedicated `app-usage` thread samples the current process every ~1.5 s and
//! posts [`UserEvent::AppUsageUpdated`] to the event loop without ever
//! blocking the UI thread. With nothing else drawn since the last sample, it
//! only posts changes worth a frame, and not often (SPEC 43).

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use winit::event_loop::EventLoopProxy;

use crate::event::UserEvent;

/// Initial short interval after enabling so CPU/GPU deltas appear promptly.
const WARMUP_INTERVAL: Duration = Duration::from_millis(300);
/// Steady-state sampling interval.
const SAMPLE_INTERVAL: Duration = Duration::from_millis(1500);

/// With the application at rest: the time between two posts, and what has to
/// change (points of CPU or GPU, bytes of memory).
const REST_INTERVAL: Duration = Duration::from_secs(5);
const REST_PCT: f32 = 1.0;
const REST_BYTES: u64 = 5 * 1024 * 1024;

/// A point-in-time snapshot of this process's resource consumption.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct AppUsage {
    /// Process CPU utilization normalized across all logical cores (`0.0..=100.0`).
    pub cpu_pct: f32,
    /// Process GPU utilization (`0.0..=100.0`), or `None` if unavailable on this platform/driver.
    pub gpu_pct: Option<f32>,
    /// Process resident memory / working set in bytes.
    pub ram_bytes: u64,
}

impl AppUsage {
    /// Compact CPU string, e.g. `"0.4%"` or `"14%"`.
    pub fn cpu_text(&self) -> String {
        format_pct(self.cpu_pct)
    }

    /// Compact GPU string, e.g. `"2.1%"` or `"—"` when unavailable.
    pub fn gpu_text(&self) -> String {
        match self.gpu_pct {
            Some(v) => format_pct(v),
            None => "\u{2014}".to_owned(),
        }
    }

    /// Compact RAM string, e.g. `"64 MB"` or `"1.2 GB"`.
    pub fn ram_text(&self) -> String {
        format_bytes(self.ram_bytes)
    }

    /// True when the formatted status-bar texts (`cpu_text`, `gpu_text`,
    /// `ram_text`) match `other`, so no redraw is needed.
    pub fn same_display(&self, other: &Self) -> bool {
        self.cpu_text() == other.cpu_text()
            && self.gpu_text() == other.gpu_text()
            && self.ram_text() == other.ram_text()
    }

    /// Whether it changed enough since `other` to draw a frame for it.
    fn worth_a_frame(&self, other: &Self) -> bool {
        let gpu = |usage: &Self| usage.gpu_pct.unwrap_or(0.0);
        (self.cpu_pct - other.cpu_pct).abs() >= REST_PCT
            || (gpu(self) - gpu(other)).abs() >= REST_PCT
            || self.ram_bytes.abs_diff(other.ram_bytes) >= REST_BYTES
    }

    /// Detailed tooltip for hovering the status bar usage cluster.
    pub fn tooltip(&self) -> String {
        let gpu = match self.gpu_pct {
            Some(v) => format_pct(v),
            None => "unavailable".to_owned(),
        };
        format!(
            "App usage \u{2014} CPU: {} \u{b7} GPU: {} \u{b7} RAM: {}",
            self.cpu_text(),
            gpu,
            format_bytes_detailed(self.ram_bytes)
        )
    }
}

fn format_pct(pct: f32) -> String {
    let clamped = pct.clamp(0.0, 100.0);
    if clamped >= 9.95 {
        format!("{:.0}%", clamped)
    } else {
        format!("{:.1}%", clamped)
    }
}

pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.1} GB", b / GB)
    } else if b >= MB {
        format!("{:.0} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

fn format_bytes_detailed(bytes: u64) -> String {
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = MB * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else {
        format!("{:.1} MB", b / MB)
    }
}

/// Decides which samples are posted.
struct Posts {
    last: AppUsage,
    at: Instant,
}

impl Posts {
    /// Whether to post `usage`; `resting` if nothing but the meter was drawn
    /// since the sample before.
    fn take(&mut self, usage: AppUsage, resting: bool, now: Instant) -> bool {
        let post = if resting {
            now.duration_since(self.at) >= REST_INTERVAL && usage.worth_a_frame(&self.last)
        } else {
            !usage.same_display(&self.last)
        };
        if post {
            *self = Self {
                last: usage,
                at: now,
            };
        }
        post
    }
}

/// Frames presented by the UI.
#[derive(Debug, Default)]
struct Frames {
    /// When unchanged between samples, the app submitted no GPU work so
    /// expensive PDH queries can be skipped at rest (SPEC 20).
    all: AtomicU64,
    /// Those drawn for something else than the meter.
    others: AtomicU64,
}

impl Frames {
    fn read(&self) -> (u64, u64) {
        let read = |count: &AtomicU64| count.load(Ordering::Relaxed);
        (read(&self.all), read(&self.others))
    }
}

/// Owns the optional background `app-usage` sampler thread.
#[derive(Default)]
pub struct UsageMonitor {
    /// Dropping this sender wakes the sampler thread immediately so it exits.
    stop_tx: Option<Sender<()>>,
    frames: Arc<Frames>,
}

impl UsageMonitor {
    pub fn new() -> Self {
        Self::default()
    }

    /// Records that a GPU frame was presented (lock-free atomic increment);
    /// `own` if it was only to show the usage.
    pub fn note_frame(&self, own: bool) {
        self.frames.all.fetch_add(1, Ordering::Relaxed);
        if !own {
            self.frames.others.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Starts or stops the background sampler thread to match `enabled`.
    pub fn set_enabled(&mut self, enabled: bool, proxy: &EventLoopProxy<UserEvent>) {
        match (enabled, self.stop_tx.is_some()) {
            (true, false) => {
                let (tx, rx) = mpsc::channel::<()>();
                let proxy = proxy.clone();
                let frames = Arc::clone(&self.frames);
                let res = std::thread::Builder::new()
                    .name("app-usage".to_owned())
                    .spawn(move || {
                        let mut sampler = platform::Sampler::new();
                        let mut last_frames = frames.read();
                        // Emit initial RAM reading right away (CPU/GPU baseline established).
                        let mut posts = Posts {
                            last: sampler.sample(true),
                            at: Instant::now(),
                        };
                        if proxy
                            .send_event(UserEvent::AppUsageUpdated(posts.last))
                            .is_err()
                        {
                            return;
                        }
                        let mut first = true;
                        loop {
                            let wait = if first {
                                first = false;
                                WARMUP_INTERVAL
                            } else {
                                SAMPLE_INTERVAL
                            };
                            match rx.recv_timeout(wait) {
                                Err(RecvTimeoutError::Timeout) => {
                                    let curr_frames = frames.read();
                                    let gpu_active = curr_frames.0 != last_frames.0;
                                    let resting = curr_frames.1 == last_frames.1;
                                    last_frames = curr_frames;
                                    let snap = sampler.sample(gpu_active);
                                    if posts.take(snap, resting, Instant::now())
                                        && proxy
                                            .send_event(UserEvent::AppUsageUpdated(snap))
                                            .is_err()
                                    {
                                        break;
                                    }
                                }
                                Ok(()) | Err(RecvTimeoutError::Disconnected) => break,
                            }
                        }
                    });
                match res {
                    Ok(_) => self.stop_tx = Some(tx),
                    Err(err) => log::warn!("app-usage: failed to spawn sampler thread: {err}"),
                }
            }
            (false, true) => {
                self.stop_tx = None;
            }
            _ => {}
        }
    }
}

/// Reads the usage on demand, for `--bench interact` (SPEC 43).
pub struct Meter(platform::Sampler);

impl Meter {
    pub fn new() -> Self {
        Self(platform::Sampler::new())
    }

    /// The usage since the last call.
    pub fn sample(&mut self) -> AppUsage {
        self.0.sample(true)
    }
}

/// The memory the process `pid` holds now; `None` if it cannot be read.
pub fn memory_of(pid: u32) -> Option<u64> {
    platform::memory_of(pid)
}

pub fn logical_cpus() -> f64 {
    std::thread::available_parallelism()
        .map(|n| n.get() as f64)
        .unwrap_or(1.0)
        .max(1.0)
}

#[cfg(windows)]
mod platform {
    use super::{AppUsage, Instant, logical_cpus};
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr;

    use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, HANDLE};
    use windows_sys::Win32::System::Performance::{
        PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PdhAddEnglishCounterW, PdhCloseQuery,
        PdhCollectQueryData, PdhGetFormattedCounterArrayW, PdhOpenQueryW,
    };
    use windows_sys::Win32::System::ProcessStatus::{
        K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX,
    };
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    const PDH_MORE_DATA: u32 = 0x8000_07D2;
    const PDH_CSTATUS_VALID_DATA: u32 = 0x0000_0000;
    const PDH_CSTATUS_NEW_DATA: u32 = 0x0000_0001;

    struct PdhGpu {
        query: isize,
        counter: isize,
        primed: bool,
        buf: Vec<PDH_FMT_COUNTERVALUE_ITEM_W>,
    }

    impl PdhGpu {
        fn new() -> Option<Self> {
            let pid = std::process::id();
            let path = format!("\\GPU Engine(pid_{pid}_*)\\Utilization Percentage");
            let wide: Vec<u16> = OsStr::new(&path)
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            let mut query: isize = 0;
            let mut counter: isize = 0;
            // SAFETY: PDH APIs with valid pointers and null-terminated UTF-16 string.
            unsafe {
                if PdhOpenQueryW(ptr::null(), 0, &mut query) != 0 {
                    return None;
                }
                if PdhAddEnglishCounterW(query, wide.as_ptr(), 0, &mut counter) != 0 {
                    PdhCloseQuery(query);
                    return None;
                }
            }
            Some(Self {
                query,
                counter,
                primed: false,
                buf: Vec::new(),
            })
        }

        fn reset_prime(&mut self) {
            self.primed = false;
        }

        fn sample(&mut self) -> Option<f32> {
            // SAFETY: `self.query` and `self.counter` are valid handles owned by `Self`.
            unsafe {
                if PdhCollectQueryData(self.query) != 0 {
                    return None;
                }
                if !self.primed {
                    self.primed = true;
                    return Some(0.0);
                }
                let mut buf_size: u32 = 0;
                let mut item_count: u32 = 0;
                let status = PdhGetFormattedCounterArrayW(
                    self.counter,
                    PDH_FMT_DOUBLE,
                    &mut buf_size,
                    &mut item_count,
                    ptr::null_mut(),
                );
                if status == 0 && item_count == 0 {
                    return Some(0.0);
                }
                if status != PDH_MORE_DATA || buf_size == 0 {
                    return Some(0.0);
                }
                let elem_size = std::mem::size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>();
                let alloc_elems = (buf_size as usize).div_ceil(elem_size);
                if self.buf.len() < alloc_elems {
                    self.buf.resize(alloc_elems, std::mem::zeroed());
                }
                let status = PdhGetFormattedCounterArrayW(
                    self.counter,
                    PDH_FMT_DOUBLE,
                    &mut buf_size,
                    &mut item_count,
                    self.buf.as_mut_ptr(),
                );
                if status != 0 {
                    return Some(0.0);
                }
                let count = (item_count as usize).min(self.buf.len());
                let mut sum = 0.0_f64;
                for item in &self.buf[..count] {
                    let st = item.FmtValue.CStatus;
                    if st == PDH_CSTATUS_VALID_DATA || st == PDH_CSTATUS_NEW_DATA {
                        let v = item.FmtValue.Anonymous.doubleValue;
                        if v.is_finite() && v > 0.0 {
                            sum += v;
                        }
                    }
                }
                Some((sum as f32).clamp(0.0, 100.0))
            }
        }
    }

    impl Drop for PdhGpu {
        fn drop(&mut self) {
            // SAFETY: `self.query` was opened by `PdhOpenQueryW`.
            unsafe {
                PdhCloseQuery(self.query);
            }
        }
    }

    pub struct Sampler {
        cpus: f64,
        last_cpu_100ns: Option<u64>,
        last_instant: Option<Instant>,
        gpu: Option<PdhGpu>,
    }

    impl Sampler {
        pub fn new() -> Self {
            Self {
                cpus: logical_cpus(),
                last_cpu_100ns: None,
                last_instant: None,
                gpu: PdhGpu::new(),
            }
        }

        pub fn sample(&mut self, gpu_active: bool) -> AppUsage {
            let now = Instant::now();
            let cpu_100ns = read_process_cpu_100ns();
            let cpu_pct = match (self.last_cpu_100ns, self.last_instant, cpu_100ns) {
                (Some(prev_cpu), Some(prev_t), Some(curr_cpu)) => {
                    let dt = now.duration_since(prev_t).as_secs_f64();
                    if dt > 0.0 {
                        let delta_secs = curr_cpu.saturating_sub(prev_cpu) as f64 / 10_000_000.0;
                        ((delta_secs / (dt * self.cpus)) * 100.0).clamp(0.0, 100.0) as f32
                    } else {
                        0.0
                    }
                }
                _ => 0.0,
            };
            self.last_cpu_100ns = cpu_100ns;
            self.last_instant = Some(now);

            // SAFETY: a pseudo-handle that is always valid.
            let ram_bytes = unsafe { working_set(GetCurrentProcess()) }.unwrap_or(0);
            let gpu_pct = if gpu_active {
                self.gpu.as_mut().and_then(PdhGpu::sample)
            } else {
                if let Some(gpu) = self.gpu.as_mut() {
                    gpu.reset_prime();
                }
                self.gpu.as_ref().map(|_| 0.0)
            };

            AppUsage {
                cpu_pct,
                gpu_pct,
                ram_bytes,
            }
        }
    }

    fn filetime_to_u64(ft: FILETIME) -> u64 {
        ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64)
    }

    fn read_process_cpu_100ns() -> Option<u64> {
        // SAFETY: `GetCurrentProcess` returns a pseudo-handle; `GetProcessTimes` writes into stack FILETIME structs.
        unsafe {
            let handle: HANDLE = GetCurrentProcess();
            let mut creation: FILETIME = std::mem::zeroed();
            let mut exit: FILETIME = std::mem::zeroed();
            let mut kernel: FILETIME = std::mem::zeroed();
            let mut user: FILETIME = std::mem::zeroed();
            if GetProcessTimes(handle, &mut creation, &mut exit, &mut kernel, &mut user) != 0 {
                Some(filetime_to_u64(kernel).saturating_add(filetime_to_u64(user)))
            } else {
                None
            }
        }
    }

    pub fn memory_of(pid: u32) -> Option<u64> {
        // SAFETY: the handle is checked and closed.
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if handle == 0 {
                return None;
            }
            let bytes = working_set(handle);
            CloseHandle(handle);
            bytes
        }
    }

    /// # Safety
    /// `handle` is an open process handle with query access.
    unsafe fn working_set(handle: HANDLE) -> Option<u64> {
        // SAFETY: `PROCESS_MEMORY_COUNTERS_EX` is POD with `cb` initialized to its exact size.
        unsafe {
            let mut pmc: PROCESS_MEMORY_COUNTERS_EX = std::mem::zeroed();
            pmc.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
            let ok = K32GetProcessMemoryInfo(
                handle,
                (&mut pmc as *mut PROCESS_MEMORY_COUNTERS_EX).cast(),
                pmc.cb,
            );
            (ok != 0).then_some(pmc.WorkingSetSize as u64)
        }
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use super::{AppUsage, Instant, logical_cpus};

    pub struct Sampler {
        cpus: f64,
        page_size: u64,
        last_cpu_us: Option<u64>,
        last_gpu_ns: Option<u64>,
        last_instant: Option<Instant>,
    }

    impl Sampler {
        pub fn new() -> Self {
            // SAFETY: `sysconf(_SC_PAGESIZE)` is thread-safe and has no preconditions.
            let page_size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) }.max(4096) as u64;
            Self {
                cpus: logical_cpus(),
                page_size,
                last_cpu_us: None,
                last_gpu_ns: None,
                last_instant: None,
            }
        }

        pub fn sample(&mut self, gpu_active: bool) -> AppUsage {
            let now = Instant::now();
            let cpu_us = read_rusage_cpu_us();
            let gpu_ns = if gpu_active {
                read_drm_fdinfo_ns()
            } else {
                self.last_gpu_ns
            };
            let dt = self
                .last_instant
                .map(|prev| now.duration_since(prev).as_secs_f64())
                .unwrap_or(0.0);

            let cpu_pct = match (self.last_cpu_us, cpu_us) {
                (Some(prev), Some(curr)) if dt > 0.0 => {
                    let delta_secs = curr.saturating_sub(prev) as f64 / 1_000_000.0;
                    ((delta_secs / (dt * self.cpus)) * 100.0).clamp(0.0, 100.0) as f32
                }
                _ => 0.0,
            };

            let gpu_pct = match (self.last_gpu_ns, gpu_ns) {
                (Some(prev), Some(curr)) if dt > 0.0 => {
                    let delta_secs = curr.saturating_sub(prev) as f64 / 1_000_000_000.0;
                    Some(((delta_secs / dt) * 100.0).clamp(0.0, 100.0) as f32)
                }
                (None, Some(_)) => Some(0.0),
                _ => None,
            };

            self.last_cpu_us = cpu_us;
            self.last_gpu_ns = gpu_ns;
            self.last_instant = Some(now);

            AppUsage {
                cpu_pct,
                gpu_pct,
                ram_bytes: read_statm_rss_bytes("self", self.page_size).unwrap_or(0),
            }
        }
    }

    fn read_rusage_cpu_us() -> Option<u64> {
        // SAFETY: `libc::rusage` is POD and initialized to zero before `getrusage`.
        unsafe {
            let mut ru: libc::rusage = std::mem::zeroed();
            if libc::getrusage(libc::RUSAGE_SELF, &mut ru) == 0 {
                let user = (ru.ru_utime.tv_sec as u64)
                    .saturating_mul(1_000_000)
                    .saturating_add(ru.ru_utime.tv_usec as u64);
                let sys = (ru.ru_stime.tv_sec as u64)
                    .saturating_mul(1_000_000)
                    .saturating_add(ru.ru_stime.tv_usec as u64);
                Some(user.saturating_add(sys))
            } else {
                None
            }
        }
    }

    pub fn memory_of(pid: u32) -> Option<u64> {
        // SAFETY: a plain query without pointers.
        let page_size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
        read_statm_rss_bytes(&pid.to_string(), u64::try_from(page_size).ok()?)
    }

    fn read_statm_rss_bytes(process: &str, page_size: u64) -> Option<u64> {
        let text = std::fs::read_to_string(format!("/proc/{process}/statm")).ok()?;
        let pages: u64 = text.split_whitespace().nth(1)?.parse().ok()?;
        Some(pages.saturating_mul(page_size))
    }

    /// Reads per-process DRM GPU engine nanoseconds from `/proc/self/fdinfo/*`
    /// (supported by amdgpu, i915, xe, nouveau, msm on Linux 5.19+).
    fn read_drm_fdinfo_ns() -> Option<u64> {
        let entries = std::fs::read_dir("/proc/self/fdinfo").ok()?;
        let mut total_ns: u64 = 0;
        let mut found = false;
        let mut seen_clients = Vec::new();
        for entry in entries.flatten() {
            let Ok(text) = std::fs::read_to_string(entry.path()) else {
                continue;
            };
            if !text.contains("drm-engine-") {
                continue;
            }
            // Deduplicate shared DRM client IDs across duplicated fds.
            if let Some(client_id) = text
                .lines()
                .find_map(|l| l.strip_prefix("drm-client-id:"))
                .map(str::trim)
            {
                if seen_clients.iter().any(|c: &String| c == client_id) {
                    continue;
                }
                seen_clients.push(client_id.to_owned());
            }
            for line in text.lines() {
                if let Some(rest) = line.strip_prefix("drm-engine-")
                    && let Some((_, val)) = rest.split_once(':')
                {
                    let val = val.trim();
                    if let Some(ns_str) = val.strip_suffix(" ns")
                        && let Ok(ns) = ns_str.trim().parse::<u64>()
                    {
                        total_ns = total_ns.saturating_add(ns);
                        found = true;
                    }
                }
            }
        }
        found.then_some(total_ns)
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use super::{AppUsage, Instant, logical_cpus};

    pub struct Sampler {
        cpus: f64,
        last_cpu_us: Option<u64>,
        last_instant: Option<Instant>,
    }

    impl Sampler {
        pub fn new() -> Self {
            Self {
                cpus: logical_cpus(),
                last_cpu_us: None,
                last_instant: None,
            }
        }

        pub fn sample(&mut self, _gpu_active: bool) -> AppUsage {
            let now = Instant::now();
            let (cpu_us, max_rss) = read_rusage();
            let cpu_pct = match (self.last_cpu_us, self.last_instant, cpu_us) {
                (Some(prev_cpu), Some(prev_t), Some(curr_cpu)) => {
                    let dt = now.duration_since(prev_t).as_secs_f64();
                    if dt > 0.0 {
                        let delta_secs = curr_cpu.saturating_sub(prev_cpu) as f64 / 1_000_000.0;
                        ((delta_secs / (dt * self.cpus)) * 100.0).clamp(0.0, 100.0) as f32
                    } else {
                        0.0
                    }
                }
                _ => 0.0,
            };
            self.last_cpu_us = cpu_us;
            self.last_instant = Some(now);

            AppUsage {
                cpu_pct,
                gpu_pct: None,
                ram_bytes: read_mach_rss_bytes().unwrap_or(max_rss),
            }
        }
    }

    fn read_rusage() -> (Option<u64>, u64) {
        // SAFETY: `libc::rusage` is POD and zero-initialized.
        unsafe {
            let mut ru: libc::rusage = std::mem::zeroed();
            if libc::getrusage(libc::RUSAGE_SELF, &mut ru) == 0 {
                let user = (ru.ru_utime.tv_sec as u64)
                    .saturating_mul(1_000_000)
                    .saturating_add(ru.ru_utime.tv_usec as u64);
                let sys = (ru.ru_stime.tv_sec as u64)
                    .saturating_mul(1_000_000)
                    .saturating_add(ru.ru_stime.tv_usec as u64);
                // On macOS `ru_maxrss` is in bytes.
                (Some(user.saturating_add(sys)), ru.ru_maxrss.max(0) as u64)
            } else {
                (None, 0)
            }
        }
    }

    pub fn memory_of(pid: u32) -> Option<u64> {
        let pid = libc::c_int::try_from(pid).ok()?;
        let size = std::mem::size_of::<libc::proc_taskinfo>() as libc::c_int;
        // SAFETY: `proc_taskinfo` is POD, and the call writes at most `size`
        // bytes into it.
        unsafe {
            let mut info: libc::proc_taskinfo = std::mem::zeroed();
            let out = (&mut info as *mut libc::proc_taskinfo).cast();
            let read = libc::proc_pidinfo(pid, libc::PROC_PIDTASKINFO, 0, out, size);
            (read == size).then_some(info.pti_resident_size)
        }
    }

    fn read_mach_rss_bytes() -> Option<u64> {
        #[repr(C)]
        struct MachTaskBasicInfo {
            virtual_size: u64,
            resident_size: u64,
            resident_size_max: u64,
            user_time: [u32; 2],
            system_time: [u32; 2],
            policy: i32,
            suspend_count: i32,
        }
        const MACH_TASK_BASIC_INFO: u32 = 20;
        // SAFETY: standard Mach `task_info` call on `mach_task_self()`.
        unsafe {
            let mut info: MachTaskBasicInfo = std::mem::zeroed();
            let mut count =
                (std::mem::size_of::<MachTaskBasicInfo>() / std::mem::size_of::<u32>()) as u32;
            // `libc` deprecates `mach_task_self` in favour of the `mach2`
            // crate; one call is not worth a new dependency.
            #[allow(deprecated)]
            let task = libc::mach_task_self();
            let kr = libc::task_info(
                task,
                MACH_TASK_BASIC_INFO,
                (&mut info as *mut MachTaskBasicInfo).cast(),
                &mut count,
            );
            if kr == libc::KERN_SUCCESS {
                Some(info.resident_size)
            } else {
                None
            }
        }
    }
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
mod platform {
    use super::AppUsage;

    pub fn memory_of(_pid: u32) -> Option<u64> {
        None
    }

    pub struct Sampler;

    impl Sampler {
        pub fn new() -> Self {
            Self
        }

        pub fn sample(&mut self, _gpu_active: bool) -> AppUsage {
            AppUsage::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_pct_rules() {
        assert_eq!(format_pct(0.0), "0.0%");
        assert_eq!(format_pct(1.24), "1.2%");
        assert_eq!(format_pct(9.9), "9.9%");
        assert_eq!(format_pct(10.0), "10%");
        assert_eq!(format_pct(142.0), "100%");
        assert_eq!(format_pct(-5.0), "0.0%");
    }

    #[test]
    fn format_bytes_rules() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(42 * 1024), "42 KB");
        assert_eq!(format_bytes(64 * 1024 * 1024), "64 MB");
        assert_eq!(format_bytes(1536 * 1024 * 1024), "1.5 GB");
    }

    #[test]
    fn at_rest_only_a_real_change_is_posted_and_not_often() {
        let (t0, mb) = (Instant::now(), 1024 * 1024_u64);
        let usage = |cpu_pct, gpu, ram| AppUsage {
            cpu_pct,
            gpu_pct: Some(gpu),
            ram_bytes: ram * mb,
        };
        let last = usage(0.5, 0.0, 200);
        let posts = || Posts { last, at: t0 };
        let later = t0 + Duration::from_secs(60);
        for small in [usage(1.4, 0.9, 204), usage(0.0, 0.0, 196)] {
            assert!(!posts().take(small, true, later));
            // Something else is drawn: it follows along.
            assert!(posts().take(small, false, t0));
        }
        for big in [
            usage(1.5, 0.0, 200),
            usage(0.5, 1.0, 200),
            usage(0.5, 0.0, 205),
        ] {
            let mut posts = posts();
            assert!(!posts.take(big, true, t0 + REST_INTERVAL - SAMPLE_INTERVAL));
            assert!(posts.take(big, true, t0 + REST_INTERVAL));
            // The next one waits again.
            assert!(!posts.take(last, true, t0 + REST_INTERVAL + SAMPLE_INTERVAL));
            assert!(posts.take(last, true, t0 + REST_INTERVAL * 2));
        }
    }

    #[test]
    fn the_frames_of_the_meter_are_not_activity() {
        let monitor = UsageMonitor::new();
        monitor.note_frame(true);
        assert_eq!(monitor.frames.read(), (1, 0));
        monitor.note_frame(false);
        assert_eq!(monitor.frames.read(), (2, 1));
    }

    #[test]
    fn sampler_reports_nonzero_ram() {
        let mut s = platform::Sampler::new();
        let snap = s.sample(true);
        assert!(snap.ram_bytes > 0, "expected non-zero process RAM");
        assert!((0.0..=100.0).contains(&snap.cpu_pct));
    }
}
