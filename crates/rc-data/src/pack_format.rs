//! Format versions declared by `pack.mcmeta`, common to resource packs (`rc-assets`) and to data
//! packs (`rc-sim`): the versions a pack or one of its overlays supports, compared with the game's.
//! Up to the last format without a minor number (`last` below), older games read only the old
//! fields: a pack that reaches them must still fill those in, and both must agree.

use std::borrow::Cow;

use serde_json::{Map, Value};

/// Pack format (major, minor).
pub type Format = (i32, i32);
/// Supported formats, both ends included.
pub type Range = (Format, Format);

/// Last format without a minor number, resource packs.
pub const LAST_RESOURCES: i32 = 64;
/// Last format without a minor number, data packs.
pub const LAST_DATA: i32 = 81;
/// Lowest `pack_format` of a pack that declares several versions.
const OLDEST_MULTI: i32 = 15;

/// Compatibility of a pack with the game's format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Compat {
    Compatible,
    TooOld,
    TooNew,
    Unknown,
}

impl Compat {
    pub fn ok(self) -> bool {
        self == Compat::Compatible
    }

    /// Suffix of the keys `pack.incompatible.<…>` and `pack.incompatible.confirm.<…>`.
    pub fn key(self) -> &'static str {
        match self {
            Compat::Compatible => "compatible",
            Compat::TooOld => "old",
            Compat::TooNew => "new",
            Compat::Unknown => "unknown",
        }
    }
}

/// Compatibility of a declared range with the game's format; none readable: unknown.
pub fn compat(range: Option<Range>, game: Format) -> Compat {
    match range {
        None => Compat::Unknown,
        Some((_, hi)) if hi < game => Compat::TooOld,
        Some((lo, _)) if game < lo => Compat::TooNew,
        Some(_) => Compat::Compatible,
    }
}

/// Text of a JSON file of a pack as the game decodes it: bytes that are not UTF-8 are replaced, one
/// byte order mark at the start is skipped.
pub fn json_text(bytes: &[u8]) -> Cow<'_, str> {
    String::from_utf8_lossy(bytes.strip_prefix("\u{feff}".as_bytes()).unwrap_or(bytes))
}

/// Does the game read this text of a JSON file? Only the syntax counts: deep nesting, huge numbers
/// and escaped half characters, which our values refuse, are fine (its limit of 255 levels is not
/// checked).
pub fn is_json(text: &[u8]) -> bool {
    serde_json::from_slice::<serde::de::IgnoredAny>(text).is_ok()
}

/// JSON of `pack.mcmeta`.
pub fn meta_json(bytes: &[u8]) -> Option<Value> {
    serde_json::from_str(&json_text(bytes)).ok()
}

/// Integer; a number written with decimals loses them, like in the game.
fn int(v: &Value) -> Option<i32> {
    i32::try_from(v.as_i64().or_else(|| v.as_f64().map(|f| f as i64))?).ok()
}

/// Format written `M` (`minor` by default) or `[M]`, `[M, m, …]`.
fn format(v: &Value, minor: i32) -> Option<Format> {
    let int = |v: &Value| int(v).filter(|n| *n >= 0);
    let Value::Array(a) = v else { return Some((int(v)?, minor)) };
    let numbers = a.iter().map(int).collect::<Option<Vec<i32>>>().filter(|n| n.len() <= 256)?;
    Some((*numbers.first()?, numbers.get(1).copied().unwrap_or(minor)))
}

/// Majors of an old field: integer, `[a, b]` or `{min_inclusive, max_inclusive}`.
fn majors(v: &Value) -> Option<(i32, i32)> {
    let (a, b) = match v {
        Value::Array(a) => match a.as_slice() {
            [x, y] => (int(x)?, int(y)?),
            _ => return None,
        },
        Value::Object(o) => (int(o.get("min_inclusive")?)?, int(o.get("max_inclusive")?)?),
        v => (int(v)?, int(v)?),
    };
    (a <= b).then_some((a, b))
}

/// Version fields as written, before the rules that bind them.
struct Declared {
    min: Option<Format>,
    max: Option<Format>,
    /// Old field: `supported_formats` of a pack, `formats` of an overlay.
    old: Option<(i32, i32)>,
    /// `pack_format`, of a pack only.
    main: Option<i32>,
}

