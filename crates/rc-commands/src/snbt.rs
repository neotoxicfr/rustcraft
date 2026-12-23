//! Command SNBT (§ 2.4.1): syntactic reading (numbers typed and checked against their bounds).
//!
//! Whitespace is skipped before each symbol, unquoted name or number, like the
//! game's grammar. On failure, the error returned is that of the first dead end
//! met (the game keeps the furthest: identical in common cases).

use crate::reader::{Reader, is_unquoted, is_whitespace};
use crate::{CmdError, LITERAL_INCORRECT};

/// Value read.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Compound(Vec<(String, Value)>),
    List(Vec<Value>),
    /// Typed array: `B`, `I` or `L`, then its elements.
    Array(char, Vec<i64>),
    Str(String),
    Number(Num),
    Bool(bool),
}

/// Number with the type its suffix (or its form) gives it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Num {
    Byte(i8),
    Short(i16),
    Int(i32),
    Long(i64),
    Float(f32),
    Double(f64),
}

impl Num {
    /// Java's integer conversion: low 32 bits of a long, a real cut towards zero (saturated).
    pub fn as_i32(self) -> i32 {
        match self {
            Num::Float(f) => f as i32,
            Num::Double(f) => f as i32,
            n => n.as_i64() as i32,
        }
    }

    pub(crate) fn as_i64(self) -> i64 {
        match self {
            Num::Byte(i) => i64::from(i),
            Num::Short(i) => i64::from(i),
            Num::Int(i) => i64::from(i),
            Num::Long(i) => i,
            Num::Float(f) => f as i64,
            Num::Double(f) => f as i64,
        }
    }

    pub(crate) fn as_f64(self) -> f64 {
        match self {
            Num::Float(f) => f64::from(f),
            Num::Double(f) => f,
            n => n.as_i64() as f64,
        }
    }

    pub fn as_f32(self) -> f32 {
        match self {
            Num::Float(f) => f,
            Num::Double(f) => f as f32,
            n => n.as_i64() as f32,
        }
    }

    fn is_zero(self) -> bool {
        match self {
            Num::Float(f) => f == 0.0,
            Num::Double(f) => f == 0.0,
            n => n.as_i64() == 0,
        }
    }
}

const BUILTINS: [(&str, usize); 2] = [("bool", 1), ("uuid", 1)];

fn skip_ws(r: &mut Reader<'_>) {
    while r.can_read() && is_whitespace(r.peek()) {
        r.skip();
    }
}

fn expected(r: &Reader<'_>, what: &str) -> CmdError {
    r.err(LITERAL_INCORRECT, vec![what.to_owned()])
}

/// Expected symbol (whitespace skipped before).
fn sym(r: &mut Reader<'_>, c: char) -> Result<(), CmdError> {
    skip_ws(r);
    if r.next_is(c) {
        r.skip();
        Ok(())
    } else {
        Err(expected(r, &c.to_string()))
    }
}

fn try_sym(r: &mut Reader<'_>, c: char) -> bool {
    let save = r.cursor;
    skip_ws(r);
    if r.next_is(c) {
        r.skip();
        true
    } else {
        r.cursor = save;
        false
    }
}

fn can_start_number(c: char) -> bool {
    c.is_ascii_digit() || matches!(c, '+' | '-' | '.')
}

/// Full SNBT value (leading whitespace skipped).
pub fn value(r: &mut Reader<'_>) -> Result<Value, CmdError> {
    skip_ws(r);
    if !r.can_read() {
        return Err(r.err0("snbt.parser.expected_unquoted_string"));
    }
    match r.peek() {
        '"' | '\'' => Ok(Value::Str(quoted(r)?)),
        '{' => compound(r),
        '[' => list(r),
        c if can_start_number(c) => number(r, None).map(Value::Number),
        _ => unquoted_or_builtin(r),
    }
}

