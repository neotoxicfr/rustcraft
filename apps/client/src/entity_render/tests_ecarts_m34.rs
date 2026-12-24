//! Moving blocks drawn like the terrain: tint, light, model and offset of the cell they come from,
//! shading of the dimension, light smoothed over each face, opaque leaves; copies of the item in a
//! vault; light of the glowing kinds. 26.3 data and game, windowless GPU; without them, tests
//! skipped (failure under `RUSTCRAFT_OPT_REQUIRE=1`).

use rc_assets::geom::Dir;
use rc_proto::nbt::Nbt;
use rc_proto_v777::entity::Meta;

use super::keyframes::testkit;
use super::tests_g2f03::{Kit, kit};
use super::*;
use crate::block_entities::BlockEntities;

type Placed = (u8, u32, u32, Instance);

/// State of `block` with the given properties (the others free).
fn state_with(k: &Kit, block: &str, props: &[(&str, &str)]) -> u32 {
    let b = k.r.source.blocks.iter().find(|b| b.name == format!("minecraft:{block}")).expect(block);
    let fits = |&s: &u32| props.iter().all(|(n, v)| k.r.source.state_properties(s).any(|(a, b)| a == *n && b == *v));
    if props.is_empty() { b.default_state } else { (b.first_state..b.first_state + b.state_count).find(fits).expect(block) }
}

fn clear(k: &mut Kit) {
    k.r.instances.iter_mut().for_each(Vec::clear);
    k.r.mats.clear();
}

fn placed(k: &Kit) -> Vec<Placed> {
    k.r.instances.iter().flatten().copied().collect()
}

/// Colour of an instance for the light gray `shade` times the RGB `tint`.
fn colour(shade: f32, tint: u32) -> u32 {
    let c = rc_mesh::blocks::vertex_color(255, shade, tint);
    (c >> 16 & 0xff) | (c & 0xff00) | (c & 0xff) << 16 | (c & 0xff00_0000)
}

/// Direction a placed face looks to, from its vertices.
fn faces(k: &Kit, p: &Placed) -> Dir {
    let n = k.r.item_verts[p.1 as usize].normal;
    Dir::ALL.into_iter().find(|d| d.normal() == n).expect("axis")
}

/// Light (block × 16, sky × 16) of the four corners of a placed face.
fn corners(p: &Placed) -> [[u32; 2]; 4] {
    assert_ne!(p.3.light & LIGHT_CORNERS, 0, "light per corner");
    p.3.rect.map(|l| [l as u32 & 0xff, l as u32 >> 8])
}

/// Biome colours of a cell: one per column.
fn biome_of(x: i32, z: i32) -> [u32; 4] {
    [(0x10 * (x + 2) as u32) << 16 | (0x10 * (z + 2) as u32) << 8 | 0x80; 4]
}

/// Raw light of a cell: a different block level on each axis step.
fn light_of(x: i32, y: i32, z: i32) -> (u8, u8) {
    ((3 + x + 2 * z) as u8, (y - 58) as u8)
}

fn frame<'a>(visible: &'a crate::render::FrameVisibility, state: &'a dyn Fn(i32, i32, i32) -> u32) -> BlockFrame<'a> {
    BlockFrame {
        pt: 0.0,
        origin: [0, 0],
        cam: [0.5, 65.0, 5.5],
        game_time: 0,
        min_y: -64,
        light: &light_of,
        visible,
        items: None,
        render_distance: 12,
        top: 320,
        state,
        viewer: [0.5, 64.0, 3.5],
        scoping: false,
        scoped_view: false,
        biome_tints: &|x, _, z| biome_of(x, z),
        cracked: &[],
    }
}

/// Block `moved` pushed towards `dir`, in the moving cell `pos`.
fn push(k: &mut Kit, pos: [i32; 3], m: rc_sim::MovingBlock) -> Vec<Placed> {
    let mut all = BlockEntities::new(k.r.source.clone());
    all.on_block_change(pos, 0, state_with(k, "moving_piston", &[("facing", "east")]));
    all.set_mover(pos, m);
    clear(k);
    k.r.push_block_entities(&all, &frame(&crate::render::FrameVisibility::everything(), &|_, _, _| 0));
    placed(k)
}

