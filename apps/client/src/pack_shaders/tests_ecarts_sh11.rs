//! Texts drawn with the shaders of packs: the faces that are laid out, corner by corner, then drawings by the card, on
//! Vulkan and on DX12, compared with ours pixel by pixel: screens, signs, names, floating texts, maps and debug displays.

use std::cell::Cell;

use glam::{Mat4, Vec3};
use rc_proto::nbt::Nbt;
use rc_testdata::{need, scratch};
use rc_text::StyledChar;

use super::draws::{Layer, Phase};
use super::entities::View;
use super::pipelines::{DRAWN, Family};
use super::tests::{installed, witness_pack, write};
use super::tests_ecarts_sh09::{accepted_pack, pack};
use super::tests_ecarts_sh10::*;
use super::tests_ecarts_sh13::cards;
use super::text::{Kept, Mode, Part, Sheet};
use super::uniforms::FrameValues;
use super::vertices::Vertex;
use super::*;
use crate::block_entities::BlockEntities;
use crate::block_text::{BlockText, SignDraw};
use crate::debug_render::DebugLines;
use crate::entities::Entities;
use crate::entity_render::TextDraw;
use crate::glyph_pool::tests::{SIZE, Target, test_projection};
use crate::glyph_pool::{BackFaceTest, Through, through_walls};
use crate::gui::tests_opt::{H, W};
use crate::gui::{Gui, plain};
use crate::nametag::{NameRef, NameTags};
use crate::render::upload::Uploader;
use crate::text_display::TextDisplays;

const WHITE: u32 = 0xffff_ffff;
/// In no font of the game but the one whose glyphs are half as large as their images.
const HALF: &str = "\u{4e2d}";
/// Of the font of [`whole_game`] whose glyphs only say what they cover.
const GREY: &str = "\u{e000}";

fn compound(values: &[(&str, Nbt)]) -> Nbt {
    Nbt::Compound(values.iter().map(|(name, value)| ((*name).into(), value.clone())).collect())
}

fn string(text: &str) -> Nbt {
    Nbt::String(text.into())
}

/// A text with these styles set.
fn styled(text: &str, styles: &[&str], color: &str) -> Nbt {
    let styles = styles.iter().map(|style| (*style, Nbt::Byte(1)));
    compound(&[("text", string(text)), ("color", string(color))].into_iter().chain(styles).collect::<Vec<_>>())
}

fn sprite() -> Nbt {
    compound(&[("atlas", string("minecraft:items")), ("sprite", string("minecraft:item/diamond"))])
}

fn head(hat: bool) -> Nbt {
    compound(&[("player", compound(&[("name", string("Somebody"))])), ("hat", Nbt::Byte(hat.into()))])
}

/// Everything that a line can hold, but for what is drawn at random; the sprite last.
fn everything() -> Nbt {
    let Nbt::List(mut all) = everything_but_a_sprite() else { unreachable!() };
    all.push(sprite());
    Nbt::List(all)
}

fn everything_but_a_sprite() -> Nbt {
    let all = [
        styled("Aa", &[], "white"),
        styled("Bb", &["bold"], "red"),
        styled("Ij", &["italic", "underlined"], "#40c0ff"),
        styled("St", &["strikethrough", "bold"], "yellow"),
        styled(HALF, &["bold", "underlined"], "green"),
        styled(GREY, &["bold"], "white"),
        head(true),
        head(false),
    ];
    Nbt::List(all.to_vec())
}

fn chars(gui: &Gui, text: &Nbt) -> Vec<StyledChar> {
    rc_text::styled_chars(&rc_text::flatten(&rc_text::from_nbt(text).expect("text"), &gui.lang))
}

/// The game with all its fonts, and one more: a TrueType font of a single glyph, a triangle that fills half of 8 units by 8.
fn whole_game(install: &rc_data::Install) -> Assets {
    let index = need(install.asset_index(), "asset index (fonts)").expect("asset index");
    with_a_triangle(install, Some((index.0.as_path(), index.1.as_path())))
}

/// The fonts of the client alone without `index`.
fn with_a_triangle(install: &rc_data::Install, index: Option<(&std::path::Path, &std::path::Path)>) -> Assets {
    let font = scratch(std::env::temp_dir().join("rc-triangle-font"));
    let providers = r#"{"providers":[{"type":"ttf","file":"minecraft:triangle.ttf","size":8.0}]}"#;
    write(&font, &[("assets/minecraft/font/default.json", providers)]);
    std::fs::write(font.join("assets/minecraft/font/triangle.ttf"), triangle_font()).expect("font");
    Assets::for_install(&install.client_jar, &[font], index).expect("game")
}

fn triangle_font() -> Vec<u8> {
    let words = |values: &[i16]| values.iter().flat_map(|value| value.to_be_bytes()).collect::<Vec<u8>>();
    let longs = |values: &[u32]| values.iter().flat_map(|value| value.to_be_bytes()).collect::<Vec<u8>>();
    // 64 units to the size; the outline goes through three corners that are on it.
    let head =
        [longs(&[0x1_0000, 0, 0, 0x5f0f_3cf5]), words(&[0, 64]), vec![0; 16], words(&[0, 0, 64, 64, 0, 8, 2, 0, 0])];
    let hhea = [longs(&[0x1_0000]), words(&[64, 0, 0, 72, 0, 0, 64, 1, 0, 0, 0, 0, 0, 0, 0, 2])];
    let maxp = [longs(&[0x1_0000]), words(&[2, 3, 1, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0])];
    let glyf = [words(&[1, 0, 0, 64, 64, 2, 0]), vec![1; 3], words(&[0, 64, -64, 0, 0, 64]), vec![0]];
    let one = u32::from(GREY.chars().next().expect("character"));
    let cmap = [words(&[0, 1, 3, 10]), longs(&[12]), words(&[12, 0]), longs(&[28, 0, 1, one, one, 1])];
    let tables = [
        (b"cmap", cmap.concat()),
        (b"glyf", glyf.concat()),
        (b"head", head.concat()),
        (b"hhea", hhea.concat()),
        (b"hmtx", words(&[72, 0, 72, 0])),
        (b"loca", words(&[0, 0, 15])),
        (b"maxp", maxp.concat()),
    ];
    let mut font = [longs(&[0x1_0000]), words(&[tables.len() as i16, 64, 2, 48])].concat();
    let mut at = (font.len() + tables.len() * 16) as u32;
    for (name, table) in &tables {
        font.extend(*name);
        font.extend(longs(&[0, at, table.len() as u32]));
        at += (table.len() as u32).next_multiple_of(4);
    }
    for (_, table) in tables {
        font.extend(table);
        font.resize(font.len().next_multiple_of(4), 0);
    }
    font
}

