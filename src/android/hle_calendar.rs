//! Civil-date math for the `java.util.Calendar` / `java.util.Date`
//! HLE model (fork milestone 16), in UTC. Howard Hinnant's
//! days-from-civil algorithms; no time zones are modelled (the
//! runtime answers UTC everywhere), which keeps Diary/Editor-
//! style date displays and arithmetic working without a tz
//! database.

pub const DAY_MS: i64 = 86_400_000;

/// Current wall-clock time as epoch milliseconds.
/// Wall-clock milliseconds since the Unix epoch, on every
/// target this crate builds for (fork milestone 20):
/// `std::time::SystemTime::now()` *panics* on
/// wasm32-unknown-unknown — std has no OS clock there — so
/// wasm reads `Date.now()` through js_sys instead. Every
/// wall-clock read in the crate routes through here (and
/// `now_nanos`); a direct `SystemTime::now()` anywhere else
/// is a latent wasm trap (uhabits' launch died on exactly
/// that, at its first clock read).
pub fn now_millis() -> i64 {
    #[cfg(target_arch = "wasm32")]
    {
        js_sys::Date::now() as i64
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0)
    }
}

/// Wall-clock nanoseconds (fork milestone 20): millisecond
/// precision on wasm — `Date.now()` has no finer grain —
/// which is fine, because every caller uses this only as a
/// random seed.
pub fn now_nanos() -> u64 {
    #[cfg(target_arch = "wasm32")]
    {
        (js_sys::Date::now() as u64).wrapping_mul(1_000_000)
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0)
    }
}

/// Days since 1970-01-01 for a proleptic Gregorian date
/// (`m` 1-based).
pub fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y_adj = if m <= 2 { y - 1 } else { y };
    let era = if y_adj >= 0 { y_adj } else { y_adj - 399 } / 400;
    let yoe = y_adj - era * 400; // [0, 399]
    let mp = (m + 9) % 12; // [0, 11], March = 0
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// (year, month 1-based, day) for days since 1970-01-01.
pub fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097; // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153; // [0, 11], March = 0
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

pub fn is_leap(y: i64) -> bool {
    (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
}

pub fn days_in_month(y: i64, m: i64) -> i64 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap(y) {
                29
            } else {
                28
            }
        }
        _ => 30,
    }
}

/// Broken-down UTC parts of an instant.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Parts {
    pub year: i64,
    /// 0-based month (Calendar's MONTH field).
    pub month0: i64,
    pub day: i64,
    pub hour: i64, // 0–23
    pub minute: i64,
    pub second: i64,
    pub millis: i64,
    /// Calendar DAY_OF_WEEK: 1 = Sunday … 7 = Saturday.
    pub day_of_week: i64,
    /// 1-based day within the year.
    pub day_of_year: i64,
}

pub fn parts_from_millis(ms: i64) -> Parts {
    let days = ms.div_euclid(DAY_MS);
    let rem = ms.rem_euclid(DAY_MS);
    let (year, month, day) = civil_from_days(days);
    // 1970-01-01 was a Thursday (Calendar value 5).
    let day_of_week = (days + 4).rem_euclid(7) + 1;
    let day_of_year = days - days_from_civil(year, 1, 1) + 1;
    Parts {
        year,
        month0: month - 1,
        day,
        hour: rem / 3_600_000,
        minute: (rem % 3_600_000) / 60_000,
        second: (rem % 60_000) / 1_000,
        millis: rem % 1_000,
        day_of_week,
        day_of_year,
    }
}

pub fn millis_from_parts(p: &Parts) -> i64 {
    // Normalise an out-of-range month by carrying into the year.
    let total_months = p.year * 12 + p.month0;
    let y = total_months.div_euclid(12);
    let m0 = total_months.rem_euclid(12);
    let days = days_from_civil(y, m0 + 1, 1) + (p.day - 1);
    days * DAY_MS
        + p.hour * 3_600_000
        + p.minute * 60_000
        + p.second * 1_000
        + p.millis
}

pub const MONTH_SHORT: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
pub const MONTH_LONG: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
pub const DAY_SHORT: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
pub const DAY_LONG: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];

/// `Date.toString()` shape: `Thu Jan 01 00:00:00 UTC 1970`.
pub fn format_date(ms: i64) -> String {
    let p = parts_from_millis(ms);
    format!(
        "{} {} {:02} {:02}:{:02}:{:02} UTC {}",
        DAY_SHORT[(p.day_of_week - 1) as usize],
        MONTH_SHORT[p.month0 as usize],
        p.day,
        p.hour,
        p.minute,
        p.second,
        p.year
    )
}

