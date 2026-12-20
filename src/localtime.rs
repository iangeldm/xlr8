//! Local time without extra dependencies (SPEC 09).
//!
//! Only the UTC offset is needed (to group usage statistics by local day), so
//! it comes straight from the OS: `localtime_r` + `tm_gmtoff` on Unix,
//! `GetTimeZoneInformation` + `SystemTimeToTzSpecificLocalTime` on Windows.
//! Any failure falls back to UTC with a warning.

use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// How long [`cached_offset_secs`] reuses an offset before asking the OS
/// again (catches daylight saving changes within a minute).
const OFFSET_CACHE: Duration = Duration::from_secs(60);

/// Last offset read for [`cached_offset_secs`] and when.
static OFFSET: Mutex<Option<(Instant, i32)>> = Mutex::new(None);

/// The local UTC offset now, read from the OS at most once a minute, for
/// per-frame use (block header times, SPEC 12).
pub fn cached_offset_secs() -> i32 {
    let now = Instant::now();
    let mut cached = OFFSET
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    match *cached {
        Some((at, offset)) if now.saturating_duration_since(at) < OFFSET_CACHE => offset,
        _ => {
            let offset = local_offset_secs(SystemTime::now());
            *cached = Some((now, offset));
            offset
        }
    }
}

/// Wall clock time of `unix_secs` shifted by `offset_secs`, as `HH:MM:SS`.
pub fn time_string(unix_secs: i64, offset_secs: i32) -> String {
    let secs = (unix_secs + i64::from(offset_secs)).rem_euclid(86_400);
    format!(
        "{:02}:{:02}:{:02}",
        secs / 3_600,
        (secs % 3_600) / 60,
        secs % 60
    )
}

/// Local wall clock time of `at` (with the offset `offset_secs`) as
/// `HH:MM:SS`.
pub fn local_time_string(at: SystemTime, offset_secs: i32) -> String {
    time_string(unix_secs(at), offset_secs)
}

/// Seconds east of UTC of the local time zone at `at` (daylight saving time
/// included). `0` (UTC) when the OS cannot tell.
pub fn local_offset_secs(at: SystemTime) -> i32 {
    match os_offset(unix_secs(at)) {
        Some(offset) => offset,
        None => {
            log::warn!("localtime: cannot read the local time zone; using UTC");
            0
        }
    }
}

/// Local calendar date of `at` as `YYYY-MM-DD`.
pub fn local_date(at: SystemTime) -> String {
    date_string(unix_secs(at), local_offset_secs(at))
}

/// Calendar date of `unix_secs` shifted by `offset_secs`, as `YYYY-MM-DD`.
pub fn date_string(unix_secs: i64, offset_secs: i32) -> String {
    let days = (unix_secs + i64::from(offset_secs)).div_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    format!("{y:04}-{m:02}-{d:02}")
}

/// Signed seconds since the Unix epoch.
fn unix_secs(at: SystemTime) -> i64 {
    match at.duration_since(UNIX_EPOCH) {
        Ok(d) => i64::try_from(d.as_secs()).unwrap_or(i64::MAX),
        Err(e) => -i64::try_from(e.duration().as_secs()).unwrap_or(i64::MAX),
    }
}

/// Days since 1970-01-01 → (year, month, day). Howard Hinnant's algorithm.
pub fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

/// (year, month, day) → days since 1970-01-01. Inverse of [`civil_from_days`].
#[cfg(any(windows, test))]
pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let m = i64::from(m);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

#[cfg(unix)]
fn os_offset(secs: i64) -> Option<i32> {
    let t = libc::time_t::try_from(secs).ok()?;
    // SAFETY: `tm` is plain data, fully written by `localtime_r` on success;
    // both pointers are valid for the duration of the call.
    unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&t, &mut tm).is_null() {
            return None;
        }
        i32::try_from(tm.tm_gmtoff).ok()
    }
}

