//! Equivalence proofs of the compact JSON reader against the old allocating one: crafted texts
//! (escapes, keys written twice, long numbers and keys, every error), and every JSON file of the
//! jar against a rendering digest frozen with the old reader. Game data required for the last
//! one (jar 26.3 and rc-data cache); absent: skipped, except `RUSTCRAFT_OPT_REQUIRE=1`.

use md5::{Digest, Md5};

use super::*;

/// md5 of the debug rendering of every JSON file of the jar (see [`jar_json_files`]), taken with
/// the old reader (`BTreeMap<String, Json>` objects, `String` numbers) before the compact tree.
/// The same on every system: only text goes in (numbers included), no C library arithmetic.
/// Taken again for the files of 26.4.1: on those of 26.3 this code still gives
/// `81dfa95ccf68989b9421042607560df4`.
const JAR_RENDERING_MD5: &str = "eb37d8516d0da25afe70c75f1b94c5a3";

/// Texts that reach every branch of both readers, valid or not.
const CRAFTED: &[&str] = &[
    r#"{"a": -0.6666667, "b": [1, 2.5e3], "c": "x\"y", "d": true}"#,
    r#"{"type": "minecraft:add", "argument2": {"x": null}, "argument1": [false, -1E+5, 0.0]}"#,
    r#"{"k": 1, "k": 2}"#,
    r#"{"k": 1, "j": 0, "k": 2, "a": {}, "k": 3}"#,
    r#"{"Ab": "\n\t\r\b\f\"\\\/é\ud83d", "Ab": 2, "Ab": 3}"#,
    r#"{"a_key_much_longer_than_twenty_three_bytes": 1.2345678901234567890123456789e-10}"#,
    r#"{"é": "ünïcode ✓", "": ""}"#,
    "  [ ]  ",
    "{}",
    "\t[[], [[]], {}, [{}]]\r\n",
    "-",
    "1e",
    "\"\"",
    "",
    "   ",
    "{",
    "[1,",
    "[1 2]",
    r#"{"a" 1}"#,
    r#"{"a":1,}"#,
    r#"{"a":1 "b":2}"#,
    "{1: 2}",
    "tru",
    "nul",
    "fals",
    "x",
    "+1",
    "1 2",
    r#""abc"#,
    r#""a\"#,
    r#""\u12""#,
    r#""\uzzzz""#,
    r#"{"k\"#,
    r#"["a", "b\"c", "d"]"#,
    r#"{"\ud83d\ude00": "\uD83D\uDE00!", "😀": 2}"#,
    r#""\ud83dx\ude00\ud83d\u0041""#,
    r#""\ud83d\u12""#,
    r#""\u+123""#,
    "[01]",
    "[1.]",
    "[1-2]",
];

#[test]
fn keeps_number_text() {
    for compact in [true, false] {
        let v = parse_mode(CRAFTED[0], compact).unwrap();
        assert_eq!(v.get("a"), Some(&Json::Num("-0.6666667".into())));
        assert_eq!(v.get("a").and_then(Json::as_f32), Some(-0.666_666_7));
        assert_eq!(v.get("b").and_then(Json::as_array).map(<[Json]>::len), Some(2));
        assert_eq!(v.get("c").and_then(Json::as_str), Some("x\"y"));
        assert_eq!(v.get("d").and_then(Json::as_bool), Some(true));
    }
}

/// Both readers give the same tree, or the same error at the same byte.
#[test]
fn compact_reader_matches_the_allocating_one_on_crafted_texts() {
    let mut errors = 0;
    for t in CRAFTED {
        let old = parse_mode(t, false);
        errors += usize::from(old.is_err());
        assert_eq!(parse_mode(t, true), old, "{t:?}");
    }
    assert!(errors >= 20, "the crafted texts must keep reaching the error paths: {errors}");
}

