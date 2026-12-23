//! Named time zones (`Europe/Paris`) and dates in other languages, read from the system: its date
//! library under Windows (`icu.dll`, Windows 10 1903 and later), its zone files elsewhere
//! (`/usr/share/zoneinfo`, no languages). Names come from resource packs: a zone is looked up by
//! the date library, or as a relative path without `..`.

/// Zones equal to UTC all year, by the name their short form takes.
const UTC: [&str; 8] = ["UTC", "Etc/UTC", "UCT", "Etc/UCT", "Universal", "Etc/Universal", "Zulu", "Etc/Zulu"];
const GMT: [&str; 10] =
    ["GMT", "Etc/GMT", "GMT0", "Etc/GMT0", "GMT+0", "Etc/GMT+0", "GMT-0", "Etc/GMT-0", "Greenwich", "Etc/Greenwich"];

/// Family of a zone name: how its texts are made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Family {
    Utc,
    Gmt,
    /// `Etc/GMT±n`: hours east of UTC (the sign of the name is the opposite one).
    Hours(i32),
    /// A place: offsets and texts of the system.
    Place,
}

pub(super) fn family(id: &str) -> Family {
    if UTC.contains(&id) {
        return Family::Utc;
    }
    if GMT.contains(&id) {
        return Family::Gmt;
    }
    let west = |n: &str| n.parse::<i32>().ok().filter(|h| h.to_string() == n);
    let east = id.strip_prefix("Etc/GMT").and_then(|n| match n.as_bytes().first()? {
        b'+' => west(&n[1..]).filter(|h| (1..=12).contains(h)).map(|h| -h),
        b'-' => west(&n[1..]).filter(|h| (1..=14).contains(h)),
        _ => None,
    });
    east.map_or(Family::Place, Family::Hours)
}

/// Whether a zone of this name exists. Without a zone base on this system, every name does.
pub(super) fn known(id: &str) -> bool {
    family(id) != Family::Place || system::known(id)
}

/// Offset east of UTC (seconds, daylight saving time included) of zone `id` at `ms`; `None`:
/// unknown to the system.
pub(super) fn offset_secs(id: &str, ms: i64) -> Option<i32> {
    match family(id) {
        Family::Utc | Family::Gmt => Some(0),
        Family::Hours(h) => Some(h * 3600),
        Family::Place => system::offset_secs(id, ms),
    }
}