/// An interface of ours that finds the skins and the sprites of the texts.
fn ours_beside(screen: &Screen, install: &rc_data::Install) -> Gui {
    let mut gui = our_gui(&screen.env);
    gui.objects.assets = Some(Arc::new(game(install)));
    gui
}

fn witness(install: &rc_data::Install, card: &Card, shaders: &PackShaderSources) -> Screen {
    let mut screen = Screen::new(card, whole_game(install), shaders, DRAWN);
    screen.gui.objects.assets = Some(Arc::new(game(install)));
    screen
}

/// The shadow of a glyph comes before it, a quarter as bright, one unit further. Each corner is a hair inside the glyph in
/// its page. The lines come after the glyphs, from their corner at the bottom left.
#[test]
fn a_text_of_the_screens_is_laid_out_like_in_the_game() {
    let Some(install) = installed() else { return };
    let shaders = accepted_pack(&install, &witness_pack(&install, "texts"));
    let Some(card) = cards().into_iter().next() else { return };
    let mut screen = witness(&install, &card, &shaders);
    let queue = &card.2;

    let found = screen.faces(|g| {
        g.text(queue, &plain("H"), 10.0, 20.0, 0xff12_3456, true, 0);
    });
    let [("text_gui", None, face)] = found.as_slice() else { panic!("{found:?}") };
    assert_eq!(corners(&face[..4]), around([11.0, 21.0, 8.0, 8.0]));
    assert_eq!(corners(&face[4..]), around([10.0, 20.0, 8.0, 8.0]));
    assert_eq!([0, 4].map(|i| face[i].color), [[4, 13, 21, 255], [0x12, 0x34, 0x56, 255]]);
    let [near, far] = [0.01, 7.99].map(|at| at / 256.0);
    assert_eq!([0, 1, 2, 3].map(|i| face[i].uv), [[near, near], [near, far], [far, far], [far, near]]);
    assert_eq!(face.iter().map(|v| v.position[2]).sum::<f32>(), 0.0, "all that is not a line is flat");
    assert_eq!(screen.gui.pages_of_packs(), [(256, false)]);

    // Through then under, each with its shadow first.
    let line = chars(&screen.gui, &styled("H", &["underlined", "strikethrough"], "white"));
    let found = screen.faces(|g| {
        g.text(queue, &line, 10.0, 20.0, WHITE, true, 0);
    });
    let [("text_gui", None, face)] = found.as_slice() else { panic!("{found:?}") };
    let lines = &face[8..];
    let from_the_bottom = |[x, y]: [f32; 2]| [[x, y + 1.0], [x + 7.0, y + 1.0], [x + 7.0, y], [x, y]];
    let wanted = [[10.0, 24.5], [9.0, 23.5], [10.0, 29.0], [9.0, 28.0]].map(from_the_bottom);
    assert_eq!(lines.chunks(4).map(corners).collect::<Vec<_>>(), wanted);
    assert_eq!([0, 4, 8, 12].map(|i| lines[i].position[2]), [0.01, 0.04, 0.01, 0.04]);

    // Glyphs half as large as their images: so is what their shadow is away.
    let found = screen.faces(|g| {
        g.text(queue, &plain(HALF), 10.0, 20.0, WHITE, true, 0);
    });
    let [("text_gui", None, face)] = found.as_slice() else { panic!("{found:?}") };
    let [shadow, main] = [corners(&face[..4]), corners(&face[4..])];
    assert_eq!(shadow, main.map(|[x, y]| [x + 0.5, y + 0.5]));
    assert_eq!((main[0], main[2][1]), ([10.0, 20.0], 28.0));
    assert_eq!(screen.gui.pages_of_packs(), [(256, false)]);

    // What only covers has its own pages and its own program.
    let found = screen.faces(|g| {
        g.text(queue, &plain(GREY), 10.0, 20.0, WHITE, false, 0);
    });
    let [("text_gui_grayscale", None, face)] = found.as_slice() else { panic!("{found:?}") };
    assert_eq!(corners(face), around([10.0, 19.0, 8.0, 8.0]));
    assert_eq!(screen.gui.pages_of_packs(), [(256, false), (256, true)]);

    // Another page when one is full: 15 rows of 15 at the most.
    let many: String = (0..226).map(|i| char::from_u32(0x5000 + i).expect("character")).collect();
    let found = screen.faces(|g| {
        g.text(queue, &plain(&many), 0.0, 0.0, WHITE, false, 0);
    });
    assert_eq!(
        found.iter().map(|(name, _, face)| (*name, face.len() / 4 > 0)).collect::<Vec<_>>(),
        [("text_gui", true); 2]
    );
    assert_eq!(found.iter().map(|(.., face)| face.len() / 4).sum::<usize>(), 226);
    assert_eq!(screen.gui.pages_of_packs(), [(256, false), (256, true), (256, false)]);
}

/// The scissor counts for the text as a whole: it is left out if nothing of it can be seen, and whole otherwise.
#[test]
fn a_text_is_cut_as_a_whole() {
    let Some(install) = installed() else { return };
    let shaders = accepted_pack(&install, &witness_pack(&install, "scissor"));
    let Some(card) = cards().into_iter().next() else { return };
    let mut screen = witness(&install, &card, &shaders);
    let found = screen.faces(|g| {
        g.set_clip(Some([0.0, 0.0, 12.0, 100.0]));
        g.text(&card.2, &plain("HHHH"), 10.0, 20.0, WHITE, false, 0);
        g.text(&card.2, &plain("HHHH"), 40.0, 20.0, WHITE, false, 0);
        g.set_clip(None);
    });
    let [("text_gui", Some(_), face)] = found.as_slice() else { panic!("{found:?}") };
    assert_eq!(face.len(), 4 * 4);
}

/// A head has the face and the hat of a skin, a sprite its image: 8 units wide, a unit higher than a glyph, with a shadow.
#[test]
fn an_object_in_a_text_is_a_face_of_its_image() {
    let Some(install) = installed() else { return };
    let shaders = accepted_pack(&install, &witness_pack(&install, "objects"));
    let Some(card) = cards().into_iter().next() else { return };
    let mut screen = witness(&install, &card, &shaders);
    let mut faces = |text: &Nbt| {
        let line = chars(&screen.gui, text);
        let found = screen.faces(|g| {
            g.text(&card.2, &line, 10.0, 20.0, WHITE, true, 0);
        });
        let [("text_gui", None, face)] = found.as_slice() else { panic!("{found:?}") };
        face.clone()
    };
    let place = |face: &[Vertex]| [face[0].uv, face[2].uv].map(|uv| uv.map(|at| at * 64.0));
    let (with, without) = (faces(&head(true)), faces(&head(false)));
    assert_eq!((with.len(), without.len()), (16, 8));
    let [skin, hat] = [[[8.0, 8.0], [16.0, 16.0]], [[40.0, 8.0], [48.0, 16.0]]];
    assert_eq!(with.chunks(4).map(place).collect::<Vec<_>>(), [skin, hat, skin, hat]);
    assert_eq!(without.chunks(4).map(place).collect::<Vec<_>>(), [skin, skin]);
    let at = [around([11.0, 20.0, 8.0, 8.0]), around([10.0, 19.0, 8.0, 8.0])];
    assert_eq!(without.chunks(4).map(corners).collect::<Vec<_>>(), at);
    assert_eq!(faces(&sprite()).chunks(4).map(corners).collect::<Vec<_>>(), at);
}

