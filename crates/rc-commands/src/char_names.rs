//! Characters designated by name (`\N{…}` of the command SNBT), with the names the game knows.

/// Code points assigned without a proper name in Java's name table: it only knows them
/// in the form "BLOCK HEX" (`CJK UNIFIED IDEOGRAPHS 4E00`) and refuses their constructed names
/// (`HANGUL SYLLABLE GA`). Taken from the Java 25 runtime shipped with the game (surrogates,
/// impossible in a Rust string, stay refused).
const JAVA_UNNAMED: [(u32, u32, &str); 18] = [
    (0x84, 0x84, "LATIN 1 SUPPLEMENT"),
    (0x3400, 0x4DBF, "CJK UNIFIED IDEOGRAPHS EXTENSION A"),
    (0x4E00, 0x9FFF, "CJK UNIFIED IDEOGRAPHS"),
    (0xAC00, 0xD7A3, "HANGUL SYLLABLES"),
    (0xE000, 0xF8FF, "PRIVATE USE AREA"),
    (0x17000, 0x187F7, "TANGUT"),
    (0x18D00, 0x18D08, "TANGUT SUPPLEMENT"),
    (0x20000, 0x2A6DF, "CJK UNIFIED IDEOGRAPHS EXTENSION B"),
    (0x2A700, 0x2B739, "CJK UNIFIED IDEOGRAPHS EXTENSION C"),
    (0x2B740, 0x2B81D, "CJK UNIFIED IDEOGRAPHS EXTENSION D"),
    (0x2B820, 0x2CEA1, "CJK UNIFIED IDEOGRAPHS EXTENSION E"),
    (0x2CEB0, 0x2EBE0, "CJK UNIFIED IDEOGRAPHS EXTENSION F"),
    (0x2EBF0, 0x2EE5D, "CJK UNIFIED IDEOGRAPHS EXTENSION I"),
    (0x30000, 0x3134A, "CJK UNIFIED IDEOGRAPHS EXTENSION G"),
    (0x31350, 0x323AF, "CJK UNIFIED IDEOGRAPHS EXTENSION H"),
    (0xF0000, 0xFFFFD, "SUPPLEMENTARY PRIVATE USE AREA A"),
    (0x100000, 0x10FFFD, "SUPPLEMENTARY PRIVATE USE AREA B"),
    (0xD800, 0xDFFF, "SURROGATES"),
];

/// Control characters that Java's table names (names of the old standard) and that
/// `unicode_names2` does not name; those whose name carries parentheses (`LINE FEED (LF)`)
/// are outside the grammar of `\N{…}` and omitted.
const JAVA_CONTROLS: [(u32, &str); 60] = [
    (0x0, "NULL"),
    (0x1, "START OF HEADING"),
    (0x2, "START OF TEXT"),
    (0x3, "END OF TEXT"),
    (0x4, "END OF TRANSMISSION"),
    (0x5, "ENQUIRY"),
    (0x6, "ACKNOWLEDGE"),
    (0x7, "BEL"),
    (0x8, "BACKSPACE"),
    (0x9, "CHARACTER TABULATION"),
    (0xB, "LINE TABULATION"),
    (0xE, "SHIFT OUT"),
    (0xF, "SHIFT IN"),
    (0x10, "DATA LINK ESCAPE"),
    (0x11, "DEVICE CONTROL ONE"),
    (0x12, "DEVICE CONTROL TWO"),
    (0x13, "DEVICE CONTROL THREE"),
    (0x14, "DEVICE CONTROL FOUR"),
    (0x15, "NEGATIVE ACKNOWLEDGE"),
    (0x16, "SYNCHRONOUS IDLE"),
    (0x17, "END OF TRANSMISSION BLOCK"),
    (0x18, "CANCEL"),
    (0x19, "END OF MEDIUM"),
    (0x1A, "SUBSTITUTE"),
    (0x1B, "ESCAPE"),
    (0x1C, "INFORMATION SEPARATOR FOUR"),
    (0x1D, "INFORMATION SEPARATOR THREE"),
    (0x1E, "INFORMATION SEPARATOR TWO"),
    (0x1F, "INFORMATION SEPARATOR ONE"),
    (0x7F, "DELETE"),
    (0x80, "PADDING CHARACTER"),
    (0x81, "HIGH OCTET PRESET"),
    (0x82, "BREAK PERMITTED HERE"),
    (0x83, "NO BREAK HERE"),
    (0x86, "START OF SELECTED AREA"),
    (0x87, "END OF SELECTED AREA"),
    (0x88, "CHARACTER TABULATION SET"),
    (0x89, "CHARACTER TABULATION WITH JUSTIFICATION"),
    (0x8A, "LINE TABULATION SET"),
    (0x8B, "PARTIAL LINE FORWARD"),
    (0x8C, "PARTIAL LINE BACKWARD"),
    (0x8D, "REVERSE LINE FEED"),
    (0x8E, "SINGLE SHIFT TWO"),
    (0x8F, "SINGLE SHIFT THREE"),
    (0x90, "DEVICE CONTROL STRING"),
    (0x91, "PRIVATE USE ONE"),
    (0x92, "PRIVATE USE TWO"),
    (0x93, "SET TRANSMIT STATE"),
    (0x94, "CANCEL CHARACTER"),
    (0x95, "MESSAGE WAITING"),
    (0x96, "START OF GUARDED AREA"),
    (0x97, "END OF GUARDED AREA"),
    (0x98, "START OF STRING"),
    (0x99, "SINGLE GRAPHIC CHARACTER INTRODUCER"),
    (0x9A, "SINGLE CHARACTER INTRODUCER"),
    (0x9B, "CONTROL SEQUENCE INTRODUCER"),
    (0x9C, "STRING TERMINATOR"),
    (0x9D, "OPERATING SYSTEM COMMAND"),
    (0x9E, "PRIVACY MESSAGE"),
    (0x9F, "APPLICATION PROGRAM COMMAND"),
];

