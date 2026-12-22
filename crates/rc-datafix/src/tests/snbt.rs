//! Text form of NBT for the tests (the game's `{key: value}` notation): enough to write the
//! cases readably and to print a difference.

use rc_proto::nbt::Nbt;

/// Parses `text`; panics on a malformed case (a test's own input).
pub(crate) fn nbt(text: &str) -> Nbt {
    let chars: Vec<char> = text.chars().collect();
    let mut at = 0;
    let value = value(&chars, &mut at);
    skip_space(&chars, &mut at);
    assert!(at == chars.len(), "trailing text at {at} in {text}");
    value
}

fn skip_space(c: &[char], at: &mut usize) {
    while *at < c.len() && c[*at].is_whitespace() {
        *at += 1;
    }
}

fn expect(c: &[char], at: &mut usize, ch: char) {
    skip_space(c, at);
    assert!(c.get(*at) == Some(&ch), "expected {ch} at {at}");
    *at += 1;
}

fn value(c: &[char], at: &mut usize) -> Nbt {
    skip_space(c, at);
    match c[*at] {
        '{' => {
            *at += 1;
            let mut fields = Vec::new();
            loop {
                skip_space(c, at);
                if c[*at] == '}' {
                    *at += 1;
                    return Nbt::Compound(fields);
                }
                let key = word(c, at);
                expect(c, at, ':');
                fields.push((key, value(c, at)));
                skip_space(c, at);
                if c[*at] == ',' {
                    *at += 1;
                }
            }
        }
        '[' => {
            *at += 1;
            let array = (c[*at].is_alphabetic() && c.get(*at + 1) == Some(&';')).then(|| c[*at]);
            if array.is_some() {
                *at += 2;
            }
            let mut items = Vec::new();
            loop {
                skip_space(c, at);
                if c[*at] == ']' {
                    *at += 1;
                    break;
                }
                items.push(value(c, at));
                skip_space(c, at);
                if c[*at] == ',' {
                    *at += 1;
                }
            }
            let ints = || items.iter().map(|v| v.as_i64().expect("array of integers"));
            match array {
                Some('B') => Nbt::ByteArray(ints().map(|v| v as u8).collect()),
                Some('I') => Nbt::IntArray(ints().map(|v| v as i32).collect()),
                Some('L') => Nbt::LongArray(ints().collect()),
                _ => Nbt::List(items),
            }
        }
        _ => {
            let quoted = matches!(c[*at], '"' | '\'');
            let text = word(c, at);
            if quoted { Nbt::String(text) } else { scalar(&text) }
        }
    }
}

/// A key or an unquoted / quoted word.
fn word(c: &[char], at: &mut usize) -> String {
    skip_space(c, at);
    let quote = c[*at];
    if quote == '"' || quote == '\'' {
        *at += 1;
        // UTF-16: an escape may be half of a character.
        let mut units: Vec<u16> = Vec::new();
        while c[*at] != quote {
            let escaped = c[*at] == '\\';
            *at += usize::from(escaped);
            let ch = match c[*at] {
                'n' if escaped => '\n',
                'r' if escaped => '\r',
                't' if escaped => '\t',
                'u' if escaped => {
                    let digits: String = c[*at + 1..*at + 5].iter().collect();
                    units.push(u16::from_str_radix(&digits, 16).expect("four hexadecimal digits"));
                    *at += 5;
                    continue;
                }
                ch => ch,
            };
            units.extend_from_slice(ch.encode_utf16(&mut [0; 2]));
            *at += 1;
        }
        *at += 1;
        return String::from_utf16_lossy(&units);
    }
    let start = *at;
    // Unquoted words stop at `:` (keys); identifiers are written quoted.
    while *at < c.len() && (c[*at].is_alphanumeric() || "_-.+/".contains(c[*at])) {
        *at += 1;
    }
    // Without this, a list would take the same place as an empty text again and again.
    assert!(*at > start, "unexpected character at {start}");
    c[start..*at].iter().collect()
}

/// A number with its type suffix (`1b`, `2s`, `3`, `4L`, `5.0f`, `6.0d` / `6.0`), `true` /
/// `false` as bytes, anything else as text.
fn scalar(text: &str) -> Nbt {
    let (body, suffix) = text.split_at(text.len() - text.chars().last().map_or(0, char::len_utf8));
    let parsed = match suffix {
        "b" | "B" => body.parse().ok().map(Nbt::Byte),
        "s" | "S" => body.parse().ok().map(Nbt::Short),
        "L" | "l" => body.parse().ok().map(Nbt::Long),
        "f" | "F" => body.parse().ok().map(Nbt::Float),
        "d" | "D" => body.parse().ok().map(Nbt::Double),
        _ => None,
    };
    parsed
        .or_else(|| text.parse().ok().map(Nbt::Int))
        // In an array of longs, which has no suffixes.
        .or_else(|| text.parse().ok().map(Nbt::Long))
        .or_else(|| text.contains('.').then(|| text.parse().ok().map(Nbt::Double)).flatten())
        .unwrap_or_else(|| match text {
            "true" => Nbt::Byte(1),
            "false" => Nbt::Byte(0),
            _ => Nbt::String(text.to_owned()),
        })
}