/// Text of a whole pattern in language `locale`, in zone `id` (`None`: the system's); `None` when
/// the system has no date library.
pub(super) fn text(pattern: &str, locale: &str, id: Option<&str>, ms: i64) -> Option<String> {
    system::text(pattern, locale, id, ms)
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod system {
    use std::ffi::{CStr, CString, c_char, c_void};
    use std::sync::OnceLock;

    // Signatures of the system's date library; the last pointer is a status: positive = failure.
    type Canonical = unsafe extern "C" fn(*const u16, i32, *mut u16, i32, *mut i8, *mut i32) -> i32;
    type CalOpen = unsafe extern "C" fn(*const u16, i32, *const c_char, i32, *mut i32) -> *mut c_void;
    type CalSet = unsafe extern "C" fn(*mut c_void, f64, *mut i32);
    type CalGet = unsafe extern "C" fn(*const c_void, i32, *mut i32) -> i32;
    type CalClose = unsafe extern "C" fn(*mut c_void);
    type DatOpen =
        unsafe extern "C" fn(i32, i32, *const c_char, *const u16, i32, *const u16, i32, *mut i32) -> *mut c_void;
    type DatFormat = unsafe extern "C" fn(*const c_void, f64, *mut u16, i32, *mut c_void, *mut i32) -> i32;
    type DatClose = unsafe extern "C" fn(*mut c_void);

    /// Its entry points.
    struct Icu {
        canonical: Canonical,
        cal_open: CalOpen,
        cal_set: CalSet,
        cal_get: CalGet,
        cal_close: CalClose,
        dat_open: DatOpen,
        dat_format: DatFormat,
        dat_close: DatClose,
    }

    /// The library, opened at the first named zone or foreign language: it does not exist before
    /// Windows 10 1903, so the program does not link to it.
    fn icu() -> Option<&'static Icu> {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn LoadLibraryExW(name: *const u16, file: *mut c_void, flags: u32) -> *mut c_void;
            fn GetProcAddress(module: *mut c_void, name: *const c_char) -> *mut c_void;
        }
        const SYSTEM_FOLDER_ONLY: u32 = 0x800;
        static ICU: OnceLock<Option<Icu>> = OnceLock::new();
        ICU.get_or_init(|| {
            let name: Vec<u16> = "icu.dll\0".encode_utf16().collect();
            // SAFETY: zero-terminated name; the library stays loaded for the life of the program.
            let module = unsafe { LoadLibraryExW(name.as_ptr(), std::ptr::null_mut(), SYSTEM_FOLDER_ONLY) };
            if module.is_null() {
                return None;
            }
            let entry = |name: &CStr| {
                // SAFETY: valid module and zero-terminated name.
                let p = unsafe { GetProcAddress(module, name.as_ptr()) };
                (!p.is_null()).then_some(p)
            };
            // SAFETY: each address is the function of that name, whose documented C signature is
            // the one of the field.
            unsafe {
                Some(Icu {
                    canonical: std::mem::transmute::<*mut c_void, Canonical>(entry(c"ucal_getCanonicalTimeZoneID")?),
                    cal_open: std::mem::transmute::<*mut c_void, CalOpen>(entry(c"ucal_open")?),
                    cal_set: std::mem::transmute::<*mut c_void, CalSet>(entry(c"ucal_setMillis")?),
                    cal_get: std::mem::transmute::<*mut c_void, CalGet>(entry(c"ucal_get")?),
                    cal_close: std::mem::transmute::<*mut c_void, CalClose>(entry(c"ucal_close")?),
                    dat_open: std::mem::transmute::<*mut c_void, DatOpen>(entry(c"udat_open")?),
                    dat_format: std::mem::transmute::<*mut c_void, DatFormat>(entry(c"udat_format")?),
                    dat_close: std::mem::transmute::<*mut c_void, DatClose>(entry(c"udat_close")?),
                })
            }
        })
        .as_ref()
    }

    pub fn known(id: &str) -> bool {
        let Some(icu) = icu() else { return true };
        let id: Vec<u16> = id.encode_utf16().collect();
        let (mut out, mut listed, mut status) = ([0u16; 128], 0i8, 0i32);
        // SAFETY: lengths given with their buffers, outputs valid for the call.
        unsafe { (icu.canonical)(id.as_ptr(), id.len() as i32, out.as_mut_ptr(), 128, &mut listed, &mut status) };
        status <= 0 && listed != 0
    }

    pub fn offset_secs(id: &str, ms: i64) -> Option<i32> {
        // Fields of a calendar: offset of the zone, then what summer adds (milliseconds).
        const ZONE: i32 = 15;
        const DAYLIGHT: i32 = 16;
        let icu = icu()?;
        let id: Vec<u16> = id.encode_utf16().collect();
        let mut status = 0i32;
        // SAFETY: calendar opened, read and closed here; every pointer valid for its call.
        unsafe {
            let cal = (icu.cal_open)(id.as_ptr(), id.len() as i32, c"".as_ptr(), 0, &mut status);
            if cal.is_null() {
                return None;
            }
            (icu.cal_set)(cal, ms as f64, &mut status);
            let off = (icu.cal_get)(cal, ZONE, &mut status) + (icu.cal_get)(cal, DAYLIGHT, &mut status);
            (icu.cal_close)(cal);
            (status <= 0).then_some(off / 1000)
        }
    }

    pub fn text(pattern: &str, locale: &str, id: Option<&str>, ms: i64) -> Option<String> {
        const BY_PATTERN: i32 = -2;
        let icu = icu()?;
        let locale = CString::new(locale).ok().filter(|l| l.count_bytes() < 100)?;
        let pattern: Vec<u16> = pattern.encode_utf16().collect();
        let id: Option<Vec<u16>> = id.map(|i| i.encode_utf16().collect());
        let (zone, zone_len) = id.as_ref().map_or((std::ptr::null(), 0), |i| (i.as_ptr(), i.len() as i32));
        let mut status = 0i32;
        // SAFETY: format opened, used and closed here; lengths given with their buffers.
        unsafe {
            let (p, n) = (pattern.as_ptr(), pattern.len() as i32);
            let f = (icu.dat_open)(BY_PATTERN, BY_PATTERN, locale.as_ptr(), zone, zone_len, p, n, &mut status);
            if f.is_null() {
                return None;
            }
            let mut out = vec![0u16; 256];
            let mut len = (icu.dat_format)(f, ms as f64, out.as_mut_ptr(), 256, std::ptr::null_mut(), &mut status);
            if len > 256 {
                status = 0;
                out.resize(len as usize, 0);
                len = (icu.dat_format)(f, ms as f64, out.as_mut_ptr(), len, std::ptr::null_mut(), &mut status);
            }
            (icu.dat_close)(f);
            (status <= 0).then(|| String::from_utf16_lossy(&out[..(len.max(0) as usize).min(out.len())]))
        }
    }
}

#[cfg(not(windows))]
mod system {
    const BASE: &str = "/usr/share/zoneinfo";

