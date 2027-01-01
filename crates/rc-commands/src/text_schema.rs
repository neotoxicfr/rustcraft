//! Reading of a text component written in NBT or SNBT (`docs/specs/text.md`): canonical form (a
//! plain text without style nor children is a string, a list is its first element followed by its
//! children, colours in capitals) and the message of the game's decoder.
//!
//! A style or a child the game refuses is dropped and the rest of the text is kept; contents it
//! refuses lose the whole text.

use rc_proto::nbt::Nbt;

use crate::component_schema::{ENTITY, Say, Shape};
use crate::component_value::{
    Fields, Known, NOT_A_STRING, Read, Wrong, elements, get, identifier, ints, list, named, neither, no_key, non_empty,
    not_a_list, not_a_map, profile, shadow_color, tag_text, template_into, text_or, told,
};
use crate::reader::Reader;
use crate::selector::SelParser;
use crate::{CmdError, component_value};

/// Text component.
pub fn read(v: &Nbt, d: Known<'_>) -> Read {
    match v {
        Nbt::String(_) => Read::ok(v.clone()),
        Nbt::Compound(map) => {
            let r = whole(map, v, d);
            if r.value.is_some() { r } else { neither_of(not_a_list(v), r) }
        }
        v if elements(v).is_some() => {
            let r = non_empty(list(v, 0, usize::MAX, |e| read(e, d))).map(gathered);
            if r.value.is_some() { r } else { neither_of(r, not_a_map(v)) }
        }
        v => neither_of(not_a_list(v), not_a_map(v)),
    }
}

/// Message of a value that is neither a string, nor the list, nor the object expected.
fn neither_of(as_list: Read, as_object: Read) -> Read {
    let first = neither(Some(NOT_A_STRING), as_list.error.as_deref());
    Read::err(neither(Some(&first), as_object.error.as_deref()))
}

/// First text of a list, the others becoming its last children.
fn gathered(v: Nbt) -> Nbt {
    let Nbt::List(l) = v else { return v };
    let mut l = l.into_iter();
    let first = l.next().unwrap_or(Nbt::String(String::new()));
    let rest: Vec<Nbt> = l.collect();
    if rest.is_empty() {
        return first;
    }
    let mut fields = match first {
        Nbt::Compound(f) => f,
        text => vec![("text".to_owned(), text)],
    };
    match fields.iter_mut().find(|(k, _)| k == "extra") {
        Some((_, Nbt::List(have))) => have.extend(rest),
        _ => fields.push(("extra".to_owned(), Nbt::List(rest))),
    }
    Nbt::Compound(fields)
}

/// Contents, style and children of a text written as an object.
fn whole(map: &[(String, Nbt)], v: &Nbt, d: Known<'_>) -> Read {
    let mut wrong = Wrong::default();
    let contents = contents(map, v, d);
    wrong.add(contents.error);
    let extra = get(map, "extra").and_then(|v| {
        let r = non_empty(list(v, 0, usize::MAX, |e| read(e, d)));
        wrong.add(r.error);
        r.value
    });
    let mut look = Vec::new();
    wrong.add(style_into(map, d, &mut look));
    let value = contents.value.map(|v| {
        let Nbt::Compound(mut fields) = v else { return v };
        fields.append(&mut look);
        fields.extend(extra.map(|v| ("extra".to_owned(), v)));
        match &mut fields[..] {
            [(k, text @ Nbt::String(_))] if k == "text" => std::mem::replace(text, Nbt::Byte(0)),
            _ => Nbt::Compound(fields),
        }
    });
    Read { value, error: wrong.message() }
}

// ---------------------------------------------------------------------------------------------
// Contents

/// Contents of the kind named by `type`, else of the first kind that reads.
fn contents(map: &[(String, Nbt)], v: &Nbt, d: Known<'_>) -> Read {
    const KINDS: [(&str, &str); 6] = [
        ("text", "text"),
        ("translatable", "translate"),
        ("keybind", "keybind"),
        ("score", "score"),
        ("selector", "selector"),
        ("nbt", "nbt"),
    ];
    if let Some(kind) = get(map, "type") {
        return match kind.as_str() {
            Some(kind) => {
                contents_of(kind, map, v, d).unwrap_or_else(|| Read::err(format!("Unknown element id: {kind}")))
            }
            None => Read::err(NOT_A_STRING),
        };
    }
    for (kind, key) in KINDS {
        if get(map, key).is_some()
            && let Some(r) = contents_of(kind, map, v, d)
            && r.error.is_none()
        {
            return r;
        }
    }
    match contents_of("object", map, v, d) {
        Some(r) if r.error.is_none() => r,
        _ => Read::err(NO_MATCH),
    }
}