fn unquoted_word(r: &mut Reader<'_>) -> Result<String, CmdError> {
    skip_ws(r);
    let w = r.read_unquoted();
    if w.is_empty() {
        return Err(r.err0("snbt.parser.expected_unquoted_string"));
    }
    Ok(w)
}

fn unquoted_or_builtin(r: &mut Reader<'_>) -> Result<Value, CmdError> {
    let start = r.cursor;
    let w = unquoted_word(r)?;
    if w.chars().next().is_some_and(can_start_number) {
        r.cursor = start;
        return Err(r.err0("snbt.parser.invalid_unquoted_start"));
    }
    if try_sym(r, '(') {
        let mut args = Vec::new();
        loop {
            skip_ws(r);
            if r.next_is(')') {
                break;
            }
            args.push(value(r)?);
            if !try_sym(r, ',') {
                break;
            }
        }
        sym(r, ')')?;
        if !BUILTINS.contains(&(w.as_str(), args.len())) {
            return Err(r.err("snbt.parser.no_such_operation", vec![format!("{w}/{}", args.len())]));
        }
        return match (w.as_str(), args.remove(0)) {
            ("bool", Value::Bool(b)) => Ok(Value::Bool(b)),
            ("bool", Value::Number(n)) => Ok(Value::Bool(!n.is_zero())),
            ("bool", _) => Err(r.err0("snbt.parser.expected_number_or_boolean")),
            (_, Value::Str(s)) if let Some(ints) = crate::text_schema::uuid_ints(&s) => {
                Ok(Value::Array('I', ints.map(i64::from).to_vec()))
            }
            _ => Err(r.err0("snbt.parser.expected_string_uuid")),
        };
    }
    if w.eq_ignore_ascii_case("true") {
        Ok(Value::Bool(true))
    } else if w.eq_ignore_ascii_case("false") {
        Ok(Value::Bool(false))
    } else {
        Ok(Value::Str(w))
    }
}

/// Quoted string with SNBT escapes.
pub fn quoted(r: &mut Reader<'_>) -> Result<String, CmdError> {
    skip_ws(r);
    let q = r.read();
    let mut out = String::new();
    loop {
        if !r.can_read() {
            return Err(expected(r, &q.to_string()));
        }
        let c = r.read();
        if c == q {
            return Ok(out);
        }
        if c != '\\' {
            out.push(c);
            continue;
        }
        if !r.can_read() {
            return Err(expected(r, "\\"));
        }
        let e = r.read();
        match e {
            'b' => out.push('\u{8}'),
            's' => out.push(' '),
            't' => out.push('\t'),
            'n' => out.push('\n'),
            'f' => out.push('\u{c}'),
            'r' => out.push('\r'),
            '\\' | '\'' | '"' => out.push(e),
            'x' | 'u' | 'U' => {
                let n = match e {
                    'x' => 2,
                    'u' => 4,
                    _ => 8,
                };
                let start = r.cursor;
                for _ in 0..n {
                    if !r.can_read() || !r.peek().is_ascii_hexdigit() {
                        r.cursor = start;
                        return Err(r.err("snbt.parser.expected_hex_escape", vec![n.to_string()]));
                    }
                    r.skip();
                }
                let v = u32::from_str_radix(&r.slice(start, r.cursor), 16).unwrap_or(0);
                match char::from_u32(v) {
                    Some(ch) => out.push(ch),
                    None => {
                        r.cursor = start;
                        return Err(r.err("snbt.parser.invalid_codepoint", vec![format!("U+{v:08X}")]));
                    }
                }
            }
            'N' => {
                if !r.next_is('{') {
                    return Err(expected(r, "{"));
                }
                r.skip();
                let start = r.cursor;
                while r.can_read() && (r.peek().is_ascii_alphanumeric() || matches!(r.peek(), '-' | ' ')) {
                    r.skip();
                }
                if r.cursor == start {
                    return Err(r.err0("snbt.parser.invalid_character_name"));
                }
                if !r.next_is('}') {
                    return Err(expected(r, "}"));
                }
                r.skip();
                out.push('?');
            }
            _ => {
                r.cursor -= 1;
                return Err(expected(r, "b, s, t, n, f, r, \\, ', \", x, u, U, N"));
            }
        }
    }
}