/// In the world a text has some depth: its shadow, the second stroke of what is bold, itself, its lines, and behind all of
/// it its background, drawn first.
#[test]
fn a_text_of_the_world_has_the_depths_of_the_game() {
    let Some(install) = installed() else { return };
    let shaders = accepted_pack(&install, &witness_pack(&install, "depths"));
    let Some(card) = cards().into_iter().next() else { return };
    let mut screen = witness(&install, &card, &shaders);
    let gui = &mut screen.gui;
    gui.begin(W, H);
    let line = chars(gui, &styled("H", &["bold", "underlined"], "white"));
    let mut depths = |shadow| {
        let (faces, end) = gui.text_faces(&card.2, &line, [3.0, 4.0], WHITE, shadow, 0x4000_0000, [0.0; 2]);
        assert_eq!(end, 3.0 + 7.0);
        assert_eq!(faces[0].corners, [[2.0, 13.0], [10.0, 13.0], [10.0, 3.0], [2.0, 3.0]]);
        assert_eq!(faces[0].color, [0, 0, 0, 0x40]);
        faces.iter().map(|face| face.depth).collect::<Vec<_>>()
    };
    assert_eq!(depths(true), [-0.01, 0.0, 0.001, 0.03, 0.03 + 0.001, 0.01, 0.01 + 0.03]);
    assert_eq!(depths(false), [-0.01, 0.0, 0.001, 0.01]);
    // Nothing of it went to the screen.
    gui.upload(&card.1, &card.2, &mut screen.up);
    assert!(gui.recorded_faces().is_empty());
}

/// Signs, names, floating texts, names on maps and texts of the debug displays, as the frame prepares them.
struct World {
    target: Target,
    names: NameTags,
    signs: BlockText,
    floating: TextDisplays,
    lines: DebugLines,
    blocks: BlockEntities,
    entities: Entities,
}

const FROM_THE_EYE: BackFaceTest = BackFaceTest { eye: Vec3::ZERO, pixels_per_radian: 187.0 };
/// Color, glowing, hanging; the last line holds everything.
const SIGNS: [(&str, bool, bool); 4] =
    [("blue", true, false), ("black", true, false), ("white", false, false), ("lime", false, true)];

fn placed(x: f32, y: f32, scale: f32) -> Mat4 {
    Mat4::from_translation(Vec3::new(x, y, -2.0)) * Mat4::from_scale(Vec3::new(scale, -scale, scale))
}

