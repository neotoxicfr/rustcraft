//! Command text NBT: reading (the grammar shared with the typing, `commands.md` § 2.4.1),
//! compact writing (conversion to the game's text) and colored rendering of `data get` (cyan keys, green
//! strings, gold numbers, red suffixes; key order of a Java hash table).

pub use rc_commands::snbt::parse_uuid;

use rc_commands::reader::{Reader, is_whitespace};
use rc_commands::snbt::{Num, Value};
use rc_proto::nbt::Nbt;
use rc_text::Component;

use super::text::{AQUA, GOLD, GREEN, RED, colored, join, lit};

/// Value read by the shared reader, as the server stores it. A key written twice keeps its last
/// value; a list stays as it is in memory, even heterogeneous (the `{"": x}` wrapper only exists
/// at binary writing).
fn stored(v: Value) -> Nbt {
    match v {
        Value::Compound(entries) => {
            let mut f: Vec<(String, Nbt)> = Vec::with_capacity(entries.len());
            for (k, v) in entries {
                f.retain(|(o, _)| *o != k);
                f.push((k, stored(v)));
            }
            Nbt::Compound(f)
        }
        Value::List(l) => Nbt::List(l.into_iter().map(stored).collect()),
        Value::Array('B', a) => Nbt::ByteArray(a.into_iter().map(|v| v as u8).collect()),
        Value::Array('I', a) => Nbt::IntArray(a.into_iter().map(|v| v as i32).collect()),
        Value::Array(_, a) => Nbt::LongArray(a),
        Value::Str(s) => Nbt::String(s),
        Value::Bool(b) => Nbt::Byte(i8::from(b)),
        Value::Number(Num::Byte(n)) => Nbt::Byte(n),
        Value::Number(Num::Short(n)) => Nbt::Short(n),
        Value::Number(Num::Int(n)) => Nbt::Int(n),
        Value::Number(Num::Long(n)) => Nbt::Long(n),
        Value::Number(Num::Float(n)) => Nbt::Float(n),
        Value::Number(Num::Double(n)) => Nbt::Double(n),
    }
}

/// Reading of a complete value in a text; refused, the key of the error.
pub fn parse(s: &str) -> Result<Nbt, &'static str> {
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    let v = parse_at(&chars, &mut i)?;
    if chars[i..].iter().any(|&c| !is_whitespace(c)) {
        return Err("argument.nbt.trailing");
    }
    Ok(v)
}

/// Reading in the middle of a text (position advanced past the value).
pub fn parse_at(s: &[char], i: &mut usize) -> Result<Nbt, &'static str> {
    let mut r = Reader::new(s, *i);
    let v = rc_commands::snbt::value(&mut r).map_err(|e| e.key)?;
    *i = r.cursor;
    Ok(stored(v))
}

/// Quotes and escapes of a string.
pub fn quote(s: &str) -> String {
    let mut out = String::from(" ");
    let mut q: Option<char> = None;
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' | '\'' => {
                let qq = *q.get_or_insert(if c == '"' { '\'' } else { '"' });
                if qq == c {
                    out.push('\\');
                }
                out.push(c);
            }
            '\u{8}' => out.push_str("\\b"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\u{c}' => out.push_str("\\f"),
            '\r' => out.push_str("\\r"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\x{:02X}", c as u32)),
            c => out.push(c),
        }
    }
    let q = q.unwrap_or('"');
    out.replace_range(0..1, &q.to_string());
    out.push(q);
    out
}

/// Key left bare by the colored rendering of `data get`.
fn simple_key(k: &str) -> bool {
    !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '+' | '-'))
}

/// Key left bare by the compact SNBT text: `[A-Za-z._][A-Za-z0-9._+-]*`, except `true` and `false`.
fn unquoted_key(k: &str) -> bool {
    let mut cs = k.chars();
    cs.next().is_some_and(|c| c.is_ascii_alphabetic() || matches!(c, '.' | '_'))
        && cs.all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '+' | '-'))
        && !k.eq_ignore_ascii_case("true")
        && !k.eq_ignore_ascii_case("false")
}