impl Declared {
    /// `None`: a field is there but unreadable.
    fn read(o: &Map<String, Value>, old: &str) -> Option<Declared> {
        fn field<T>(o: &Map<String, Value>, key: &str, read: impl Fn(&Value) -> Option<T>) -> Option<Option<T>> {
            match o.get(key).filter(|v| !v.is_null()) {
                None => Some(None),
                Some(v) => read(v).map(Some),
            }
        }
        Some(Declared {
            min: field(o, "min_format", |v| format(v, 0))?,
            max: field(o, "max_format", |v| format(v, i32::MAX))?,
            old: field(o, old, majors)?,
            main: field(o, "pack_format", int)?,
        })
    }

    /// Lowest major declared by an overlay (none: the highest number).
    fn lowest(&self) -> i32 {
        let min = self.min.map_or(i32::MAX, |m| m.0);
        min.min(self.old.map_or(i32::MAX, |o| o.0))
    }

    /// Range declared, `None` if the fields break a rule. `pack`: a pack, whose `pack_format` counts
    /// too, not an overlay; `need_old`: an overlay whose neighbours reach the older games.
    fn range(&self, last: i32, pack: bool, need_old: bool) -> Option<Range> {
        let main_in = |(a, b): (i32, i32)| self.main.is_some_and(|f| (a..=b).contains(&f) && f >= OLDEST_MULTI);
        match (self.min, self.max, self.old) {
            (Some(lo), Some(hi), None) if lo <= hi && lo.0 > last && !need_old => {
                (!pack || self.main.is_none() || main_in((lo.0, hi.0))).then_some((lo, hi))
            }
            (Some(lo), Some(hi), Some((a, b))) if lo <= hi && (lo.0 <= last || need_old) => {
                let agree = a == lo.0 && (b == hi.0 || b == last);
                (agree && (!pack || main_in((lo.0, hi.0)))).then_some((lo, hi))
            }
            (None, None, Some((a, b))) => (b <= last && (!pack || main_in((a, b)))).then_some(((a, 0), (b, 0))),
            (None, None, None) if pack => self.main.filter(|f| *f <= last).map(|f| ((f, 0), (f, 0))),
            _ => None,
        }
    }
}

/// Formats supported by the `pack` object; `None`: unreadable, the game then keeps the pack's
/// description alone and its compatibility is unknown.
pub fn pack_range(pack: &Map<String, Value>, last: i32) -> Option<Range> {
    Declared::read(pack, "supported_formats")?.range(last, true, false)
}

/// Folder names the game accepts for an overlay.
fn overlay_folder(dir: &str) -> bool {
    !dir.is_empty() && dir.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}