/// `value` with every compound's keys sorted: the game keeps a compound's fields in no
/// particular order, so two conversions are compared on their content. A list the game builds out
/// of such a table (`hidden_components`, at 4307) is sorted too.
pub(crate) fn sorted(value: &Nbt) -> Nbt {
    match value {
        Nbt::Compound(fields) => {
            let mut fields: Vec<(String, Nbt)> = fields.iter().map(|(k, v)| (k.clone(), sorted(v))).collect();
            fields.sort_by(|a, b| a.0.cmp(&b.0));
            if let Some((_, Nbt::List(hidden))) = fields.iter_mut().find(|(k, _)| k == "hidden_components") {
                hidden.sort_by_key(show);
            }
            Nbt::Compound(fields)
        }
        Nbt::List(items) => Nbt::List(items.iter().map(sorted).collect()),
        v => v.clone(),
    }
}

/// The differences between two [`sorted`] values, one per line, each with where it is.
pub(crate) fn difference(game: &Nbt, ours: &Nbt) -> Option<String> {
    let mut found = Vec::new();
    differences("", game, ours, &mut found);
    (!found.is_empty()).then(|| found.join("\n    "))
}

fn differences(place: &str, game: &Nbt, ours: &Nbt, found: &mut Vec<String>) {
    if game == ours {
        return;
    }
    match (game, ours) {
        (Nbt::Compound(g), Nbt::Compound(o)) => {
            let only = |of: &[(String, Nbt)], other: &Nbt| {
                Nbt::Compound(of.iter().filter(|(k, _)| other.get(k).is_none()).cloned().collect())
            };
            let (of_game, of_ours) = (only(g, ours), only(o, game));
            let empty = Nbt::Compound(Vec::new());
            if of_game != empty || of_ours != empty {
                let (of_game, of_ours) = (show(&of_game), show(&of_ours));
                found.push(format!("{place}: only in the game's {of_game}, only in ours {of_ours}"));
            }
            for (k, v) in g {
                if let Some(ours) = ours.get(k) {
                    differences(&format!("{place}.{k}"), v, ours, found);
                }
            }
        }
        (Nbt::List(g), Nbt::List(o)) if g.len() == o.len() => {
            for (i, (g, o)) in g.iter().zip(o).enumerate() {
                differences(&format!("{place}[{i}]"), g, o, found);
            }
        }
        _ => found.push(format!("{place}: the game's {}, ours {}", show(game), show(ours))),
    }
}

/// One line of text for a value, to print a difference.
pub(crate) fn show(value: &Nbt) -> String {
    match value {
        Nbt::Byte(v) => format!("{v}b"),
        Nbt::Short(v) => format!("{v}s"),
        Nbt::Int(v) => format!("{v}"),
        Nbt::Long(v) => format!("{v}L"),
        Nbt::Float(v) => format!("{v:?}f"),
        Nbt::Double(v) => format!("{v:?}d"),
        Nbt::String(s) => format!("{s:?}"),
        Nbt::ByteArray(a) => format!("[B;{}]", a.iter().map(|b| (*b as i8).to_string()).collect::<Vec<_>>().join(",")),
        Nbt::IntArray(a) => format!("[I;{}]", a.iter().map(i32::to_string).collect::<Vec<_>>().join(",")),
        Nbt::LongArray(a) => format!("[L;{}]", a.iter().map(i64::to_string).collect::<Vec<_>>().join(",")),
        Nbt::List(items) => format!("[{}]", items.iter().map(show).collect::<Vec<_>>().join(",")),
        Nbt::Compound(fields) => {
            format!("{{{}}}", fields.iter().map(|(k, v)| format!("{k:?}:{}", show(v))).collect::<Vec<_>>().join(","))
        }
    }
}

/// The escapes the reference files use (`tests/oracle/README.md`).
#[test]
fn escapes_in_quoted_texts() {
    let read = nbt(r#"["a\nb\r\t", '\'"\"\\', "\u00a7\ud83d\ude00", "u"]"#);
    let expected = ["a\nb\r\t", "'\"\"\\", "\u{a7}\u{1f600}", "u"];
    assert_eq!(read, Nbt::List(expected.map(|text| Nbt::String(text.to_owned())).into()));
}

/// A character that starts nothing stops the reading.
#[test]
#[should_panic(expected = "unexpected character at 3")]
fn stray_characters_are_refused() {
    nbt("[1 # 2]");
}

/// Only a letter makes an array: a text may start with `;`. Longs have no suffix in theirs.
#[test]
fn arrays_and_lists() {
    assert_eq!(nbt(r#"[";a"]"#), Nbt::List(vec![Nbt::String(";a".to_owned())]));
    assert_eq!(nbt("[L; 1, -4294967296]"), Nbt::LongArray(vec![1, -4294967296]));
}

/// Two values that differ are told apart where they do.
#[test]
fn differences_are_located() {
    let at = |ours: &str| difference(&nbt("{a: [1, {b: 2b}]}"), &nbt(ours));
    assert_eq!(at("{a: [1, {b: 2b}]}"), None);
    assert_eq!(at("{a: [1, {b: 3b}]}").as_deref(), Some(".a[1].b: the game's 2b, ours 3b"));
    assert_eq!(
        at("{a: [1, {c: 2b}]}").as_deref(),
        Some(r#".a[1]: only in the game's {"b":2b}, only in ours {"c":2b}"#)
    );
    assert_eq!(at("{a: [2, {b: 3b}]}").map(|found| found.lines().count()), Some(2), "all of them");
}
