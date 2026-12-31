//! Times are always stored as Unix seconds and only become local time when shown or typed.
use jiff::{civil::Date, tz::TimeZone, Timestamp, ToSpan, ZonedDateTime};
use std::time::{SystemTime, UNIX_EPOCH};

pub fn secs(t: SystemTime) -> i64 {
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs() as i64,
        Err(e) => -(e.duration().as_secs() as i64),
    }
}

pub fn now() -> i64 {
    secs(SystemTime::now())
}

fn local(s: i64) -> Option<ZonedDateTime> {
    Some(Timestamp::from_second(s).ok()?.to_zoned_datetime(TimeZone::system()))
}

pub fn show(s: i64) -> String {
    match local(s) {
        Some(z) if s != 0 => z.strftime("%Y-%m-%d %H:%M").to_string(),
        _ => String::new(),
    }
}

pub fn date(s: i64) -> String {
    local(s).map(|z| z.strftime("%Y-%m-%d").to_string()).unwrap_or_default()
}

pub fn stamp() -> String {
    local(now()).map(|z| z.strftime("%Y%m%d-%H%M%S").to_string()).unwrap_or_default()
}

/// Midnight today, minus `days` days.
pub fn days_ago(days: i64) -> i64 {
    let today = ZonedDateTime::now().date();
    today.checked_sub(days.days()).ok().and_then(start_of).unwrap_or(0)
}

fn start_of(d: Date) -> Option<i64> {
    Some(d.to_zoned_datetime(TimeZone::system()).ok()?.timestamp().as_second())
}

/// Accepts 2026-12-31, 2026/12/31, 20261231. With `end` it returns the last second of that day.
pub fn parse_day(s: &str, end: bool) -> Option<i64> {
    let s = s.trim().replace(['/', '.'], "-");
    let parts: Vec<&str> = s.split('-').collect();
    let (y, m, d) = match parts.as_slice() {
        [y, m, d] => (y.parse().ok()?, m.parse().ok()?, d.parse().ok()?),
        [one] if one.len() == 8 && one.is_ascii() => {
            (one[..4].parse().ok()?, one[4..6].parse().ok()?, one[6..].parse().ok()?)
        }
        _ => return None,
    };
    let day = Date::new(y, m, d).ok()?;
    if end {
        Some(start_of(day.tomorrow().ok()?)? - 1)
    } else {
        start_of(day)
    }
}
