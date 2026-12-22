//! Fonts, blockstates and atlases of the packs, read like the game.

use crate::blockstate::{Block, Definition, Drawn, drawn};
use crate::font::{Font, FontOptions};
use crate::gui::{GuiAtlas, atlas_sprite};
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

/// Opaque square of a single gray.
fn flat(side: u32, value: u8) -> Vec<u8> {
    let pixels: Vec<u8> = (0..side * side).flat_map(|_| [value, value, value, 255]).collect();
    png(side, side, png::ColorType::Rgba, &pixels)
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

/// Colours of a sheet written as a palette or with one transparent colour: the alpha comes from
/// the transparency list of the file, whole cells without it.
#[test]
fn bitmap_width_reads_the_transparency_of_palettes_and_colour_keys() {
    use png::ColorType::{Grayscale, Indexed, Rgb};
    // Index, gray or colour 1 in the first three columns of "a", 0 elsewhere.
    let sheet = |color: png::ColorType, transparent: &'static [u8]| {
        let each = if color == Rgb { 3 } else { 1 };
        let pixels: Vec<u8> = (0..8 * 16u32).flat_map(|i| vec![u8::from(i % 16 < 3); each]).collect();
        let mut out = Vec::new();
        let mut e = png::Encoder::new(&mut out, 16, 8);
        e.set_color(color);
        e.set_depth(png::BitDepth::Eight);
        if color == Indexed {
            e.set_palette(vec![200, 200, 200, 0, 0, 0]);
        }
        if !transparent.is_empty() {
            e.set_trns(transparent);
        }
        e.write_header().expect("header").write_image_data(&pixels).expect("pixels");
        out
    };
    let provider = r#"{"type":"bitmap","file":"minecraft:font/g.png","ascent":7,"chars":["ab"]}"#;
    let cases = [
        ("palette", Indexed, &[][..], [9.0, 9.0]),
        ("palette-clear", Indexed, &[0], [4.0, 1.0]),
        ("gray-key", Grayscale, &[0, 0], [4.0, 1.0]),
        ("rgb-key", Rgb, &[0, 0, 0, 0, 0, 0], [4.0, 1.0]),
    ];
    for (name, color, transparent, [a, b]) in cases {
        let file = ("assets/minecraft/textures/font/g.png", &sheet(color, transparent)[..]);
        let f = font(&format!("m40-sheet-{name}"), provider, file).unwrap_or_else(|| panic!("{name}: font failed"));
        assert_eq!(f.advance('a' as u32), Some((a, 1.0)), "{name}");
        assert_eq!(f.advance('b' as u32), Some((b, 1.0)), "{name}");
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

fn strings(values: &[&str]) -> Vec<String> {
    values.iter().map(|s| (*s).to_owned()).collect()
}

/// What draws each state of a block with a `facing` (north, south, east) and an `age` (0, 1), in
/// that order, from its files (top pack first): models drawn, `None` for the missing cube.
fn models(files: &[&str]) -> Vec<Option<Vec<String>>> {
    let (facing, age) = (strings(&["north", "south", "east"]), strings(&["0", "1"]));
    let states: Vec<[u8; 2]> = (0..3).flat_map(|f| [[f, 0], [f, 1]]).collect();
    let block =
        Block { properties: vec![("facing", &facing), ("age", &age)], states: states.iter().map(|s| &s[..]).collect() };
    let files: Vec<Definition> = files.iter().filter_map(|f| Definition::read(f.as_bytes())).collect();
    let name = |v: &crate::blockstate::Variants| v[0].1.model.strip_prefix("minecraft:").expect("namespace").to_owned();
    let model = |d: Drawn<'_>| match d {
        Drawn::Variant(v) => vec![name(v)],
        Drawn::Cases { held, .. } => held.into_iter().map(name).collect(),
    };
    drawn(&files, &block).into_iter().map(|d| d.map(model)).collect()
}

/// Models of the six states, one letter each ("-": missing cube).
fn letters(files: &[&str]) -> String {
    models(files).into_iter().map(|m| m.map_or_else(|| "-".to_owned(), |m| m.concat())).collect::<Vec<_>>().join(" ")
}

const BASE: &str = r#"{"variants":{"":{"model":"b"}}}"#;

/// A file is accepted whole or refused whole: a single non-conforming variant, condition or list
/// leaves every state to the lower pack.
#[test]
fn a_non_conforming_blockstate_leaves_its_block_to_the_lower_pack() {
    let refused = [
        r#"{}"#,
        r#"{"variants":{}}"#,
        r#"{"multipart":[]}"#,
        r#"{"variants":{"":[]}}"#,
        r#"{"variants":{"":{}}}"#,
        r#"{"variants":{"":{"model":"Upper Case"}}}"#,
        r#"{"variants":{"":{"model":"t","y":45}}}"#,
        r#"{"variants":{"":{"model":"t","x":true}}}"#,
        r#"{"variants":{"":{"model":"t","uvlock":1}}}"#,
        r#"{"variants":{"":[{"model":"t","weight":0}]}}"#,
        r#"{"variants":{"":[{"model":"t","weight":2000000000},{"model":"u","weight":2000000000}]}}"#,
        r#"{"variants":{"facing=north":{"model":"t"},"facing=south":{"model":3}}}"#,
        r#"{"variants":{"":{"model":"t"}},"multipart":[{}]}"#,
        r#"{"multipart":[{"when":{"facing":"north"}}]}"#,
        r#"{"multipart":[{"apply":{"model":"t"},"when":{}}]}"#,
        r#"{"multipart":[{"apply":{"model":"t"},"when":{"facing":"north|"}}]}"#,
        r#"{"multipart":[{"apply":{"model":"t"},"when":{"facing":"!"}}]}"#,
        r#"{"multipart":[{"apply":{"model":"t"},"when":{"facing":["north"]}}]}"#,
        r#"{"multipart":[{"apply":{"model":"t"},"when":{"OR":[{"age":"0"}],"facing":"north"}}]}"#,
        r#"{"multipart":[{"apply":{"model":"t"},"when":{"OR":[{"age":"0"},{}]}}]}"#,
    ];
    for file in refused {
        assert_eq!(letters(&[file, BASE]), "b b b b b b", "{file}");
    }
    // Accepted: what the game reads without complaint.
    let accepted = [
        // The weight of a variant that is not in a list is not read.
        r#"{"variants":{"":{"model":"t","weight":0}}}"#,
        r#"{"variants":{"":{"model":"t","x":-90,"y":90.0,"z":720,"uvlock":null}}}"#,
        r#"{"variants":null,"multipart":[{"apply":{"model":"t"},"when":null}],"other":3}"#,
        r#"{"multipart":[{"apply":{"model":"t"},"when":{"AND":[]}}]}"#,
    ];
    for file in accepted {
        assert_eq!(letters(&[file, BASE]), "t t t t t t", "{file}");
    }
    let quarter = Definition::read(accepted[1].as_bytes()).expect("angles");
    let (facing, state) = (strings(&["north"]), [0u8]);
    let block = Block { properties: vec![("facing", &facing)], states: vec![&state] };
    let all = [quarter];
    let Some(Drawn::Variant(v)) = &drawn(&all, &block)[0] else { panic!("variant") };
    assert_eq!((v[0].1.x, v[0].1.y, v[0].1.z, v[0].1.uvlock), (270, 90, 0, false));
}

/// Order of the file kept, an overlap resolved like the game: the variant replaces the one of the
/// first state it finds taken, and stops there.
#[test]
fn overlapping_variants_follow_the_order_of_the_file() {
    // "" first: "facing=north" takes the first north state only.
    assert_eq!(letters(&[r#"{"variants":{"":{"model":"a"},"facing=north":{"model":"n"}}}"#]), "n a a a a a");
    // "" last (a sorted map would put it first): it takes north back and stops, the rest is missing.
    assert_eq!(letters(&[r#"{"variants":{"facing=north":{"model":"n"},"":{"model":"a"}}}"#]), "a n - - - -");
    // What it leaves goes to the cases of the same file, then to the lower pack.
    let cases = r#"{"variants":{"facing=south":{"model":"s"}},"multipart":[{"apply":{"model":"m"}}]}"#;
    assert_eq!(letters(&[cases]), "m m s s m m");
    assert_eq!(letters(&[r#"{"variants":{"age=1":{"model":"t"}}}"#, BASE]), "b t b t b t");
    // Twice the same key: the last value, at the first place.
    assert_eq!(letters(&[r#"{"variants":{"":{"model":"a"},"age=1":{"model":"o"},"":{"model":"z"}}}"#]), "z o z z z z");
}

/// A key naming what the block does not have only loses its variant; a condition that does drops
/// the whole block, the game's own file included (a wall of an old pack).
#[test]
fn unknown_properties_lose_a_variant_but_a_whole_block_in_cases() {
    let keys = r#"{"variants":{"half=top":{"model":"x"},"facing=up":{"model":"x"},"facing":{"model":"x"},
        "facing=south,age=01,":{"model":"s"},"facing=north,facing=east":{"model":"e"}}}"#;
    assert_eq!(letters(&[keys, BASE]), "b b b s e e");
    for when in [r#"{"half":"top"}"#, r#"{"facing":"up"}"#, r#"{"OR":[{"age":"0"},{"facing":"north|!up"}]}"#] {
        let file =
            format!(r#"{{"multipart":[{{"apply":{{"model":"t"}}}},{{"apply":{{"model":"u"}},"when":{when}}}]}}"#);
        assert_eq!(letters(&[&file, BASE]), "- - - - - -", "{when}");
        assert_eq!(letters(&[BASE, &file]), "- - - - - -", "{when} in the lower pack");
    }
}

/// Conditions of the cases: terms separated by `|`, each with its own `!`; numbers and booleans.
#[test]
fn case_conditions_hold_like_the_game() {
    let with = |when: &str| {
        letters(&[&format!(
            r#"{{"multipart":[{{"apply":{{"model":"."}}}},{{"apply":{{"model":"t"}},"when":{when}}}]}}"#
        )])
    };
    assert_eq!(with(r#"{"facing":"north|east"}"#), ".t .t . . .t .t");
    assert_eq!(with(r#"{"facing":"!north|south"}"#), ". . .t .t .t .t");
    assert_eq!(with(r#"{"facing":"south|!north"}"#), ". . .t .t .t .t");
    assert_eq!(with(r#"{"facing":"north","age":1}"#), ". .t . . . .");
    assert_eq!(with(r#"{"OR":[{"facing":"east"},{"AND":[{"facing":"north"},{"age":"0"}]}]}"#), ".t . . . .t .t");
    assert_eq!(with(r#"{"OR":[]}"#), ". . . . . .");
    assert_eq!(with(r#"{"AND":[]}"#), ".t .t .t .t .t .t");
}

/// Cases cover every state, even one they draw nothing for: the lower pack does not serve. The
/// first case gives the particle, whether it holds or not.
#[test]
fn cases_cover_every_state_and_the_first_one_gives_the_particle() {
    let file = r#"{"multipart":[{"apply":[{"model":"p"},{"model":"q"}],"when":{"facing":"east"}},
        {"apply":{"model":"s"},"when":{"facing":"south"}}]}"#;
    assert_eq!(letters(&[file, BASE]), "  s s p p");
    let (facing, state) = (strings(&["north", "south", "east"]), [1u8]);
    let block = Block { properties: vec![("facing", &facing)], states: vec![&state] };
    let all = [Definition::read(file.as_bytes()).expect("cases")];
    let Some(Drawn::Cases { held, first }) = &drawn(&all, &block)[0] else { panic!("cases") };
    assert_eq!((held.len(), first[0].1.model.as_str(), first.len()), (1, "minecraft:p", 2));
}

/// The definition of an atlas is the union of the files of every pack, the last source that gives
/// a sprite winning, from the lowest pack to the highest and in the order of each file.
#[test]
fn atlas_definitions_stack_over_the_lower_packs() {
    let definition = |sources: &str| format!(r#"{{"sources":[{sources}]}}"#);
    let blocks = "assets/minecraft/atlases/blocks.json";
    let block_folder = r#"{"type":"directory","source":"block","prefix":"block/"}"#;
    let (one, two, three, four) = (flat(16, 1), flat(16, 2), flat(16, 3), flat(16, 4));
    // The base recolours "tool" with a palette: gray 9 becomes gray 90.
    let trims = r#"{"type":"minecraft:paletted_permutations","textures":["minecraft:trims/tool"],
        "palette_key":"minecraft:key","permutations":{"gold":"minecraft:gold"}}"#;
    let base = dir(
        "m40-atlas-base",
        &[
            (blocks, definition(&format!("{block_folder},{trims}")).as_bytes()),
            ("assets/minecraft/textures/block/stone.png", &one),
            ("assets/minecraft/textures/block/dirt.png", &two),
            ("assets/minecraft/textures/trims/tool.png", &flat(16, 9)),
            ("assets/minecraft/textures/palettes/key.png", &flat(1, 9)),
            ("assets/minecraft/textures/palettes/gold.png", &flat(1, 90)),
        ],
    );
    let gray =
        |assets: &crate::Assets, sprite: &str| atlas_sprite(assets, "minecraft:blocks", sprite).map(|i| i.rgba[0]);
    let pack = |name: &str, sources: &str| {
        let files = [
            (blocks, definition(sources)),
            // Names the game's atlas and the pack both declare.
            ("assets/mod/none.txt", String::new()),
        ];
        let mut all: Vec<(&str, &[u8])> = files.iter().map(|(p, b)| (*p, b.as_bytes())).collect();
        all.push(("assets/mod/textures/art/x.png", &three));
        all.push(("assets/mod/textures/art/y.png", &four));
        dir(&format!("m40-atlas-{name}"), &all)
    };
    let single =
        |texture: &str, sprite: &str| format!(r#"{{"type":"single","resource":"{texture}","sprite":"{sprite}"}}"#);

    // A pack declaring its own sprite only: those of the game stay, permutations included.
    let own = pack("own", &single("mod:art/x", "mod:x"));
    let a = stack(&[&own], &base);
    assert_eq!(gray(&a, "mod:x"), Some(3));
    assert_eq!(gray(&a, "minecraft:block/stone"), Some(1));
    assert_eq!(gray(&a, "minecraft:trims/tool_gold"), Some(90));
    assert_eq!(gray(&a, "mod:art/x"), None);

    // The same sprite: the highest pack, and the last source of a file; a source whose texture is
    // nowhere gives nothing.
    let sources = [
        single("mod:art/x", "minecraft:block/stone"),
        single("mod:art/y", "minecraft:block/stone"),
        single("mod:art/absent", "minecraft:block/stone"),
        single("mod:art/x", "minecraft:trims/tool_gold"),
    ];
    let over = pack("over", &sources.join(","));
    let a = stack(&[&over], &base);
    assert_eq!(gray(&a, "minecraft:block/stone"), Some(4));
    assert_eq!(gray(&a, "minecraft:trims/tool_gold"), Some(3));
    assert_eq!(gray(&stack(&[&own, &over], &base), "minecraft:block/stone"), Some(4));

    // A filter takes away what comes before it, lower packs included, not what comes after.
    let filter = r#"{"type":"filter","pattern":{"namespace":"minecraft","path":"stone|tool"}}"#;
    let hiding = pack("filter", &[single("mod:art/x", "mod:stone"), filter.to_owned()].join(","));
    let a = stack(&[&hiding], &base);
    assert_eq!(gray(&a, "minecraft:block/stone"), None);
    assert_eq!(gray(&a, "minecraft:trims/tool_gold"), None);
    assert_eq!(gray(&a, "minecraft:block/dirt"), Some(2));
    assert_eq!(gray(&a, "mod:stone"), Some(3));
    assert_eq!(gray(&stack(&[&over, &hiding], &base), "minecraft:block/stone"), Some(4));
    // `null` counts as absent: here every namespace.
    let filter = r#"{"type":"filter","pattern":{"namespace":null,"path":"stone"}}"#;
    let a = stack(&[&pack("filter-null", &[single("mod:art/x", "mod:stone"), filter.to_owned()].join(","))], &base);
    assert_eq!([gray(&a, "minecraft:block/stone"), gray(&a, "mod:stone")], [None, None]);
    assert_eq!(gray(&a, "minecraft:block/dirt"), Some(2));

    // A non-conforming source loses the file of its pack, not the others.
    for bad in [r#"{"type":"unknown"}"#, r#"{"type":"directory","source":"art"}"#, r#"{"type":"single"}"#] {
        let broken = pack("broken", &[single("mod:art/x", "minecraft:block/stone"), bad.to_owned()].join(","));
        assert_eq!(gray(&stack(&[&broken], &base), "minecraft:block/stone"), Some(1), "{bad}");
    }

    // Rectangle of a texture, in halves of its size here.
    let quarters: Vec<u8> = (0..16u8).flat_map(|i| [10 * (i % 4 / 2 + 2 * (i / 8)), 0, 0, 255]).collect();
    let quarters = png(4, 4, png::ColorType::Rgba, &quarters);
    let cutting = definition(
        r#"{"type":"unstitch","resource":"mod:sheet","divisor_x":2,"divisor_y":2,"regions":[
            {"sprite":"mod:corner","x":1,"y":1,"width":1,"height":1},{"sprite":"mod:out","x":1,"y":1,"width":2,"height":1}]}"#,
    );
    let sheet = dir("m40-atlas-cut", &[(blocks, cutting.as_bytes()), ("assets/mod/textures/sheet.png", &quarters)]);
    let a = stack(&[&sheet], &base);
    let corner = atlas_sprite(&a, "minecraft:blocks", "mod:corner").expect("corner");
    assert_eq!((corner.width, corner.height, corner.rgba[0]), (2, 2, 30));
    assert!(atlas_sprite(&a, "minecraft:blocks", "mod:out").is_none());
}

/// The interface atlas takes the sprites of every namespace: `pack:…`, without the namespace for
/// those of the game.
#[test]
fn interface_sprites_of_every_namespace_are_in_the_atlas() {
    let base = dir("m40-gui-base", &[("assets/minecraft/textures/gui/sprites/hud/dot.png", &flat(4, 1))]);
    let pack = dir("m40-gui", &[("assets/mod/textures/gui/sprites/hud/dot.png", &flat(6, 2))]);
    let atlas = GuiAtlas::load(&stack(&[&pack], &base));
    let first = |name: &str| {
        let s = atlas.sprites.get(name).unwrap_or_else(|| panic!("{name} absent"));
        (s.width, atlas.image.rgba[((s.y * atlas.image.width + s.x) * 4) as usize])
    };
    assert_eq!(first("hud/dot"), (4, 1));
    assert_eq!(first("mod:hud/dot"), (6, 2));
}

/// A pack that declares its own item atlas adds its recoloured textures to the item models
/// without losing those of the game (armour trims), and may take one over.
#[test]
fn item_models_keep_the_recoloured_textures_of_every_pack() {
    let atlas = "assets/minecraft/atlases/items.json";
    let recolour = |texture: &str, palette: &str| {
        format!(
            r#"{{"sources":[{{"type":"paletted_permutations","textures":["{texture}"],
            "palette_key":"minecraft:key","permutations":{{"gold":"{palette}"}}}}]}}"#
        )
    };
    let item = |name: &str| format!(r#"{{"model":{{"type":"model","model":"minecraft:item/{name}"}}}}"#);
    let model = |texture: &str| format!(r#"{{"parent":"builtin/generated","textures":{{"layer0":"{texture}"}}}}"#);
    let base = dir(
        "m40-items-base",
        &[
            (atlas, recolour("minecraft:trims/tool", "minecraft:gold").as_bytes()),
            ("assets/minecraft/items/tool.json", item("tool").as_bytes()),
            ("assets/minecraft/models/item/tool.json", model("minecraft:trims/tool_gold").as_bytes()),
            ("assets/minecraft/textures/trims/tool.png", &flat(16, 9)),
            ("assets/minecraft/textures/palettes/key.png", &flat(1, 9)),
            ("assets/minecraft/textures/palettes/gold.png", &flat(1, 90)),
        ],
    );
    let own = dir(
        "m40-items-own",
        &[
            (atlas, recolour("mod:art", "mod:other").as_bytes()),
            ("assets/minecraft/items/own.json", item("own").as_bytes()),
            ("assets/minecraft/models/item/own.json", model("mod:art_gold").as_bytes()),
            ("assets/mod/textures/art.png", &flat(16, 9)),
            ("assets/mod/textures/palettes/other.png", &flat(1, 50)),
        ],
    );
    let over = dir(
        "m40-items-over",
        &[
            (atlas, recolour("minecraft:trims/tool", "mod:over").as_bytes()),
            ("assets/mod/textures/palettes/over.png", &flat(1, 70)),
        ],
    );
    let gray = |assets: &crate::Assets, sprite: &str| {
        let m = crate::item::ItemModels::load(assets, ["minecraft:tool"]);
        m.sprite_names.iter().position(|n| n == sprite).map(|i| m.sprites[i].rgba[0])
    };
    let a = stack(&[&own], &base);
    assert_eq!(gray(&a, "minecraft:trims/tool_gold"), Some(90), "of the game");
    assert_eq!(gray(&a, "mod:art_gold"), Some(50), "of the pack");
    assert_eq!(gray(&stack(&[&over, &own], &base), "minecraft:trims/tool_gold"), Some(70), "taken over");
}