fn compound(r: &mut Reader<'_>) -> Result<Value, CmdError> {
    sym(r, '{')?;
    let mut entries = Vec::new();
    loop {
        skip_ws(r);
        if r.next_is('}') {
            break;
        }
        let key_start = r.cursor;
        let key = if r.next_is('"') || r.next_is('\'') {
            quoted(r)?
        } else {
            let k = r.read_unquoted();
            if k.is_empty() {
                return Err(expected(r, "\""));
            }
            k
        };
        sym(r, ':')?;
        if key.is_empty() {
            r.cursor = key_start;
            return Err(r.err0("snbt.parser.empty_key"));
        }
        let v = value(r)?;
        entries.push((key, v));
        if !try_sym(r, ',') {
            break;
        }
    }
    sym(r, '}')?;
    Ok(Value::Compound(entries))
}

fn list(r: &mut Reader<'_>) -> Result<Value, CmdError> {
    sym(r, '[')?;
    // Typed array: `B;`, `I;`, `L;`.
    let save = r.cursor;
    skip_ws(r);
    if let (Some(t @ ('B' | 'I' | 'L')), Some(';')) = (r.peek_at(0), next_non_ws(r, 1)) {
        r.skip();
        sym(r, ';')?;
        let mut items = Vec::new();
        loop {
            skip_ws(r);
            if r.next_is(']') {
                break;
            }
            let at = r.cursor;
            match (t, number(r, Some(t))?) {
                (_, n @ Num::Byte(_)) | ('I' | 'L', n @ (Num::Short(_) | Num::Int(_))) | ('L', n @ Num::Long(_)) => {
                    items.push(n.as_i64());
                }
                _ => {
                    r.cursor = at;
                    return Err(r.err0("snbt.parser.invalid_array_element_type"));
                }
            }
            if !try_sym(r, ',') {
                break;
            }
        }
        sym(r, ']')?;
        return Ok(Value::Array(t, items));
    }
    r.cursor = save;
    let mut items = Vec::new();
    loop {
        skip_ws(r);
        if r.next_is(']') {
            break;
        }
        items.push(value(r)?);
        if !try_sym(r, ',') {
            break;
        }
    }
    sym(r, ']')?;
    Ok(Value::List(items))
}

fn next_non_ws(r: &Reader<'_>, mut off: usize) -> Option<char> {
    while let Some(c) = r.peek_at(off) {
        if !is_whitespace(c) {
            return Some(c);
        }
        off += 1;
    }
    None
}

/// Run of digits (base 2, 10 or 16) with inner `_`; empty → error.
fn numeral(r: &mut Reader<'_>, ok: fn(char) -> bool, empty: &'static str) -> Result<String, CmdError> {
    let start = r.cursor;
    while r.can_read() && (ok(r.peek()) || r.peek() == '_') {
        r.skip();
    }
    let s = r.slice(start, r.cursor);
    if s.is_empty() {
        return Err(r.err0(empty));
    }
    if s.starts_with('_') || s.ends_with('_') {
        return Err(r.err0("snbt.parser.underscore_not_allowed"));
    }
    Ok(s)
}

fn dec(c: char) -> bool {
    c.is_ascii_digit()
}

fn integer_suffix(r: &mut Reader<'_>) {
    let c = r.peek_at(0).map(|c| c.to_ascii_lowercase());
    let n = r.peek_at(1).map(|c| c.to_ascii_lowercase());
    match (c, n) {
        (Some('u' | 's'), Some('b' | 's' | 'i' | 'l')) => r.cursor += 2,
        (Some('b' | 's' | 'i' | 'l'), _) => r.cursor += 1,
        _ => {}
    }
}