impl World {
    fn new((_, device, queue): &Card) -> Option<World> {
        let data = Arc::new(rc_testdata::version_data()?);
        let target = Target::new(device, queue, test_projection(), Vec3::ZERO);
        let layout = &target.cam_layout;
        let mut names = NameTags::new(device, layout, FORMAT);
        names.set_background(0.25);
        let mut lines = DebugLines::new(device, layout, FORMAT);
        lines.right_up = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0]];
        let (signs, floating) = (BlockText::new(device, layout, FORMAT), TextDisplays::new(device, layout, FORMAT));

        let rank = |registry: &str, name: &str| {
            let entries = &data.registry(registry).expect("registry").entries;
            entries.iter().position(|entry| entry == name).expect("entry") as i32
        };
        let sign = rank("minecraft:block_entity_type", "minecraft:sign");
        let oak = data.blocks.iter().find(|block| block.name == "minecraft:oak_sign").expect("sign").default_state;
        let one = |(x, (color, glowing, _)): (u8, (&str, bool, bool))| {
            let messages = Nbt::List(vec![string("Hill"), string(HALF), string(""), everything()]);
            let glowing = Nbt::Byte(glowing.into());
            let text = [("messages", messages), ("color", string(color)), ("has_glowing_text", glowing)];
            let sides = compound(&[("front_text", compound(&text)), ("back_text", compound(&text))]);
            rc_packets::chunk::BlockEntity { x, y: 64, z: 1, kind: sign, data: Some(sides) }
        };
        let column: Vec<_> = (0..).zip(SIGNS).map(one).collect();
        let mut blocks = BlockEntities::new(data.clone());
        blocks.load_chunk(0, 0, &column, |_, _, _| oak);

        let type_names = data.registry("minecraft:entity_type").expect("registry").entries.clone();
        let kind = rank("minecraft:entity_type", "minecraft:text_display");
        let mut entities = Entities { type_names, ..Default::default() };
        for (id, (text, width, flags)) in (0..).zip(Self::floating_texts()) {
            let add = rc_packets::entity::AddEntity {
                id,
                uuid: 1 + id as u128,
                kind,
                pos: [0.5, 64.0, 0.5],
                velocity: [0.0; 3],
                pitch: 0.0,
                yaw: 0.0,
                head_yaw: 0.0,
                data: 0,
            };
            entities.apply(rc_client::EntityEvent::Add(Box::new(add)));
            use rc_packets::entity::Meta;
            let values = vec![(23, Meta::Component(text)), (24, Meta::Int(width)), (27, Meta::Byte(flags))];
            entities.apply(rc_client::EntityEvent::Data { id, values });
        }
        entities.tick();
        Some(World { target, names, signs, floating, lines, blocks, entities })
    }

    /// Text, line width and flags: shadow 1, through the walls 2, usual background 4, left 8.
    fn floating_texts() -> [(Nbt, i32, i8); 4] {
        [(everything(), 200, 1), (string("two lines"), 20, 4 | 8), (everything(), 200, 2), (string("faint"), 200, 1)]
    }

    /// Lays out and sends a frame, for our own programs or for those of the packs.
    fn prepare(&mut self, gui: &mut Gui, (_, device, queue): &Card, up: &mut Uploader, by_packs: bool) {
        gui.begin(W, H);
        gui.begin_world_texts(by_packs);
        self.names.begin(Vec3::X, Vec3::Y);
        let names = [
            (string("Name"), [-0.9, 1.2], false, (15, 15)),
            (string("Sneaks"), [0.0, 1.2], true, (15, 3)),
            (styled("Dark", &["bold"], "gold"), [0.9, 1.2], false, (0, 1)),
        ];
        for (id, (name, [x, y], sneaks, light)) in (0..).zip(&names) {
            let laid = |lang: &rc_text::Lang| {
                rc_text::styled_chars(&rc_text::flatten(&rc_text::from_nbt(name).expect("text"), lang))
            };
            self.names.push(gui, queue, id, NameRef::Nbt(name), laid, Vec3::new(*x, *y, -2.0), *sneaks, *light);
        }

        let sign = |(i, (_, _, hanging)): (usize, (&str, bool, bool))| {
            let at = placed([-0.7, 0.7][i % 2], [0.75, 0.25][i / 2], 0.013);
            let turned = at * Mat4::from_rotation_y(std::f32::consts::PI);
            SignDraw { pos: [i as i32, 64, 1], faces: [at, turned], light: 0xf0a0, hanging, near: true }
        };
        let signs: Vec<SignDraw> = SIGNS.into_iter().enumerate().map(sign).collect();
        self.signs.prepare(gui, queue, &signs, &self.blocks, &FROM_THE_EYE);

        let texts = Self::floating_texts();
        let of_entity = |id: usize, x: f32, y: f32, opacity: u8, background: u32| TextDraw {
            id: id as i32,
            m: placed(x, y, 0.014),
            light: 0xa0f0,
            opacity,
            background,
            flags: texts[id].2,
            label: u32::MAX,
            hand: false,
        };
        // The map looks away from the reader.
        let of_map = |x: f32, hand| TextDraw {
            m: placed(x, -1.1, 0.03) * Mat4::from_scale(Vec3::new(1.0, 1.0, -1.0)),
            flags: 0,
            label: 0,
            hand,
            ..of_entity(0, 0.0, 0.0, 255, 0x8000_0000)
        };
        let texts = [
            of_entity(0, -0.7, -0.25, 255, 0x8040_2010),
            of_entity(1, 0.7, -0.35, 255, 0),
            of_entity(2, -0.7, -0.6, 200, 0x6000_4080),
            of_entity(3, 0.7, -0.6, 90, 0),
            of_map(-0.9, false),
            of_map(0.9, true),
        ];
        let labels = [string("Home")];
        self.floating.prepare(gui, queue, &texts, &labels, &self.entities, 0x4000_0000, &FROM_THE_EYE);

        self.lines.clear();
        self.lines.text(gui, queue, [-0.3, -0.85, -2.0], "trace", 0xff40_ff80, 0.32);
        self.lines.front_text(gui, queue, [0.3, -0.85, -2.0], "on top", 0xffff_8040, 0.32);
        self.send(gui, (device, queue), up);
    }

    fn send(&mut self, gui: &mut Gui, (device, queue): (&wgpu::Device, &wgpu::Queue), up: &mut Uploader) {
        let through = through_walls(self.names.seen(), self.floating.seen(), Vec3::ZERO);
        let view = || gui.glyph_view();
        self.names.upload(&through, device, queue, up, gui.glyph_gen, view);
        self.signs.upload(device, queue, up, gui.glyph_gen, view);
        self.floating.upload(&through, device, queue, up, gui.glyph_gen, view);
        self.lines.upload(device, queue, up, (SIZE, SIZE), gui);
        gui.upload(device, queue, up);
    }

    /// The same with nothing but `name`, or the floating text that nothing hides, at each of these depths, in the middle of
    /// the image; what is behind them is opaque.
    fn stack(
        &mut self,
        (gui, up): (&mut Gui, &mut Uploader),
        (_, device, queue): &Card,
        name: &Nbt,
        texts: &[(Through, f32)],
        by_packs: bool,
    ) {
        gui.begin(W, H);
        gui.begin_world_texts(by_packs);
        self.names.set_background(1.0);
        self.names.begin(Vec3::X, Vec3::Y);
        let mut floating = Vec::new();
        for (id, (kind, z)) in (0..).zip(texts) {
            if *kind == Through::Name {
                let line = chars(gui, name);
                let at = Vec3::new(0.0, 0.1, *z);
                self.names.push(gui, queue, id, NameRef::Nbt(name), |_| line, at, false, (15, 15));
                continue;
            }
            floating.push(TextDraw {
                id: 2,
                m: Mat4::from_translation(Vec3::new(0.0, -0.1, *z)) * Mat4::from_scale(Vec3::new(0.025, -0.025, 0.025)),
                light: 0xf0f0,
                opacity: 255,
                background: 0xff20_4060,
                flags: 2,
                label: u32::MAX,
                hand: false,
            });
        }
        self.signs.prepare(gui, queue, &[], &self.blocks, &FROM_THE_EYE);
        self.floating.prepare(gui, queue, &floating, &[], &self.entities, 0, &FROM_THE_EYE);
        self.lines.clear();
        self.send(gui, (device, queue), up);
    }

    /// The image of the last frame prepared, over a wall at this depth (0: none, 1: before everything).
    fn draw(&self, screen: &mut Screen, by_packs: bool, wall: f32) -> Vec<u8> {
        let Screen { env, gui, packs, up } = screen;
        let (device, queue) = (&env.device, &env.queue);
        if by_packs {
            packs.begin(&FrameValues { size: (SIZE, SIZE), ..Default::default() }, None);
            let light = packs.light_view(&self.target.lightmap);
            let view = View {
                projection: test_projection(),
                rotation: Mat4::IDENTITY,
                eye: Vec3::ZERO,
                fog: None,
                lights: [[0.0, 1.0, 0.0]; 2],
                flat: false,
                target: None,
                scissor: None,
            };
            gui.record_world_texts(packs, false, &view, &light);
            packs.draws.new_batch();
            gui.record_world_texts(packs, true, &view, &light);
            packs.draws.upload(queue, up);
        }
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.target.color_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color { r: 0.1, g: 0.2, b: 0.3, a: 1.0 }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.target.depth_view,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(wall), store: wgpu::StoreOp::Store }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            pass.set_bind_group(0, &self.target.cam_bind, &[]);
            let size = SIZE as f32;
            if by_packs {
                let replay =
                    |layer, pass: &mut wgpu::RenderPass<'_>| packs.draws.replay(Family::WorldText, layer, pass);
                let layers = [Layer::Solid, Layer::Blended, Layer::Last, Layer::Front];
                layers.into_iter().for_each(|layer| replay(layer, &mut pass));
                pass.set_viewport(0.0, 0.0, size, size, 1.0, 1.0);
                replay(Layer::OnTop, &mut pass);
                pass.set_viewport(0.0, 0.0, size, size, 0.0, 1.0);
                replay(Layer::Hand(Phase::Translucent), &mut pass);
            } else {
                self.names.draw_normal(&mut pass);
                self.signs.draw(&mut pass);
                self.floating.draw_offset(&mut pass);
                self.lines.draw_in_the_world(&mut pass, &|_, _, _| false);
                for turn in 0..self.names.turns() {
                    self.names.draw_see_through(&mut pass, turn);
                    self.floating.draw_see_through(&mut pass, turn);
                }
                self.lines.draw_front_texts(&mut pass, false);
                self.floating.draw_hand(&mut pass);
            }
        }
        self.target.read(device, queue, up, encoder)
    }
}