const NO_MATCH: &str = "No matching codec found";

/// Contents of one kind; `None`: no such kind.
fn contents_of(kind: &str, map: &[(String, Nbt)], v: &Nbt, d: Known<'_>) -> Option<Read> {
    let string = |key: &str| match get(map, key) {
        Some(Nbt::String(s)) => Read::ok(Nbt::String(s.clone())),
        Some(_) => Read::err(NOT_A_STRING),
        None => no_key(key, v),
    };
    let one = |key: &str| string(key).map(|v| Nbt::Compound(vec![(key.to_owned(), v)]));
    Some(match kind {
        "text" => one("text"),
        "keybind" => one("keybind"),
        "translatable" => {
            let mut all = Gathered::default();
            all.required("translate", string("translate"));
            all.lenient("fallback", get(map, "fallback").map(|v| component_value::read(&Shape::Str(usize::MAX), v, d)));
            let with = get(map, "with").map(|v| list(v, 0, usize::MAX, |e| argument(e, d)));
            all.strict("with", with.map(|r| Read { value: r.value.filter(|v| !is_empty_list(v)), ..r }));
            all.finish()
        }
        "score" => match get(map, "score") {
            None => no_key("score", v),
            Some(given @ Nbt::Compound(score)) => {
                let mut all = Gathered::default();
                for key in ["name", "objective"] {
                    all.required(
                        key,
                        match get(score, key) {
                            Some(Nbt::String(s)) => Read::ok(Nbt::String(s.clone())),
                            Some(_) => Read::err(NOT_A_STRING),
                            None => no_key(key, given),
                        },
                    );
                }
                all.finish().map(|v| Nbt::Compound(vec![("score".to_owned(), v)]))
            }
            Some(other) => not_a_map(other),
        },
        "selector" => {
            let mut all = Gathered::default();
            all.required("selector", string("selector").then(|v| selector(v, d)));
            all.strict("separator", get(map, "separator").map(|v| read(v, d)));
            all.finish()
        }
        "nbt" => {
            let mut all = Gathered::default();
            all.required("nbt", string("nbt").then(|v| compiled(v, "Invalid NBT path", d, crate::args::nbt_path)));
            for key in ["interpret", "plain"] {
                let flag = get(map, key).map(|v| component_value::read(&Shape::Bool, v, d));
                all.lenient(key, flag.map(|r| Read { value: r.value.filter(|v| *v != Nbt::Byte(0)), ..r }));
            }
            all.lenient("separator", get(map, "separator").map(|v| read(v, d)));
            all.fields_of(source(map, v, d));
            all.finish().then(|v| {
                if v.get("interpret").is_some() && v.get("plain").is_some() {
                    Read::err("'interpret' and 'plain' flags can't be both on")
                } else {
                    Read::ok(v)
                }
            })
        }
        "object" => {
            let mut all = Gathered::default();
            all.fields_of(object(map, v, d));
            all.strict("fallback", get(map, "fallback").map(|v| read(v, d)));
            all.finish()
        }
        _ => return None,
    })
}

fn is_empty_list(v: &Nbt) -> bool {
    matches!(v, Nbt::List(l) if l.is_empty())
}

/// Fields read one after the other: nothing is kept without the required ones.
#[derive(Default)]
struct Gathered {
    fields: Fields,
    wrong: Wrong,
    incomplete: bool,
}

impl Gathered {
    fn required(&mut self, key: &str, r: Read) {
        self.incomplete |= r.value.is_none();
        self.strict(key, Some(r));
    }

    /// An error is told, what could be read stays.
    fn strict(&mut self, key: &str, r: Option<Read>) {
        let Some(r) = r else { return };
        self.wrong.add(r.error);
        self.fields.extend(r.value.map(|v| (key.to_owned(), v)));
    }

    /// A wrong value counts as absent.
    fn lenient(&mut self, key: &str, r: Option<Read>) {
        self.strict(key, r.filter(|r| r.error.is_none()));
    }