/// Code points added after the Unicode version of Java 25 (`unicode_names2` 4 names them,
/// Java considers them unassigned and refuses their name).
const JAVA_UNASSIGNED: [(u32, u32); 45] = [
    (0x88F, 0x88F),
    (0xC5C, 0xC5C),
    (0xCDC, 0xCDC),
    (0x1ACF, 0x1ADD),
    (0x1AE0, 0x1AEB),
    (0x20C1, 0x20C1),
    (0x2B96, 0x2B96),
    (0xA7CE, 0xA7CF),
    (0xA7D2, 0xA7D2),
    (0xA7D4, 0xA7D4),
    (0xA7F1, 0xA7F1),
    (0xFBC3, 0xFBD2),
    (0xFD90, 0xFD91),
    (0xFDC8, 0xFDCE),
    (0x10940, 0x10959),
    (0x10EC5, 0x10EC7),
    (0x10ED0, 0x10ED8),
    (0x10EFA, 0x10EFB),
    (0x11B60, 0x11B67),
    (0x11DB0, 0x11DDB),
    (0x11DE0, 0x11DE9),
    (0x16EA0, 0x16EB8),
    (0x16EBB, 0x16ED3),
    (0x16FF2, 0x16FF6),
    (0x18D80, 0x18DF2),
    (0x1CCFA, 0x1CCFC),
    (0x1CEBA, 0x1CED0),
    (0x1CEE0, 0x1CEF0),
    (0x1E6C0, 0x1E6DE),
    (0x1E6E0, 0x1E6F5),
    (0x1E6FE, 0x1E6FF),
    (0x1F6D8, 0x1F6D8),
    (0x1F777, 0x1F77A),
    (0x1F8D0, 0x1F8D8),
    (0x1FA54, 0x1FA57),
    (0x1FA8A, 0x1FA8A),
    (0x1FA8E, 0x1FA8E),
    (0x1FAC8, 0x1FAC8),
    (0x1FACD, 0x1FACD),
    (0x1FAEA, 0x1FAEA),
    (0x1FAEF, 0x1FAEF),
    (0x1FBFA, 0x1FBFA),
    (0x2B73A, 0x2B73F),
    (0x2CEA2, 0x2CEAD),
    (0x323B0, 0x33479),
];