/// Pixels that are not of the background, and those whose colour is further than `limit` from the other image.
fn compared(found: &[u8], expected: &[u8], limit: u8) -> (usize, usize) {
    let (found, expected) = (found.as_chunks::<4>().0, expected.as_chunks::<4>().0);
    let drawn = expected.iter().filter(|texel| **texel != expected[0]).count();
    let far = |(a, b): &(&[u8; 4], &[u8; 4])| a[..3].iter().zip(*b).any(|(a, b)| a.abs_diff(*b) > limit);
    (drawn, found.iter().zip(expected).filter(far).count())
}

/// The programs of the game draw the texts of the world like ours, those that a wall hides too. A few pixels are away, 35
/// on both cards, the same as in 26.3: the soft edges of the glyphs of a TrueType font, where an outline or a shadow lies
/// under the text. Fewer layers of it show through in the game; its sorting by distance only accounts for some of that.
#[test]
fn the_programs_of_the_game_draw_the_same_texts_of_the_world() {
    let Some(install) = installed() else { return };
    let shaders = accepted_pack(&install, &witness_pack(&install, "world-texts"));
    for card in cards() {
        let mut theirs = witness(&install, &card, &shaders);
        let mut ours = ours_beside(&theirs, &install);
        let Some(mut world) = World::new(&card) else { return };
        for (wall, least) in [(0.0, 9000), (1.0, 1000)] {
            world.prepare(&mut ours, &card, &mut theirs.up, false);
            let expected = world.draw(&mut theirs, false, wall);
            world.prepare(&mut theirs.gui, &card, &mut theirs.up, true);
            let found = world.draw(&mut theirs, true, wall);
            let (drawn, far) = compared(&found, &expected, 3);
            eprintln!("{:?}, wall {wall}: {far} pixels of {drawn} away", card.0);
            assert!(drawn > least, "{:?}, wall {wall}: {drawn} pixels drawn", card.0);
            assert!(far * 200 < drawn, "{:?}, wall {wall}: {far} pixels of {drawn} away", card.0);
        }
    }
}

/// What a glyph of a TrueType font covers in part lets what is behind it show, through the walls too: where it covers a
/// half, a white one is a grey of 128, laid by half over the background of 32, 64 and 96. That grey hid the background
/// before 26.4.1. By the packs and by us.
#[test]
fn soft_edges_blend_through_the_walls() {
    let Some(install) = installed() else { return };
    let shaders = accepted_pack(&install, &witness_pack(&install, "soft-edges"));
    for card in cards() {
        let mut theirs = Screen::new(&card, with_a_triangle(&install, None), &shaders, DRAWN);
        let mut ours = our_gui(&theirs.env);
        let Some(mut world) = World::new(&card) else { return };
        for by_packs in [false, true] {
            let gui = if by_packs { &mut theirs.gui } else { &mut ours };
            world.stack((gui, &mut theirs.up), &card, &string(""), &[(Through::Display, -1.0)], by_packs);
            let found = world.draw(&mut theirs, by_packs, 1.0);
            let near = |texel: &&[u8; 4]| texel[..3].iter().zip([80, 96, 112]).all(|(a, b)| a.abs_diff(b) <= 2);
            let blended = found.as_chunks::<4>().0.iter().filter(near).count();
            assert!(blended > 100, "{:?}, by the packs: {by_packs}: {blended} pixels", card.0);
        }
    }
}

/// What the walls do not hide does not test the depth: names and floating texts are drawn together from the farthest to the
/// nearest, whatever comes first, each as a whole. A nearer text with an opaque background hides all of the one behind it,
/// its letters of other pages and its images too. By the packs and by us.
#[test]
fn of_the_texts_seen_through_the_walls_the_nearest_is_over_the_others() {
    use Through::{Display, Name};
    let Some(install) = installed() else { return };
    let shaders = accepted_pack(&install, &witness_pack(&install, "stacked-texts"));
    let (near, far, farther) = (-2.0, -3.0, -4.0);
    for card in cards() {
        let mut theirs = witness(&install, &card, &shaders);
        let mut ours = ours_beside(&theirs, &install);
        let Some(mut world) = World::new(&card) else { return };
        for by_packs in [false, true] {
            let mut image = |texts: &[(Through, f32)]| {
                let gui = if by_packs { &mut theirs.gui } else { &mut ours };
                world.stack((gui, &mut theirs.up), &card, &everything(), texts, by_packs);
                world.draw(&mut theirs, by_packs, 1.0)
            };
            for front in [Name, Display] {
                let alone = image(&[(front, near)]);
                let behind = image(&[(Display, far), (Name, farther)]);
                assert!(compared(&behind, &alone, 3).1 > 500, "{:?}: a text that shows the difference", card.0);
                for [a, b] in [[Name, Display], [Display, Name], [Name, Name], [Display, Display]] {
                    for texts in [
                        [(front, near), (a, far), (b, farther)],
                        [(a, far), (front, near), (b, farther)],
                        [(b, farther), (a, far), (front, near)],
                    ] {
                        let (drawn, away) = compared(&image(&texts), &alone, 0);
                        let case = format!("{:?}, by the packs: {by_packs}, {texts:?}", card.0);
                        assert!(drawn > 500 && away == 0, "{case}: {away} pixels of {drawn} away");
                    }
                }
            }
        }
    }
}

/// The line through a text seen through a wall is over its heads, its sprites and its letters of any page, which do not
/// belong to the page of the line.
#[test]
fn a_line_is_over_all_the_text_that_it_strikes_through_a_wall() {
    let Some(install) = installed() else { return };
    let shaders = accepted_pack(&install, &witness_pack(&install, "struck-texts"));
    let struck = |text: Nbt| {
        let Nbt::Compound(mut fields) = text else { unreachable!() };
        fields.extend([("strikethrough".into(), Nbt::Byte(1)), ("color".into(), string("red"))]);
        Nbt::Compound(fields)
    };
    let letters = [styled("H", &["strikethrough"], "red"), styled(HALF, &["strikethrough"], "red")];
    let name = Nbt::List(letters.into_iter().chain([head(true), sprite()].map(struck)).collect());
    for card in cards() {
        let mut theirs = witness(&install, &card, &shaders);
        let mut ours = ours_beside(&theirs, &install);
        let Some(mut world) = World::new(&card) else { return };
        let one = [(Through::Name, -1.0)];
        world.stack((&mut ours, &mut theirs.up), &card, &name, &one, false);
        let expected = world.draw(&mut theirs, false, 1.0);
        world.stack((&mut theirs.gui, &mut theirs.up), &card, &name, &one, true);
        let found = world.draw(&mut theirs, true, 1.0);
        let (drawn, far) = compared(&found, &expected, 3);
        // Where two texels of an image meet on the very center of a pixel, either is right.
        assert!(drawn > 500 && far * 500 < drawn, "{:?}: {far} pixels of {drawn} away", card.0);
        // From one end to the other, but for the letters of the same page: nothing cuts the line.
        let red = |row: &&[[u8; 4]]| row.iter().filter(|[r, g, b, _]| *r > 200 && *g < 115 && *b < 115).count();
        let longest = found.as_chunks::<4>().0.chunks(SIZE as usize).map(|row| red(&row)).max().expect("rows");
        let width = |row: &[[u8; 4]]| row.iter().filter(|texel| texel[..3] != expected[..3]).count();
        let whole = expected.as_chunks::<4>().0.chunks(SIZE as usize).map(width).max().expect("rows");
        assert!(longest * 10 > whole * 9, "{:?}: a line of {longest} pixels under a text of {whole}", card.0);
    }
}