    /// File of a zone, whose name comes from a pack: a relative path that stays in the base.
    fn file(id: &str) -> Option<Vec<u8>> {
        let plain = |c: u8| c.is_ascii_alphanumeric() || b"/_+-".contains(&c);
        if id.starts_with('/') || !id.bytes().all(plain) {
            return None;
        }
        std::fs::read(format!("{BASE}/{id}")).ok().filter(|f| f.starts_with(b"TZif"))
    }

    pub fn known(id: &str) -> bool {
        file(id).is_some() || !std::path::Path::new(BASE).is_dir()
    }

    pub fn offset_secs(id: &str, ms: i64) -> Option<i32> {
        super::files::offset_secs(&file(id)?, ms.div_euclid(1000))
    }

    pub fn text(_: &str, _: &str, _: Option<&str>, _: i64) -> Option<String> {
        None
    }
}

/// Zone files (RFC 8536): transitions, then the rule of the years after the last one.
#[cfg(any(test, not(windows)))]
mod files {
    use super::super::local_time::{civil, days_from_civil};

    fn int(d: &[u8], at: usize, len: usize) -> Option<i64> {
        let b = d.get(at..at + len)?;
        let first = if b[0] & 0x80 == 0 { 0 } else { -1 };
        Some(b.iter().fold(first, |v, &x| v << 8 | i64::from(x)))
    }

    /// Offset east of UTC (seconds) at `t` (seconds since 1970).
    pub fn offset_secs(d: &[u8], t: i64) -> Option<i32> {
        // Counters of a header: UTC marks, standard marks, leap seconds, transitions, types, letters.
        let counts = |at: usize| -> Option<[usize; 6]> {
            let mut c = [0; 6];
            for (i, c) in c.iter_mut().enumerate() {
                *c = usize::try_from(int(d, at + 20 + 4 * i, 4)?).ok()?;
            }
            Some(c)
        };
        let len = |c: &[usize; 6], w: usize| c[3] * (w + 1) + c[4] * 6 + c[5] + c[2] * (w + 4) + c[1] + c[0];
        // The second block, on 64 bits, replaces the first one; the rule follows it.
        let mut c = counts(0)?;
        let (mut at, mut w, mut rule) = (44, 4, "");
        if *d.get(4)? >= b'2' {
            at += len(&c, 4);
            c = counts(at)?;
            (at, w) = (at + 44, 8);
            let end = d.get(at + len(&c, 8)..)?;
            rule = std::str::from_utf8(end).ok()?.trim_matches('\n');
        }
        let mut past = 0;
        while past < c[3] && int(d, at + past * w, w)? <= t {
            past += 1;
        }
        if past == c[3] && !rule.is_empty() {
            return by_rule(rule, t);
        }
        let ty = if past == 0 { 0 } else { usize::from(*d.get(at + c[3] * w + past - 1)?) };
        int(d, at + c[3] * (w + 1) + ty * 6, 4).map(|o| o as i32)
    }

    /// Number at the start of `s`, moved past it.
    fn number(s: &mut &str) -> Option<i64> {
        let n = s.bytes().take_while(u8::is_ascii_digit).count();
        let (v, rest) = s.split_at(n);
        *s = rest;
        v.parse().ok()
    }

    /// `[±]h[:mm[:ss]]` in seconds.
    fn duration(s: &mut &str) -> Option<i64> {
        let sign = if s.starts_with('-') { -1 } else { 1 };
        *s = s.strip_prefix(['+', '-']).unwrap_or(s);
        let mut v = number(s)? * 3600;
        for unit in [60, 1] {
            let Some(rest) = s.strip_prefix(':') else { break };
            *s = rest;
            v += number(s)? * unit;
        }
        Some(sign * v)
    }

    /// Letters of a zone, or any text between `<` and `>`.
    fn name(s: &mut &str) -> Option<()> {
        let n = match s.strip_prefix('<') {
            Some(rest) => rest.find('>')? + 2,
            None => s.bytes().take_while(u8::is_ascii_alphabetic).count(),
        };
        *s = &s[n..];
        (n > 0).then_some(())
    }

