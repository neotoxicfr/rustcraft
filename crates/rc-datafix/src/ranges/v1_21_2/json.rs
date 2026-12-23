//! JSON held in saved texts, which worlds from before 1.21.5 use for text components: a reader as
//! tolerant as the game's, and a writer that gives the same text as the game's, since other rules
//! compare or store it.

use std::fmt::{Debug, LowerExp};

use rc_proto::nbt::Nbt;

use crate::walk::array_to_list;

/// A JSON value. A number keeps the text it is written with, an object the order of its members.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Json {
    Null,
    Bool(bool),
    Number(String),
    Text(String),
    List(Vec<Json>),
    Object(Vec<(String, Json)>),
}

impl Json {
    /// Reads `text` with the tolerances of the game's lenient reader (names and texts without
    /// quotes or between single ones, comments, `;` for `,`, `=` for `:`, missing list elements as
    /// `null`...). A member given twice keeps its last value. `None` when it is malformed, or when
    /// something follows the value. As for the game, a text that holds no value at all is `null`,
    /// and nothing is checked after a `null`.
    pub(crate) fn parse(text: &str) -> Option<Json> {
        Reader::document(text, false)
    }

    /// `text` is one complete document of strict JSON, as the game's strict reader sees it (an
    /// empty text is one).
    pub(crate) fn is_strict(text: &str) -> bool {
        Reader::document(text, true).is_some()
    }

    /// The value as the game writes it: no space, its escapes; `sorted`: the members of every
    /// object in the order of their names (by UTF-16 code units), as they come otherwise.
    pub(crate) fn write(&self, sorted: bool) -> String {
        let mut out = String::new();
        self.write_to(&mut out, sorted);
        out
    }

    fn write_to(&self, out: &mut String, sorted: bool) {
        match self {
            Json::Null => out.push_str("null"),
            Json::Bool(flag) => out.push_str(if *flag { "true" } else { "false" }),
            Json::Number(number) => out.push_str(number),
            Json::Text(text) => write_text(text, out),
            Json::List(items) => {
                out.push('[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    item.write_to(out, sorted);
                }
                out.push(']');
            }
            Json::Object(members) => {
                let mut members: Vec<&(String, Json)> = members.iter().collect();
                if sorted {
                    members.sort_by(|(a, _), (b, _)| a.encode_utf16().cmp(b.encode_utf16()));
                }
                out.push('{');
                for (i, (name, value)) in members.into_iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    write_text(name, out);
                    out.push(':');
                    value.write_to(out, sorted);
                }
                out.push('}');
            }
        }
    }

    /// The member `name` of an object.
    pub(crate) fn get(&self, name: &str) -> Option<&Json> {
        match self {
            Json::Object(members) => members.iter().find(|(key, _)| key == name).map(|(_, value)| value),
            _ => None,
        }
    }

    /// A text, a number or a flag, as a text.
    pub(crate) fn as_text(&self) -> Option<&str> {
        match self {
            Json::Text(text) | Json::Number(text) => Some(text),
            Json::Bool(true) => Some("true"),
            Json::Bool(false) => Some("false"),
            Json::Null | Json::List(_) | Json::Object(_) => None,
        }
    }

    /// The value as the game turns JSON into saved data: a flag is a byte, a number has the
    /// smallest type that holds it. `None` where the game gives up: a `null` anywhere, or a number
    /// with too many decimals or zeros.
    pub(crate) fn into_nbt(self) -> Option<Nbt> {
        Some(match self {
            Json::Null => return None,
            Json::Bool(flag) => Nbt::Byte(flag.into()),
            Json::Number(number) => number_to_nbt(&number)?,
            Json::Text(text) => Nbt::String(text),
            Json::List(items) => Nbt::List(items.into_iter().map(Json::into_nbt).collect::<Option<_>>()?),
            Json::Object(members) => {
                let field = |(mut name, value): (String, Json)| {
                    if name.starts_with(MARK) {
                        name.insert(0, MARK);
                    }
                    Some((name, value.into_nbt()?))
                };
                Nbt::Compound(members.into_iter().map(field).collect::<Option<_>>()?)
            }
        })
    }

    /// Saved data as the game turns them into JSON. `None` when they hold a decimal that is not
    /// finite, which it cannot write.
    pub(crate) fn from_nbt(value: &Nbt) -> Option<Json> {
        Some(match value {
            Nbt::Byte(v) => Json::Number(v.to_string()),
            Nbt::Short(v) => Json::Number(v.to_string()),
            Nbt::Int(v) => Json::Number(v.to_string()),
            Nbt::Long(v) => Json::Number(v.to_string()),
            Nbt::Float(v) => Json::Number(decimal_text(*v + 0.0, f64::from(*v))?),
            Nbt::Double(v) => Json::Number(decimal_text(*v + 0.0, *v)?),
            Nbt::String(v) => Json::Text(v.clone()),
            Nbt::List(items) => Json::List(items.iter().map(Json::from_nbt).collect::<Option<_>>()?),
            Nbt::ByteArray(_) | Nbt::IntArray(_) | Nbt::LongArray(_) => {
                let mut list = value.clone();
                array_to_list(&mut list);
                return Json::from_nbt(&list);
            }
            Nbt::Compound(entries) => {
                let member = |(name, value): &(String, Nbt)| {
                    Some((name.strip_prefix(MARK).unwrap_or(name).to_owned(), Json::from_nbt(value)?))
                };
                Json::Object(entries.iter().map(member).collect::<Option<_>>()?)
            }
        })
    }
}

