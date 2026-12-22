//! Rules on texts, which stop being JSON inside a text: 4290, 4291, 4292.

use std::net::Ipv6Addr;

use super::json::Json;
use crate::ranges::*;

pub(crate) const RULES: &[Rule] = &[
    rule(4290, 0, Kind::DataComponents, hold_lone_pages),
    fallible_rule(4290, 0, Kind::TextComponent, json_to_data).layouts(&[Kind::TextComponent]),
    // One pass for the three: a text that the first one uncovers keeps its old form.
    fallible_rule(4291, 0, Kind::TextComponent, legacy_hover_event),
    rule(4291, 0, Kind::TextComponent, flags_in_texts).nth(1).same_pass(),
    fallible_rule(4292, 0, Kind::TextComponent, hover_and_click_events).layouts(&[Kind::TextComponent]).same_pass(),
    rule(4307, 0, Kind::DataComponents, free_lone_pages).nth(1),
];

/// 4290: a text holds structured data, no longer JSON. One that is not JSON is taken as it is.
fn json_to_data(component: &mut Nbt, step: &Step<'_>) -> Fixed {
    let Some(data) = component.as_str().and_then(Json::parse).and_then(Json::into_nbt) else { return Ok(()) };
    *component = data;
    // The game fails here on a number or a flag alone, which is no text component.
    step.read_again(Kind::TextComponent, component, &[])
}

/// Marks a page that [`hold_lone_pages`] has changed.
const LONE: &str = "\u{1}lone page";

/// Before 4290: a page of a book is a text, or a compound that holds it in `raw`. Once it is data,
/// a text alone would be taken for the second form, which the game does not do before it reads the
/// book again. It has the second form for the time of the rules on what texts hold.
fn hold_lone_pages(components: &mut Nbt, _: &Step<'_>) {
    for page in pages(components).filter(|page| matches!(page, Nbt::String(_))) {
        let lone = std::mem::replace(page, compound([(LONE, Nbt::Byte(1))]));
        set(page, "raw", lone);
    }
}

/// After 4307: the end of [`hold_lone_pages`].
fn free_lone_pages(components: &mut Nbt, _: &Step<'_>) {
    pages(components).for_each(free_lone_page);
}

/// The text alone again, if `page` is one that [`hold_lone_pages`] has changed.
pub(crate) fn free_lone_page(page: &mut Nbt) {
    if page.get(LONE).is_some()
        && let Some(lone) = remove(page, "raw")
    {
        *page = lone;
    }
}

/// The pages of a written book.
fn pages(components: &mut Nbt) -> impl Iterator<Item = &mut Nbt> {
    let book = field_mut(components, "minecraft:written_book_content");
    book.and_then(|book| list_mut(book, "pages")).into_iter().flatten()
}

// ---- 4291 ----

/// 4291: a hover event of before 1.16 has a `value` in place of `contents`. A text to show is the
/// same in both; an item or an entity is not, and the text says what the event was.
fn legacy_hover_event(component: &mut Nbt, step: &Step<'_>) -> Fixed {
    // Put aside or not; as it was read, without what the map completes in its `contents`.
    let old = unread(component, "hoverEvent").or_else(|| component.get("hoverEvent"));
    let Some(old) = old.filter(|event| event.get("value").is_some()) else { return Ok(()) };
    let event = if text_or(old, "action", "") == "show_text" {
        let mut event = old.clone();
        rename(&mut event, "value", "contents");
        event
    } else {
        let json = Json::from_nbt(old).ok_or("a hover event with a number that JSON cannot hold")?;
        let shown = compound([("text", text(format!("Legacy hoverEvent: {}", json.write(true))))]);
        compound([("action", text("show_text")), ("contents", shown)])
    };
    forget(component, "hoverEvent");
    set(component, "hoverEvent", event);
    step.read_again(Kind::TextComponent, component, &["hoverEvent"])
}

/// 4291: a style written as a text becomes a flag.
fn flags_in_texts(component: &mut Nbt, _: &Step<'_>) {
    for name in ["bold", "italic", "underlined", "strikethrough", "obfuscated"] {
        if let Some(style) = field_mut(component, name)
            && let Some(written) = style.as_str()
        {
            *style = Nbt::Byte(written.eq_ignore_ascii_case("true").into());
        }
    }
}

// ---- 4292 ----

/// 4292: `hoverEvent` and `clickEvent` become `hover_event` and `click_event`, each action with
/// fields of its own. An event that did not read keeps its old name, unless the other one is there.
/// A text with neither is not read again: a `hover_event` it already has stays out of sight.
fn hover_and_click_events(component: &mut Nbt, step: &Step<'_>) -> Fixed {
    if component.get("hoverEvent").is_none() && component.get("clickEvent").is_none() {
        set_aside(component, "hover_event");
        return Ok(());
    }
    if let Some(event) = field_mut(component, "hoverEvent")
        && text_or(event, "action", "") == "show_text"
        && let Some(shown) = field_mut(event, "contents")
    {
        write_unvisited(shown)?;
    }
    step.write_out(Kind::TextComponent, component, &[])?;
    if let Some(mut event) = remove(component, "hoverEvent") {
        update_hover_event(&mut event);
        set(component, "hover_event", event);
    }
    if let Some(mut event) = remove(component, "clickEvent")
        && update_click_event(&mut event)
    {
        set(component, "click_event", event);
    }
    step.read_again(Kind::TextComponent, component, &[])
}