/// Overlay folders of `pack.mcmeta` that apply to the format `game`, in declared order (the last
/// one wins). `None`: invalid section, and the game then ignores the whole pack.
pub fn overlays(meta: &Value, last: i32, game: Format) -> Option<Vec<String>> {
    let Some(section) = meta.get("overlays") else { return Some(Vec::new()) };
    let entry = |v: &Value| {
        let o = v.as_object()?;
        let dir = o.get("directory")?.as_str().filter(|d| overlay_folder(d))?;
        Some((dir.to_owned(), Declared::read(o, "formats")?))
    };
    let entries: Vec<(String, Declared)> = section.get("entries")?.as_array()?.iter().map(entry).collect::<Option<_>>()?;
    // An overlay aimed at the older games imposes the old field on all of them.
    let need_old = entries.iter().any(|(_, d)| d.lowest() <= last);
    let mut out = Vec::new();
    for (dir, d) in entries {
        if d.min.is_none() && d.max.is_none() && d.old.is_none() {
            eprintln!("pack overlay {dir} without formats, ignored");
            continue;
        }
        if compat(Some(d.range(last, false, need_old)?), game).ok() {
            out.push(dir);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Compatibility of a pack whose `pack` object holds `fields`, for the resource format 97.1.
    fn resources(fields: &str) -> Compat {
        let v = meta_json(format!("{{{fields}}}").as_bytes()).expect("json");
        compat(pack_range(v.as_object().expect("object"), LAST_RESOURCES), (97, 1))
    }

    /// One line per rule of the `pack` object: a pack that breaks one is of unknown compatibility.
    /// The old code only knew the first ones and called `[15, 9999]`, very common, compatible.
    #[test]
    fn pack_formats_follow_the_rules_of_the_game() {
        use Compat::{Compatible, TooNew, TooOld, Unknown};
        for (fields, expected) in [
            // min and max go together, in order.
            (r#""min_format":97,"max_format":97"#, Compatible),
            (r#""min_format":[97,2],"max_format":99"#, TooNew),
            (r#""min_format":90,"max_format":[97,0]"#, TooOld),
            (r#""min_format":90,"max_format":[97,1,5]"#, Compatible),
            (r#""min_format":97"#, Unknown),
            (r#""max_format":97"#, Unknown),
            (r#""min_format":98,"max_format":97"#, Unknown),
            // New versions only: no old field, `pack_format` within the range if it is there.
            (r#""min_format":90,"max_format":97,"supported_formats":[90,97]"#, Unknown),
            (r#""min_format":90,"max_format":97,"pack_format":90"#, Compatible),
            (r#""min_format":90,"max_format":97,"pack_format":80"#, Unknown),
            // Older games reached: every field, and they agree.
            (r#""min_format":34,"max_format":97,"supported_formats":[34,97],"pack_format":34"#, Compatible),
            (r#""min_format":34,"max_format":97,"supported_formats":[34,64],"pack_format":34"#, Compatible),
            (r#""min_format":34,"max_format":97,"pack_format":34"#, Unknown),
            (r#""min_format":34,"max_format":97,"supported_formats":[34,97]"#, Unknown),
            (r#""min_format":34,"max_format":97,"supported_formats":[35,97],"pack_format":35"#, Unknown),
            (r#""min_format":34,"max_format":97,"supported_formats":[34,70],"pack_format":34"#, Unknown),
            (r#""min_format":9,"max_format":97,"supported_formats":[9,97],"pack_format":9"#, Unknown),
            // Old field alone: nothing newer than the last format without a minor.
            (r#""pack_format":15,"supported_formats":[15,9999]"#, Unknown),
            (r#""pack_format":34,"supported_formats":[34,64]"#, TooOld),
            (r#""pack_format":34,"supported_formats":{"min_inclusive":34,"max_inclusive":46}"#, TooOld),
            (r#""supported_formats":[34,46]"#, Unknown),
            (r#""pack_format":34,"supported_formats":[34]"#, Unknown),
            (r#""pack_format":50,"supported_formats":[34,46]"#, Unknown),
            // `pack_format` alone.
            (r#""pack_format":34"#, TooOld),
            (r#""pack_format":1"#, TooOld),
            (r#""pack_format":97"#, Unknown),
            (r#""pack_format":"34""#, Unknown),
            ("", Unknown),
        ] {
            assert_eq!(resources(fields), expected, "{fields}");
        }
    }

    /// Data packs have their own last format without a minor: 71 is readable, thus too old, and 82
    /// alone is not.
    #[test]
    fn data_packs_have_their_own_limit() {
        let data = |fields: &str| {
            let v = meta_json(format!("{{{fields}}}").as_bytes()).expect("json");
            compat(pack_range(v.as_object().expect("object"), LAST_DATA), (121, 0))
        };
        assert_eq!(data(r#""pack_format":71"#), Compat::TooOld);
        assert_eq!(data(r#""pack_format":82"#), Compat::Unknown);
        assert_eq!(data(r#""min_format":121,"max_format":121"#), Compat::Compatible);
    }

    /// Overlays of a data pack: `formats` reaching past the last format without a minor breaks the
    /// section; folder names take capitals and dots, never a slash.
    #[test]
    fn data_overlays() {
        let read = |entries: &str| {
            let v = meta_json(format!(r#"{{"overlays":{{"entries":[{entries}]}}}}"#).as_bytes()).expect("json");
            overlays(&v, LAST_DATA, (121, 0))
        };
        assert_eq!(read(r#"{"directory":"a","formats":[48,9999]}"#), None);
        assert_eq!(read(r#"{"directory":"a","formats":[48,81]}"#), Some(vec![]));
        let both = r#"{"directory":"V1.21","min_format":48,"max_format":130,"formats":[48,130]},
                      {"directory":"b_2","min_format":121,"max_format":121,"formats":121}"#;
        assert_eq!(read(both), Some(vec!["V1.21".to_owned(), "b_2".to_owned()]));
        assert_eq!(read(r#"{"directory":"a/b","min_format":121,"max_format":121}"#), None);
        assert_eq!(read(r#"{"directory":"a"}"#), Some(vec![]));
        // Aimed at old versions by one entry: the old field is then due from all.
        let one_old = r#"{"directory":"a","formats":[48,81]},{"directory":"b","min_format":121,"max_format":121}"#;
        assert_eq!(read(one_old), None);
    }
}