/// While data are converted, the names of their own that start with it have it once more
/// ([`crate::ranges`]).
const MARK: char = '\u{1}';

/// Writes a text between quotes.
fn write_text(text: &str, out: &mut String) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\0'..='\u{1f}' | '\u{2028}' | '\u{2029}' => out.push_str(&format!("\\u{:04x}", u32::from(c))),
            _ => out.push(c),
        }
    }
    out.push('"');
}

/// A decimal (`value`: the same as a double) as Java prints it: with an exponent below a thousandth
/// and from ten million, and always a digit after the point. `None` when it is not finite.
pub(crate) fn decimal_text<T: Debug + LowerExp>(decimal: T, value: f64) -> Option<String> {
    if !value.is_finite() {
        return None;
    }
    if value == 0.0 || (1e-3..1e7).contains(&value.abs()) {
        return Some(format!("{decimal:?}"));
    }
    let shortest = format!("{decimal:e}");
    // Two digits at least: the closest ones, which only differ for the smallest numbers of all.
    let text = if shortest.contains('.') { shortest } else { format!("{decimal:.1e}") };
    Some(text.replace('e', "E"))
}

/// A JSON number with the smallest type that holds its exact value: 64 bits if it is whole, else a
/// float when it loses nothing of the double. `None` from 10,000 decimals, or as many zeros added.
fn number_to_nbt(number: &str) -> Option<Nbt> {
    let (digits, exponent) = number.split_once(['e', 'E']).unwrap_or((number, "0"));
    let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
    let decimals = fraction.len() as i64 - i64::from(exponent.parse::<i32>().ok()?);
    if decimals.abs() >= 10_000 {
        return None;
    }
    if let Some(value) = whole_number(whole, fraction, decimals) {
        return Some(if let Ok(value) = i8::try_from(value) {
            Nbt::Byte(value)
        } else if let Ok(value) = i16::try_from(value) {
            Nbt::Short(value)
        } else if let Ok(value) = i32::try_from(value) {
            Nbt::Int(value)
        } else {
            Nbt::Long(value)
        });
    }
    let double: f64 = number.parse().ok()?;
    let float = double as f32;
    Some(if f64::from(float) == double { Nbt::Float(float) } else { Nbt::Double(double) })
}