fn moving(moved: u32, extending: bool, source: bool) -> rc_sim::MovingBlock {
    rc_sim::MovingBlock { moved, dir: Dir::East as u8, extending, source }
}

/// The falling block `state` at `pos`, appeared at `from`, one frame before and one after a move.
fn fall(k: &mut Kit, state: u32, from: [f64; 3], pos: [f64; 3], start: Option<[i32; 3]>) -> Vec<Placed> {
    let names = k.r.source.registry("minecraft:entity_type").expect("types").entries.clone();
    let kind = names.iter().position(|n| n == "minecraft:falling_block").expect("falling_block") as i32;
    let mut all = crate::entities::Entities { type_names: names, ..Default::default() };
    all.apply(rc_client::EntityEvent::Add(Box::new(rc_proto_v777::entity::AddEntity {
        id: 7,
        uuid: 1007,
        kind,
        pos: from,
        velocity: [0.0; 3],
        pitch: 0.0,
        yaw: 0.0,
        head_yaw: 0.0,
        data: state as i32,
    })));
    let mut e = all.map.remove(&7).expect("entity added");
    (e.pos, e.pos_o) = (pos, pos);
    if start.is_some() {
        e.meta.insert(8, Meta::BlockPos(start));
    }
    let world = ShadowWorld {
        state: &|_, _, _| 0,
        brightness: &|_, _, _| 15,
        ambient: 0.0,
        biome_tints: &|x, _, z| biome_of(x, z),
        piglins_zombify: &|_| true,
    };
    let everything = crate::render::FrameVisibility::everything();
    k.r.prepare(std::iter::once(&e), 0.0, [0, 0], [0.5, 65.0, 5.5], &light_of, &everything, None, &world);
    placed(k)
}

/// First vertices of the faces, in the order of placement: the model drawn.
fn model(list: &[Placed]) -> Vec<u32> {
    list.iter().map(|p| p.1).collect()
}

/// Grass pushed to the east: tint and light of the cell it leaves, each face lit from the cell in
/// front of it, shaded by its direction like the terrain; a block that comes back is lit from the
/// other side.
#[test]
fn pushed_block_is_lit_and_tinted_from_the_cell_it_leaves() {
    let Some(mut k) = kit() else { return };
    k.r.opt.moving_block_backs_left_out = false; // every face is looked at
    k.r.terrain_look.smooth = false;
    let grass = state_with(&k, "grass_block", &[("snowy", "false")]);
    for (extending, from) in [(true, [0, 64, 0]), (false, [2, 64, 0])] {
        let list = push(&mut k, [1, 64, 0], moving(grass, extending, false));
        // Six faces of the cube and four tinted sides over them.
        assert_eq!(list.len(), 10);
        let tint = biome_of(from[0], from[2])[0];
        for p in &list {
            let d = faces(&k, p);
            let o = d.offset();
            let (b, s) = light_of(from[0] + o[0], from[1] + o[1], from[2] + o[2]);
            assert_eq!(corners(p), [[u32::from(b) * 16, u32::from(s) * 16]; 4], "{d:?}");
            let shade = rc_mesh::wire::SHADE_DEFAULT[d as usize];
            let wanted = [colour(shade, tint), colour(shade, 0xff_ffff)];
            assert!(wanted.contains(&p.3.color), "{d:?}: {:x} not in {wanted:x?}", p.3.color);
            assert_eq!(p.3.light & LIGHT_FLAT, LIGHT_FLAT, "no entity lighting");
        }
        let top: Vec<_> = list.iter().filter(|p| faces(&k, p) == Dir::Up).collect();
        assert_eq!(top.len(), 1);
        assert_eq!(top[0].3.color, colour(1.0, tint), "tinted top");
        assert!(list.iter().any(|p| p.3.color == colour(0.5, 0xff_ffff)), "bottom at half light");
    }
}