/// Type suffix then value of an integer whose digits are read. The value must fit its type:
/// signed bounds in base 10 or with `s…`, unsigned bounds (then folded onto the type) in base 16
/// and 2 or with `u…`. Without suffix: int, or the type of the `array` it is in. The errors, at
/// the end of the number, are the game's.
fn integer(r: &mut Reader<'_>, neg: bool, radix: u32, digits: &str, array: Option<char>) -> Result<Num, CmdError> {
    let at = r.cursor;
    integer_suffix(r);
    let suffix = r.slice(at, r.cursor).to_ascii_lowercase();
    let ty = suffix.chars().last().or_else(|| array.map(|t| t.to_ascii_lowercase())).unwrap_or('i');
    let signed = if suffix.len() == 2 { suffix.starts_with('s') } else { radix == 10 };
    // What the furthest failure expects after a number that has no complete suffix.
    let unsuffixed = match suffix.as_str() {
        "" if radix == 10 => Some("."),
        "" => Some("u|U"),
        "s" => Some("b|B"),
        _ => None,
    }
    .filter(|_| array.is_none());
    if neg && !signed {
        return Err(match unsuffixed {
            Some(w) => expected(r, w),
            None => r.err0("snbt.parser.expected_non_negative_number"),
        });
    }
    let digits = digits.replace('_', "");
    let bits = match ty {
        'b' => 8,
        's' => 16,
        'l' => 64,
        _ => 32,
    };
    let m = i128::from_str_radix(&digits, radix).ok();
    let v = m.map(|m| if neg { -m } else { m }).filter(|v| {
        if signed { (-(1i128 << (bits - 1))..1i128 << (bits - 1)).contains(v) } else { *v < 1i128 << bits }
    });
    if let Some(v) = v {
        return Ok(match ty {
            'b' => Num::Byte(v as i8),
            's' => Num::Short(v as i16),
            'l' => Num::Long(v as i64),
            _ => Num::Int(v as i32),
        });
    }
    if let Some(w) = unsuffixed {
        return Err(expected(r, w));
    }
    let text = format!("{}{digits}", if neg { "-" } else { "" });
    let why = match m {
        // Read as an int first, then compared to the bounds of the byte or the short.
        Some(m) if bits < 32 && m <= i128::from(i32::MAX) => {
            if signed {
                format!("Value out of range. Value:\"{text}\" Radix:{radix}")
            } else {
                format!("out of range: {m}")
            }
        }
        _ if bits >= 32 && !signed => {
            format!("String value {text} exceeds range of unsigned {}.", if ty == 'l' { "long" } else { "int" })
        }
        _ if radix == 10 => format!("For input string: \"{text}\""),
        _ => format!("For input string: \"{text}\" under radix {radix}"),
    };
    Err(r.err("snbt.parser.number_parse_failure", vec![why]))
}