    /// Every field of an object read apart.
    fn fields_of(&mut self, r: Read) {
        self.wrong.add(r.error);
        match r.value {
            Some(Nbt::Compound(f)) => self.fields.extend(f),
            _ => self.incomplete = true,
        }
    }

    fn finish(self) -> Read {
        Read { value: (!self.incomplete).then_some(Nbt::Compound(self.fields)), error: self.wrong.message() }
    }
}

/// Parameter of a translation: a number, a boolean, a string, or a text.
fn argument(v: &Nbt, d: Known<'_>) -> Read {
    match v {
        Nbt::Compound(_) | Nbt::List(_) | Nbt::ByteArray(_) | Nbt::IntArray(_) | Nbt::LongArray(_) => read(v, d),
        plain => Read::ok(plain.clone()),
    }
}

/// Text the command reader `parse` must read to its end.
fn compiled(v: Nbt, what: &str, d: Known<'_>, parse: impl FnOnce(&mut Reader<'_>) -> Result<(), CmdError>) -> Read {
    let Some(text) = v.as_str() else { return Read::ok(v) };
    let chars: Vec<char> = text.chars().collect();
    let mut r = Reader::new(&chars, 0);
    let refused = match parse(&mut r) {
        Ok(()) if !r.can_read() => return Read::ok(v),
        Ok(()) => {
            let rest = format!("{}[{}]", r.slice(0, r.cursor), r.slice(r.cursor, chars.len()));
            CmdError { key: "command.trailing_data", args: vec![rest], cursor: None }
        }
        Err(e) => e,
    };
    Read::err(format!("{what}: {text}: {}", told(&refused, &chars, d)))
}

fn selector(v: Nbt, d: Known<'_>) -> Read {
    let Some(data) = d else { return Read::ok(v) };
    compiled(v, "Invalid selector component", d, |r| SelParser::new(r, true, data).parse().map(|_| ()))
}

/// Where an `nbt` content reads: the kind named by `source`, else the first that reads.
fn source(map: &[(String, Nbt)], v: &Nbt, d: Known<'_>) -> Read {
    let of = |kind: &str| {
        let given = match get(map, kind) {
            Some(Nbt::String(s)) => Read::ok(Nbt::String(s.clone())),
            Some(_) => Read::err(NOT_A_STRING),
            None => no_key(kind, v),
        };
        let place = given.then(|v| match kind {
            "entity" => selector(v, d),
            "block" => compiled(v, "Invalid coordinates path", d, |r| crate::args::coords(r, 3, true, false)),
            _ => text_or(identifier(v.as_str().unwrap_or_default())),
        });
        place.map(|v| Nbt::Compound(vec![(kind.to_owned(), v)]))
    };
    chosen(map, "source", &[("entity", "entity"), ("block", "block"), ("storage", "storage")], of)
}

/// What an `object` content shows: a sprite or a player's head.
fn object(map: &[(String, Nbt)], v: &Nbt, d: Known<'_>) -> Read {
    let ident = |key: &str| get(map, key).map(|v| component_value::read(&Shape::Ident, v, d));
    let of = |kind: &str| {
        let mut all = Gathered::default();
        if kind == "atlas" {
            let atlas = ident("atlas");
            let own = Nbt::String("minecraft:blocks".to_owned());
            all.required("sprite", ident("sprite").unwrap_or_else(|| no_key("sprite", v)));
            all.strict("atlas", atlas.map(|r| Read { value: r.value.filter(|v| *v != own), ..r }));
        } else {
            all.required("player", get(map, "player").map_or_else(|| no_key("player", v), |v| profile(v, d)));
            let hat = get(map, "hat").map(|v| component_value::read(&Shape::Bool, v, d));
            all.strict("hat", hat.map(|r| Read { value: r.value.filter(|v| *v == Nbt::Byte(0)), ..r }));
        }
        all.finish()
    };
    chosen(map, "object", &[("atlas", "sprite"), ("player", "player")], of)
}