/// Lookup by name like Java: case-insensitive, edge whitespace removed; exact proper name
/// (no alias), or "BLOCK HEX" (uppercase hexadecimal without leading zero) for a code
/// point without a proper name. Java 25 table (Unicode 16): named controls, additions of Unicode 17
/// unknown.
pub(crate) fn char_by_name(name: &str) -> Option<char> {
    let n = name.trim_matches(|c: char| c <= ' ').to_ascii_uppercase();
    if let Some(&(cp, _)) = JAVA_CONTROLS.iter().find(|c| c.1 == n) {
        return char::from_u32(cp);
    }
    let unnamed = |cp: u32| {
        JAVA_UNNAMED
            .iter()
            .find(|r| (r.0..=r.1).contains(&cp))
            .map(|r| r.2)
            .or_else(|| JAVA_UNASSIGNED.iter().any(|r| (r.0..=r.1).contains(&cp)).then_some(""))
    };
    if let Some((block, hex)) = n.rsplit_once(' ')
        && let Ok(cp) = u32::from_str_radix(hex, 16)
        && unnamed(cp).is_some_and(|b| !b.is_empty() && b == block)
        && format!("{cp:X}") == hex
    {
        return char::from_u32(cp);
    }
    let c = unicode_names2::character(&n)?;
    (unnamed(c as u32).is_none() && unicode_names2::name(c)?.to_string() == n).then_some(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `\N{…}` accepts exactly the names Java accepts (taken from the game's Java 25 runtime).
    #[test]
    fn character_names_java() {
        // Without a proper name: "BLOCK HEX" form only, constructed names refused.
        assert_eq!(char_by_name("HANGUL SYLLABLE GA"), None);
        assert_eq!(char_by_name("CJK UNIFIED IDEOGRAPH-4E00"), None);
        assert_eq!(char_by_name("TANGUT IDEOGRAPH-17000"), None);
        assert_eq!(char_by_name("CJK UNIFIED IDEOGRAPHS 4E00"), Some('\u{4E00}'));
        assert_eq!(char_by_name("cjk unified ideographs 4e00"), Some('\u{4E00}'));
        assert_eq!(char_by_name("HANGUL SYLLABLES AC00"), Some('가'));
        assert_eq!(char_by_name("TANGUT 17000"), Some('\u{17000}'));
        assert_eq!(char_by_name("PRIVATE USE AREA E000"), Some('\u{E000}'));
        assert_eq!(char_by_name("CJK UNIFIED IDEOGRAPHS 04E00"), None);
        assert_eq!(char_by_name("CJK UNIFIED IDEOGRAPHS +4E00"), None);
        assert_eq!(char_by_name("BASIC LATIN 41"), None);
        // Listed one by one in the Unicode database: Java names them.
        assert_eq!(char_by_name("CJK COMPATIBILITY IDEOGRAPH-F900"), Some('\u{F900}'));
        assert_eq!(char_by_name("KHITAN SMALL SCRIPT CHARACTER-18B00"), Some('\u{18B00}'));
        assert_eq!(char_by_name("NUSHU CHARACTER-1B170"), Some('\u{1B170}'));
        assert_eq!(char_by_name("  latin small letter a  "), Some('a'));
        // Controls named by Java; Unicode 17 additions unknown to Java 25.
        assert_eq!(char_by_name("NULL"), Some('\0'));
        assert_eq!(char_by_name("escape"), Some('\u{1B}'));
        assert_eq!(char_by_name("SIDETIC LETTER N01"), None);
        assert_eq!(char_by_name("CJK UNIFIED IDEOGRAPH-323B0"), None);
    }

    /// Full comparison with the official game's table (`target/g3f10/java-names.txt`, a list
    /// extracted from the official game, outside the repository): to run by hand after an `unicode_names2` bump.
    #[test]
    #[ignore = "Java table outside the repository"]
    fn character_names_full_table() {
        let p = concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/g3f10/java-names.txt");
        let text = std::fs::read_to_string(p).expect("Java table missing");
        let mut java = hashbrown::HashMap::new();
        for l in text.lines() {
            let (h, n) = l.split_once(' ').unwrap();
            java.insert(u32::from_str_radix(h, 16).unwrap(), n.to_owned());
        }
        let ok_chars = |n: &str| n.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | ' '));
        let mut bad = Vec::new();
        for (&cp, n) in &java {
            if ok_chars(n) && char_by_name(n).map(|c| c as u32) != Some(cp) {
                bad.push(format!("Java {cp:X} {n}"));
            }
        }
        for c in (0..=0x10FFFFu32).filter_map(char::from_u32) {
            if let Some(n) = unicode_names2::name(c).map(|n| n.to_string())
                && java.get(&(c as u32)) != Some(&n)
                && char_by_name(&n).is_some()
            {
                bad.push(format!("Rust {:X} {n}", c as u32));
            }
        }
        bad.sort();
        assert!(bad.is_empty(), "{} differences: {:?}", bad.len(), &bad[..bad.len().min(40)]);
    }
}