/// Number; `array`: type of the array it is an element of.
fn number(r: &mut Reader<'_>, array: Option<char>) -> Result<Num, CmdError> {
    skip_ws(r);
    let start = r.cursor;
    let neg = r.next_is('-');
    if neg || r.next_is('+') {
        r.skip();
    }
    // Hexadecimal / binary / zero.
    if r.next_is('0') {
        let after = r.peek_at(1).map(|c| c.to_ascii_lowercase());
        if after == Some('x') {
            r.cursor += 2;
            let digits = numeral(r, |c| c.is_ascii_hexdigit(), "snbt.parser.expected_hex_numeral")?;
            return integer(r, neg, 16, &digits, array);
        }
        if after == Some('b') && r.peek_at(2).is_some_and(|c| c == '0' || c == '1') {
            r.cursor += 2;
            let digits = numeral(r, |c| c == '0' || c == '1', "snbt.parser.expected_binary_numeral")?;
            return integer(r, neg, 2, &digits, array);
        }
    }
    let whole_start = r.cursor;
    let whole = if r.can_read() && dec(r.peek()) {
        Some(numeral(r, dec, "snbt.parser.expected_decimal_numeral")?)
    } else {
        None
    };
    let mut is_float = false;
    if r.next_is('.') {
        r.skip();
        is_float = true;
        let has_frac = r.can_read() && dec(r.peek());
        if has_frac {
            numeral(r, dec, "snbt.parser.expected_decimal_numeral")?;
        } else if whole.is_none() {
            return Err(r.err0("snbt.parser.expected_decimal_numeral"));
        }
    } else if whole.is_none() {
        r.cursor = start;
        return Err(r.err0("snbt.parser.expected_decimal_numeral"));
    }
    if r.peek_at(0).is_some_and(|c| c == 'e' || c == 'E') {
        let save = r.cursor;
        r.skip();
        if r.next_is('+') || r.next_is('-') {
            r.skip();
        }
        if r.can_read() && dec(r.peek()) {
            numeral(r, dec, "snbt.parser.expected_decimal_numeral")?;
            is_float = true;
        } else {
            r.cursor = save;
        }
    }
    let suffix = r.peek_at(0).map(|c| c.to_ascii_lowercase()).filter(|c| matches!(c, 'f' | 'd'));
    if suffix.is_some() || is_float {
        let text = r.slice(start, r.cursor).replace('_', "");
        if suffix.is_some() {
            r.skip();
        }
        let n = if suffix == Some('f') {
            text.parse().ok().filter(|f: &f32| f.is_finite()).map(Num::Float)
        } else {
            text.parse().ok().filter(|f: &f64| f.is_finite()).map(Num::Double)
        };
        return n.ok_or_else(|| r.err0("snbt.parser.infinity_not_allowed"));
    }
    let whole = whole.unwrap_or_default();
    if whole.len() > 1 && whole.starts_with('0') {
        r.cursor = whole_start;
        return Err(r.err0("snbt.parser.leading_zero_not_allowed"));
    }
    integer(r, neg, 10, &whole, array)
}

/// "As argument" value: the rest is left to the reader (separator checked elsewhere).
pub fn parse_argument(r: &mut Reader<'_>) -> Result<Value, CmdError> {
    value(r)
}

/// Compound required (error at the cursor after the value).
pub fn compound_argument(r: &mut Reader<'_>) -> Result<Value, CmdError> {
    let v = parse_argument(r)?;
    if !matches!(v, Value::Compound(_)) {
        return Err(r.err0("argument.nbt.expected.compound"));
    }
    Ok(v)
}