/// Hash code of a Java string (UTF-16).
fn java_hash(s: &str) -> i32 {
    s.encode_utf16().fold(0i32, |h, c| h.wrapping_mul(31).wrapping_add(i32::from(c)))
}

/// Iteration order of a Java hash table filled in the given order (capacity 16,
/// doubled beyond 3/4). Approximation: no tree in the buckets (>8 collisions).
pub fn java_order(keys: &[&str]) -> Vec<usize> {
    java_order_in(keys, java_table_grown(16, keys.len()))
}

/// Capacity of a Java hash table of capacity `cap` once it holds `len` keys: doubled beyond 3/4,
/// it never shrinks.
pub(crate) fn java_table_grown(mut cap: usize, len: usize) -> usize {
    while len > cap * 3 / 4 {
        cap *= 2;
    }
    cap
}

/// [`java_order`] of a table whose capacity `cap` (a power of two) is known: one that lost keys,
/// or that was not created with 16.
pub(crate) fn java_order_in(keys: &[&str], cap: usize) -> Vec<usize> {
    let mut idx: Vec<usize> = (0..keys.len()).collect();
    let bucket = |k: &str| {
        let h = java_hash(k);
        let h = (h ^ ((h as u32) >> 16) as i32) as u32 as usize;
        h & (cap - 1)
    };
    idx.sort_by_key(|&i| (bucket(keys[i]), i));
    idx
}

fn ordered(f: &[(String, Nbt)]) -> Vec<&(String, Nbt)> {
    let keys: Vec<&str> = f.iter().map(|(k, _)| k.as_str()).collect();
    java_order(&keys).into_iter().map(|i| &f[i]).collect()
}

/// Compact SNBT text.
pub fn to_snbt(v: &Nbt) -> String {
    let mut s = String::new();
    write(v, &mut s);
    s
}

fn write(v: &Nbt, s: &mut String) {
    match v {
        Nbt::Byte(b) => s.push_str(&format!("{b}b")),
        Nbt::Short(b) => s.push_str(&format!("{b}s")),
        Nbt::Int(b) => s.push_str(&b.to_string()),
        Nbt::Long(b) => s.push_str(&format!("{b}L")),
        Nbt::Float(f) => s.push_str(&format!("{}f", super::text::jf(*f))),
        Nbt::Double(f) => s.push_str(&format!("{}d", super::text::jd(*f))),
        Nbt::String(t) => s.push_str(&quote(t)),
        Nbt::ByteArray(a) => {
            s.push_str("[B;");
            s.push_str(&a.iter().map(|b| format!("{}B", *b as i8)).collect::<Vec<_>>().join(","));
            s.push(']');
        }
        Nbt::IntArray(a) => {
            s.push_str("[I;");
            s.push_str(&a.iter().map(i32::to_string).collect::<Vec<_>>().join(","));
            s.push(']');
        }
        Nbt::LongArray(a) => {
            s.push_str("[L;");
            s.push_str(&a.iter().map(|b| format!("{b}L")).collect::<Vec<_>>().join(","));
            s.push(']');
        }
        Nbt::List(l) => {
            s.push('[');
            for (i, e) in l.iter().enumerate() {
                if i > 0 {
                    s.push(',');
                }
                write(e, s);
            }
            s.push(']');
        }
        Nbt::Compound(f) => {
            s.push('{');
            // Keys sorted in the order of Java strings (UTF-16 units).
            let mut keys: Vec<&(String, Nbt)> = f.iter().collect();
            keys.sort_by(|a, b| a.0.encode_utf16().cmp(b.0.encode_utf16()));
            for (i, (k, e)) in keys.into_iter().enumerate() {
                if i > 0 {
                    s.push(',');
                }
                if unquoted_key(k) {
                    s.push_str(k);
                } else {
                    s.push_str(&quote(k));
                }
                s.push(':');
                write(e, s);
            }
            s.push('}');
        }
    }
}

/// Colored rendering (no indentation).
pub fn pretty(v: &Nbt) -> Component {
    let mut out = Vec::new();
    pretty_into(v, &mut out, 0, true);
    join(out)
}

