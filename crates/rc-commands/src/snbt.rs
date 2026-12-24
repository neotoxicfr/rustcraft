//! Command SNBT (§ 2.4.1): the reading of values shared by the typing of a command and by the
//! server that runs it.
//!
//! Each form of the grammar is tried in the game's order and notes what it expected where it gives
//! up. A text that cannot be read is refused with the failure noted furthest in the text, the
//! first of them when several stand there. Whitespace is skipped before every symbol, run of
//! digits and unquoted word (`- 5`, `1 b` and `0x 1F` are numbers), never inside one.

use crate::char_names::char_by_name;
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

/// Text identifier `a-b-c-d-e` (five hexadecimal groups, sign allowed, 36 characters at most,
/// each group within the bounds of a signed long, then truncated to its width: 32, 16, 16, 16, 48 bits).
pub fn parse_uuid(s: &str) -> Option<u128> {
    if s.chars().count() > 36 {
        return None;
    }
    let parts: Vec<&str> = s.split('-').collect();
    if parts.len() != 5 {
        return None;
    }
    let mut out: u128 = 0;
    for (p, bits) in parts.iter().zip([32u32, 16, 16, 16, 48]) {
        let (neg, d) = match p.as_bytes().first() {
            Some(b'-') => (true, &p[1..]),
            Some(b'+') => (false, &p[1..]),
            _ => (false, *p),
        };
        if d.is_empty() || !d.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let m = u128::from_str_radix(d, 16).ok()?;
        let v = if neg { -i128::try_from(m).ok()? } else { i128::try_from(m).ok()? };
        let v = i64::try_from(v).ok()?;
        out = out << bits | (u128::from(v as u64) & ((1u128 << bits) - 1));
    }
    Some(out)
}

/// Values one inside the other a text may hold. The game sets no limit of its own; without one, a
/// text of a few thousand brackets would overflow the stack and end the process. Above the 512
/// levels `/data` accepts, whose refusal has the same message.
const MAX_LEVELS: usize = 640;