/// The kind named under `key`, else the first of `kinds` (name, field it cannot do without) that
/// reads.
fn chosen(map: &[(String, Nbt)], key: &str, kinds: &[(&str, &str)], of: impl Fn(&str) -> Read) -> Read {
    match get(map, key) {
        Some(Nbt::String(kind)) if kinds.iter().any(|(k, _)| k == kind) => of(kind),
        Some(Nbt::String(kind)) => Read::err(format!("Unknown element id: {kind}")),
        Some(_) => Read::err(NOT_A_STRING),
        None => kinds
            .iter()
            .filter(|(_, field)| get(map, field).is_some())
            .map(|(kind, _)| of(kind))
            .find(|r| r.error.is_none())
            .unwrap_or_else(|| Read::err(NO_MATCH)),
    }
}

// ---------------------------------------------------------------------------------------------
// Style

/// Style alone, as the `style` argument gives it.
pub(crate) fn style(v: &Nbt, d: Known<'_>) -> Read {
    let Nbt::Compound(map) = v else { return not_a_map(v) };
    let mut out = Vec::new();
    let error = style_into(map, d, &mut out);
    Read { value: Some(Nbt::Compound(out)), error }
}

fn style_into(map: &[(String, Nbt)], d: Known<'_>, out: &mut Fields) -> Option<String> {
    let mut wrong = Wrong::default();
    let mut field = |key: &str, read: &dyn Fn(&Nbt) -> Read| {
        let Some(r) = get(map, key).map(read) else { return };
        wrong.add(r.error);
        out.extend(r.value.map(|v| (key.to_owned(), v)));
    };
    field("color", &text_color);
    field("shadow_color", &|v| shadow_color(v, d));
    for key in ["bold", "italic", "underlined", "strikethrough", "obfuscated"] {
        field(key, &|v| component_value::read(&Shape::Bool, v, d));
    }
    field("click_event", &|v| click_event(v, d));
    field("hover_event", &|v| hover_event(v, d));
    field("insertion", &|v| component_value::read(&Shape::Str(usize::MAX), v, d));
    field("font", &|v| component_value::read(&Shape::Ident, v, d));
    wrong.message()
}

/// Colour: one of the sixteen names, or `#` and hexadecimal digits.
fn text_color(v: &Nbt) -> Read {
    let Some(s) = v.as_str() else { return Read::err(NOT_A_STRING) };
    if rc_text::parse_color(s).is_some() && !s.starts_with('#') {
        return Read::ok(v.clone());
    }
    let Some(digits) = s.strip_prefix('#') else { return Read::err(format!("Invalid color name: {s}")) };
    match i32::from_str_radix(digits, 16) {
        Ok(rgb) if (0..=0xFF_FFFF).contains(&rgb) => Read::ok(Nbt::String(format!("#{rgb:06X}"))),
        Ok(_) => Read::err(format!("Color value out of range: {s}")),
        Err(_) => Read::err(format!("Invalid color value: {s}")),
    }
}

/// Name under `action`, then the fields of that action.
fn action(v: &Nbt, of: impl FnOnce(&str, &[(String, Nbt)], &mut Gathered) -> bool) -> Read {
    let Nbt::Compound(map) = v else { return not_a_map(v) };
    let name = match get(map, "action") {
        None => return no_key("action", v),
        Some(Nbt::String(s)) => s,
        Some(_) => return Read::err(NOT_A_STRING),
    };
    let mut all = Gathered::default();
    all.fields.push(("action".to_owned(), Nbt::String(name.clone())));
    if of(name, map, &mut all) { all.finish() } else { Read::err(format!("Unknown element name: {name}")) }
}

fn click_event(v: &Nbt, d: Known<'_>) -> Read {
    let mut forbidden = false;
    let r = action(v, |name, map, all| {
        let given = |key: &str| get(map, key).map_or_else(|| no_key(key, v), |v| Read::ok(v.clone()));
        let as_shape = |key: &str, shape: &Shape| given(key).then(|v| component_value::read(shape, &v, d));
        let any = Shape::Str(usize::MAX);
        match name {
            "open_url" => all.required("url", as_shape("url", &any).then(address)),
            "open_file" => forbidden = true,
            "run_command" | "suggest_command" => all.required("command", as_shape("command", &any).then(chat_text)),
            "change_page" => all.required("page", as_shape("page", &Shape::Int(1, i32::MAX, Say::Positive))),
            "copy_to_clipboard" => all.required("value", as_shape("value", &any)),
            "show_dialog" => all.required("dialog", given("dialog").then(|v| dialog(v, d))),
            "custom" => {
                all.required("id", as_shape("id", &Shape::Ident));
                all.strict("payload", get(map, "payload").map(|v| Read::ok(v.clone())));
            }
            _ => return false,
        }
        true
    });
    if forbidden { Read::err("Click event type not allowed: OPEN_FILE") } else { r }
}