/// The retracting base stays lit from its own cell while its head takes the cell it leaves.
#[test]
fn retracting_base_and_head_have_their_own_cells() {
    let Some(mut k) = kit() else { return };
    k.r.opt.moving_block_backs_left_out = false; // every face is looked at
    k.r.terrain_look.smooth = false;
    let base = state_with(&k, "piston", &[("facing", "east"), ("extended", "false")]);
    let list = push(&mut k, [1, 64, 0], moving(base, false, true));
    let bases: Vec<u32> = list.iter().map(|p| p.3.base).collect();
    let (first, last) = (bases[0], bases[bases.len() - 1]);
    assert_ne!(first, last, "head and base");
    // Up faces: head from (2, 64, 0), base from (1, 64, 0).
    let up = |base: u32| list.iter().find(|p| p.3.base == base && faces(&k, p) == Dir::Up).map(corners).expect("up");
    let lit = |x: i32| [[u32::from(light_of(x, 65, 0).0) * 16, u32::from(light_of(x, 65, 0).1) * 16]; 4];
    // The base's top is a full side; the arm of the head lies inside its cell.
    assert_eq!(up(last), lit(1), "base");
    assert_ne!(up(first), lit(1), "head");
}

/// Stone moved in the Nether keeps the brightness of its own ceiling and floor: 0.9.
#[test]
fn moving_block_takes_the_shading_of_the_dimension() {
    let Some(mut k) = kit() else { return };
    k.r.opt.moving_block_backs_left_out = false; // every face is looked at
    let stone = state_with(&k, "stone", &[]);
    for (shade, up, down) in [(rc_mesh::wire::SHADE_NETHER, 0.9, 0.9), (rc_mesh::wire::SHADE_DEFAULT, 1.0, 0.5)] {
        k.r.terrain_look.shade = shade;
        for list in [push(&mut k, [1, 64, 0], moving(stone, true, false)), {
            let at = [0.5, 64.0, 0.5];
            fall(&mut k, stone, at, at, None)
        }] {
            let of = |d: Dir| list.iter().find(|p| faces(&k, p) == d).expect("face").3.color;
            assert_eq!(of(Dir::Up), colour(up, 0xff_ffff));
            assert_eq!(of(Dir::Down), colour(down, 0xff_ffff));
            assert_eq!(of(Dir::North), colour(0.8, 0xff_ffff));
            assert_eq!(of(Dir::East), colour(0.6, 0xff_ffff));
        }
    }
}

/// The model of a moving block is the one the terrain shows at the cell it leaves, for a pushed
/// block, a transient one and a falling one, which keeps it all the way down.
#[test]
fn moving_block_keeps_the_model_of_its_cell() {
    let Some(mut k) = kit() else { return };
    k.r.opt.moving_block_backs_left_out = false; // every face is looked at
    // The cells are up to fifty blocks from the eye.
    k.r.view_scale = 8.0;
    let grass = state_with(&k, "grass_block", &[("snowy", "false")]);
    let models = k.r.objects.block_models().expect("models");
    let seed_offset = k.r.source.state(grass).expect("state").seed_offset();
    // Drawn faces ↔ faces picked by the mesher.
    let mut seen: Vec<(Vec<u32>, Vec<u32>)> = Vec::new();
    for x in 0..32 {
        let cell = [x, 64, 5 * x % 32];
        let mut terrain = Vec::new();
        models.select(grass, seed_offset, cell, &mut terrain);
        let pushed = model(&push(&mut k, [x + 1, 64, cell[2]], moving(grass, true, false)));
        clear(&mut k);
        k.r.push_transient(std::iter::once((cell, grass)), [0, 0], &|_, _, _| (15, 15), &|_, _, _| [0; 4]);
        assert_eq!(model(&placed(&k)), pushed, "transient at {cell:?}");
        let from = [f64::from(x) + 0.5, 64.0, f64::from(cell[2]) + 0.5];
        for depth in [0.0, 7.3] {
            let fell = model(&fall(&mut k, grass, from, [from[0], 64.0 - depth, from[2]], None));
            assert_eq!(fell, pushed, "fallen {depth} from {cell:?}");
        }
        // Met while it falls: the server tells where it started.
        let met = fall(&mut k, grass, [from[0], 50.0, from[2]], [from[0], 49.0, from[2]], Some(cell));
        assert_eq!(model(&met), pushed, "start sent by the server");
        match seen.iter().find(|(t, _)| *t == terrain) {
            Some((_, drawn)) => assert_eq!(*drawn, pushed, "same terrain model at {cell:?}"),
            None => {
                assert!(seen.iter().all(|(_, drawn)| *drawn != pushed), "another terrain model at {cell:?}");
                seen.push((terrain, pushed));
            }
        }
    }
    assert_eq!(seen.len(), 4, "the four turns of the grass");
}