/// Value frozen by hand: the last of a key written twice wins, members come in key order, and the
/// rendering is the old tree map's one.
#[test]
fn a_key_written_twice_keeps_its_last_value_and_members_come_in_key_order() {
    for compact in [true, false] {
        let v = parse_mode(r#"{"k": 1, "b": 0, "k": 2, "a": {"y": 1, "x": 2}, "k": 3}"#, compact).unwrap();
        let Json::Obj(m) = &v else { panic!("object expected: {v:?}") };
        assert_eq!(m.iter().map(|(k, _)| k).collect::<Vec<_>>(), ["a", "b", "k"]);
        assert_eq!(m.len(), 3);
        assert_eq!(v.get("k"), Some(&Json::Num("3".into())));
        assert_eq!(v.get("missing"), None);
        assert_eq!(format!("{v:?}"), r#"Obj({"a": Obj({"x": Num("2"), "y": Num("1")}), "b": Num("0"), "k": Num("3")})"#);
    }
}

/// Value frozen by hand for the scanner both readers share (whitespace and number text), which
/// comparing the two readers cannot check.
#[test]
fn every_whitespace_and_number_form_is_read() {
    let text = " \t\r\n[ -1.5E+3 ,\t{ \"a\" :\r\n 2e-7 }, 0, 17 ]\n\t";
    for compact in [true, false] {
        let v = parse_mode(text, compact).unwrap();
        assert_eq!(format!("{v:?}"), r#"Arr([Num("-1.5E+3"), Obj({"a": Num("2e-7")}), Num("0"), Num("17")])"#);
    }
}

/// A number whose form JSON forbids is an error at its first byte, for both readers; the allowed
/// forms keep their text.
#[test]
fn malformed_numbers_are_refused() {
    for compact in [true, false] {
        for text in ["-", "1e", "1e+", "01", "-01", "00", "1.", "1.e3", "-.5", "--1"] {
            let refused = Err("invalid JSON at byte 1: malformed number".to_owned());
            assert_eq!(parse_mode(&format!("[{text}]"), compact), refused, "{text}");
        }
        for text in ["1-2", "1.2.3", "1e2e3", "1+", ".5", "+1", "-x"] {
            assert!(parse_mode(text, compact).is_err(), "{text}");
        }
        for text in ["0", "-0", "0.5", "-0.0e-0", "10", "1E+05"] {
            assert_eq!(parse_mode(text, compact), Ok(Json::Num(text.into())), "{text}");
        }
    }
}

/// An integer field drops the fraction and keeps the low 32 bits, whatever the way the number is
/// written; only a number of 10,000 digits or more is refused.
#[test]
fn integers_are_read_like_the_game() {
    let read = |text: &str| parse(text).expect("number").as_i32();
    for (text, expected) in [
        ("63", 63),
        ("-0", 0),
        ("2e0", 2),
        ("1.2345e3", 1234),
        ("0.5e1", 5),
        ("12345e5", 1_234_500_000),
        ("2.9", 2),
        ("-2.9", -2),
        ("1e-400", 0),
        ("2147483648", i32::MIN),
        ("-2147483649", i32::MAX),
        ("3e9", -1_294_967_296),
        ("4294967297", 1),
        ("-4294967297.5", -1),
        ("18446744073709551617", 1),
        ("1e40", 0),
        ("1e9999", 0),
    ] {
        assert_eq!(read(text), Some(expected), "{text}");
    }
    for text in ["1e10000", "1e-10000", "1e99999999999999999999"] {
        assert_eq!(read(text), None, "{text}");
    }
}

/// The game's reader opens 255 arrays or objects inside one another and refuses the next one: an
/// error for both readers, however deep the file goes on.
#[test]
fn containers_nest_up_to_the_limit_of_the_game() {
    for compact in [true, false] {
        for (open, close) in [("[", "]"), (r#"{"a":"#, "}")] {
            let nested = |depth: usize| {
                let inner = if open == "[" { "" } else { "0" };
                format!("{}{inner}{}", open.repeat(depth), close.repeat(depth))
            };
            assert!(parse_mode(&nested(255), compact).is_ok(), "{open}");
            for depth in [256, 100_000] {
                let error = parse_mode(&nested(depth), compact).expect_err("too deep");
                assert_eq!(
                    error,
                    format!("invalid JSON at byte {}: arrays and objects nested too deep", 255 * open.len())
                );
            }
        }
        // Containers side by side do not add up.
        assert!(parse_mode(&format!("[{}[]]", "[[]],{},".repeat(300)), compact).is_ok());
    }
}

/// Two escapes that make a surrogate pair are one character: a key written that way is the same
/// key as the one written plainly. A half without its other half gives U+FFFD.
#[test]
fn escaped_surrogate_pairs_are_one_character() {
    for compact in [true, false] {
        let v = parse_mode(r#"{"\ud83d\ude00": "a\uD83D\uDE00b", "z": "\ud83dx\ude00\ud83d\u0041"}"#, compact).unwrap();
        assert_eq!(v.get("😀").and_then(Json::as_str), Some("a😀b"));
        assert_eq!(v.get("z").and_then(Json::as_str), Some("\u{FFFD}x\u{FFFD}\u{FFFD}A"));
        for text in [r#""\u+123""#, r#""\ud83d\u12""#, r#""\ud83d\uzzzz""#] {
            assert!(parse_mode(text, compact).is_err(), "{text}");
        }
    }
}

/// A value of the tree stays four words: numbers and keys stored in place do not grow it.
#[test]
fn json_value_size() {
    assert_eq!(std::mem::size_of::<Json>(), 32);
    assert_eq!(std::mem::size_of::<(SmolStr, Json)>(), 56);
}

/// Every JSON file of the jar, sorted by key: generation data and block tags of the pack (biome
/// reports included), fluid and biome tags of the decoration data.
pub(crate) fn jar_json_files(w: &crate::chunkgen::WorldData) -> Vec<(String, String)> {
    let mut files: Vec<(String, String)> = w.pack.texts().map(|(k, t)| (format!("pack {k}"), t.to_owned())).collect();
    for kind in ["tags_fluid", "tags_worldgen_biome"] {
        for (k, b) in w.decor.files_of(kind) {
            files.push((format!("decor {kind}/{k}"), String::from_utf8(b.to_vec()).expect("UTF-8 tag file")));
        }
    }
    files.sort();
    files
}

fn rendering_digest(files: &[(String, String)], compact: bool) -> String {
    let mut h = Md5::new();
    for (k, t) in files {
        h.update(k.as_bytes());
        h.update(b"\n");
        h.update(format!("{:?}", parse_mode(t, compact)).as_bytes());
        h.update(b"\n");
    }
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// Every JSON file of the jar reads the same tree with both readers, and that tree renders as the
/// old reader's did before the compact tree existed.
#[test]
fn every_jar_file_reads_the_tree_of_the_old_reader() {
    let Some(w) = crate::structure::tests::world_data() else { return };
    let files = jar_json_files(w);
    assert!(files.len() > 1500, "JSON files of the jar: {}", files.len());
    assert!(files.iter().any(|(k, _)| k == "pack biome_parameters/minecraft:overworld"), "biome reports missing");
    for (k, t) in &files {
        assert_eq!(parse_mode(t, true), parse_mode(t, false), "{k}");
    }
    assert_eq!(rendering_digest(&files, true), JAR_RENDERING_MD5, "compact reader");
    assert_eq!(rendering_digest(&files, false), JAR_RENDERING_MD5, "allocating reader");
}