/// The programs of the game draw the texts of the screens like ours, at every scale and in small.
#[test]
fn the_programs_of_the_game_draw_the_same_texts_of_the_screens() {
    let Some(install) = installed() else { return };
    let shaders = accepted_pack(&install, &witness_pack(&install, "screen-texts"));
    for card in cards() {
        let mut theirs = witness(&install, &card, &shaders);
        let mut ours = ours_beside(&theirs, &install);
        for scale in 1..=6 {
            // Where two texels of an image of the text meet on the very center of a pixel, either is right.
            let line = |gui: &Gui, by: u32| {
                chars(gui, &if [2, 3, 4, 6].contains(&by) { everything() } else { everything_but_a_sprite() })
            };
            let draw = |gui: &mut Gui| {
                gui.scale_option = scale;
                gui.begin(W, H);
                let large = line(gui, scale);
                gui.text(&card.2, &large, 10.0, 10.0, WHITE, true, 0);
                gui.text(&card.2, &large, 10.0, 30.0, 0x80ff_ffff, false, 0);
                if scale % 2 == 0 {
                    let small = line(gui, scale / 2);
                    gui.pose = 0.5;
                    gui.text(&card.2, &small, 20.0, 100.0, 0xffff_c080, true, 0);
                    gui.pose = 1.0;
                }
            };
            draw(&mut ours);
            let expected = draw_ours(&theirs.env, &mut ours, &mut theirs.up);
            draw(&mut theirs.gui);
            let (found, _) = theirs.draw();
            assert!(found.as_chunks::<4>().0.iter().filter(|texel| **texel != BEHIND).count() > 300);
            assert_near(&format!("{:?}, scale {scale}", card.0), &found, &expected, 2, |_, _| true);
        }
    }
}

/// A pack finds a text by its colour and moves it, as those that make a display of their own of a title or of a name do:
/// on the screen and in the world, what has another colour stays.
#[test]
fn a_pack_moves_the_text_of_a_colour() {
    let Some(install) = installed() else { return };
    let more = "if (ivec3(round(Color.rgb * 255.0)) == ivec3(10, 20, 30)) gl_Position.x += gl_Position.w;\n";
    let text = ending(&install, "text.vsh", more);
    let shaders = accepted_pack(&install, &pack("moving-text", &[("text.vsh", &text)]));
    for card in cards() {
        let mut screen = Screen::new(&card, game(&install), &shaders, DRAWN);
        assert!(!screen.packs.families.contains_key(&Family::Interface), "only its texts");
        let gui = &mut screen.gui;
        gui.scale_option = 2;
        gui.begin(W, H);
        gui.text(&card.2, &plain("MMMM"), 10.0, 10.0, 0xff0a_141e, false, 0);
        gui.text(&card.2, &plain("MMMM"), 10.0, 30.0, 0xff0a_141f, false, 0);
        let (image, _) = screen.draw();
        let any = |x: std::ops::Range<u32>, rows: std::ops::Range<u32>| {
            rows.flat_map(|y| x.clone().map(move |x| (x, y))).any(|(x, y)| texel(&image, x, y) != BEHIND)
        };
        assert_eq!([any(20..80, 20..40), any(820..880, 20..40)], [false, true], "{:?}: gone", card.0);
        assert_eq!([any(20..80, 60..80), any(820..880, 60..80)], [true, false], "{:?}: stays", card.0);

        let Some(mut world) = World::new(&card) else { return };
        screen.gui.begin(W, H);
        screen.gui.begin_world_texts(true);
        world.names.begin(Vec3::X, Vec3::Y);
        for (id, color, y) in [(0, "#0a141e", 0.5), (1, "#0a141f", -0.5)] {
            let (name, at) = (styled("MMMM", &[], color), Vec3::new(-0.7, y, -2.0));
            let line = chars(&screen.gui, &name);
            world.names.push(&mut screen.gui, &card.2, id, NameRef::Nbt(&name), |_| line, at, false, (15, 15));
        }
        screen.gui.upload(&card.1, &card.2, &mut screen.up);
        let image = world.draw(&mut screen, true, 0.0);
        let dark = |left: bool, up: bool| {
            let texels = image.as_chunks::<4>().0.iter().enumerate();
            let there = |i: u32| (i % SIZE < SIZE / 2, i / SIZE < SIZE / 2) == (left, up);
            // The text is darker than the background behind it, which stays.
            texels.filter(|(i, texel)| there(*i as u32) && texel[2] < 35).count()
        };
        assert!(dark(true, true) == 0 && dark(false, true) > 20, "{:?}: gone", card.0);
        assert!(dark(true, false) > 20 && dark(false, false) == 0, "{:?}: stays", card.0);
    }
}