/// Same rendering without colors (`nbt` content with `plain`).
pub fn pretty_plain(v: &Nbt) -> Component {
    let mut out = Vec::new();
    pretty_into(v, &mut out, 0, false);
    join(out)
}

/// Coloring color, only for the colored rendering.
fn paint(rich: bool, c: Component, color: u32) -> Component {
    if rich { colored(c, color) } else { c }
}

fn num(out: &mut Vec<Component>, n: String, suffix: Option<&str>, rich: bool) {
    out.push(paint(rich, lit(n), GOLD));
    if let Some(s) = suffix {
        out.push(paint(rich, lit(s), RED));
    }
}

/// Typed array of prefix `kind`: only the 128 values shown are written out.
fn array_into(
    out: &mut Vec<Component>,
    kind: &str,
    values: impl ExactSizeIterator<Item = String>,
    suffix: Option<&str>,
    rich: bool,
) {
    out.push(lit("["));
    out.push(paint(rich, lit(kind), RED));
    out.push(lit(";"));
    let n = values.len();
    for (i, x) in values.take(128).enumerate() {
        out.push(lit(" "));
        num(out, x, suffix, rich);
        if i != n - 1 {
            out.push(lit(","));
        }
    }
    if n > 128 {
        out.push(paint(rich, lit("<...>"), 0xAAAAAA));
    }
    out.push(lit("]"));
}

