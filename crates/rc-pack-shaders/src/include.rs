//! Names of the files a shader text includes.

use rc_assets::source::parse_id;

/// Identifiers of the `#include` lines of `text`. Conditions are not evaluated and commented-out lines count
/// too: one name too many only has a program judged for nothing, one missing would leave out a program the pack
/// changes. A name that is no identifier never leads to a file: left out.
pub(crate) fn includes(text: &str) -> Vec<String> {
    let joined = text.replace("\\\r\n", "").replace("\\\n", "");
    let mut out = Vec::new();
    for (at, _) in joined.match_indices('#') {
        let Some(rest) = skip_blank(&joined[at + 1..]).strip_prefix("include") else { continue };
        let rest = rest.trim_start_matches([' ', '\t']);
        let name = match rest.as_bytes().first() {
            Some(b'<') => rest[1..].split_once('>'),
            Some(b'"') => rest[1..].split_once('"'),
            _ => None,
        };
        out.extend(name.and_then(|(name, _)| parse_id(name)));
    }
    out
}

/// After the spaces and the comments `/* */` that may separate `#` from its word.
fn skip_blank(mut text: &str) -> &str {
    loop {
        text = text.trim_start_matches([' ', '\t']);
        let Some((_, after)) = text.strip_prefix("/*").and_then(|t| t.split_once("*/")) else { return text };
        text = after;
    }
}
