//! `local_time` property of the item definitions: ICU-style lettered date pattern (root
//! locale `""` by default), optional time zone, text redone at most once per second.
//!
//! Root locale (months `M01`…, days `Sun`…) and English (`en`, `en_US`) are written here; any other
//! locale, and the names of places (letters z v V), come from the system's date library
//! ([`zones`]), or fall back to English and to `GMT+1` where it has none.

use super::zones::{self, Family};
use super::{EvalEnv, SelectProp, TimeZone};

const MONTHS_EN: [&str; 12] =
    ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
const DAYS_EN: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];

/// Days since 1970 → (year, month 1..12, day 1..31).
pub(super) fn civil(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// (year, month, day) → days since 1970.
pub(super) fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = i64::from((m + 9) % 12);
    let doy = (153 * mp + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn pad(out: &mut String, v: i64, width: usize) {
    use std::fmt::Write;
    let _ = write!(out, "{v:0width$}");
}

/// Offset `+hh[mm]` / `+hh:mm` (`colon`), minutes omitted if zero and `short`, seconds if any.
fn offset(out: &mut String, off: i32, colon: bool, short: bool) {
    out.push(if off < 0 { '-' } else { '+' });
    let a = off.unsigned_abs();
    pad(out, i64::from(a / 3600), 2);
    if short && a.is_multiple_of(3600) {
        return;
    }
    for (part, wanted) in [(a % 3600 / 60, true), (a % 60, !a.is_multiple_of(60))] {
        if wanted {
            if colon {
                out.push(':');
            }
            pad(out, i64::from(part), 2);
        }
    }
}

/// `GMT+0`, `GMT+1`, `GMT+5:30` (short) or `GMT+01:00` (long).
fn gmt(out: &mut String, off: i32, long: bool) {
    out.push_str("GMT");
    if long {
        return offset(out, off, true, false);
    }
    out.push(if off < 0 { '-' } else { '+' });
    let a = off.unsigned_abs();
    pad(out, i64::from(a / 3600), 1);
    if a % 3600 / 60 != 0 {
        out.push(':');
        pad(out, i64::from(a % 3600 / 60), 2);
    }
}

/// Every letter outside apostrophes is one of a date (`l`, obsolete, writes nothing).
pub(super) fn valid(pattern: &str) -> bool {
    let mut quoted = false;
    pattern.chars().all(|c| {
        quoted ^= c == '\'';
        quoted || !c.is_ascii_alphabetic() || "GyYuUrQqMLlwWdDFgEecabBhHkKmsSAzZOvVXx".contains(c)
    })
}

/// Week of a period: number of the one that holds day `day` (from 1), `rank` days after the first
/// day of its week, when a week counts from its first day in the period (root locale and English).
fn week(day: i64, rank: i64) -> i64 {
    (day - 1 + (rank - day + 1).rem_euclid(7)) / 7 + 1
}

/// Text of the zone letters z v V, repeated `n` times.
fn zone_text(out: &mut String, (c, n): (char, usize), root: bool, ms: i64, zone: &TimeZone, off: i32) {
    if !matches!((c, n), ('z', _) | ('v', 1 | 4) | ('V', 1..=4)) {
        return out.push_str("null");
    }
    let id = match zone {
        TimeZone::Named(id) => Some(&**id),
        _ => None,
    };
    if let (Some(id), 'V', 2) = (id, c, n) {
        return out.push_str(id);
    }
    let family = match (id, zone) {
        (Some(id), _) => zones::family(id),
        (None, TimeZone::Fixed(_)) => Family::Hours(0),
        _ => Family::Place,
    };
    let long = n >= 4;
    if family == Family::Place {
        // The root locale abbreviates no place.
        let locale = if root { "" } else { "en_US" };
        let known = if root && c == 'z' { None } else { zones::text(&c.to_string().repeat(n), locale, id, ms) };
        return match (known, id) {
            (Some(t), _) => out.push_str(&t),
            (None, Some(id)) if (c, n) == ('V', 3) => {
                out.push_str(&id.rsplit('/').next().unwrap_or(id).replace('_', " "));
            }
            _ => gmt(out, off, long),
        };
    }
    match (c, n, family) {
        ('V', 1, Family::Utc) => out.push_str("utc"),
        ('V', 1, Family::Gmt) => out.push_str("gmt"),
        ('V', 1, Family::Hours(h)) if h != 0 => {
            out.push_str(if h < 0 { "utcw" } else { "utce" });
            pad(out, i64::from(h.abs()), 2);
        }
        ('V', 1, _) => out.push_str("unk"),
        ('V', 3, _) => out.push_str(if root { "Unknown" } else { "Unknown Location" }),
        ('z', 1..=3, Family::Utc) => out.push_str("UTC"),
        ('z', _, Family::Utc) if !root => out.push_str("Coordinated Universal Time"),
        ('z' | 'v', _, Family::Gmt) if !root => out.push_str(if long { "Greenwich Mean Time" } else { "GMT" }),
        _ => gmt(out, off, long || c == 'V'),
    }
}

/// Text of a pattern at instant `ms` (UTC) in `zone`, `off` seconds east of UTC at that instant.
pub(super) fn format(pattern: &str, locale: &str, ms: i64, zone: &TimeZone, off: i32, out: &mut String) {
    let root = locale.is_empty() || locale == "root";
    if !root && !matches!(locale, "en" | "en_US" | "en-US") {
        let mut fixed = String::new();
        let id = match zone {
            TimeZone::System => None,
            TimeZone::Named(id) => Some(&**id),
            TimeZone::Fixed(off) => {
                gmt(&mut fixed, *off, true);
                Some(&*fixed)
            }
        };
        if let Some(t) = zones::text(pattern, locale, id, ms) {
            return out.push_str(&t);
        }
    }
    let t = ms + i64::from(off) * 1000;
    let days = t.div_euclid(86_400_000);
    let in_day = t.rem_euclid(86_400_000);
    let (y, mo, d) = civil(days);
    let wd = (days + 4).rem_euclid(7) as usize; // 0 = Sunday
    let doy = days - days_from_civil(y, 1, 1) + 1;
    let (era, era_year) = (usize::from(y > 0), if y > 0 { y } else { 1 - y });
    // The week of 1 January is the first one of its year, even for the days before.
    let next_year = days_from_civil(y + 1, 1, 1) - days <= 6 - wd as i64;
    let (week_year, week_of_year) = if next_year { (y + 1, 1) } else { (y, week(doy, wd as i64)) };
    let (h, mi, s, milli) = (in_day / 3_600_000, in_day / 60_000 % 60, in_day / 1000 % 60, in_day % 1000);
    let month = |out: &mut String, n: usize| {
        let i = mo as usize - 1;
        match n {
            1 | 2 | 6.. => pad(out, i64::from(mo), n),
            5 if root => pad(out, i64::from(mo), 1),
            5 => out.push_str(&MONTHS_EN[i][..1]),
            _ if root => {
                out.push('M');
                pad(out, i64::from(mo), 2);
            }
            3 => out.push_str(&MONTHS_EN[i][..3]),
            _ => out.push_str(MONTHS_EN[i]),
        }
    };
    let day_name = |out: &mut String, n: usize| match n {
        5 => out.push_str(&DAYS_EN[wd][..1]),
        6 if !root => out.push_str(&DAYS_EN[wd][..2]),
        4 if !root => out.push_str(DAYS_EN[wd]),
        _ => out.push_str(&DAYS_EN[wd][..3]),
    };
    // Noon has its own name when the pattern shows nothing that differs from 12:00:00.
    let noon = h == 12 && (mi == 0 || !pattern.contains('m')) && (s == 0 || !pattern.contains('s'));
    let year = |out: &mut String, y: i64, n: usize| if n == 2 { pad(out, y.rem_euclid(100), 2) } else { pad(out, y, n) };
    let chars: Vec<char> = pattern.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\'' {
            if chars.get(i + 1) == Some(&'\'') {
                out.push('\'');
                i += 2;
                continue;
            }
            i += 1;
            while i < chars.len() {
                if chars[i] == '\'' {
                    if chars.get(i + 1) == Some(&'\'') {
                        out.push('\'');
                        i += 2;
                        continue;
                    }
                    break;
                }
                out.push(chars[i]);
                i += 1;
            }
            i += 1;
            continue;
        }
        if !c.is_ascii_alphabetic() {
            out.push(c);
            i += 1;
            continue;
        }
        let mut n = 1;
        while chars.get(i + n) == Some(&c) {
            n += 1;
        }
        i += n;
        match c {
            'G' if root => out.push_str(["BCE", "CE"][era]),
            'G' => match n {
                4 => out.push_str(["Before Christ", "Anno Domini"][era]),
                5 => out.push_str(["B", "A"][era]),
                _ => out.push_str(["BC", "AD"][era]),
            },
            // The year of a cycle does not exist here: it is written as the year of the era.
            'y' | 'U' => year(out, era_year, n),
            'Y' => year(out, week_year, n),
            'u' | 'r' => pad(out, y, n),
            'w' => pad(out, week_of_year, n),
            'W' => pad(out, week(i64::from(d), wd as i64), n),
            // Days since 1 January 4713 before our era.
            'g' => pad(out, days + 2_440_588, n),
            'Q' | 'q' => {
                let q = (mo - 1) / 3 + 1;
                match n {
                    1 | 2 => pad(out, i64::from(q), n),
                    5.. => pad(out, i64::from(q), 1),
                    3 => {
                        out.push('Q');
                        pad(out, i64::from(q), 1);
                    }
                    _ if root => {
                        out.push('Q');
                        pad(out, i64::from(q), 1);
                    }
                    _ => out.push_str(["1st quarter", "2nd quarter", "3rd quarter", "4th quarter"][q as usize - 1]),
                }
            }
            'M' | 'L' => month(out, n),
            'd' => pad(out, i64::from(d), n),
            'D' => pad(out, doy, n),
            'F' => pad(out, i64::from((d - 1) / 7 + 1), n),
            'E' => day_name(out, n),
            // Rank of the day in a week that starts on Sunday.
            'e' if n <= 2 => pad(out, wd as i64 + 1, n),
            'c' if n <= 2 => pad(out, wd as i64 + 1, 1),
            'e' | 'c' => day_name(out, n),
            'b' | 'B' if noon && !root => out.push_str(if n == 5 { "n" } else { "noon" }),
            'B' if !root => out.push_str(match h {
                0..12 => "in the morning",
                12..18 => "in the afternoon",
                18..21 => "in the evening",
                _ => "at night",
            }),
            'a' | 'b' if n == 5 && !root => out.push(if h < 12 { 'a' } else { 'p' }),
            'a' | 'b' | 'B' => out.push_str(if h < 12 { "AM" } else { "PM" }),
            'h' => pad(out, if h % 12 == 0 { 12 } else { h % 12 }, n),
            'H' => pad(out, h, n),
            'k' => pad(out, if h == 0 { 24 } else { h }, n),
            'K' => pad(out, h % 12, n),
            'm' => pad(out, mi, n),
            's' => pad(out, s, n),
            // Fraction of a second: first `n` digits of the milliseconds (zeros beyond).
            'S' => {
                let digits = format!("{milli:03}");
                for k in 0..n {
                    out.push(digits.as_bytes().get(k).map_or('0', |&b| b as char));
                }
            }
            'A' => pad(out, in_day, n),
            'z' | 'v' | 'V' => zone_text(out, (c, n), root, ms, zone, off),
            'O' if n == 1 || n == 4 => gmt(out, off, n == 4),
            'Z' => match n {
                1..=3 => offset(out, off, false, false),
                5 if off == 0 => out.push('Z'),
                5 => offset(out, off, true, false),
                _ => gmt(out, off, true),
            },
            // The game writes this word for a repetition that has no meaning.
            'O' => out.push_str("null"),
            'X' | 'x' if n > 5 => out.push_str("null"),
            'X' | 'x' => {
                if c == 'X' && off == 0 {
                    out.push('Z');
                } else {
                    match n {
                        1 => offset(out, off, false, true),
                        2 | 4 => offset(out, off, false, false),
                        _ => offset(out, off, true, false),
                    }
                }
            }
            _ => {}
        }
    }
}

/// Value of a `local_time` property passed to `f` (without copy); `None` without a clock.
pub(super) fn with_value<R>(p: &SelectProp, env: &dyn EvalEnv, f: impl FnOnce(Option<&str>) -> R) -> R {
    let SelectProp::LocalTime { pattern, locale, zone, cache } = p else { return f(None) };
    let Some(now) = env.now_ms() else { return f(None) };
    let mut c = cache.0.borrow_mut();
    // Pacing on the monotonic clock, text on the wall clock (like the game).
    let up = env.uptime_ms();
    if up > c.0 {
        let off = match zone {
            TimeZone::System => None,
            TimeZone::Fixed(s) => Some(*s),
            TimeZone::Named(id) => zones::offset_secs(id, now),
        };
        let off = off.unwrap_or_else(|| env.utc_offset_secs(now) as i32);
        c.1.clear();
        format(pattern, locale, now, zone, off, &mut c.1);
        c.0 = up.saturating_add(1000);
    }
    f(Some(&c.1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fmt(p: &str, locale: &str, ms: i64, off: i32) -> String {
        let mut s = String::new();
        format(p, locale, ms, &TimeZone::Fixed(off), off, &mut s);
        s
    }

    /// 2026-12-24 23:30:05.123 UTC (Thursday).
    const T: i64 = 1_798_155_005_123;

    #[test]
    fn numeric_patterns_and_time_zones() {
        assert_eq!(fmt("MM-dd", "", T, 0), "12-24");
        // One hour further east: already the 25th.
        assert_eq!(fmt("MM-dd", "", T, 3600), "12-25");
        assert_eq!(fmt("yyyy-MM-dd HH:mm:ss.SSS", "", T, 0), "2026-12-24 23:30:05.123");
        assert_eq!(fmt("yy D F h a k K S A", "", T, 0), "26 358 4 11 PM 23 11 1 84605123");
        assert_eq!(fmt("'the' dd '''x''' ''", "", T, 0), "the 24 'x' '");
        assert_eq!(fmt("Z ZZZZ ZZZZZ X XXX x z", "", T, -19_800), "-0530 GMT-05:30 -05:30 -0530 -05:30 -0530 GMT-5:30");
        assert_eq!(fmt("X x O", "", T, 0), "Z +00 GMT+0");
    }

    #[test]
    fn root_and_english_names() {
        assert_eq!(fmt("MMM MMMM MMMMM EEE EEEE e G QQQ", "", T, 0), "M12 M12 12 Thu Thu 5 CE Q4");
        assert_eq!(fmt("MMM MMMM MMMMM EEE EEEE EEEEE e G QQQQ", "en_US", T, 0), "Dec December D Thu Thursday T 5 AD 4th quarter");
    }

    #[test]
    fn time_zones_read() {
        use super::super::time_zone;
        assert_eq!(time_zone(None), Some(TimeZone::System));
        let forms = [("GMT+1", 1, 0, 0), ("Gmt-05:30", -5, -30, 0), ("GMT+0130", 1, 30, 0), ("GMT+130", 1, 30, 0)];
        for (id, h, m, s) in forms.into_iter().chain([("GMT+013045", 1, 30, 45), ("GMT+1:30:45", 1, 30, 45)]) {
            assert_eq!(time_zone(Some(id)), Some(TimeZone::Fixed(h * 3600 + m * 60 + s)), "{id}");
        }
        for id in ["UTC", "GMT", "GMT+0", "Etc/GMT+3", "Etc/GMT-14", "Europe/Paris"] {
            assert_eq!(time_zone(Some(id)), Some(TimeZone::Named(id.into())), "{id}");
        }
        // The base of the system tells the places that exist.
        if !cfg!(windows) {
            return;
        }
        let unknown = ["", "gmt", "GMT+", "GMT+1:3", "GMT+24", "GMT+23:60", "UTC+1", "Etc/GMT+13", "Nowhere/Nothing", "../UTC"];
        for id in unknown {
            assert_eq!(time_zone(Some(id)), None, "{id}");
        }
    }
}