/// Full SNBT value (leading whitespace skipped). Refused, the reader stands at the failure.
pub fn value(r: &mut Reader<'_>) -> Result<Value, CmdError> {
    let mut g = Grammar { r, furthest: None, levels: 0 };
    if let Some(v) = g.value() {
        return Ok(v);
    }
    let Some((at, key, arg)) = g.furthest else { return Err(r.err0("snbt.parser.expected_unquoted_string")) };
    r.cursor = at;
    Err(match arg {
        Arg::None => r.err0(key),
        Arg::Word(w) => r.err(key, vec![w.to_owned()]),
        Arg::Text(t) => r.err(key, vec![t]),
    })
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

fn can_start_number(c: char) -> bool {
    c.is_ascii_digit() || matches!(c, '+' | '-' | '.')
}

/// What a failure's message names.
enum Arg {
    None,
    Word(&'static str),
    Text(String),
}

/// Reading in progress. A rule returns `None` when it cannot read its form: the reason is noted and
/// the reader left anywhere, for the rule that has another form to try to put it back (`attempt`).
struct Grammar<'r, 'a> {
    r: &'r mut Reader<'a>,
    furthest: Option<(usize, &'static str, Arg)>,
    /// Values being read, one inside the other.
    levels: usize,
}

/// Integer read, not yet checked against its type (an array gives it its own).
struct Integer<'a> {
    negative: bool,
    radix: u32,
    digits: &'a [char],
    /// `s…` or `u…` suffix; without either, base 10 is signed and the others are not.
    signed: Option<bool>,
    kind: Option<char>,
}

impl<'a> Grammar<'_, 'a> {
    /// Notes a failure at the cursor, unless one is known there or further.
    fn refuse<T>(&mut self, key: &'static str, arg: Arg) -> Option<T> {
        let at = self.r.cursor;
        if self.furthest.as_ref().is_none_or(|f| at > f.0) {
            self.furthest = Some((at, key, arg));
        }
        None
    }

    /// `rule`, the reader put back where it was when it reads nothing.
    fn attempt<T>(&mut self, rule: impl FnOnce(&mut Self) -> Option<T>) -> Option<T> {
        let mark = self.r.cursor;
        let read = rule(self);
        if read.is_none() {
            self.r.cursor = mark;
        }
        read
    }

    fn skip_ws(&mut self) {
        while self.r.peek_at(0).is_some_and(is_whitespace) {
            self.r.skip();
        }
    }

    /// One of the symbols `shown` separates by `|`.
    fn symbol(&mut self, shown: &'static str) -> Option<()> {
        self.skip_ws();
        if self.r.peek_at(0).is_some_and(|c| c != '|' && shown.contains(c)) {
            self.r.skip();
            return Some(());
        }
        self.refuse(LITERAL_INCORRECT, Arg::Word(shown))
    }

    /// Value one level down, refused past `MAX_LEVELS`.
    fn value(&mut self) -> Option<Value> {
        if self.levels == MAX_LEVELS {
            // Said rather than the other forms already refused at this place.
            self.furthest = None;
            return self.refuse("arguments.nbtpath.too_deep", Arg::None);
        }
        self.levels += 1;
        let read = self.value_here();
        self.levels -= 1;
        read
    }

    fn value_here(&mut self) -> Option<Value> {
        let next = self.next_symbol();
        match next {
            Some('"' | '\'') => self.quoted().map(Value::Str),
            Some('{') => self.compound(),
            Some('[') => self.list(),
            Some(c) if can_start_number(c) => {
                if let Some(n) = self.attempt(Self::real) {
                    return Some(Value::Number(n));
                }
                match self.attempt(Self::integer) {
                    Some(n) => self.typed(&n, n.kind.unwrap_or('i')).map(Value::Number),
                    None => self.word_or_operation(),
                }
            }
            _ => self.word_or_operation(),
        }
    }

    /// Next character past the whitespace, nothing read.
    fn next_symbol(&self) -> Option<char> {
        self.r.remaining().iter().copied().find(|&c| !is_whitespace(c))
    }

    /// Elements separated by commas, one more comma allowed after the last.
    fn items<T>(&mut self, item: fn(&mut Self) -> Option<T>) -> Vec<T> {
        let mut out = Vec::new();
        while out.is_empty() || self.attempt(|g| g.symbol(",")).is_some() {
            let Some(v) = self.attempt(item) else { break };
            out.push(v);
        }
        out
    }

    fn compound(&mut self) -> Option<Value> {
        self.symbol("{")?;
        let entries = self.items(Self::entry);
        self.symbol("}")?;
        Some(Value::Compound(entries))
    }

    fn entry(&mut self) -> Option<(String, Value)> {
        let key = match self.attempt(Self::quoted) {
            Some(k) => k,
            None => self.word()?,
        };
        self.symbol(":")?;
        let v = self.value()?;
        if key.is_empty() {
            return self.refuse("snbt.parser.empty_key", Arg::None);
        }
        Some((key, v))
    }

    fn list(&mut self) -> Option<Value> {
        self.symbol("[")?;
        // Typed array: `B;`, `L;`, `I;`, whose elements are checked once it is closed.
        let array = self.attempt(|g| {
            let kinds = [("B", 'B'), ("L", 'L'), ("I", 'I')];
            let kind = kinds.into_iter().find(|k| g.attempt(|g| g.symbol(k.0)).is_some())?.1;
            g.symbol(";")?;
            Some((kind, g.items(Self::integer)))
        });
        let Some((kind, integers)) = array else {
            let items = self.items(Self::value);
            self.symbol("]")?;
            return Some(Value::List(items));
        };
        self.symbol("]")?;
        // The array's own type first, then the narrower ones it takes.
        let accepted: &[char] = match kind {
            'B' => &['b'],
            'I' => &['i', 'b', 's'],
            _ => &['l', 'b', 's', 'i'],
        };
        let mut items = Vec::with_capacity(integers.len());
        for n in &integers {
            let kind = n.kind.unwrap_or(accepted[0]);
            if !accepted.contains(&kind) {
                return self.refuse("snbt.parser.invalid_array_element_type", Arg::None);
            }
            items.push(self.typed(n, kind)?.as_i64());
        }
        Some(Value::Array(kind, items))
    }

    fn word(&mut self) -> Option<String> {
        self.skip_ws();
        let w = self.r.read_unquoted();
        if w.is_empty() {
            return self.refuse("snbt.parser.expected_unquoted_string", Arg::None);
        }
        Some(w)
    }

    /// Unquoted string, `true`, `false`, or an operation `name(arguments…)`: `bool/1`, `uuid/1`.
    fn word_or_operation(&mut self) -> Option<Value> {
        let word = self.word()?;
        let arguments = self.attempt(|g| {
            g.symbol("(")?;
            let arguments = g.items(Self::value);
            g.symbol(")")?;
            Some(arguments)
        });
        if word.starts_with(can_start_number) {
            return self.refuse("snbt.parser.invalid_unquoted_start", Arg::None);
        }
        let Some(arguments) = arguments else {
            return Some(if word.eq_ignore_ascii_case("true") {
                Value::Bool(true)
            } else if word.eq_ignore_ascii_case("false") {
                Value::Bool(false)
            } else {
                Value::Str(word)
            });
        };
        match (word.as_str(), arguments.as_slice()) {
            ("bool", [Value::Bool(b)]) => Some(Value::Bool(*b)),
            ("bool", [Value::Number(n)]) => Some(Value::Bool(!n.is_zero())),
            ("bool", [_]) => self.refuse("snbt.parser.expected_number_or_boolean", Arg::None),
            ("uuid", [arg]) => {
                let id = if let Value::Str(s) = arg { parse_uuid(s) } else { None };
                let Some(id) = id else { return self.refuse("snbt.parser.expected_string_uuid", Arg::None) };
                Some(Value::Array('I', [96, 64, 32, 0].map(|shift| i64::from((id >> shift) as i32)).to_vec()))
            }
            (_, args) => {
                let operation = format!("{word}/{}", args.len());
                self.refuse("snbt.parser.no_such_operation", Arg::Text(operation))
            }
        }
    }

    /// Quoted string with its escapes; the other quote needs none.
    fn quoted(&mut self) -> Option<String> {
        let (quote, other) = if self.attempt(|g| g.symbol("\"")).is_some() {
            ("\"", "'")
        } else {
            self.symbol("'")?;
            ("'", "\"")
        };
        let mut out = Utf16Text::default();
        loop {
            let start = self.r.cursor;
            while let Some(c) = self.r.peek_at(0).filter(|c| !matches!(c, '"' | '\'' | '\\')) {
                out.push(u32::from(c));
                self.r.skip();
            }
            if self.r.cursor > start {
                continue;
            }
            let _ = self.refuse::<()>("snbt.parser.invalid_string_contents", Arg::None);
            if self.attempt(|g| g.symbol("\\")).is_some() {
                out.push(self.escape()?);
            } else if self.attempt(|g| g.symbol(other)).is_some() {
                out.push(u32::from(other.as_bytes()[0]));
            } else {
                break;
            }
        }
        self.symbol(quote)?;
        Some(out.finish())
    }

    /// Code point of the escape whose backslash is read: half a surrogate pair is one too.
    fn escape(&mut self) -> Option<u32> {
        const PLAIN: [(&str, char); 9] = [
            ("b", '\u{8}'),
            ("s", ' '),
            ("t", '\t'),
            ("n", '\n'),
            ("f", '\u{c}'),
            ("r", '\r'),
            ("\\", '\\'),
            ("'", '\''),
            ("\"", '"'),
        ];
        for (letter, c) in PLAIN {
            if self.attempt(|g| g.symbol(letter)).is_some() {
                return Some(u32::from(c));
            }
        }
        for (letter, length, shown) in [("x", 2, "2"), ("u", 4, "4"), ("U", 8, "8")] {
            if self.attempt(|g| g.symbol(letter)).is_some() {
                let digits = self.r.remaining().get(..length).filter(|d| d.iter().all(char::is_ascii_hexdigit));
                let Some(digits) = digits else {
                    return self.refuse("snbt.parser.expected_hex_escape", Arg::Word(shown));
                };
                self.r.cursor += length;
                let code = digits.iter().fold(0u32, |v, c| v << 4 | c.to_digit(16).unwrap_or(0));
                if code > u32::from(char::MAX) {
                    return self.refuse("snbt.parser.invalid_codepoint", Arg::Text(format!("U+{code:08X}")));
                }
                return Some(code);
            }
        }
        self.symbol("N")?;
        self.symbol("{")?;
        let start = self.r.cursor;
        while self.r.peek_at(0).is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | ' ')) {
            self.r.skip();
        }
        let name = self.r.slice(start, self.r.cursor);
        if !name.is_empty() {
            self.symbol("}")?;
            if let Some(c) = char_by_name(&name) {
                return Some(u32::from(c));
            }
        }
        self.refuse("snbt.parser.invalid_character_name", Arg::None)
    }

    /// Run of digits with inner `_`.
    fn digits(&mut self, digit: fn(&char) -> bool, none: &'static str) -> Option<&'a [char]> {
        self.skip_ws();
        let rest = self.r.remaining();
        let length = rest.iter().take_while(|c| digit(c) || **c == '_').count();
        let run = &rest[..length];
        if run.is_empty() {
            return self.refuse(none, Arg::None);
        }
        if run[0] == '_' || run[length - 1] == '_' {
            return self.refuse("snbt.parser.underscore_not_allowed", Arg::None);
        }
        self.r.cursor += length;
        Some(run)
    }

    fn decimal(&mut self) -> Option<&'a [char]> {
        self.digits(char::is_ascii_digit, "snbt.parser.expected_decimal_numeral")
    }

    /// Optional sign: is it `-`?
    fn sign(&mut self) -> bool {
        self.attempt(|g| g.symbol("+")).is_none() && self.attempt(|g| g.symbol("-")).is_some()
    }

    /// `1.`, `1.5`, `.5`, `1e3`, `2f`…: a point, an exponent or a suffix.
    fn real(&mut self) -> Option<Num> {
        let mut text = String::from(if self.sign() { "-" } else { "" });
        let digits = |text: &mut String, run: &[char]| text.extend(run.iter().filter(|c| **c != '_'));
        let whole = self.attempt(Self::decimal);
        digits(&mut text, whole.unwrap_or_default());
        let point = self.attempt(|g| g.symbol(".")).is_some();
        if point {
            let fraction = self.attempt(Self::decimal);
            if whole.is_none() {
                fraction?;
            }
            text.push('.');
            digits(&mut text, fraction.unwrap_or_default());
        } else {
            whole?;
        }
        let exponent = self.attempt(|g| {
            g.symbol("e|E")?;
            Some((g.sign(), g.decimal()?))
        });
        if let Some((negative, run)) = exponent {
            text.push_str(if negative { "e-" } else { "e" });
            digits(&mut text, run);
        }
        let single = self.attempt(|g| g.symbol("f|F")).is_some();
        if !single && self.attempt(|g| g.symbol("d|D")).is_none() && !point && exponent.is_none() {
            return None;
        }
        let number = if single { text.parse().map(Num::Float) } else { text.parse().map(Num::Double) };
        match number {
            Ok(Num::Float(f)) if !f.is_finite() => self.refuse("snbt.parser.infinity_not_allowed", Arg::None),
            Ok(Num::Double(f)) if !f.is_finite() => self.refuse("snbt.parser.infinity_not_allowed", Arg::None),
            number => number.ok(),
        }
    }

    fn integer(&mut self) -> Option<Integer<'a>> {
        let negative = self.sign();
        let (radix, digits) = if self.attempt(|g| g.symbol("0")).is_none() {
            (10, self.decimal()?)
        } else if self.attempt(|g| g.symbol("x|X")).is_some() {
            (16, self.digits(char::is_ascii_hexdigit, "snbt.parser.expected_hex_numeral")?)
        } else if let Some(bits) = self.attempt(|g| {
            g.symbol("b|B")?;
            g.digits(|c| matches!(c, '0' | '1'), "snbt.parser.expected_binary_numeral")
        }) {
            (2, bits)
        } else if self.attempt(Self::decimal).is_some() {
            return self.refuse("snbt.parser.leading_zero_not_allowed", Arg::None);
        } else {
            (10, &['0'][..])
        };
        let (signed, kind) = self.attempt(Self::integer_suffix).unzip();
        Some(Integer { negative, radix, digits, signed: signed.flatten(), kind })
    }

    /// `u` or `s` then a type, or a type alone.
    fn integer_suffix(&mut self) -> Option<(Option<bool>, char)> {
        for (prefix, signed) in [("u|U", false), ("s|S", true)] {
            let kind = self.attempt(|g| {
                g.symbol(prefix)?;
                g.integer_type()
            });
            if let Some(kind) = kind {
                return Some((Some(signed), kind));
            }
        }
        Some((None, self.integer_type()?))
    }

    fn integer_type(&mut self) -> Option<char> {
        let types = [("b|B", 'b'), ("s|S", 's'), ("i|I", 'i'), ("l|L", 'l')];
        types.into_iter().find(|t| self.attempt(|g| g.symbol(t.0)).is_some()).map(|t| t.1)
    }

    /// Value of an integer at the type `kind`, which it must fit: signed bounds in base 10 or with
    /// `s…`, unsigned bounds (then folded onto the type) in base 16 and 2 or with `u…`.
    fn typed(&mut self, n: &Integer<'_>, kind: char) -> Option<Num> {
        let signed = n.signed.unwrap_or(n.radix == 10);
        if n.negative && !signed {
            return self.refuse("snbt.parser.expected_non_negative_number", Arg::None);
        }
        let bits = match kind {
            'b' => 8,
            's' => 16,
            'l' => 64,
            _ => 32,
        };
        let digits: String = n.digits.iter().filter(|c| **c != '_').collect();
        let m = i128::from_str_radix(&digits, n.radix).ok();
        let v = m.map(|m| if n.negative { -m } else { m }).filter(|v| {
            if signed { (-(1i128 << (bits - 1))..1i128 << (bits - 1)).contains(v) } else { *v < 1i128 << bits }
        });
        if let Some(v) = v {
            return Some(match kind {
                'b' => Num::Byte(v as i8),
                's' => Num::Short(v as i16),
                'l' => Num::Long(v as i64),
                _ => Num::Int(v as i32),
            });
        }
        let (radix, text) = (n.radix, format!("{}{digits}", if n.negative { "-" } else { "" }));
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
                format!("String value {text} exceeds range of unsigned {}.", if kind == 'l' { "long" } else { "int" })
            }
            _ if radix == 10 => format!("For input string: \"{text}\""),
            _ => format!("For input string: \"{text}\" under radix {radix}"),
        };
        self.refuse("snbt.parser.number_parse_failure", Arg::Text(why))
    }
}