/// What the game does to a text that 4291 has just uncovered: no rule visits it, but as it is
/// written its hover event takes its new name, with the new form of what the map lists in it, and
/// the old one stays beside as it was read. Nothing changes in a text already converted.
fn write_unvisited(component: &mut Nbt) -> Fixed {
    if let Nbt::List(parts) = component {
        return parts.iter_mut().try_for_each(write_unvisited);
    }
    for name in ["extra", "separator"] {
        if let Some(part) = field_mut(component, name) {
            write_unvisited(part)?;
        }
    }
    let Some(mut read) = remove(component, "hoverEvent") else { return Ok(()) };
    let mut event = unread(component, "hoverEvent").unwrap_or(&read).clone();
    match text_or(&read, "action", "") {
        "show_text" => {
            if let Some(mut shown) = remove(&mut read, "contents") {
                write_unvisited(&mut shown)?;
                set(&mut event, "value", shown);
            }
        }
        "show_entity" => {
            if let Some(entity) = remove(&mut read, "type") {
                set(&mut event, "id", entity);
            }
            if let Some(mut name) = remove(&mut read, "name") {
                write_unvisited(&mut name)?;
                set(&mut event, "name", name);
            }
        }
        _ => return Err("an item shown by a text of a hover event of before 1.16"),
    }
    set(component, "hover_event", event);
    Ok(())
}

/// What `contents` held is now in the event itself.
fn update_hover_event(event: &mut Nbt) {
    match text_or(event, "action", "") {
        "show_text" => rename(event, "contents", "value"),
        "show_item" => spread_contents(event, &["id", "count", "components"]),
        "show_entity" => {
            spread_contents(event, &["id", "type", "name"]);
            rename(event, "id", "uuid");
            rename(event, "type", "id");
        }
        _ => {}
    }
}

/// Puts the fields `names` of the `contents` of `event` in the event; the others are lost.
fn spread_contents(event: &mut Nbt, names: &[&str]) {
    let Some(mut contents) = remove(event, "contents") else { return };
    for name in names {
        if let Some(value) = remove(&mut contents, name) {
            set(event, name, value);
        }
    }
}

/// The `value` of a click event takes the name of what it is. `false`: the game drops the event,
/// since a click would do nothing.
fn update_click_event(event: &mut Nbt) -> bool {
    let value = text_or(event, "value", "");
    let name = match text_or(event, "action", "") {
        "open_url" if is_web_address(value) => "url",
        "open_file" => "path",
        "run_command" | "suggest_command" if value.chars().all(|c| c >= ' ' && c != '\u{7f}' && c != '§') => "command",
        "change_page" => {
            let Some(page) = event.get("value").and_then(page_number) else { return false };
            remove(event, "value");
            set(event, "page", Nbt::Int(page.max(1)));
            return true;
        }
        "open_url" | "run_command" | "suggest_command" => return false,
        _ => return true,
    };
    rename(event, "value", name);
    true
}

/// A number, or a text that Java reads as an int: a sign at most, then digits of any writing system.
fn page_number(value: &Nbt) -> Option<i32> {
    let Some(written) = value.as_str() else { return as_i32(value) };
    let to_ascii = |c: char| {
        let zero = ZEROS.iter().find(|&&zero| (zero..zero + 10).contains(&u32::from(c)));
        zero.and_then(|zero| char::from_digit(u32::from(c) - zero, 10)).unwrap_or(c)
    };
    written.chars().map(to_ascii).collect::<String>().parse().ok()
}

/// The digit zero of each writing system but ours, among the characters of one UTF-16 unit.
const ZEROS: [u32; 36] = [
    0x660, 0x6f0, 0x7c0, 0x966, 0x9e6, 0xa66, 0xae6, 0xb66, 0xbe6, 0xc66, 0xce6, 0xd66, 0xde6, 0xe50, 0xed0, 0xf20,
    0x1040, 0x1090, 0x17e0, 0x1810, 0x1946, 0x19d0, 0x1a80, 0x1a90, 0x1b50, 0x1bb0, 0x1c40, 0x1c50, 0xa620, 0xa8d0,
    0xa900, 0xa9d0, 0xa9f0, 0xaa50, 0xabf0, 0xff10,
];

// ---- Web addresses ----

/// Punctuation allowed in the query and the fragment of an address, besides [`has_only`]'s.
const IN_QUERY: &str = ";/?:@&=+$,[]";