/// Dialog named, or written in place (whose own fields are not checked here).
fn dialog(v: Nbt, d: Known<'_>) -> Read {
    match &v {
        Nbt::Compound(map) => match get(map, "type") {
            Some(kind) => text_or(named("minecraft:dialog_type", kind, d)).map(|kind| {
                let fields = map.iter().map(|(k, v)| (k.clone(), if k == "type" { kind.clone() } else { v.clone() }));
                Nbt::Compound(fields.collect())
            }),
            None => no_key("type", &v),
        },
        Nbt::String(_) => component_value::read(&Shape::Held("minecraft:dialog"), &v, d),
        _ => not_a_map(&v),
    }
}

fn chat_text(v: Nbt) -> Read {
    let refused = v.as_str().and_then(|s| s.chars().find(|&c| !rc_text::allowed_chat_char(c)));
    match refused {
        Some(c) => Read::err(format!("Disallowed chat character: '{c}'")),
        None => Read::ok(v),
    }
}

fn address(v: Nbt) -> Read {
    let Some(url) = v.as_str() else { return Read::ok(v) };
    if rc_text::valid_url(url) {
        return Read::ok(v);
    }
    let reason = match uri_error(url) {
        Some((reason, at)) => format!("{reason} at index {at}: {url}"),
        None => match url.split_once(':') {
            Some(_) => format!("Unsupported protocol in URI: {url}: {url}"),
            None => format!("Missing protocol in URI: {url}: {url}"),
        },
    };
    Read::err(reason)
}

/// First thing wrong in the syntax of an address, and where; `None`: it is well formed.
fn uri_error(url: &str) -> Option<(&'static str, usize)> {
    let chars: Vec<char> = url.chars().collect();
    let until = |from: usize, stops: &str| {
        chars[from..].iter().position(|&c| stops.contains(c)).map_or(chars.len(), |i| from + i)
    };
    let word = |c: char| c.is_ascii_alphanumeric();
    let allowed = |c: char, more: &str| {
        word(c) || c == '%' || "_-!.~'()*,;:$&+=@".contains(c) || more.contains(c) || (!c.is_ascii() && !c.is_control())
    };
    let bad =
        |from: usize, to: usize, more: &str| chars[from..to].iter().position(|&c| !allowed(c, more)).map(|i| from + i);
    let colon = until(0, "/?#:");
    let mut at = 0;
    if chars.get(colon) == Some(&':') {
        if colon == 0 {
            return Some(("Expected scheme name", 0));
        }
        let scheme = |i: usize, c: char| if i == 0 { c.is_ascii_alphabetic() } else { word(c) || "+-.".contains(c) };
        if let Some(i) = (0..colon).find(|&i| !scheme(i, chars[i])) {
            return Some(("Illegal character in scheme name", i));
        }
        at = colon + 1;
        if chars.get(at) != Some(&'/') {
            let end = until(at, "#");
            if end == at {
                return Some(("Expected scheme-specific part", at));
            }
            return bad(at, end, "?/[]").map(|i| ("Illegal character in opaque part", i));
        }
    }
    if chars[at..].starts_with(&['/', '/']) {
        at += 2;
        let end = until(at, "/?#");
        if end == at && end == chars.len() {
            return Some(("Expected authority", at));
        }
        if let Some(i) = bad(at, end, "[]") {
            return Some(("Illegal character in authority", i));
        }
        at = end;
    }
    let path = until(at, "?#");
    if let Some(i) = bad(at, path, "/") {
        return Some(("Illegal character in path", i));
    }
    let mut end = path;
    if chars.get(path) == Some(&'?') {
        end = until(path + 1, "#");
        if let Some(i) = bad(path + 1, end, "?/[]") {
            return Some(("Illegal character in query", i));
        }
    }
    let fragment = (end + 1).min(chars.len());
    bad(fragment, chars.len(), "?/[]").map(|i| ("Illegal character in fragment", i))
}