/// The number whose digits are those of `whole` (perhaps with a sign), then `fraction`, the last
/// `decimals` of them after the point; `None` when it is not whole, or does not fit 64 bits.
fn whole_number(whole: &str, fraction: &str, decimals: i64) -> Option<i64> {
    let sign = if whole.starts_with('-') { "-" } else { "" };
    let digits = format!("{}{fraction}", &whole[sign.len()..]);
    let digits = digits.trim_start_matches('0');
    let kept = digits.trim_end_matches('0');
    if kept.is_empty() {
        return Some(0);
    }
    let zeros = usize::try_from((digits.len() - kept.len()) as i64 - decimals).ok()?;
    // 19 digits at most: no need for a longer text.
    if kept.len() + zeros > 19 {
        return None;
    }
    format!("{sign}{kept}{}", "0".repeat(zeros)).parse().ok()
}

/// Lists and objects inside one another, at most.
const DEEPEST: usize = 255;
/// A number this long is a text without quotes for the game, whose reader keeps no more at once.
const TOO_LONG: usize = 1024;

const SPACE: [char; 4] = [' ', '\t', '\r', '\n'];
/// What a text without quotes cannot hold.
const END_OF_WORD: [char; 16] =
    ['/', '\\', ';', '#', '=', '{', '}', '[', ']', ':', ',', ' ', '\t', '\u{c}', '\r', '\n'];

/// What is left of a text to read. Its functions give `None` when it is malformed.
struct Reader<'a> {
    rest: &'a str,
    strict: bool,
}

impl<'a> Reader<'a> {
    /// The one value of `text`; `null` when there is none.
    fn document(text: &'a str, strict: bool) -> Option<Json> {
        let rest = text.strip_prefix('\u{feff}').unwrap_or(text);
        let mut reader = Reader { rest, strict };
        reader.skip_space()?;
        // What web services put first so that a browser does not run their JSON.
        if !strict && let Some(rest) = reader.rest.strip_prefix(")]}'\n") {
            reader.rest = rest;
            reader.skip_space()?;
        }
        if reader.rest.is_empty() {
            return Some(Json::Null);
        }
        let value = reader.value(0)?;
        // Comments are for before the end.
        let complete = value == Json::Null || reader.rest.trim_start_matches(SPACE).is_empty();
        complete.then_some(value)
    }

    /// The value that starts here, inside `depth` lists and objects.
    fn value(&mut self, depth: usize) -> Option<Json> {
        match self.rest.chars().next()? {
            '[' | '{' if depth == DEEPEST => None,
            '[' => self.list(depth + 1),
            '{' => self.object(depth + 1),
            '"' | '\'' => self.quoted().map(Json::Text),
            _ => self.unquoted(),
        }
    }

    /// The elements of a list, each inside `depth` lists and objects.
    fn list(&mut self, depth: usize) -> Option<Json> {
        self.take('[');
        let mut items = Vec::new();
        loop {
            self.skip_space()?;
            if items.is_empty() && self.take(']') {
                break;
            }
            let left_out = !self.strict && self.rest.starts_with([',', ';', ']']);
            items.push(if left_out { Json::Null } else { self.value(depth)? });
            self.skip_space()?;
            if self.take(']') {
                break;
            }
            if !self.take_comma() {
                return None;
            }
        }
        Some(Json::List(items))
    }

    /// The members of an object, their values inside `depth` lists and objects.
    fn object(&mut self, depth: usize) -> Option<Json> {
        self.take('{');
        let mut members: Vec<(String, Json)> = Vec::new();
        self.skip_space()?;
        if self.take('}') {
            return Some(Json::Object(members));
        }
        loop {
            self.skip_space()?;
            let name = match self.rest.chars().next()? {
                '"' | '\'' => self.quoted()?,
                _ if self.strict => return None,
                _ => self.word()?.to_owned(),
            };
            self.skip_space()?;
            if !self.take(':') {
                if self.strict || !self.take('=') {
                    return None;
                }
                self.take('>');
            }
            self.skip_space()?;
            let value = self.value(depth)?;
            match members.iter_mut().find(|(known, _)| *known == name) {
                Some((_, old)) => *old = value,
                None => members.push((name, value)),
            }
            self.skip_space()?;
            if self.take('}') {
                return Some(Json::Object(members));
            }
            if !self.take_comma() {
                return None;
            }
        }
    }