/// Where each kind of text goes, how it is drawn, its light and its place.
#[test]
fn the_texts_of_the_world_are_sorted_like_in_the_game() {
    let Some(install) = installed() else { return };
    let shaders = accepted_pack(&install, &witness_pack(&install, "kinds"));
    let Some(card) = cards().into_iter().next() else { return };
    let mut screen = witness(&install, &card, &shaders);
    let Some(mut world) = World::new(&card) else { return };
    let gui = &mut screen.gui;
    let name = string("H");
    let mut named = |gui: &mut Gui, sneaks, light| {
        gui.begin(W, H);
        gui.begin_world_texts(true);
        world.names.begin(Vec3::X, Vec3::Y);
        let line = chars(gui, &name);
        world.names.push(gui, &card.2, 7, NameRef::Nbt(&name), |_| line, Vec3::new(5.0, 6.0, 7.0), sneaks, light);
        gui.world_texts().expect("texts of the packs").groups()
    };
    let page = Sheet::Page { rank: 0, grey: false };

    // Lit at least a little where nothing hides it, in white; faint, with its background and as lit as its entity behind.
    let found = named(gui, false, (1, 0));
    let [(Part::Opaque, Mode::Normal, first, front), (Part::SeeThrough, Mode::SeeThrough, second, behind)] =
        found.as_slice()
    else {
        panic!("{:?}", found.iter().map(|(part, mode, sheet, _)| (*part, *mode, *sheet)).collect::<Vec<_>>())
    };
    assert_eq!([first, second], [&page; 2]);
    let seen = |v: &Vertex| (v.color, v.light);
    assert_eq!((front.len(), seen(&front[0])), (4, ([255; 4], [32, 32])));
    assert_eq!((behind.len(), seen(&behind[0])), (8, ([0, 0, 0, 63], [16, 0])));
    assert_eq!(seen(&behind[4]), ([255, 255, 255, 127], [16, 0]));
    // A unit is a fortieth of a block; the first glyph starts half a width, in whole units, on the left.
    let at = |v: &Vertex| (Vec3::from(v.position) - Vec3::new(5.0, 6.0, 7.0)) * 40.0;
    assert!(at(&front[0]).abs_diff_eq(Vec3::new(-3.0, 0.0, 0.0), 1e-4), "{:?}", at(&front[0]));
    assert!(at(&front[2]).abs_diff_eq(Vec3::new(5.0, -8.0, 0.0), 1e-4), "{:?}", at(&front[2]));
    assert!(at(&behind[0]).abs_diff_eq(Vec3::new(-4.0, -9.0, -0.01), 1e-4), "{:?}", at(&behind[0]));

    let found = named(gui, true, (1, 0));
    let [(Part::Names, Mode::Normal, _, only)] = found.as_slice() else { panic!("{} kinds", found.len()) };
    assert_eq!((only.len(), seen(&only[0])), (8, ([0, 0, 0, 63], [16, 0])));

    world.prepare(gui, &card, &mut screen.up, true);
    let kinds: BTreeSet<String> = gui
        .world_texts()
        .expect("texts of the packs")
        .groups()
        .into_iter()
        .map(|(part, mode, sheet, _)| {
            let sheet = match sheet {
                Sheet::Page { grey, .. } => ["glyphs", "grey glyphs"][usize::from(grey)],
                Sheet::Image(_) => "images",
            };
            format!("{part:?} {mode:?} {sheet}")
        })
        .collect();
    let expected = [
        "Hand Normal glyphs",
        "Names Normal glyphs",
        "OnTop Normal glyphs",
        "Opaque Nearer glyphs",
        "Opaque Nearer grey glyphs",
        "Opaque Nearer images",
        "Opaque Normal glyphs",
        "Opaque Normal grey glyphs",
        "Opaque Normal images",
        "Others Nearer glyphs",
        "Others Normal glyphs",
        "SeeThrough SeeThrough glyphs",
        "SeeThrough SeeThrough grey glyphs",
        "SeeThrough SeeThrough images",
        "Traces Normal glyphs",
    ];
    assert_eq!(kinds.iter().map(String::as_str).collect::<Vec<_>>(), expected);
}

/// The outline of a glowing sign is eight times the text, each glyph as far from its place as its own shadow would be:
/// half a unit for those of half the size. By the packs and by us.
#[test]
fn the_outline_of_a_sign_is_as_far_as_the_shadow_of_each_glyph() {
    let Some(install) = installed() else { return };
    let shaders = accepted_pack(&install, &witness_pack(&install, "outline"));
    let Some(card) = cards().into_iter().next() else { return };
    let mut screen = witness(&install, &card, &shaders);
    let Some(mut world) = World::new(&card) else { return };
    let gui = &mut screen.gui;
    gui.begin(W, H);
    gui.begin_world_texts(true);
    let still = [Mat4::IDENTITY; 2];
    let sign = SignDraw { pos: [0, 64, 1], faces: still, light: 0, hanging: false, near: true };
    world.signs.prepare(gui, &card.2, &[sign], &world.blocks, &FROM_THE_EYE);
    let groups = gui.world_texts().expect("texts of the packs").groups();
    let of = |wanted: Mode| {
        let of_glyphs = Sheet::Page { rank: 0, grey: false };
        &groups.iter().find(|(_, mode, sheet, _)| (*mode, *sheet) == (wanted, of_glyphs)).expect("group").3
    };
    let (text, outline) = (of(Mode::Nearer), of(Mode::Normal));
    let eight = [[-1, -1], [-1, 0], [-1, 1], [0, -1], [0, 1], [1, -1], [1, 0], [1, 1]];
    // Four letters on the first line, one on the second.
    for (first, letters, far) in [(0, 4, 1.0), (4, 1, 0.5)] {
        let (text, outline) = (&text[first * 4..], &outline[eight.len() * first * 4..]);
        for (copy, [x, y]) in eight.into_iter().enumerate() {
            let copy = &outline[copy * letters * 4..][..letters * 4];
            let shift = |(v, of): (&Vertex, &Vertex)| Vec3::from(v.position) - Vec3::from(of.position);
            let wanted = Vec3::new(x as f32 * far, y as f32 * far, 0.0);
            assert!(copy.iter().zip(text).map(shift).all(|d| d == wanted), "{letters}: {x}, {y}");
        }
    }

    let mut ours = our_gui(&screen.env);
    ours.begin(W, H);
    for (text, far) in [("H", 1.0), (HALF, 0.5)] {
        let mut left = |copy| {
            let quads = ours.text_quads_at(&card.2, &plain(text), [20.0, 10.0], WHITE, copy);
            quads.iter().map(|v| v.pos).reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1])]).expect("glyph")
        };
        let [x, y] = left([0.0; 2]);
        assert_eq!(left([-1.0, 1.0]), [x - far, y + far], "{text}");
    }
}

/// A text is centred by its width in whole units, rounded up, whatever its glyphs add up to.
#[test]
fn a_centred_text_is_centred_by_whole_units() {
    let Some(install) = installed() else { return };
    let shaders = accepted_pack(&install, &witness_pack(&install, "centred"));
    let Some(card) = cards().into_iter().next() else { return };
    let mut screen = witness(&install, &card, &shaders);
    let mut ours = our_gui(&screen.env);
    ours.begin(W, H);
    screen.gui.begin(W, H);
    // The bold ones of half the size are half a unit wider than a whole number.
    let line = chars(&ours, &styled(HALF, &["bold"], "white"));
    let (_, end) = screen.gui.text_faces(&card.2, &line, [0.0; 2], WHITE, false, 0, [0.0; 2]);
    assert_ne!(end, end.ceil(), "a text that shows the difference");
    let start = |x: Vec<f32>| x.into_iter().reduce(f32::min).expect("glyph");
    let alone = start(ours.text_quads_left(&card.2, &line, WHITE, false).iter().map(|v| v.pos[0]).collect());
    let centred = start(ours.text_quads(&card.2, &line, WHITE, 0).iter().map(|v| v.pos[0]).collect());
    assert_eq!(centred, alone - end.ceil() / 2.0);
    let theirs = screen.gui.centred_faces(&card.2, &line, WHITE, 0);
    assert_eq!(start(theirs.iter().flat_map(|face| face.corners).map(|[x, _]| x).collect()), centred);
}