/// The game would open `address`: it is an `http` or `https` one, well formed for Java (RFC 2396
/// with IPv6 hosts, and characters that are not ASCII).
fn is_web_address(address: &str) -> bool {
    let Some((scheme, rest)) = address.split_once(':') else { return false };
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return false;
    }
    let (located, fragment) = rest.split_once('#').unwrap_or((rest, ""));
    if !has_only(fragment, IN_QUERY) {
        return false;
    }
    if !located.starts_with('/') {
        return !located.is_empty() && has_only(located, IN_QUERY);
    }
    let mut path = located;
    if let Some(after) = located.strip_prefix("//") {
        let (host, after_host) = after.split_at(after.find(['/', '?']).unwrap_or(after.len()));
        // The host may be missing, but not everything.
        let good_host = if host.is_empty() { rest != "//" } else { has_only(host, "$,;:@&=+") || is_ipv6_host(host) };
        if !good_host {
            return false;
        }
        path = after_host;
    }
    let (path, query) = path.split_once('?').unwrap_or((path, ""));
    has_only(path, ";/:@&=+$,") && has_only(query, IN_QUERY)
}

/// `host` is an IPv6 address in brackets, perhaps with a zone, a user before and a port after.
fn is_ipv6_host(host: &str) -> bool {
    let (user, host) = host.split_once('@').unwrap_or(("", host));
    let Some((address, port)) = host.strip_prefix('[').and_then(|host| host.split_once(']')) else { return false };
    let (address, zone) = address.split_once('%').unwrap_or((address, "none"));
    let is_port =
        |port: &str| port.is_empty() || (port.bytes().all(|b| b.is_ascii_digit()) && port.parse::<i32>().is_ok());
    has_only(user, ";:&=+$,")
        && without_leading_zeros(address).parse::<Ipv6Addr>().is_ok()
        && !zone.is_empty()
        && zone.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.')
        && (port.is_empty() || port.strip_prefix(':').is_some_and(is_port))
}

/// An IPv6 address whose last part, when written like an IPv4 one, has no zeros in front of its
/// numbers: Java reads through them, Rust does not.
fn without_leading_zeros(address: &str) -> String {
    let (groups, last) = address.split_at(address.rfind(':').map_or(0, |at| at + 1));
    if !last.contains('.') {
        return address.to_owned();
    }
    let shorter = |number: &str| match number.trim_start_matches('0') {
        "" if !number.is_empty() => "0".to_owned(),
        rest => rest.to_owned(),
    };
    format!("{groups}{}", last.split('.').map(shorter).collect::<Vec<_>>().join("."))
}

/// `part` of an address holds nothing but letters, digits, `-_.!~*'()`, characters of `others`,
/// `%` with two hexadecimal digits, and visible characters that are not ASCII.
fn has_only(part: &str, others: &str) -> bool {
    let mut chars = part.chars();
    while let Some(c) = chars.next() {
        let allowed = match c {
            '%' => (0..2).all(|_| chars.next().is_some_and(|c| c.is_ascii_hexdigit())),
            '\0'..='\u{9f}' => c.is_ascii_alphanumeric() || "-_.!~*'()".contains(c) || others.contains(c),
            _ => !c.is_whitespace(),
        };
        if !allowed {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Beyond the reference case `chunk_4291_to4292_web_addresses`.
    #[test]
    fn addresses_the_game_opens() {
        for address in [
            "http://[::1]",
            "https://u:p@[fe80::1%eth0]:8080/a?b#c",
            "http://[1::2]:",
            "http://[::01.2.3.4]/",
            "http://[::1.2.3.004]",
            "http://[1:2:3:4:5:6:001.2.3.4]",
            "http://[::000.0.0.0]",
            "http://é/%2F",
            "http:a",
            "http:/a",
            "http:///a",
            "http://?",
            "http://#",
            "http://a?[b]#[c]",
        ] {
            assert!(is_web_address(address), "{address}");
        }
        for address in [
            "http://[::1",
            "http://[::1]a",
            "http://[::1]:a",
            "http://[::1]:9999999999",
            "http://[::1%]",
            "http://[%e]",
            "http://[::1..2.3]",
            "http://[::0256.1.1.1]",
            "http://a%2/",
            "http://a/\u{a0}",
            "http://a/[b]",
            "http:",
            "http://",
            "http:#a",
            "ftp://a",
            "a",
        ] {
            assert!(!is_web_address(address), "{address}");
        }
    }

    #[test]
    fn pages_in_every_form() {
        for (value, page) in [
            (text("+12"), Some(12)),
            (text("-3"), Some(-3)),
            (text("\u{663}\u{ff11}0"), Some(310)),
            (text("2147483648"), None),
            (text(" 1"), None),
            (text("+"), None),
            (text(""), None),
            (Nbt::Long((1 << 32) + 5), Some(5)),
            (Nbt::Double(2.9), Some(2)),
            (Nbt::List(Vec::new()), None),
        ] {
            assert_eq!(page_number(&value), page, "{value:?}");
        }
    }
}