/// A flower pushed or falling keeps the offset the terrain gives it in its reference cell.
#[test]
fn moving_block_keeps_the_offset_of_its_cell() {
    let Some(mut k) = kit() else { return };
    let poppy = state_with(&k, "poppy", &[]);
    let offset = crate::crack::model_offset(&k.r.source, poppy, [3, 64, 5]);
    assert_ne!(offset, Vec3::ZERO);
    push(&mut k, [4, 64, 5], moving(poppy, true, false));
    // At the start of its course: still over the cell it leaves.
    let at = Mat4::from_cols_array_2d(&k.r.mats[0].m).transform_point3(Vec3::ZERO);
    assert!(at.abs_diff_eq(Vec3::new(3.0, 64.0, 5.0) + offset, 1e-5), "{at:?}");
    fall(&mut k, poppy, [3.5, 70.0, 5.5], [3.5, 64.25, 5.5], None);
    let at = Mat4::from_cols_array_2d(&k.r.mats[0].m).transform_point3(Vec3::ZERO);
    assert!(at.abs_diff_eq(Vec3::new(3.0, 64.25, 5.0) + offset, 1e-5), "{at:?}");
}

/// The light and the tint of a falling block come from the cell its top is in.
#[test]
fn falling_block_is_lit_from_the_cell_of_its_top() {
    let Some(mut k) = kit() else { return };
    k.r.terrain_look.smooth = false;
    let stone = state_with(&k, "stone", &[]);
    // Height 0.98: at 64.02 the top is still in cell 64... and at 64.03 in cell 65.
    for (y, cell) in [(64.0, 64), (64.019, 64), (64.03, 65), (64.5, 65)] {
        let list = fall(&mut k, stone, [0.5, 70.0, 0.5], [0.5, y, 0.5], None);
        let up = list.iter().find(|p| faces(&k, p) == Dir::Up).expect("up");
        assert_eq!(corners(up)[0][1], u32::from(light_of(0, cell + 1, 0).1) * 16, "at {y}");
    }
}

/// Smooth lighting: each corner takes the mean of the four cells that touch it in front of the
/// face, none darkened; a block that emits light stays flat, at its own level at least.
#[test]
fn moving_block_light_is_smoothed_over_its_faces() {
    let Some(mut k) = kit() else { return };
    k.r.opt.moving_block_backs_left_out = false; // every face is looked at
    let stone = state_with(&k, "stone", &[]);
    let list = push(&mut k, [1, 64, 0], moving(stone, true, false));
    let up = list.iter().find(|p| faces(&k, p) == Dir::Up).expect("up");
    assert_eq!(up.3.color, colour(1.0, 0xff_ffff), "no corner darkened");
    let verts = &k.r.item_verts[up.1 as usize..up.1 as usize + 6];
    for v in verts {
        let (x, z) = (v.pos[0] / 16.0, v.pos[2] / 16.0);
        // Block level 3 + x + 2 z at the centres of the cells, sky level constant.
        let wanted = 16.0 * (3.0 + (x - 0.5) + 2.0 * (z - 0.5));
        assert_eq!(corners(up)[v.part as usize], [wanted as u32, 7 * 16], "corner {x} {z}");
    }
    let lamp = state_with(&k, "sea_lantern", &[]);
    for p in push(&mut k, [1, 64, 0], moving(lamp, true, false)) {
        assert!(corners(&p).iter().all(|c| *c == corners(&p)[0] && c[0] == 240), "flat, at its own level");
    }
}

