//! Convert Timestamp: an epoch in s, ms, µs or ns, or an ISO 8601 date.

use super::{OutputRow, row};
use crate::localtime::{civil_from_days, days_from_civil};

const DAY: i64 = 86_400;
/// The last second of year 9999.
const LAST: i64 = 253_402_300_799;

/// `at` as `(date and time, nanoseconds)` in UTC. `None` outside years
/// 1–9999.
fn civil(at: i64) -> Option<(i64, u32, u32, i64, i64, i64)> {
    if !(-62_135_596_800..=LAST).contains(&at) {
        return None;
    }
    let (year, month, day) = civil_from_days(at.div_euclid(DAY));
    let secs = at.rem_euclid(DAY);
    Some((year, month, day, secs / 3600, secs / 60 % 60, secs % 60))
}

/// `YYYY-MM-DD HH:MM:SS ±HH:MM` at `offset` seconds from UTC.
pub fn local(at: i64, offset: i32) -> Option<String> {
    let (y, mo, d, h, mi, s) = civil(at.checked_add(i64::from(offset))?)?;
    let sign = if offset < 0 { '-' } else { '+' };
    let minutes = offset.unsigned_abs() / 60;
    Some(format!(
        "{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}:{s:02} {sign}{:02}:{:02}",
        minutes / 60,
        minutes % 60
    ))
}

pub fn convert(
    text: &str,
    now: i64,
    offset: &dyn Fn(i64) -> i32,
) -> Result<Vec<OutputRow>, String> {
    let text = text.trim();
    let millis = if text.is_empty() {
        now.saturating_mul(1000)
    } else {
        epoch_millis(text)
            .or_else(|| iso_millis(text, offset))
            .ok_or("Not a timestamp or an ISO 8601 date")?
    };
    let at = millis.div_euclid(1000);
    let fraction = millis.rem_euclid(1000);
    let out_of_range = || "The date is out of range".to_owned();
    let (y, mo, d, h, mi, s) = civil(at).ok_or_else(out_of_range)?;
    let dot = if fraction == 0 {
        String::new()
    } else {
        format!(".{fraction:03}")
    };
    Ok(vec![
        row(
            "UTC",
            format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}{dot}Z"),
        ),
        row("Local", local(at, offset(at)).ok_or_else(out_of_range)?),
        row("Epoch (s)", at.to_string()),
        row("Epoch (ms)", millis.to_string()),
    ])
}

/// The unit is told by the number of digits.
fn epoch_millis(text: &str) -> Option<i64> {
    let digits = text.strip_prefix('-').unwrap_or(text);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let value: i64 = text.parse().ok()?;
    match digits.len() {
        ..=11 => value.checked_mul(1000),
        12..=14 => Some(value),
        15..=17 => Some(value.div_euclid(1000)),
        _ => Some(value.div_euclid(1_000_000)),
    }
}

/// `YYYY-MM-DD[(T| )HH:MM[:SS[.f]]][Z|±HH[:]MM]`; without a zone, local.
fn iso_millis(text: &str, offset: &dyn Fn(i64) -> i32) -> Option<i64> {
    let number = |text: &str, len: usize| -> Option<i64> {
        (text.len() == len && text.bytes().all(|b| b.is_ascii_digit()))
            .then(|| text.parse().ok())
            .flatten()
    };
    let date = text.get(..10)?;
    let (year, month, day) = (
        number(date.get(..4)?, 4)?,
        number(date.get(5..7)?, 2)?,
        number(date.get(8..)?, 2)?,
    );
    if &date[4..5] != "-" || &date[7..8] != "-" || !(1..=12).contains(&month) {
        return None;
    }
    let days = days_from_civil(year, month as u32, u32::try_from(day).ok()?);
    // Rejects a day the month does not have.
    if civil_from_days(days) != (year, month as u32, day as u32) {
        return None;
    }
    let mut rest = &text[10..];
    let mut secs = 0;
    let mut millis = 0;
    if let Some(time) = rest.strip_prefix(['T', 't', ' ']) {
        let hour = number(time.get(..2)?, 2)?;
        let minute = number(time.get(3..5)?, 2)?;
        if time.get(2..3)? != ":" || hour > 23 || minute > 59 {
            return None;
        }
        secs = hour * 3600 + minute * 60;
        rest = &time[5..];
        if let Some(after) = rest.strip_prefix(':') {
            let second = number(after.get(..2)?, 2)?;
            if second > 60 {
                return None;
            }
            secs += second;
            rest = &after[2..];
            if let Some(after) = rest.strip_prefix(['.', ',']) {
                let end = after
                    .find(|c: char| !c.is_ascii_digit())
                    .unwrap_or(after.len());
                if end == 0 {
                    return None;
                }
                let digits = format!("{:0<3}", &after[..end.min(3)]);
                millis = digits.parse().ok()?;
                rest = &after[end..];
            }
        }
    }
    let local = days * DAY + secs;
    let at = match rest {
        "Z" | "z" => local,
        "" => {
            // The offset of the moment it names, not of its UTC reading.
            let guess = local - i64::from(offset(local));
            local - i64::from(offset(guess))
        }
        zone => {
            let sign = match zone.as_bytes().first()? {
                b'+' => 1,
                b'-' => -1,
                _ => return None,
            };
            let zone = zone[1..].replace(':', "");
            let hours = number(zone.get(..2)?, 2)?;
            let minutes = match zone.get(2..)? {
                "" => 0,
                m => number(m, 2)?,
            };
            local - sign * (hours * 3600 + minutes * 60)
        }
    };
    Some(at * 1000 + millis)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn values(text: &str) -> Vec<String> {
        convert(text, 0, &|_| -18_000)
            .expect("time")
            .into_iter()
            .map(|r| r.value)
            .collect()
    }

    #[test]
    fn epochs_in_every_unit() {
        let expected = "2023-11-14T22:13:20Z";
        for text in [
            "1700000000",
            "1700000000000",
            "1700000000000000",
            "1700000000000000000",
        ] {
            assert_eq!(values(text)[0], expected, "{text}");
        }
        assert_eq!(values("1700000000")[1], "2023-11-14 17:13:20 -05:00");
        assert_eq!(values("-1")[0], "1969-12-31T23:59:59Z");
    }

    #[test]
    fn iso_dates() {
        assert_eq!(values("2023-11-14T22:13:20Z")[2], "1700000000");
        assert_eq!(values("2023-11-14 17:13:20")[2], "1700000000");
        assert_eq!(values("2023-11-14T23:13:20.5+01:00")[3], "1700000000500");
        assert_eq!(values("1970-01-02+0000")[2], "86400");
        for bad in [
            "2023-02-30",
            "yesterday",
            "2023-11-14T25:00",
            "99999999999999999999",
        ] {
            assert!(convert(bad, 0, &|_| 0).is_err(), "{bad}");
        }
    }

    #[test]
    fn empty_input_is_now() {
        assert_eq!(values("")[2], "0");
    }
}
