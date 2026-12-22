//! Fonts, blockstates and atlases of the packs, read like the game.

use crate::font::{Font, FontOptions};
use crate::source::testkit::{dir, stack};

const DEFAULT: &str = "assets/minecraft/font/default.json";

fn png(width: u32, height: u32, color: png::ColorType, pixels: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut e = png::Encoder::new(&mut out, width, height);
    e.set_color(color);
    e.set_depth(png::BitDepth::Eight);
    e.write_header().expect("header").write_image_data(pixels).expect("pixels");
    out
}

/// Font of a pack whose default font holds one provider reading the file `file`.
fn font(name: &str, provider: &str, file: (&str, &[u8])) -> Option<Font> {
    let definition = format!(r#"{{"providers":[{{"type":"space","advances":{{"s":3}}}},{provider}]}}"#);
    let pack = dir(name, &[(DEFAULT, definition.as_bytes()), file]);
    let base = dir(&format!("{name}-base"), &[]);
    Font::try_load(&stack(&[&pack], &base), "minecraft:default", FontOptions::default(), false)
}

/// The width of a character is searched in the alpha of its sheet, whatever the kind of the file:
/// a sheet without transparency (gray, RGB) gives whole cells, and never makes the font fail.
#[test]
fn bitmap_width_reads_alpha_whatever_the_file_kind() {
    use png::ColorType::{Grayscale, GrayscaleAlpha, Rgb, Rgba};
    // 8 x 8 cells "a" and "b": gray everywhere, but alpha only in the first three columns of "a".
    let sheet = |color: png::ColorType| -> Vec<u8> {
        let pixels: Vec<u8> = (0..8 * 16u32)
            .flat_map(|i| {
                let alpha = if i % 16 < 3 { 255 } else { 0 };
                match color {
                    Grayscale => vec![200],
                    GrayscaleAlpha => vec![200, alpha],
                    Rgb => vec![0, 0, 0],
                    _ => vec![200, 200, 200, alpha],
                }
            })
            .collect();
        png(16, 8, color, &pixels)
    };
    for (color, a, b) in [(Grayscale, 9.0, 9.0), (Rgb, 9.0, 9.0), (GrayscaleAlpha, 4.0, 1.0), (Rgba, 4.0, 1.0)] {
        let provider = r#"{"type":"bitmap","file":"minecraft:font/g.png","ascent":7,"chars":["ab"]}"#;
        let file = ("assets/minecraft/textures/font/g.png", &sheet(color)[..]);
        let f =
            font(&format!("m40-sheet-{color:?}"), provider, file).unwrap_or_else(|| panic!("{color:?}: font failed"));
        assert_eq!(f.advance('a' as u32), Some((a, 1.0)), "{color:?}");
        assert_eq!(f.advance('b' as u32), Some((b, 1.0)), "{color:?}");
    }
}

/// Character tables of a font: (platform, encoding, subtable).
type Tables<'a> = &'a [(u16, u16, Vec<u8>)];

fn be16(values: &[u16]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_be_bytes()).collect()
}

fn be32(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_be_bytes()).collect()
}

/// Format 4 subtable: the characters `cps` to the glyphs 1, 2…
fn segments(cps: &[u16]) -> Vec<u8> {
    let mut all: Vec<(u16, u16)> = (1u16..).zip(cps).map(|(g, &c)| (c, g.wrapping_sub(c))).collect();
    all.push((0xffff, 1));
    let n = all.len() as u16;
    let mut out = vec![4, 16 + 8 * n, 0, n * 2, 0, 0, 0];
    out.extend(all.iter().map(|s| s.0));
    out.push(0);
    out.extend(all.iter().map(|s| s.0));
    out.extend(all.iter().map(|s| s.1));
    out.extend(all.iter().map(|_| 0));
    be16(&out)
}

/// Format 0 subtable (bytes), same glyphs.
fn bytes_table(cps: &[u8]) -> Vec<u8> {
    let mut glyphs = [0u8; 256];
    for (g, &c) in (1u8..).zip(cps) {
        glyphs[c as usize] = g;
    }
    [be16(&[0, 262, 0]), glyphs.to_vec()].concat()
}