/// Leaves are opaque once see-through leaves are off, and only then.
#[test]
fn moving_leaves_follow_the_leaves_option() {
    let Some(mut k) = kit() else { return };
    let (leaves, stone) = (state_with(&k, "oak_leaves", &[]), state_with(&k, "stone", &[]));
    for cutout in [true, false] {
        k.r.terrain_look.cutout_leaves = cutout;
        for (state, solid) in [(leaves, !cutout), (stone, false)] {
            push(&mut k, [1, 64, 0], moving(state, true, false));
            assert_eq!(k.r.instances[PASS_SOLID].is_empty(), !solid);
            assert_eq!(k.r.instances[PASS_CUTOUT_CULL].is_empty(), solid);
        }
    }
}

/// The shader lights a moving face per corner: dark on the unlit side, bright on the other, the
/// same from top to bottom.
#[test]
fn a_moving_face_is_lit_per_corner_on_screen() {
    let Some(mut k) = kit() else { return };
    k.r.shadows = false;
    clear(&mut k);
    let concrete = state_with(&k, "white_concrete", &[]);
    // Prepared empty for the eye, then the block: its south face fills the middle of the image.
    k.draw(&Kit::entity("marker", 7, |_| {}));
    let light = |x: i32, _: i32, _: i32| if x > 0 { (15, 0) } else { (4, 0) };
    k.r.push_transient(std::iter::once(([0, 64, 0], concrete)), [0, 0], &light, &|_, _, _| [0; 4]);
    // Lightmap: brightness proportional to the block level.
    let lightmap: Vec<u8> = (0..64 * 64).flat_map(|i| [(i % 64 * 4) as u8; 3].into_iter().chain([255])).collect();
    let image = super::tests_frame_rules::world_pass(&mut k, &lightmap);
    let at = |x: usize, y: usize| i32::from(image[(y * 64 + x) * 4]);
    // The eye is 4.5 blocks from the face, level with its top: columns 29 to 34, rows 33 to 38.
    let (left, right) = (at(29, 36), at(34, 36));
    assert!(left > 0 && left < 255, "left of the face: {left}");
    assert!(right > left + 20, "right {right}, left {left}");
    for x in 29..34 {
        assert!((at(x, 33) - at(x, 38)).abs() <= 8, "column {x}: {} then {}", at(x, 33), at(x, 38));
        assert!(at(x, 36) < at(x + 1, 36) + 4, "darker to the right at {x}");
    }
}

/// `MOVING_BLOCK_BACKS_LEFT_OUT`: fewer faces are sent, the image is the same to the last bit, for
/// solid, holed, crossed and blending models, far from the eye and right against it.
#[test]
fn the_backs_left_out_change_nothing_on_screen() {
    let Some(mut k) = kit() else { return };
    k.r.shadows = false;
    let light = |x: i32, y: i32, z: i32| (((x + y + z).rem_euclid(12) + 4) as u8, 0);
    let lightmap: Vec<u8> = (0..64 * 64).flat_map(|i| [(i % 64 * 4) as u8; 3].into_iter().chain([255])).collect();
    let mut seen = hashbrown::HashSet::new();
    for name in ["white_concrete", "slime_block", "oak_leaves", "poppy", "piston", "oak_stairs"] {
        let state = state_with(&k, name, &[]);
        for places in [[[0, 64, 0], [1, 64, 0], [-2, 66, -1]], [[0, 64, 3], [1, 65, 3], [-1, 65, 4]]] {
            let mut shown = |left_out: bool| {
                clear(&mut k);
                k.r.opt.moving_block_backs_left_out = left_out;
                k.draw(&Kit::entity("marker", 7, |_| {}));
                k.r.push_transient(places.iter().map(|&p| (p, state)), [0, 0], &light, &|_, _, _| [0xff_ffff; 4]);
                let sent = placed(&k).len();
                (sent, super::tests_frame_rules::world_pass(&mut k, &lightmap))
            };
            let (all, whole) = shown(false);
            let (fewer, image) = shown(true);
            assert!(fewer < all, "{name}: {fewer} faces of {all}");
            assert!(image == whole, "{name} at {places:?}: another image");
            seen.insert(image);
        }
    }
    assert!(seen.len() > 8, "images too alike: {}", seen.len());
}