#[cfg(windows)]
fn os_offset(secs: i64) -> Option<i32> {
    use windows_sys::Win32::Foundation::SYSTEMTIME;
    use windows_sys::Win32::System::Time::{
        GetTimeZoneInformation, SystemTimeToTzSpecificLocalTime, TIME_ZONE_ID_INVALID,
        TIME_ZONE_INFORMATION,
    };

    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    let utc = SYSTEMTIME {
        wYear: u16::try_from(y).ok()?,
        wMonth: m as u16,
        wDayOfWeek: 0,
        wDay: d as u16,
        wHour: (rem / 3600) as u16,
        wMinute: (rem % 3600 / 60) as u16,
        wSecond: (rem % 60) as u16,
        wMilliseconds: 0,
    };
    // SAFETY: both structs are plain data; the API fills `tzi` and `local`
    // and only reads `utc`. Every pointer outlives the calls.
    let local = unsafe {
        let mut tzi: TIME_ZONE_INFORMATION = std::mem::zeroed();
        if GetTimeZoneInformation(&mut tzi) == TIME_ZONE_ID_INVALID {
            return None;
        }
        let mut local: SYSTEMTIME = std::mem::zeroed();
        if SystemTimeToTzSpecificLocalTime(&tzi, &utc, &mut local) == 0 {
            return None;
        }
        local
    };
    let local_secs = days_from_civil(
        i64::from(local.wYear),
        u32::from(local.wMonth),
        u32::from(local.wDay),
    ) * 86_400
        + i64::from(local.wHour) * 3600
        + i64::from(local.wMinute) * 60
        + i64::from(local.wSecond);
    i32::try_from(local_secs - (days * 86_400 + rem)).ok()
}

#[cfg(not(any(unix, windows)))]
fn os_offset(_secs: i64) -> Option<i32> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn time_string_applies_the_offset_and_wraps_midnight() {
        // 2026-12-02 14:05:09 UTC.
        let t = 1_796_220_309;
        assert_eq!(time_string(t, 0), "14:05:09");
        // UTC-5 (America/Bogota) and UTC+5:30 (Asia/Kolkata).
        assert_eq!(time_string(t, -5 * 3_600), "09:05:09");
        assert_eq!(time_string(t, 5 * 3_600 + 1_800), "19:35:09");
        // Crossing midnight both ways.
        assert_eq!(time_string(t, 10 * 3_600), "00:05:09");
        assert_eq!(time_string(t - 14 * 3_600, -3_600), "23:05:09");
        let at = UNIX_EPOCH + Duration::from_secs(t as u64);
        assert_eq!(local_time_string(at, -5 * 3_600), "09:05:09");
        // The cache returns the OS offset.
        assert_eq!(cached_offset_secs(), cached_offset_secs());
    }

    #[test]
    fn civil_round_trip() {
        for days in [-800_000, -1, 0, 1, 59, 365, 11_016, 20_000, 2_932_896] {
            let (y, m, d) = civil_from_days(days);
            assert_eq!(days_from_civil(y, m, d), days, "{y}-{m}-{d}");
        }
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(-1), (1969, 12, 31));
        // 2000-02-29 (leap day of a 400-year leap century).
        assert_eq!(civil_from_days(11_016), (2000, 2, 29));
    }

    #[test]
    fn date_string_applies_offset() {
        // 2025-12-01T00:00:00Z
        let t = 1_764_547_200;
        assert_eq!(date_string(t, 0), "2025-12-01");
        // One second before midnight UTC, still 2025-11-30 in UTC…
        assert_eq!(date_string(t - 1, 0), "2025-11-30");
        // …but already 2025-12-01 at UTC+01:00.
        assert_eq!(date_string(t - 1, 3600), "2025-12-01");
        // UTC-05:00 moves midnight UTC back to the previous day.
        assert_eq!(date_string(t, -5 * 3600), "2025-11-30");
        assert_eq!(date_string(0, 0), "1970-01-01");
        assert_eq!(date_string(-1, 0), "1969-12-31");
    }

    #[test]
    fn local_offset_is_plausible() {
        let now = SystemTime::now();
        let offset = local_offset_secs(now);
        // Real zones span UTC-12:00..=UTC+14:00.
        assert!((-12 * 3600..=14 * 3600).contains(&offset), "{offset}");
        // Every real offset is a multiple of 15 minutes.
        assert_eq!(offset % 900, 0, "{offset}");
        let date = local_date(now);
        assert_eq!(date.len(), 10, "{date}");
        assert_eq!(date, date_string(unix_secs(now), offset));
    }

    #[test]
    fn unix_secs_handles_pre_epoch() {
        assert_eq!(unix_secs(UNIX_EPOCH), 0);
        assert_eq!(unix_secs(UNIX_EPOCH + Duration::from_secs(90)), 90);
        assert_eq!(unix_secs(UNIX_EPOCH - Duration::from_secs(90)), -90);
    }
}