    /// A text or a name between quotes.
    fn quoted(&mut self) -> Option<String> {
        let quote = self.next_char()?;
        if self.strict && quote == '\'' {
            return None;
        }
        // Escapes give UTF-16 units, two of them for some characters.
        let mut units = Vec::new();
        loop {
            match self.next_char()? {
                c if c == quote => return Some(String::from_utf16_lossy(&units)),
                '\\' => units.push(self.escape()?),
                '\0'..='\u{1f}' if self.strict => return None,
                c => units.extend_from_slice(c.encode_utf16(&mut [0; 2])),
            }
        }
    }

    /// What stands after a `\`.
    fn escape(&mut self) -> Option<u16> {
        Some(match self.next_char()? {
            'u' => {
                let digits = self.rest.get(..4).filter(|digits| digits.bytes().all(|b| b.is_ascii_hexdigit()))?;
                self.rest = &self.rest[4..];
                u16::from_str_radix(digits, 16).ok()?
            }
            'b' => 0x08,
            't' => 0x09,
            'n' => 0x0a,
            'f' => 0x0c,
            'r' => 0x0d,
            c @ ('"' | '\\' | '/') => c as u16,
            c @ ('\'' | '\n') if !self.strict => c as u16,
            _ => return None,
        })
    }

    /// `null`, a flag, a number, or a text without quotes.
    fn unquoted(&mut self) -> Option<Json> {
        let word = self.word()?;
        let is = |keyword: &str| if self.strict { word == keyword } else { word.eq_ignore_ascii_case(keyword) };
        Some(if is("null") {
            Json::Null
        } else if is("true") {
            Json::Bool(true)
        } else if is("false") {
            Json::Bool(false)
        } else if is_number(word) {
            Json::Number(word.to_owned())
        } else if self.strict {
            return None;
        } else {
            Json::Text(word.to_owned())
        })
    }

    /// The characters up to one that ends a word, at least one.
    fn word(&mut self) -> Option<&'a str> {
        let end = self.rest.find(END_OF_WORD).unwrap_or(self.rest.len());
        let (word, rest) = self.rest.split_at(end);
        self.rest = rest;
        // These end nothing for the strict reader, even after a `null`.
        let odd_end = self.strict && rest.starts_with(['/', '\\', ';', '#', '=']);
        (!word.is_empty() && !odd_end).then_some(word)
    }

    /// Goes past white space and, for the tolerant reader, comments.
    fn skip_space(&mut self) -> Option<()> {
        loop {
            self.rest = self.rest.trim_start_matches(SPACE);
            let end = if self.rest.starts_with('#') || self.rest.starts_with("//") {
                self.rest.find(['\r', '\n']).unwrap_or(self.rest.len())
            } else if self.rest.starts_with("/*") {
                self.rest[2..].find("*/")? + 4
            } else {
                return Some(());
            };
            if self.strict {
                return None;
            }
            self.rest = &self.rest[end..];
        }
    }

    fn next_char(&mut self) -> Option<char> {
        let c = self.rest.chars().next()?;
        self.rest = &self.rest[c.len_utf8()..];
        Some(c)
    }

    /// Goes past `c` if it comes next.
    fn take(&mut self, c: char) -> bool {
        let rest = self.rest.strip_prefix(c);
        self.rest = rest.unwrap_or(self.rest);
        rest.is_some()
    }

    fn take_comma(&mut self) -> bool {
        self.take(',') || (!self.strict && self.take(';'))
    }
}

