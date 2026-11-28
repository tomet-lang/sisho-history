//! Pure UTC and relative timestamp formatting without external date-time dependencies.

use std::time::{SystemTime, UNIX_EPOCH};

/// Returns the current Unix timestamp in seconds, or `0` if the system clock
/// is before the Unix epoch.
pub fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Formats `timestamp` relative to `now` in friendly note-taker language
/// (for example `"just now"`, `"5m ago"`, `"3h ago"`, `"yesterday"`, `"4d ago"`).
pub fn format_relative_time(timestamp: i64, now: i64) -> String {
    let delta = now.saturating_sub(timestamp);
    if delta < 60 {
        "just now".to_owned()
    } else if delta < 3_600 {
        format!("{}m ago", delta / 60)
    } else if delta < 86_400 {
        format!("{}h ago", delta / 3_600)
    } else if delta < 2 * 86_400 {
        "yesterday".to_owned()
    } else if delta < 14 * 86_400 {
        format!("{}d ago", delta / 86_400)
    } else if delta < 60 * 86_400 {
        format!("{}w ago", delta / (7 * 86_400))
    } else if delta < 365 * 86_400 {
        format!("{}mo ago", delta / (30 * 86_400))
    } else {
        format!("{}y ago", delta / (365 * 86_400))
    }
}

/// Formats a Unix timestamp (seconds since 1970-01-01T00:00:00Z) as
/// `YYYY-MM-DD HH:MM UTC`.
///
/// Uses Howard Hinnant's civil-from-days algorithm so formatting is exact across
/// leap years and negative timestamps.
pub fn format_timestamp(unix_seconds: i64) -> String {
    let days = unix_seconds.div_euclid(86_400);
    let secs_of_day = unix_seconds.rem_euclid(86_400);
    let hour = secs_of_day / 3_600;
    let minute = (secs_of_day % 3_600) / 60;

    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02} UTC")
}

/// Converts days since the Unix epoch (1970-01-01) to `(year, month, day)`.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);
    (year, m as u32, d as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_known_utc_timestamps() {
        assert_eq!(format_timestamp(0), "1970-01-01 00:00 UTC");
        assert_eq!(format_timestamp(1_700_000_000), "2023-11-14 22:13 UTC");
        // Leap day: 2024-02-29 12:34 UTC
        assert_eq!(format_timestamp(1_709_210_040), "2024-02-29 12:34 UTC");
        // Pre-epoch: 1969-12-31 23:59 UTC
        assert_eq!(format_timestamp(-60), "1969-12-31 23:59 UTC");
    }

    #[test]
    fn formats_relative_times_across_ranges() {
        let now = 1_700_000_000;
        assert_eq!(format_relative_time(now + 10, now), "just now");
        assert_eq!(format_relative_time(now - 30, now), "just now");
        assert_eq!(format_relative_time(now - 5 * 60, now), "5m ago");
        assert_eq!(format_relative_time(now - 3 * 3_600, now), "3h ago");
        assert_eq!(format_relative_time(now - 30 * 3_600, now), "yesterday");
        assert_eq!(format_relative_time(now - 4 * 86_400, now), "4d ago");
        assert_eq!(format_relative_time(now - 21 * 86_400, now), "3w ago");
        assert_eq!(format_relative_time(now - 90 * 86_400, now), "3mo ago");
        assert_eq!(format_relative_time(now - 400 * 86_400, now), "1y ago");
    }
}