/// A font of three glyphs (empty, two boxes): `tag` of the file, character tables, glyph names
/// "A" and "b" or none, and whether it has TrueType outlines.
fn font_file(tag: &[u8; 4], tables: Tables<'_>, names: bool, outlines: bool) -> Vec<u8> {
    let square = |x: u16| {
        let mut g = be16(&[1, 0, 0, x, 500, 3, 0]);
        g.extend([1u8, 1, 1, 1]);
        g.extend(be16(&[0, x, 0, x.wrapping_neg(), 0, 0, 500, 0]));
        g.resize(g.len().next_multiple_of(4), 0);
        g
    };
    let (wide, narrow) = (square(400), square(200));
    let offsets = be32(&[0, 0, wide.len() as u32, (wide.len() + narrow.len()) as u32]);
    let mut cmap = be16(&[0, tables.len() as u16]);
    let mut at = 4 + 8 * tables.len() as u32;
    for (platform, encoding, t) in tables {
        cmap.extend(be16(&[*platform, *encoding]));
        cmap.extend(at.to_be_bytes());
        at += t.len() as u32;
    }
    cmap.extend(tables.iter().flat_map(|t| t.2.iter().copied()));
    let mut post = be32(&[if names { 0x2_0000 } else { 0x3_0000 }, 0, 0, 0, 0, 0, 0, 0]);
    if names {
        // Standard names 0 (none) and 36 ("A"), then the first of the file ("b").
        post.extend(be16(&[3, 0, 36, 258]));
        post.extend(b"\x01b");
    }
    let mut head = be32(&[0x1_0000, 0x1_0000, 0, 0x5f0f_3cf5]);
    head.extend(be16(&[0, 1000, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 400, 500, 0, 8, 2, 1, 0]));
    let mut hhea = be32(&[0x1_0000]);
    hhea.extend(be16(&[800, 200u16.wrapping_neg(), 0, 600, 0, 0, 400, 1, 0, 0, 0, 0, 0, 0, 0, 3]));
    let mut maxp = be32(&[0x1_0000]);
    maxp.extend(be16(&[3, 4, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0]));
    // Table directory in the order of the names.
    let mut parts: Vec<(&[u8; 4], Vec<u8>)> = Vec::new();
    if !outlines {
        parts.push((b"CFF ", vec![1, 0, 4, 1]));
    }
    parts.push((b"cmap", cmap));
    if outlines {
        parts.push((b"glyf", [wide, narrow].concat()));
    }
    parts.push((b"head", head));
    parts.push((b"hhea", hhea));
    parts.push((b"hmtx", be16(&[500, 0, 500, 0, 300, 0])));
    if outlines {
        parts.push((b"loca", offsets));
    }
    parts.push((b"maxp", maxp));
    parts.push((b"post", post));
    let mut out = [&tag[..], &be16(&[parts.len() as u16, 0, 0, 0])].concat();
    let mut at = 12 + 16 * parts.len();
    for (name, t) in &parts {
        out.extend(*name);
        out.extend(be32(&[0, at as u32, t.len() as u32]));
        at += t.len().next_multiple_of(4);
    }
    for (_, mut t) in parts {
        t.resize(t.len().next_multiple_of(4), 0);
        out.extend(t);
    }
    out
}

/// The game refuses a font that is not in TrueType format (OpenType with CFF outlines) or has no
/// Unicode characters, and with it the whole font of the pack; it takes the characters from the
/// Unicode table of the file, or from the glyph names when it has neither that nor a symbol table.
/// Each case was checked with the font library of the game.
#[test]
fn ttf_providers_are_accepted_like_the_game() {
    const TRUETYPE: &[u8; 4] = &[0, 1, 0, 0];
    let (ab, private) = (segments(&[0x41, 0x62]), segments(&[0xf041, 0xf062]));
    let provider = r#"{"type":"ttf","file":"minecraft:x.ttf"}"#;
    let load =
        |name: &str, bytes: &[u8]| font(&format!("m40-{name}"), provider, ("assets/minecraft/font/x.ttf", bytes));
    let accepted = |name: &str, tables: Tables<'_>, names: bool| {
        let f = load(name, &font_file(TRUETYPE, tables, names, true)).unwrap_or_else(|| panic!("{name}: refused"));
        [0x41, 0x62, 0xf041].map(|c| f.advance(c).map(|a| a.0))
    };
    // Glyph 1 is 500 units wide, glyph 2 300, for 1,000 per em: 5.5 and 3.3 pixels, fitted.
    let both = [Some(6.0), Some(3.0), None];
    assert_eq!(accepted("ttf-windows", &[(3, 1, ab.clone())], false), both);
    assert_eq!(accepted("ttf-unicode", &[(0, 3, ab.clone())], false), both);
    // With a symbol table beside it, the Unicode one serves, whatever their order.
    assert_eq!(accepted("ttf-symbol-last", &[(0, 3, ab.clone()), (3, 0, private.clone())], false), both);
    assert_eq!(accepted("ttf-symbol-first", &[(3, 0, private.clone()), (3, 1, ab.clone())], false), both);
    // The last Unicode table of the file.
    assert_eq!(accepted("ttf-last", &[(0, 3, private.clone()), (3, 1, ab.clone())], false), both);
    // Roman table only: from the glyph names.
    assert_eq!(accepted("ttf-names", &[(1, 0, bytes_table(b"Ab"))], true), both);
    let mut refused = vec![
        ("ttf-cff", font_file(b"OTTO", &[(3, 1, ab.clone())], false, false)),
        ("ttf-cff-in-truetype", font_file(TRUETYPE, &[(3, 1, ab.clone())], false, false)),
        ("ttf-no-unicode", font_file(TRUETYPE, &[(1, 0, bytes_table(b"Ab"))], false, true)),
        ("ttf-symbol", font_file(TRUETYPE, &[(3, 0, private.clone())], false, true)),
        ("ttf-symbol-names", font_file(TRUETYPE, &[(3, 0, private)], true, true)),
    ];
    refused.push(("ttf-empty", Vec::new()));
    for (name, bytes) in refused {
        assert!(load(name, &bytes).is_none(), "{name}: accepted");
    }
}