    /// `,` then a day of `year` (`Mm.w.d`, `Jn` or `n`) and its hour (`/h`, 2 by default): local
    /// seconds since 1970.
    fn change(s: &mut &str, year: i64) -> Option<i64> {
        *s = s.strip_prefix(',')?;
        let first = days_from_civil(year, 1, 1);
        let day = if let Some(rest) = s.strip_prefix('M') {
            *s = rest;
            let month = u32::try_from(number(s)?).ok().filter(|m| (1..=12).contains(m))?;
            *s = s.strip_prefix('.')?;
            let week = number(s)?;
            *s = s.strip_prefix('.')?;
            let wanted = number(s)?;
            let start = days_from_civil(year, month, 1);
            let next = if month == 12 { days_from_civil(year + 1, 1, 1) } else { days_from_civil(year, month + 1, 1) };
            let mut day = start + (wanted - (start + 4)).rem_euclid(7) + (week - 1) * 7;
            // Week 5: the last one of the month.
            while day >= next {
                day -= 7;
            }
            day
        } else if let Some(rest) = s.strip_prefix('J') {
            // 29 February is never counted.
            *s = rest;
            let n = number(s)?;
            let leap = days_from_civil(year, 3, 1) - days_from_civil(year, 2, 1) == 29;
            first + n - 1 + i64::from(leap && n >= 60)
        } else {
            first + number(s)?
        };
        let hour = match s.strip_prefix('/') {
            Some(rest) => {
                *s = rest;
                duration(s)?
            }
            None => 7200,
        };
        Some(day * 86_400 + hour)
    }

    /// Offset at `t` by a rule (`CET-1CEST,M3.5.0,M10.5.0/3`: offsets there are west of UTC).
    fn by_rule(rule: &str, t: i64) -> Option<i32> {
        let s = &mut &*rule;
        name(s)?;
        let standard = -duration(s)?;
        if s.is_empty() {
            return Some(standard as i32);
        }
        name(s)?;
        let summer = if s.is_empty() || s.starts_with(',') { standard + 3600 } else { -duration(s)? };
        if s.is_empty() {
            *s = ",M3.2.0,M11.1.0";
        }
        let year = civil((t + standard).div_euclid(86_400)).0;
        let start = change(s, year)? - standard;
        let end = change(s, year)? - summer;
        let in_summer = if start < end { (start..end).contains(&t) } else { !(end..start).contains(&t) };
        Some(if in_summer { summer } else { standard } as i32)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        const WINTER: i64 = 1_700_000_000; // 14 November 2023
        const JULY: i64 = 1_783_900_800; // 13 July 2026

        /// A version 2 file: `transitions` (instant, type), `types` (offsets), rule.
        fn zone(transitions: &[(i64, u8)], types: &[i32], rule: &str) -> Vec<u8> {
            let header = |times: usize, types: usize| {
                let mut h = b"TZif2".to_vec();
                h.resize(20, 0);
                for n in [0, 0, 0, times, types, 4] {
                    h.extend((n as u32).to_be_bytes());
                }
                h
            };
            // First block: empty, except for the type that it must hold.
            let mut f = header(0, 1);
            f.extend([0; 10]);
            f.extend(header(transitions.len(), types.len()));
            f.extend(transitions.iter().flat_map(|t| t.0.to_be_bytes()));
            f.extend(transitions.iter().map(|t| t.1));
            f.extend(types.iter().flat_map(|o| [&o.to_be_bytes()[..], &[0, 0]].concat()));
            f.extend(b"ABC\0");
            f.extend(format!("\n{rule}\n").bytes());
            f
        }

        #[test]
        fn a_zone_file_gives_its_transitions_then_its_rule() {
            let file = zone(&[(-1000, 1), (5000, 0)], &[-600, 3600], "CET-1CEST,M3.5.0,M10.5.0/3");
            let at = |t| offset_secs(&file, t).expect("offset");
            assert_eq!([at(-2000), at(-1000), at(4999)], [-600, 3600, 3600]);
            assert_eq!([at(WINTER), at(JULY)], [3600, 7200]);
            // 29 March 2026 at 01:00 UTC and 25 October 2026 at 01:00 UTC.
            assert_eq!([at(1_774_745_999), at(1_774_746_000)], [3600, 7200]);
            assert_eq!([at(1_792_889_999), at(1_792_890_000)], [7200, 3600]);
        }

        #[test]
        fn rules_of_every_form() {
            let at = |rule: &str| [WINTER, JULY].map(|t| by_rule(rule, t).expect("rule"));
            assert_eq!(at("JST-9"), [32_400, 32_400]);
            assert_eq!(at("<+0545>-5:45"), [20_700, 20_700]);
            assert_eq!(at("EST5EDT,M3.2.0,M11.1.0"), [-18_000, -14_400]);
            // Southern hemisphere: summer over the new year.
            assert_eq!(at("AEST-10AEDT,M10.1.0,M4.1.0/3"), [39_600, 36_000]);
            assert_eq!(at("X3Y,J60/0,J300/0"), [-10_800, -7200]);
            // A cut file or rule gives nothing.
            assert_eq!(by_rule("CET-1CEST,M3", JULY), None);
            assert_eq!(offset_secs(b"TZif2\0\0", 0), None);
        }
    }
}
