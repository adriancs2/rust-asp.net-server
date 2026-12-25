use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// .NET DateTime ticks: 100-nanosecond intervals since 0001-01-01T00:00:00Z.
pub const UNIX_EPOCH_TICKS: i64 = 621_355_968_000_000_000;
pub const TICKS_PER_SEC: i64 = 10_000_000;

pub fn now_utc_ticks() -> i64 {
    system_time_to_ticks(SystemTime::now())
}

pub fn system_time_to_ticks(t: SystemTime) -> i64 {
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => UNIX_EPOCH_TICKS + (d.as_secs() as i64) * TICKS_PER_SEC + (d.subsec_nanos() as i64) / 100,
        Err(e) => {
            let d = e.duration();
            UNIX_EPOCH_TICKS - (d.as_secs() as i64) * TICKS_PER_SEC - (d.subsec_nanos() as i64) / 100
        }
    }
}

pub fn ticks_to_system_time(ticks: i64) -> SystemTime {
    let diff = ticks - UNIX_EPOCH_TICKS;
    if diff >= 0 {
        let secs = (diff / TICKS_PER_SEC) as u64;
        let nanos = ((diff % TICKS_PER_SEC) * 100) as u32;
        UNIX_EPOCH + Duration::new(secs, nanos)
    } else {
        UNIX_EPOCH
    }
}

/// Converts .NET ticks to (year, month, day, hour, minute, second).
pub fn ticks_to_ymdhms(ticks: i64) -> (i64, u32, u32, u32, u32, u32) {
    let unix_secs = (ticks - UNIX_EPOCH_TICKS).div_euclid(TICKS_PER_SEC);
    let days = unix_secs.div_euclid(86_400);
    let rem = unix_secs.rem_euclid(86_400) as u32;
    let h = rem / 3600;
    let m = (rem % 3600) / 60;
    let s = rem % 60;

    // Howard Hinnant's civil_from_days
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let mo = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    let y = y + if mo <= 2 { 1 } else { 0 };
    (y, mo, d, h, m, s)
}

pub fn format_ticks_compact(ticks: i64) -> String {
    let (y, mo, d, h, m, s) = ticks_to_ymdhms(ticks);
    format!("{:04}{:02}{:02}{:02}{:02}{:02}", y.max(0), mo, d, h, m, s)
}

pub fn format_ticks_iso(ticks: i64) -> String {
    let (y, mo, d, h, m, s) = ticks_to_ymdhms(ticks);
    format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z", y.max(0), mo, d, h, m, s)
}

/// Parses ISO-8601 UTC string like "2026-12-22T08:00:00Z" into .NET ticks.
pub fn parse_iso_to_ticks(s: &str) -> Option<i64> {
    let s = s.trim();
    if s.len() < 19 {
        return None;
    }
    let y: i64 = s.get(0..4)?.parse().ok()?;
    let mo: i64 = s.get(5..7)?.parse().ok()?;
    let d: i64 = s.get(8..10)?.parse().ok()?;
    let h: i64 = s.get(11..13)?.parse().ok()?;
    let m: i64 = s.get(14..16)?.parse().ok()?;
    let sec: i64 = s.get(17..19)?.parse().ok()?;

    // Howard Hinnant's days_from_civil
    let y_adj = y - if mo <= 2 { 1 } else { 0 };
    let era = if y_adj >= 0 { y_adj } else { y_adj - 399 } / 400;
    let yoe = y_adj - era * 400;
    let doy = (153 * (mo + if mo > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let unix_secs = days * 86_400 + h * 3600 + m * 60 + sec;
    Some(UNIX_EPOCH_TICKS + unix_secs * TICKS_PER_SEC)
}