/// `word` is a number of standard JSON, as the game's reader checks it.
fn is_number(word: &str) -> bool {
    fn after_digits(text: &str) -> Option<&str> {
        let rest = text.trim_start_matches(|c: char| c.is_ascii_digit());
        (rest.len() < text.len()).then_some(rest)
    }
    let rest_of_number = || {
        let unsigned = word.strip_prefix('-').unwrap_or(word);
        let mut rest = after_digits(unsigned)?;
        // No digit after a zero. The game looks at the 64 low bits of the value so far, which are
        // zero as well after a multiple of 2^64.
        let mut whole = unsigned.bytes().take(unsigned.len() - rest.len()).enumerate();
        whole.try_fold(0u64, |value, (i, digit)| {
            (i == 0 || value != 0).then(|| value.wrapping_mul(10).wrapping_add(u64::from(digit - b'0')))
        })?;
        if let Some(fraction) = rest.strip_prefix('.') {
            rest = after_digits(fraction)?;
        }
        if let Some(exponent) = rest.strip_prefix(['e', 'E']) {
            rest = after_digits(exponent.strip_prefix(['+', '-']).unwrap_or(exponent))?;
        }
        Some(rest)
    };
    word.len() < TOO_LONG && rest_of_number().is_some_and(str::is_empty)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::snbt::nbt;

    /// What the game reads in `text`, written back; `None` when it refuses it.
    fn read(text: &str) -> Option<String> {
        Json::parse(text).map(|json| json.write(false))
    }

    /// Texts the tolerant reader takes, and how it understands them.
    #[test]
    fn the_tolerant_reader_takes_what_the_game_takes() {
        for (text, expected) in [
            (r#"{"b":[1,true,null,"x"],"a":{}}"#, r#"{"b":[1,true,null,"x"],"a":{}}"#),
            ("{text:'b',color:red}", r#"{"text":"b","color":"red"}"#),
            ("{a=1,b=>2;c:3}", r#"{"a":1,"b":2,"c":3}"#),
            ("[a,,b]", r#"["a",null,"b"]"#),
            ("[,]", "[null,null]"),
            ("[1,]", "[1,null]"),
            ("[]", "[]"),
            ("[TRUE,False,nUll,truex]", r#"[true,false,null,"truex"]"#),
            (
                "[007,+5,1e400,-0,0x10,1.0,.5,1.,-,1e,NaN]",
                r#"["007","+5",1e400,-0,"0x10",1.0,".5","1.","-","1e","NaN"]"#,
            ),
            (r#"{"a":1,"b":2,"a":3}"#, r#"{"a":3,"b":2}"#),
            ("  // c\n/* d */ [#e\r1/**/,2] \t\r\n", "[1,2]"),
            ("\u{feff})]}'\n'x'", r#""x""#),
            ("'it\\'s \\u0041\\n\\/\\t\\\n\u{1}'", r#""it's A\n/\t\n\u0001""#),
            (r#""\ud83d\ude00""#, "\"\u{1f600}\""),
            ("", "null"),
            ("// c", "null"),
            ("NULL x", "null"),
        ] {
            assert_eq!(read(text).as_deref(), Some(expected), "{text}");
        }
    }

    #[test]
    fn malformed_texts_are_refused() {
        for text in [
            "a b",
            "[a b]",
            "{a:1,}",
            "{a:}",
            "{a}",
            "{",
            "[1",
            "{a:1}x",
            "a#",
            "'a' // c",
            "'a'/",
            "/* c",
            "a:b",
            "'a",
            r#""a\q""#,
            r#""\u12""#,
            r#""\u+123""#,
            "]",
            "[:]",
            ",",
        ] {
            assert_eq!(read(text), None, "{text}");
        }
        let nested = |depth: usize| format!("{}{}", "[".repeat(depth), "]".repeat(depth));
        assert_eq!((read(&nested(255)), read(&nested(256))), (Some(nested(255)), None));
    }

    /// The strict reader, with its two oddities: no value at all, and anything after a `null`.
    #[test]
    fn strict_documents() {
        for text in [r#"{"a":[1.5e3,true,null,"\u0041\n"]} "#, "12", r#""x""#, "", " \n", "null", "null x", "\u{feff}1"]
        {
            assert!(Json::is_strict(text), "{text}");
        }
        for text in [
            "a",
            "'a'",
            "{a:1}",
            "[1,]",
            "[1;2]",
            "{\"a\"=1}",
            "True",
            "nullx",
            "null;",
            "null#",
            "1 x",
            "\"\n\"",
            r#""\'""#,
            "\"\\\n\"",
            "// c\n1",
            "1 // c",
            ")]}'\n1",
            "01",
            "{\"a\":1,}",
            "[",
        ] {
            assert!(!Json::is_strict(text), "{text}");
        }
    }

    #[test]
    fn numbers_take_the_smallest_type() {
        let list = |text: &str| Json::parse(text).and_then(Json::into_nbt);
        assert_eq!(
            list("[127,-129,70000,5000000000,1e2,-0.0,100E-2,9223372036854775807,-9223372036854775808]"),
            Some(nbt("[127b,-129s,70000,5000000000L,100b,0b,1b,9223372036854775807L,-9223372036854775808L]"))
        );
        assert_eq!(list("[0.5,0.1,1e-400,16777216.5]"), Some(nbt("[0.5f,0.1d,0.0f,16777216.5d]")));
        assert_eq!(
            list("[9223372036854775808,1e400]"),
            Some(Nbt::List(vec![Nbt::Float(2f32.powi(63)), Nbt::Float(f32::INFINITY)]))
        );
        assert_eq!((list("[1e9999]").is_some(), list("[1e10000]"), list("[1e-99999999999]")), (true, None, None));
        // 2^64, then ten times that.
        let texts = nbt(r#"["184467440737095516160"]"#);
        assert_eq!(
            (list("[18446744073709551616]"), list("[184467440737095516160]")),
            (Some(Nbt::List(vec![Nbt::Float(2f32.powi(64))])), Some(texts))
        );
        let digits = |count: usize| format!("[0.{}]", "1".repeat(count - 2));
        assert!(matches!(list(&digits(1023)), Some(Nbt::List(items)) if matches!(items[0], Nbt::Double(_))));
        assert!(matches!(list(&digits(1024)), Some(Nbt::List(items)) if matches!(items[0], Nbt::String(_))));
        assert_eq!(list("{a:[null]}"), None);
        let marked = Nbt::Compound(vec![("\u{1}\u{1}a".to_owned(), Nbt::Byte(1))]);
        assert_eq!(list(r#"{"\u0001a":1}"#), Some(marked.clone()));
        assert_eq!(Json::from_nbt(&marked).map(|json| json.write(true)).as_deref(), Some(r#"{"\u0001a":1}"#));
    }

    /// Saved data as JSON, members in the order of the game: by UTF-16 unit.
    #[test]
    fn data_are_written_like_the_game_writes_them() {
        let written = |data: &str| Json::from_nbt(&nbt(data)).map(|json| json.write(true));
        assert_eq!(
            written(
                "{z:1b,a:-2s,B:[I;1,2],c:5L,d:0.5f,e:1e10f,f:0.1d,g:1e-5d,h:100.0d,i:1.4e-45f,j:4.9e-324d,k:-0.0d}"
            )
            .as_deref(),
            Some(
                r#"{"B":[1,2],"a":-2,"c":5,"d":0.5,"e":1.0E10,"f":0.1,"g":1.0E-5,"h":100.0,"i":1.4E-45,"j":4.9E-324,"k":0.0,"z":1}"#
            )
        );
        assert_eq!(Json::from_nbt(&Nbt::List(vec![Nbt::Double(f64::NAN)])), None);
        let text = Json::Text("<&>'/\"\\\u{8}\u{c}\u{1f}\u{7f}\u{2028}é".to_owned());
        assert_eq!(text.write(true), "\"<&>'/\\\"\\\\\\b\\f\\u001f\u{7f}\\u2028é\"");
        let member = |name: &str| (name.to_owned(), Json::Null);
        let names = Json::Object(vec![member("\u{ffff}"), member("\u{1f600}"), member("a")]);
        assert_eq!(names.write(true), "{\"a\":null,\"\u{1f600}\":null,\"\u{ffff}\":null}");
    }
}