/// Nobody has ever seen the dark background that the game asks for behind the names of the map of a cartography table.
#[test]
fn the_names_on_the_map_of_a_cartography_table_have_no_background() {
    use crate::gui::tests_opt;
    use crate::menu::Kind;
    use rc_packets::map::{MapDecoration, MapItemData, MapPatch};
    let Some(e) = tests_opt::env() else { return };
    let _one_at_a_time = crate::tooltips::test_fixture::world_inputs_lock();
    let world = crate::tooltips::test_fixture::TooltipWorld::new();
    let (id, grass) = (78, 1 << 2 | 2);
    let patch = Some(MapPatch { x0: 0, y0: 0, width: 128, height: 128, colors: vec![grass; 128 * 128] });
    let name = Some(string("HHHH"));
    let decorations = Some(vec![MapDecoration { kind: 4, x: 0, y: 0, rot: 8, name }]);
    crate::maps::store().apply(MapItemData { id, scale: 0, locked: false, decorations, patch });
    let mut inventory = crate::inventory::PlayerInventory::default();
    let table = Kind::Special(crate::menu_special::Sp::Cartography);
    inventory.open(1, table, Some(rc_text::Component::text("Table")));
    inventory.container.as_mut().expect("menu").slots[0] =
        Some(world.stack("minecraft:filled_map", vec![("minecraft:map_id", vec![id as u8])]));
    let mut gui = tests_opt::gui(&e, tests_opt::ALL);
    gui.begin(W, H);
    let mut screen = crate::screens::Screens::default();
    screen.open = true;
    let env = crate::stack::HudEnv::empty();
    let items = crate::hud::HotbarItems { inv: &inventory, env: &env, ..world.items() };
    screen.draw(&mut gui, &e.queue, &inventory, &items, None);
    gui.overlays_here();
    gui.models_here();
    let image = tests_opt::render(&e, &mut gui, &mut Uploader::new(&e.device, true));
    let [r, g, b, _] = crate::maps::palette()[usize::from(grass)];
    let count = |color: [u8; 3]| {
        let near = |texel: &&[u8; 4]| texel.iter().zip(color).all(|(a, b)| a.abs_diff(b) <= 2);
        image.as_chunks::<4>().0.iter().filter(near).count()
    };
    assert!(count([r, g, b]) > 1000, "the map");
    assert_eq!(count([r, g, b].map(|c| (f32::from(c) * 127.0 / 255.0) as u8)), 0, "a background darkens it");
}

/// With a pack that leaves the texts alone, nothing is laid out for the packs and nothing is kept for them; nor without
/// any.
#[test]
fn texts_that_no_pack_draws_stay_ours() {
    let Some(install) = installed() else { return };
    let text = ending(&install, "gui.vsh", "") + "\n// other\n";
    let shapes = accepted_pack(&install, &pack("shapes-alone", &[("gui.vsh", text.as_str())]));
    let Some(card) = cards().into_iter().next() else { return };
    let mut screen = witness(&install, &card, &shapes);
    assert_eq!(screen.packs.families.keys().collect::<Vec<_>>(), [&Family::Interface]);
    let mut without = ours_beside(&screen, &install);
    let Some(mut world) = World::new(&card) else { return };
    let mut up = Uploader::new(&card.1, true);
    for gui in [&mut without, &mut screen.gui] {
        world.prepare(gui, &card, &mut up, false);
        assert!(gui.world_texts().is_none() && gui.pages_of_packs().is_empty() && gui.recorded_faces().is_empty());
        gui.begin(W, H);
        let line = chars(gui, &styled("Text", &["bold", "underlined"], "red"));
        gui.text(&card.2, &line, 10.0, 10.0, WHITE, true, 0);
        gui.upload(&card.1, &card.2, &mut up);
        assert!(gui.pages_of_packs().is_empty() && gui.recorded_faces().is_empty());
    }
}

/// Other fonts: the pages are made again, and what was laid out with the old ones is not shown any more.
#[test]
fn other_fonts_start_other_pages() {
    let Some(install) = installed() else { return };
    let shaders = accepted_pack(&install, &witness_pack(&install, "fonts"));
    let Some(card) = cards().into_iter().next() else { return };
    let mut screen = witness(&install, &card, &shaders);
    let faces = |gui: &mut Gui| {
        gui.begin(W, H);
        gui.text_faces(&card.2, &plain("H"), [0.0; 2], WHITE, false, 0, [0.0; 2]).0
    };
    let old = faces(&mut screen.gui);
    let (stamp, pages) = (screen.gui.sheets_stamp(), screen.gui.pages_of_packs());
    assert_eq!((old[0].sheet, pages), (Sheet::Page { rank: 0, grey: false }, vec![(256, false)]));
    let options = rc_assets::font::FontOptions { uniform: true, jp: false };
    let load = |id: &&str| ((*id).to_owned(), rc_assets::font::Font::load(&screen.env.assets, id, options));
    let fonts = crate::resources::FONT_IDS.iter().map(load).collect();
    screen.gui.set_fonts(fonts);
    assert_ne!(screen.gui.sheets_stamp(), stamp);
    assert!(screen.gui.pages_of_packs().is_empty());
    let new = faces(&mut screen.gui);
    assert_eq!((new[0].sheet, screen.gui.pages_of_packs().len()), (old[0].sheet, 1));
    assert_ne!(new[0].uv, old[0].uv, "another glyph");
}

/// A text is laid out once as long as it stays the same and is shown, in every frame if it is drawn at random.
#[test]
fn a_text_is_laid_out_again_only_when_it_changes() {
    let mut kept = Kept::<i32, &str, u32>::default();
    let times = Cell::new(0);
    let mut show = |frame: bool, stamp, key, of: &'static str, live| {
        if frame {
            kept.begin();
        }
        let make = || {
            times.set(times.get() + 1);
            (of, times.get(), live)
        };
        *kept.laid(stamp, key, |known| *known == of, make)
    };
    assert_eq!([show(true, 0, 1, "a", false), show(true, 0, 1, "a", false)], [1, 1]);
    assert_eq!([show(true, 0, 1, "b", false), show(false, 0, 1, "b", false)], [2, 2]);
    assert_eq!(show(true, 1, 1, "b", false), 3, "other fonts");
    assert_eq!([show(true, 1, 2, "b", true), show(true, 1, 2, "b", true)], [4, 5], "at random");
    assert_eq!(show(true, 1, 1, "b", false), 6, "not shown for a while");
}