/// Network number of a type of block entity.
fn block_entity_kind(k: &Kit, name: &str) -> i32 {
    let types = &k.r.source.registry("minecraft:block_entity_type").expect("types").entries;
    types.iter().position(|n| *n == format!("minecraft:{name}")).expect(name) as i32
}

/// The item shown by a vault is laid out like a dropped stack: one copy for one item, two for ten.
/// Nobody holds it: the needle of its compass stays at rest.
#[test]
fn vault_shows_as_many_copies_as_a_dropped_stack() {
    let Some(mut k) = kit() else { return };
    let vault = state_with(&k, "vault", &[("vault_state", "active")]);
    let kind = block_entity_kind(&k, "vault");
    let mut shown = |item: &str, count: i32, spawn: [i32; 3]| {
        let field = |name: &str, value| (name.to_owned(), value);
        let stack = Nbt::Compound(vec![field("id", Nbt::String(item.into())), field("count", Nbt::Int(count))]);
        let shared = Nbt::Compound(vec![field("display_item", stack)]);
        let mut all = BlockEntities::new(k.r.source.clone());
        all.on_block_change([0, 64, 0], 0, vault);
        all.on_data([0, 64, 0], kind, Some(&Nbt::Compound(vec![field("shared_data", shared)])));
        k.r.world = crate::stack::HudEnv {
            dimension: "minecraft:overworld".into(),
            spawn: Some(("minecraft:overworld".into(), spawn)),
            ..crate::stack::HudEnv::empty()
        };
        clear(&mut k);
        let none = rc_assets::item::ItemModels::load(&rc_assets::Assets::new(vec![]), []);
        let items = std::mem::replace(&mut k.items, none);
        let everything = crate::render::FrameVisibility::everything();
        k.r.push_block_entities(&all, &BlockFrame { items: Some(&items), ..frame(&everything, &|_, _, _| 0) });
        k.items = items;
        model(&placed(&k))
    };
    for item in ["minecraft:stone", "minecraft:diamond"] {
        let one = shown(item, 1, [0; 3]);
        assert!(!one.is_empty(), "{item}");
        assert_eq!(shown(item, 10, [0; 3]).len(), 2 * one.len(), "{item}");
        assert_eq!(shown(item, 64, [0; 3]).len(), 5 * one.len(), "{item}");
    }
    let south = shown("minecraft:compass", 1, [0, 64, 1000]);
    assert!(!south.is_empty());
    assert_eq!(south, shown("minecraft:compass", 1, [0, 64, -1000]), "needle at rest");
}

/// Glowing text is outlined within 16 blocks of the feet of whoever the camera is on, not of the
/// eye, and at any distance through a spyglass.
#[test]
fn glowing_text_is_outlined_from_the_feet() {
    let Some(mut k) = kit() else { return };
    let mut all = BlockEntities::new(k.r.source.clone());
    all.on_block_change([0, 64, 0], 0, state_with(&k, "oak_sign", &[]));
    all.on_data([0, 64, 0], block_entity_kind(&k, "sign"), Some(&Nbt::Compound(vec![])));
    let mut near = |height: f64, scoped_view: bool| {
        // Sign centre `height` above the feet; the eye 1.62 higher than them.
        let viewer = [0.5, 64.5 - height, 0.5];
        clear(&mut k);
        k.r.blocks.texts.clear();
        let everything = crate::render::FrameVisibility::everything();
        let cam = [0.5, viewer[1] + 1.62, 0.5];
        k.r.push_block_entities(&all, &BlockFrame { viewer, cam, scoped_view, ..frame(&everything, &|_, _, _| 0) });
        k.r.blocks.texts.iter().map(|t| t.near).collect::<Vec<_>>()
    };
    assert_eq!(near(16.5, false), [false], "14.9 from the eye only");
    assert_eq!(near(16.5, true), [true], "spyglass");
    assert_eq!(near(15.9, false), [true]);
    assert_eq!(near(-15.9, false), [true], "17.5 from the eye");
}