/// Character allowed in an unquoted key.
pub fn is_key_char(c: char) -> bool {
    is_unquoted(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(s: &str) -> Value {
        let c: Vec<char> = s.chars().collect();
        let mut r = Reader::new(&c, 0);
        let v = value(&mut r).unwrap_or_else(|e| panic!("{s} : {e:?}"));
        assert_eq!(r.cursor, c.len(), "{s}");
        v
    }

    fn err(s: &str) -> &'static str {
        let c: Vec<char> = s.chars().collect();
        value(&mut Reader::new(&c, 0)).unwrap_err().key
    }

    #[test]
    fn value_forms() {
        assert!(
            matches!(ok("{a:1b, 'b c':\"x\\n\", d:[1,2,], e:[I;1,2], f:true}"), Value::Compound(v) if v.len() == 5)
        );
        ok("1.5e3f");
        ok("-.5");
        ok("0x1F_FFul");
        ok("0b101");
        ok("1_000");
        ok("bool(1)");
        ok("{ a : 1 }");
        assert_eq!(ok("TRUE"), Value::Bool(true));
        assert_eq!(err("01"), "snbt.parser.leading_zero_not_allowed");
        assert_eq!(err("1_"), "snbt.parser.underscore_not_allowed");
        assert_eq!(err("foo(1,2)"), "snbt.parser.no_such_operation");
        assert_eq!(err("{a:1"), LITERAL_INCORRECT);
        assert_eq!(err("[I;1.5]"), "snbt.parser.invalid_array_element_type");
        assert_eq!(err("[I;1L]"), "snbt.parser.invalid_array_element_type");
        assert_eq!(ok("[L;5000000000,1b]"), Value::Array('L', vec![5_000_000_000, 1]));
        assert_eq!(ok("bool(0)"), Value::Bool(false));
        assert_eq!(err("bool('x')"), "snbt.parser.expected_number_or_boolean");
        assert_eq!(err("uuid(1)"), "snbt.parser.expected_string_uuid");
    }

    /// A number keeps the type of its suffix; the `b` of a hexadecimal number is a digit.
    #[test]
    fn typed_numbers() {
        for (text, n) in [
            ("5", Num::Int(5)),
            ("-1b", Num::Byte(-1)),
            ("255ub", Num::Byte(-1)),
            ("0x1F", Num::Int(31)),
            ("0xFFb", Num::Int(0xFFB)),
            ("0xFFFFFFFF", Num::Int(-1)),
            ("-0x1si", Num::Int(-1)),
            ("1_000", Num::Int(1000)),
            ("-2147483648", Num::Int(i32::MIN)),
            ("99999999999L", Num::Long(99_999_999_999)),
            ("1.5f", Num::Float(1.5)),
            ("2d", Num::Double(2.0)),
            ("1.", Num::Double(1.0)),
            ("-1_0.5e1", Num::Double(-105.0)),
        ] {
            assert_eq!(ok(text), Value::Number(n), "{text}");
        }
    }

    /// A number out of the bounds of its type is refused, with the reference game's error
    /// (before: accepted, then unreadable for the server that runs the command).
    #[test]
    fn numbers_out_of_bounds_are_refused() {
        let parse = "snbt.parser.number_parse_failure";
        for (text, key, arg) in [
            ("5000000000", LITERAL_INCORRECT, "."),
            ("0x1FFFFFFFF", LITERAL_INCORRECT, "u|U"),
            ("-0x1", LITERAL_INCORRECT, "u|U"),
            ("40000s", LITERAL_INCORRECT, "b|B"),
            ("300b", parse, r#"Value out of range. Value:"300" Radix:10"#),
            ("0x1ffsb", parse, r#"Value out of range. Value:"1ff" Radix:16"#),
            ("256ub", parse, "out of range: 256"),
            ("5000000000b", parse, r#"For input string: "5000000000""#),
            ("-5000000000i", parse, r#"For input string: "-5000000000""#),
            ("0x80000000si", parse, r#"For input string: "80000000" under radix 16"#),
            ("0x1FFFFFFFFub", parse, r#"For input string: "1FFFFFFFF" under radix 16"#),
            ("5000000000ui", parse, "String value 5000000000 exceeds range of unsigned int."),
            ("99999999999999999999ul", parse, "String value 99999999999999999999 exceeds range of unsigned long."),
            ("[B;300]", parse, r#"Value out of range. Value:"300" Radix:10"#),
            ("[I;40000s]", parse, r#"Value out of range. Value:"40000" Radix:10"#),
        ] {
            let c: Vec<char> = text.chars().collect();
            let e = value(&mut Reader::new(&c, 0)).unwrap_err();
            assert_eq!((e.key, e.args), (key, vec![arg.to_owned()]), "{text}");
            let end = c.iter().position(|&c| c == ']').unwrap_or(c.len());
            assert_eq!(e.cursor, Some(end), "{text}");
        }
        assert_eq!(err("-1ub"), "snbt.parser.expected_non_negative_number");
        assert_eq!(err("1e999"), "snbt.parser.infinity_not_allowed");
        assert_eq!(err("1e99f"), "snbt.parser.infinity_not_allowed");
    }
}