/// A small `SimpleDateFormat` pattern subset (fork milestone
/// 16): the common letter runs (`yyyy`, `yy`, `MMMM`, `MMM`,
/// `MM`, `M`, `dd`, `d`, `EEEE`, `EEE`, `E`, `HH`, `H`, `hh`,
/// `h`, `mm`, `ss`, `SSS`, `a`, `Z`, `z`), quoted literals and
/// literal characters. Unknown letters pass through verbatim.
pub fn format_pattern(ms: i64, pattern: &str) -> String {
    let p = parts_from_millis(ms);
    let chars: Vec<char> = pattern.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\'' {
            if i + 1 < chars.len() && chars[i + 1] == '\'' {
                out.push('\'');
                i += 2;
                continue;
            }
            i += 1;
            while i < chars.len() && chars[i] != '\'' {
                out.push(chars[i]);
                i += 1;
            }
            i += 1; // closing quote
            continue;
        }
        if !c.is_ascii_alphabetic() {
            out.push(c);
            i += 1;
            continue;
        }
        let mut j = i;
        while j < chars.len() && chars[j] == c {
            j += 1;
        }
        let n = j - i;
        let hour12 = {
            let h = p.hour % 12;
            if h == 0 {
                12
            } else {
                h
            }
        };
        match c {
            'y' => {
                if n == 2 {
                    out.push_str(&format!("{:02}", p.year.rem_euclid(100)));
                } else {
                    out.push_str(&format!("{:0width$}", p.year, width = n.max(4)));
                }
            }
            'M' => {
                if n >= 4 {
                    out.push_str(MONTH_LONG[p.month0 as usize]);
                } else if n == 3 {
                    out.push_str(MONTH_SHORT[p.month0 as usize]);
                } else if n == 2 {
                    out.push_str(&format!("{:02}", p.month0 + 1));
                } else {
                    out.push_str(&(p.month0 + 1).to_string());
                }
            }
            'd' => out.push_str(&format!("{:0width$}", p.day, width = n)),
            'E' => {
                if n >= 4 {
                    out.push_str(DAY_LONG[(p.day_of_week - 1) as usize]);
                } else {
                    out.push_str(DAY_SHORT[(p.day_of_week - 1) as usize]);
                }
            }
            'H' => out.push_str(&format!("{:0width$}", p.hour, width = n)),
            'h' => out.push_str(&format!("{:0width$}", hour12, width = n)),
            'm' => out.push_str(&format!("{:0width$}", p.minute, width = n)),
            's' => out.push_str(&format!("{:0width$}", p.second, width = n)),
            'S' => out.push_str(&format!("{:0width$}", p.millis, width = n)),
            'a' => out.push_str(if p.hour < 12 { "AM" } else { "PM" }),
            'D' => out.push_str(&format!("{:0width$}", p.day_of_year, width = n)),
            'Z' | 'z' => out.push_str(if c == 'Z' { "+0000" } else { "UTC" }),
            _ => {
                for _ in 0..n {
                    out.push(c);
                }
            }
        }
        i = j;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn epoch_parts() {
        let p = parts_from_millis(0);
        assert_eq!(
            (p.year, p.month0, p.day, p.day_of_week, p.day_of_year),
            (1970, 0, 1, 5, 1)
        );
        assert_eq!(format_date(0), "Thu Jan 01 00:00:00 UTC 1970");
    }

    #[test]
    fn roundtrip_2026() {
        // 2026-12-08 12:00:00 UTC (a Tuesday).
        let ms = days_from_civil(2026, 12, 8) * DAY_MS + 12 * 3_600_000;
        let p = parts_from_millis(ms);
        assert_eq!(
            (p.year, p.month0, p.day, p.hour, p.day_of_week),
            (2026, 11, 8, 12, 3)
        );
        assert_eq!(millis_from_parts(&p), ms);
        assert_eq!(
            format_pattern(ms, "yyyy-MM-dd EEEE"),
            "2026-12-08 Tuesday"
        );
        assert_eq!(format_pattern(ms, "d MMM yy"), "8 Dec 26");
    }

    #[test]
    fn leap_years() {
        assert!(is_leap(2000));
        assert!(!is_leap(1900));
        assert!(is_leap(2024));
        assert_eq!(days_in_month(2024, 2), 29);
        assert_eq!(days_in_month(2026, 2), 28);
    }
}