/// Leash of a camel: 0.2 below the driver's seat, which follows it while it sits down.
#[test]
fn leash_of_a_camel_follows_its_seat() {
    let table = [[1.7, 2.375, 2.275, 0.0]];
    let height = |since: Option<i64>, baby: bool, pt: f32| {
        let mut camel = crate::debug_render::tests::test_entity("camel");
        if let Some(since) = since {
            // Sitting (negative) since that many ticks.
            camel.meta.insert(20, Meta::Long(-(1000 - since)));
        }
        if baby {
            camel.meta.insert(16, Meta::Bool(true));
        }
        let knot = crate::debug_render::tests::test_entity("leash_knot");
        let ctx = crate::leash::Ctx {
            pt,
            game_time: 1000,
            table: &table,
            local: 7,
            local_left: false,
            first_person: false,
        };
        let rope = crate::leash::ropes(&camel, &knot, 9, &ctx).next().expect("rope");
        assert!(baby || (rope.start[2] - 0.56 * f64::from(1.7f32)).abs() < 1e-6, "{rope:?}");
        rope.start[1]
    };
    assert!((height(None, false, 0.0) - 1.8).abs() < 1e-6, "{}", height(None, false, 0.0));
    let steps = [0.0, 0.5, 1.0].map(|pt| height(Some(10), false, pt));
    assert!(steps[0] > steps[1] && steps[1] > steps[2], "goes down within a tick: {steps:?}");
    assert!((height(Some(11), false, 0.0) - steps[2]).abs() < 1e-6);
    let small = height(None, true, 0.0);
    assert!((small - (1.4 - 0.093_75 - 0.12)).abs() < 1e-6, "{small}");
}

/// The mouse turns the previous look of the local player with the current one: whatever the
/// fraction of the tick, the frame reads the look as it is now, and so does the rope they hold.
#[test]
fn the_mouse_turns_the_look_between_two_ticks() {
    let mut all = testkit::spawn("player");
    all.local = 7;
    all.me = all.map.remove(&7);
    let at = [0.5, 64.0, 0.5];
    all.tick_me(at, 0.0, 0.0, true, false);
    all.tick_me(at, 0.0, 0.0, true, false);
    all.turn_me(30.0, 20.0);
    let table = vec![[0.6, 1.8, 1.62, 0.0]; all.type_names.len()];
    let knot = |all: &crate::entities::Entities, pt: f32| {
        let ctx = crate::leash::Ctx {
            pt,
            game_time: 0,
            table: &table,
            local: 7,
            local_left: false,
            first_person: true,
        };
        let held = crate::debug_render::tests::test_entity("cow");
        crate::leash::ropes(&held, all.me.as_ref().expect("me"), 7, &ctx).next().expect("rope").end
    };
    let me = all.me.as_ref().expect("me");
    for pt in [0.0, 0.5, 1.0] {
        assert_eq!(crate::entities::rot_lerp(pt, me.yaw_o, me.yaw), 30.0);
        assert_eq!(me.pitch_o + pt * (me.pitch - me.pitch_o), 20.0);
        assert_eq!(knot(&all, pt), knot(&all, 0.0));
    }
    assert_eq!(me.head, 0.0, "the head turns at the tick");
    // The tick that follows finds the look already there; the pitch stops at the vertical.
    all.tick_me(at, 30.0, 20.0, true, false);
    let me = all.me.as_ref().expect("me");
    assert_eq!((me.yaw_o, me.yaw, me.pitch_o, me.pitch, me.head), (30.0, 30.0, 20.0, 20.0, 30.0));
    all.turn_me(0.0, 500.0);
    let me = all.me.as_ref().expect("me");
    assert_eq!((me.pitch_o, me.pitch), (90.0, 90.0));
}