fn pretty_into(v: &Nbt, out: &mut Vec<Component>, depth: usize, rich: bool) {
    match v {
        Nbt::Byte(b) => num(out, b.to_string(), Some("b"), rich),
        Nbt::Short(b) => num(out, b.to_string(), Some("s"), rich),
        Nbt::Int(b) => num(out, b.to_string(), None, rich),
        Nbt::Long(b) => num(out, b.to_string(), Some("L"), rich),
        Nbt::Float(f) => num(out, super::text::jf(*f), Some("f"), rich),
        Nbt::Double(f) => num(out, super::text::jd(*f), Some("d"), rich),
        Nbt::String(t) => {
            let q = quote(t);
            let mut cs = q.chars();
            let first = cs.next().unwrap_or('"');
            let inner: String = q.chars().skip(1).take(q.chars().count().saturating_sub(2)).collect();
            out.push(lit(first.to_string()));
            out.push(paint(rich, lit(inner), GREEN));
            out.push(lit(first.to_string()));
        }
        Nbt::ByteArray(a) => array_into(out, "B", a.iter().map(|b| (*b as i8).to_string()), Some("b"), rich),
        Nbt::IntArray(a) => array_into(out, "I", a.iter().map(i32::to_string), None, rich),
        Nbt::LongArray(a) => array_into(out, "L", a.iter().map(i64::to_string), Some("L"), rich),
        Nbt::List(l) => {
            if l.is_empty() {
                out.push(lit("["));
                out.push(lit("]"));
            } else if depth >= 64 {
                out.push(lit("["));
                out.push(paint(rich, lit("<...>"), 0xAAAAAA));
                out.push(lit("]"));
            } else {
                let numeric = |e: &Nbt| {
                    matches!(
                        e,
                        Nbt::Byte(_) | Nbt::Short(_) | Nbt::Int(_) | Nbt::Long(_) | Nbt::Float(_) | Nbt::Double(_)
                    )
                };
                let wrap = l.len() < 8 && l.iter().any(|e| !numeric(e));
                out.push(lit("["));
                let n = l.len();
                for (i, e) in l.iter().enumerate() {
                    if wrap && i >= 128 {
                        break;
                    }
                    if !wrap && i != 0 {
                        out.push(lit(","));
                        out.push(lit(" "));
                    }
                    pretty_into(e, out, depth + 1, rich);
                    if wrap && i != n - 1 {
                        out.push(lit(","));
                        out.push(lit(" "));
                    }
                }
                if wrap && n > 128 {
                    out.push(paint(rich, lit("<...>"), 0xAAAAAA));
                }
                out.push(lit("]"));
            }
        }
        Nbt::Compound(f) => {
            if f.is_empty() {
                out.push(lit("{"));
                out.push(lit("}"));
            } else if depth >= 64 {
                out.push(lit("{"));
                out.push(paint(rich, lit("<...>"), 0xAAAAAA));
                out.push(lit("}"));
            } else {
                out.push(lit("{"));
                let items = ordered(f);
                let n = items.len();
                for (i, (k, e)) in items.into_iter().enumerate() {
                    if simple_key(k) {
                        out.push(paint(rich, lit(k.clone()), AQUA));
                    } else {
                        let q = quote(k);
                        let first: String = q.chars().take(1).collect();
                        let inner: String = q.chars().skip(1).take(q.chars().count() - 2).collect();
                        let mut c = lit(first.clone());
                        c.extra = vec![paint(rich, lit(inner), AQUA), lit(first)];
                        out.push(c);
                    }
                    out.push(lit(":"));
                    out.push(lit(" "));
                    pretty_into(e, out, depth + 1, rich);
                    if i != n - 1 {
                        out.push(lit(","));
                        out.push(lit(" "));
                    }
                }
                out.push(lit("}"));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_values() {
        assert_eq!(parse("1b"), Ok(Nbt::Byte(1)));
        assert_eq!(parse("-3s"), Ok(Nbt::Short(-3)));
        assert_eq!(parse("12"), Ok(Nbt::Int(12)));
        assert_eq!(parse("1.5"), Ok(Nbt::Double(1.5)));
        assert_eq!(parse("2f"), Ok(Nbt::Float(2.0)));
        assert_eq!(parse("5L"), Ok(Nbt::Long(5)));
        assert_eq!(parse("0x1F"), Ok(Nbt::Int(31)));
        assert_eq!(parse("true"), Ok(Nbt::Byte(1)));
        assert_eq!(parse("abc"), Ok(Nbt::String("abc".into())));
        assert_eq!(parse("'a\"b'"), Ok(Nbt::String("a\"b".into())));
        assert_eq!(
            parse("{a:1,b:[I;1,2],c:{d:\"x\"}}"),
            Ok(Nbt::Compound(vec![
                ("a".into(), Nbt::Int(1)),
                ("b".into(), Nbt::IntArray(vec![1, 2])),
                ("c".into(), Nbt::Compound(vec![("d".into(), Nbt::String("x".into()))])),
            ]))
        );
        assert_eq!(parse("[1,2]"), Ok(Nbt::List(vec![Nbt::Int(1), Nbt::Int(2)])));
        assert!(parse("{a:1").is_err());
        assert_eq!(parse("1 x"), Err("argument.nbt.trailing"));
    }

    /// Bounds and suffixes of numbers, like the game's grammar.
    #[test]
    fn numbers() {
        for text in ["300b", "70000s", "2147483648", "9223372036854775808L", "-1ub", "-0x1", "0xFFsb", "01", "1_"] {
            assert!(parse(text).is_err(), "{text}");
        }
        assert_eq!(parse("-9223372036854775808L"), Ok(Nbt::Long(i64::MIN)));
        assert_eq!(parse("200ub"), Ok(Nbt::Byte(-56)));
        assert_eq!(parse("1sb"), Ok(Nbt::Byte(1)));
        assert_eq!(parse("0xFF"), Ok(Nbt::Int(255)));
        assert_eq!(parse("0xFFFFFFFF"), Ok(Nbt::Int(-1)));
        assert_eq!(parse("0x80000000"), Ok(Nbt::Int(i32::MIN)));
        assert_eq!(parse("-0x10sb"), Ok(Nbt::Byte(-16)));
        assert_eq!(parse("0xFFs"), Ok(Nbt::Short(255)));
        assert_eq!(parse("0x1b"), Ok(Nbt::Int(27)));
        assert_eq!(parse("0xFFub"), Ok(Nbt::Byte(-1)));
        assert_eq!(parse("0b"), Ok(Nbt::Byte(0)));
        assert_eq!(parse("0b101"), Ok(Nbt::Int(5)));
        assert_eq!(parse("0b101b"), Ok(Nbt::Byte(5)));
        assert_eq!(parse("1_000"), Ok(Nbt::Int(1000)));
        // Not finite: refused as a real, read as the integer before the exponent, like the game.
        assert_eq!(parse("1e40f"), Err("argument.nbt.trailing"));
        assert_eq!(parse("1e400"), Err("argument.nbt.trailing"));
        assert_eq!(parse("1."), Ok(Nbt::Double(1.0)));
        assert_eq!(parse(".5"), Ok(Nbt::Double(0.5)));
        assert_eq!(parse("-.5"), Ok(Nbt::Double(-0.5)));
        assert_eq!(parse("1e3"), Ok(Nbt::Double(1000.0)));
        assert_eq!(parse("01.5"), Ok(Nbt::Double(1.5)));
        assert_eq!(parse("2F"), Ok(Nbt::Float(2.0)));
        // Direct rounding to single float (no double rounding via double).
        assert_eq!(parse("0.1f"), Ok(Nbt::Float(0.1)));
        assert!(parse("1e").is_err());
        assert!(parse("1u").is_err());
    }

    /// Typed arrays, empty key, `\N{…}`, built-in operations, heterogeneous lists.
    #[test]
    fn grammar() {
        let err = |s: &str| parse(s).unwrap_err();
        assert_eq!(err("[B;300]"), "snbt.parser.number_parse_failure");
        assert_eq!(err("[B;1s]"), "snbt.parser.invalid_array_element_type");
        assert_eq!(err("[I;1L]"), "snbt.parser.invalid_array_element_type");
        assert_eq!(parse("[I;1b,2s,3]"), Ok(Nbt::IntArray(vec![1, 2, 3])));
        assert_eq!(parse("[L;1,2L,3b]"), Ok(Nbt::LongArray(vec![1, 2, 3])));
        assert_eq!(parse("[B;200ub,1]"), Ok(Nbt::ByteArray(vec![200, 1])));
        assert!(parse("[I;1.5]").is_err());
        assert!(parse("{\"\":1}").is_err());
        assert_eq!(parse("\"\\N{LATIN SMALL LETTER A}\""), Ok(Nbt::String("a".into())));
        assert_eq!(parse("'\\N{snowman}'"), Ok(Nbt::String("☃".into())));
        assert_eq!(parse("'\\ud83d\\ude00'"), Ok(Nbt::String("😀".into())));
        assert_eq!(parse("[B;- 1, 2 b]"), Ok(Nbt::ByteArray(vec![255, 2])));
        assert_eq!(parse("{a:1,b:2,a:3}"), parse("{b:2,a:3}"));
        assert_eq!(err("\"\\N{NOT A NAME}\""), "snbt.parser.invalid_character_name");
        assert_eq!(err("\"\\x4\""), "snbt.parser.expected_hex_escape");
        assert_eq!(parse("bool(0.5)"), Ok(Nbt::Byte(1)));
        assert_eq!(parse("bool(0)"), Ok(Nbt::Byte(0)));
        assert_eq!(parse("bool(true)"), Ok(Nbt::Byte(1)));
        assert_eq!(err("bool(\"x\")"), "snbt.parser.expected_number_or_boolean");
        assert_eq!(err("bool(1,2)"), "snbt.parser.no_such_operation");
        assert_eq!(err("foo(1)"), "snbt.parser.no_such_operation");
        assert_eq!(parse("uuid(\"0-0-0-0-1\")"), Ok(Nbt::IntArray(vec![0, 0, 0, 1])));
        assert!(parse_uuid("00000000-0000-0000-0000-0000000000001").is_none());
        assert_eq!(parse_uuid("00000000000000001-0-0-0-1"), Some((1u128 << 96) | 1));
        // Heterogeneous list kept as is.
        let l = parse("[1,\"a\",{b:1}]").unwrap();
        assert_eq!(l, Nbt::List(vec![Nbt::Int(1), Nbt::String("a".into()), parse("{b:1}").unwrap()]));
        assert_eq!(to_snbt(&l), "[1,\"a\",{b:1}]");
    }

    /// Whitespace is skipped before every symbol, like the game's grammar and the command checker:
    /// between an array's type and its `;`, between an operation's name and its `(`. Without a
    /// parenthesis the word ends the value and the spaces after it stay to be read.
    #[test]
    fn spaces_before_symbols() {
        assert_eq!(parse("[I ;1]"), Ok(Nbt::IntArray(vec![1])));
        assert_eq!(parse("[I;1]"), parse("[I ;1]"));
        assert_eq!(parse("[ B  ; 1 , 2 ]"), Ok(Nbt::ByteArray(vec![1, 2])));
        assert_eq!(parse("[L\t;]"), Ok(Nbt::LongArray(Vec::new())));
        assert_eq!(parse("[I ,B]"), Ok(Nbt::List(vec![Nbt::String("I".into()), Nbt::String("B".into())])));
        assert_eq!(parse("{v:bool (1)}"), Ok(Nbt::Compound(vec![("v".into(), Nbt::Byte(1))])));
        assert_eq!(parse("uuid  ( \"0-0-0-0-1\" )"), Ok(Nbt::IntArray(vec![0, 0, 0, 1])));
        assert_eq!(parse("foo (1)"), Err("snbt.parser.no_such_operation"));
        assert_eq!(parse("[a , b ]"), Ok(Nbt::List(vec![Nbt::String("a".into()), Nbt::String("b".into())])));
        for text in ["bool  run", "I ", "true "] {
            let s: Vec<char> = text.chars().collect();
            let mut i = 0;
            assert!(parse_at(&s, &mut i).is_ok(), "{text}");
            assert_eq!(i, text.find(' ').unwrap(), "{text}: spaces read past the value");
        }
        // A no-break space is no whitespace for the game.
        assert!(parse("[I\u{A0};1]").is_err());
    }

    /// Arrays in `data get`: 128 values at most, a comma after each but the array's last one, then
    /// the fold mark.
    #[test]
    fn arrays_are_folded_after_128_values() {
        let shown = |v: &Nbt| super::super::cmds_ents::plain(&pretty(v));
        assert_eq!(shown(&Nbt::ByteArray(vec![1, 255])), "[B; 1b, -1b]");
        assert_eq!(shown(&Nbt::LongArray(vec![-5])), "[L; -5L]");
        assert_eq!(shown(&Nbt::IntArray(Vec::new())), "[I;]");
        let values = |n: i32| (0..n).map(|i| format!(" {i}")).collect::<Vec<_>>().join(",");
        assert_eq!(shown(&Nbt::IntArray((0..128).collect())), format!("[I;{}]", values(128)));
        assert_eq!(shown(&Nbt::IntArray((0..129).collect())), format!("[I;{},<...>]", values(128)));
    }

    #[test]
    fn write_keys() {
        let n = parse("{b:1,a:1,\"1x\":2,\"true\":3,Z:4,\"_k\":5,\"a b\":6}").unwrap();
        assert_eq!(to_snbt(&n), "{\"1x\":2,Z:4,_k:5,a:1,\"a b\":6,b:1,\"true\":3}");
        assert_eq!(to_snbt(&Nbt::String("\u{1f}".into())), "\"\\x1F\"");
    }

    #[test]
    fn write_snbt() {
        assert_eq!(to_snbt(&Nbt::String("a'b".into())), "\"a'b\"");
        assert_eq!(to_snbt(&Nbt::String("a\"b".into())), "'a\"b'");
        assert_eq!(to_snbt(&Nbt::Double(1.0)), "1.0d");
        assert_eq!(to_snbt(&Nbt::List(vec![Nbt::Float(0.5), Nbt::Float(2.0)])), "[0.5f,2.0f]");
        // Order of a Java hash table: "id" (3355) before "Count"? — buckets 3355&15=11, …
        let keys = ["count", "id"];
        let o = java_order(&keys);
        assert_eq!(o.len(), 2);
    }
}