/// Text built from code points whose surrogate halves pair up like the game's 16-bit units, however
/// each was written. A half left alone cannot be kept here: it becomes the replacement character
/// the game draws for it.
#[derive(Default)]
struct Utf16Text {
    text: String,
    /// First half, waiting for its second.
    half: Option<u32>,
}

impl Utf16Text {
    fn push(&mut self, code: u32) {
        if let Some(first) = self.half.take() {
            let pair = char::decode_utf16([first as u16, code as u16]).next();
            if let (0xDC00..=0xDFFF, Some(Ok(c))) = (code, pair) {
                self.text.push(c);
                return;
            }
            self.text.push(char::REPLACEMENT_CHARACTER);
        }
        match code {
            0xD800..=0xDBFF => self.half = Some(code),
            _ => self.text.push(char::from_u32(code).unwrap_or(char::REPLACEMENT_CHARACTER)),
        }
    }

    fn finish(mut self) -> String {
        if self.half.is_some() {
            self.text.push(char::REPLACEMENT_CHARACTER);
        }
        self.text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(s: &str) -> Result<(Value, usize), CmdError> {
        let c: Vec<char> = s.chars().collect();
        let mut r = Reader::new(&c, 0);
        value(&mut r).map(|v| (v, r.cursor))
    }

    fn ok(s: &str) -> Value {
        let (v, end) = read(s).unwrap_or_else(|e| panic!("{s} : {e:?}"));
        assert_eq!(end, s.chars().count(), "{s}");
        v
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
        ok("{ a : 1 }");
        assert_eq!(ok("TRUE"), Value::Bool(true));
        assert_eq!(ok("[L;5000000000,1b]"), Value::Array('L', vec![5_000_000_000, 1]));
        assert_eq!(ok("bool(1)"), Value::Bool(true));
        assert_eq!(ok("bool(0)"), Value::Bool(false));
        assert_eq!(ok("bool(0.5)"), Value::Bool(true));
        assert_eq!(ok("uuid(\"0-0-0-0-1\")"), Value::Array('I', vec![0, 0, 0, 1]));
        assert_eq!(ok("uuid('ffffffff-0-0-0-2')"), Value::Array('I', vec![-1, 0, 0, 2]));
    }

    /// A text nested without end is refused where it goes too deep, within a small stack; before, it
    /// ended the process. The deepest one that is read fits too, its release included.
    #[test]
    fn endless_nesting_is_refused() {
        let small = std::thread::Builder::new().stack_size(1 << 20);
        let read_all = small.spawn(|| {
            for (open, close) in [("[", "]"), ("{a:", "}")] {
                let e = read(&open.repeat(100_000)).unwrap_err();
                assert_eq!((e.key, e.cursor), ("arguments.nbtpath.too_deep", Some(MAX_LEVELS * open.len())), "{open}");
                ok(&(open.repeat(MAX_LEVELS - 1) + "1" + &close.repeat(MAX_LEVELS - 1)));
            }
            // An operation whose arguments are not read is a word.
            assert_eq!(read(&"bool(".repeat(100_000)).unwrap(), (Value::Str("bool".into()), 4));
        });
        read_all.expect("thread").join().expect("read");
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
            ("1_000__0", Num::Int(10000)),
            ("0b", Num::Byte(0)),
            ("0b11111111b", Num::Byte(-1)),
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

    /// Whitespace is skipped before each piece of a number and of an escape, not only between
    /// values. Before: "- 5" and "1 b" were refused while typing.
    #[test]
    fn spaces_inside_numbers_and_escapes() {
        for (text, n) in [
            ("- 5", Num::Int(-5)),
            ("1 b", Num::Byte(1)),
            ("1 u b", Num::Byte(1)),
            ("0x 1F", Num::Int(31)),
            ("1. 5", Num::Double(1.5)),
            ("- . 5e - 3 f", Num::Float(-5.0e-4)),
        ] {
            assert_eq!(ok(text), Value::Number(n), "{text}");
        }
        assert_eq!(ok("[ I ; - 1 , ]"), Value::Array('I', vec![-1]));
        assert_eq!(ok(r#""\ n""#), Value::Str("\n".into()));
        assert_eq!(ok(r#""\N {SNOWMAN }""#), Value::Str("☃".into()));
        // The space after a number nothing completes stays to be read.
        assert_eq!(read("5 run").unwrap(), (Value::Number(Num::Int(5)), 1));
        assert_eq!(read("true x").unwrap(), (Value::Bool(true), 4));
    }

    /// Two halves of a pair make one character, however each is written; a half alone reads as the
    /// replacement character. Before: refused.
    #[test]
    fn escaped_surrogate_halves() {
        for (text, want) in [
            (r#""\ud83d\ude00""#, "😀"),
            (r#""\U0000d83d\ude00!""#, "😀!"),
            (r#""\ud83dx""#, "\u{FFFD}x"),
            (r#""\ud83d""#, "\u{FFFD}"),
            (r#""\ude00\ud83d\ud83d\ude00""#, "\u{FFFD}\u{FFFD}😀"),
            (r#"'it\"s "it"'"#, "it\"s \"it\""),
        ] {
            assert_eq!(ok(text), Value::Str(want.into()), "{text}");
        }
    }

    /// The error of a refused text is the failure noted furthest in it, the first of them: error
    /// and place answered by the reference game 26.3 for each text.
    #[test]
    fn refusals_are_the_games() {
        let expected = LITERAL_INCORRECT;
        let failed = "snbt.parser.number_parse_failure";
        for (text, key, arg, at) in [
            ("{a:01}", expected, ".", 5),
            ("{a:0 5}", "snbt.parser.leading_zero_not_allowed", "", 6),
            ("{a:1_}", expected, "(", 5),
            ("{a:0x_1}", expected, "(", 7),
            ("{a:0x}", "snbt.parser.expected_hex_numeral", "", 5),
            ("{a:0b2}", "snbt.parser.expected_binary_numeral", "", 5),
            ("{a:+}", "snbt.parser.expected_decimal_numeral", "", 4),
            ("{a:.}", "snbt.parser.expected_decimal_numeral", "", 4),
            ("{a:1e}", expected, "+", 5),
            ("{a:1u}", expected, "b|B", 5),
            ("{a:1 x}", expected, ".", 5),
            ("{a:true x}", expected, "(", 8),
            ("{a:1e999}", expected, "f|F", 8),
            ("{a:1e99f}", "snbt.parser.infinity_not_allowed", "", 8),
            ("{a:300b}", failed, r#"Value out of range. Value:"300" Radix:10"#, 7),
            ("{a:-129b}", failed, r#"Value out of range. Value:"-129" Radix:10"#, 8),
            ("{a:0xFFsb}", failed, r#"Value out of range. Value:"FF" Radix:16"#, 9),
            ("{a:256ub}", failed, "out of range: 256", 8),
            ("{a:70000us}", failed, "out of range: 70000", 10),
            ("{a:0b111111111b}", failed, "out of range: 511", 15),
            ("{a:9223372036854775808L}", failed, r#"For input string: "9223372036854775808""#, 23),
            ("{a:99999999999ui}", failed, "String value 99999999999 exceeds range of unsigned int.", 16),
            ("{a:5000000000}", expected, ".", 13),
            ("{a:0x1FFFFFFFF}", expected, "u|U", 14),
            ("{a:-0x1}", expected, "u|U", 7),
            ("{a:-1ub}", "snbt.parser.expected_non_negative_number", "", 7),
            ("{a:40000s}", expected, "b|B", 9),
            ("{a:[B;300]}", failed, r#"Value out of range. Value:"300" Radix:10"#, 10),
            ("{a:[B;300}", expected, "u|U", 9),
            ("{a:[B;1_]}", expected, "+", 6),
            ("{a:[I;1.5]}", expected, "u|U", 7),
            ("{a:[I;1L]}", "snbt.parser.invalid_array_element_type", "", 9),
            ("{a:bool(\"x\")}", "snbt.parser.expected_number_or_boolean", "", 12),
            ("{a:uuid(\"x\")}", "snbt.parser.expected_string_uuid", "", 12),
            ("{a:uuid(1)}", "snbt.parser.expected_string_uuid", "", 10),
            ("{a:foo(1,2)}", "snbt.parser.no_such_operation", "foo/2", 11),
            ("{a:foo(1}", expected, ".", 8),
            ("{\"\":1}", expected, ".", 5),
            ("{\"\":\"a\"}", "snbt.parser.empty_key", "", 7),
            ("{", expected, "\"", 1),
            ("{:1}", expected, "\"", 1),
            ("{a", expected, ":", 2),
            ("{a:", "snbt.parser.expected_unquoted_string", "", 3),
            ("{a:}", "snbt.parser.expected_unquoted_string", "", 3),
            ("{a:1", expected, ".", 4),
            ("{a:1b", expected, ",", 5),
            ("{a:[", expected, "B", 4),
            ("{a:[}", expected, "B", 4),
            ("{a:[1,2", expected, ".", 7),
            ("{a:\"abc", "snbt.parser.invalid_string_contents", "", 7),
            (r#"{a:"\q"}"#, expected, "b", 5),
            (r#"{a:"\x4 1"}"#, "snbt.parser.expected_hex_escape", "2", 6),
            (r#"{a:"\U00110000"}"#, "snbt.parser.invalid_codepoint", "U+00110000", 14),
            (r#"{a:"\N{NOT A NAME}"}"#, "snbt.parser.invalid_character_name", "", 18),
        ] {
            let e = read(text).expect_err(text);
            let args: Vec<String> = if arg.is_empty() { Vec::new() } else { vec![arg.to_owned()] };
            assert_eq!((e.key, e.args, e.cursor), (key, args, Some(at)), "{text}");
        }
    }
}