fn hover_event(v: &Nbt, d: Known<'_>) -> Read {
    action(v, |name, map, all| {
        match name {
            "show_text" => {
                all.required("value", get(map, "value").map_or_else(|| no_key("value", v), |v| read(v, d)));
            }
            "show_item" => {
                let mut fields = Vec::new();
                all.incomplete |= !template_into(map, v, d, &mut fields, &mut all.wrong);
                all.fields.append(&mut fields);
            }
            "show_entity" => {
                let id = get(map, "id").map_or_else(|| no_key("id", v), |v| text_or(named(ENTITY, v, d)));
                all.required("id", id);
                all.required("uuid", get(map, "uuid").map_or_else(|| no_key("uuid", v), |v| uuid(v, d)));
                all.strict("name", get(map, "name").map(|v| read(v, d)));
            }
            _ => return false,
        }
        true
    })
}

/// Entity identifier: four integers, or its text.
fn uuid(v: &Nbt, d: Known<'_>) -> Read {
    ints(v, 4, d).or_else(|| match v.as_str() {
        Some(s) => match uuid_ints(s) {
            Some(ints) => Read::ok(Nbt::IntArray(ints.to_vec())),
            None => Read::err(format!("Invalid UUID {s}: Invalid UUID string: {s}")),
        },
        None => Read::err(NOT_A_STRING),
    })
}

/// The four integers of a UUID written in text (five hexadecimal groups, each cut to its size).
pub(crate) fn uuid_ints(s: &str) -> Option<[i32; 4]> {
    let groups: Vec<&str> = s.split('-').collect();
    if groups.len() != 5 || s.len() > 36 {
        return None;
    }
    let mut bits = 0u128;
    for (group, size) in groups.iter().zip([32u32, 16, 16, 16, 48]) {
        if group.is_empty() || !group.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let v = u64::from_str_radix(group, 16).ok()?;
        bits = bits << size | u128::from(v) & ((1 << size) - 1);
    }
    Some([96, 64, 32, 0].map(|shift| (bits >> shift) as u32 as i32))
}

/// Characters of a canonical text once written in JSON.
pub(crate) fn json_len(v: &Nbt) -> usize {
    fn string(s: &str) -> usize {
        let of = |c: char| match c {
            '"' | '\\' | '\n' | '\r' | '\t' | '\u{8}' | '\u{c}' => 2,
            c if c < ' ' || matches!(c, '\u{2028}' | '\u{2029}') => 6,
            c => c.len_utf16(),
        };
        2 + s.chars().map(of).sum::<usize>()
    }
    match v {
        Nbt::String(s) => string(s),
        // Written `true` or `false` in the fields a byte stands for.
        Nbt::Byte(b) => {
            if *b == 0 {
                5
            } else {
                4
            }
        }
        Nbt::Compound(f) => {
            1 + f.iter().map(|(k, v)| string(k) + 2 + json_len(v)).sum::<usize>() + usize::from(f.is_empty())
        }
        Nbt::Float(f) => crate::javafmt::jf(*f).len(),
        Nbt::Double(f) => crate::javafmt::jd(*f).len(),
        v => match elements(v) {
            Some(l) => 1 + l.iter().map(|v| 1 + json_len(v)).sum::<usize>() + usize::from(l.is_empty()),
            None => tag_text(v).trim_end_matches(['L', 's']).len(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uuids_are_cut_like_javas() {
        assert_eq!(uuid_ints("00000001-0000-0002-0000-000300000004"), Some([1, 2, 3, 4]));
        assert_eq!(uuid_ints("1-0-2-0-300000004"), Some([1, 2, 3, 4]));
        assert_eq!(uuid_ints("1-2-3-4"), None);
        assert_eq!(uuid_ints("x-0-2-0-3"), None);
    }

    #[test]
    fn length_once_in_json() {
        let v = Nbt::Compound(vec![
            ("text".into(), Nbt::String("a\"b".into())),
            ("bold".into(), Nbt::Byte(1)),
            ("extra".into(), Nbt::List(vec![Nbt::String("c".into())])),
        ]);
        // {"text":"a\"b","bold":true,"extra":["c"]}
        assert_eq!(json_len(&v), r#"{"text":"a\"b","bold":true,"extra":["c"]}"#.len());
        assert_eq!(json_len(&Nbt::Compound(Vec::new())), 2);
    }
}
