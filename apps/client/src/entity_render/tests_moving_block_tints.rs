//! Equivalence proof of `RUSTCRAFT_OPT_BLOCKTINTLAZY`: a moving block (pushed by a piston, piston
//! head and retracting base included, falling, transient) of each biome-tinted state and of
//! untinted states places the same instances and matrices, colours included, whether its biome
//! colours are always read or only for a biome-tinted state; the tinted states carry the expected
//! biome colour, the others never read it. 26.3 data and game, windowless GPU; without them, test
//! skipped (failure under `RUSTCRAFT_OPT_REQUIRE=1`).

use std::cell::Cell;

use super::tests_g2f03::{Kit, kit};
use super::*;
use crate::block_entities::BlockEntities;

/// Biome colours handed to the moving blocks (grass, foliage, dry foliage, water).
const BIOME: [u32; 4] = [0x11_2233, 0x44_5566, 0x77_8899, 0xaa_bbcc];

/// Instances (source, first vertex, count, bytes) and matrices placed by a frame.
type Placed = (Vec<(u8, u32, u32, Vec<u8>)>, Vec<Vec<u8>>);

fn placed(r: &EntityRenderer) -> Placed {
    let inst = r.instances.iter().flatten().map(|(s, f, c, i)| (*s, *f, *c, bytemuck::bytes_of(i).to_vec())).collect();
    let mats = r.mats.iter().map(|m| bytemuck::bytes_of(m).to_vec()).collect();
    (inst, mats)
}

fn clear(r: &mut EntityRenderer) {
    r.instances.iter_mut().for_each(Vec::clear);
    r.mats.clear();
}

fn state_with(k: &Kit, block: &str, props: &[(&str, &str)]) -> u32 {
    let b = k.r.source.blocks.iter().find(|b| b.name == format!("minecraft:{block}")).expect(block);
    (b.first_state..b.first_state + b.state_count)
        .find(|&s| props.iter().all(|(n, v)| k.r.source.state_properties(s).any(|(a, b)| a == *n && b == *v)))
        .unwrap_or_else(|| panic!("{block} {props:?}"))
}

/// Biome colour slots (0 grass … 3 water) read by the layers of `state`, from the raw kinds.
fn biome_slots(k: &Kit, state: u32) -> Vec<usize> {
    use rc_data::tint::{DRY_FOLIAGE, FOLIAGE, GRASS, WATER};
    let kinds = k.r.source.client_states[state as usize].tint_kind;
    [GRASS, FOLIAGE, DRY_FOLIAGE, WATER].iter().enumerate().filter(|(_, k)| kinds.contains(k)).map(|(i, _)| i).collect()
}

/// Biome colours that count their reads.
fn counting(reads: &Cell<u32>) -> impl Fn(i32, i32, i32) -> [u32; 4] + '_ {
    move |_, _, _| {
        reads.set(reads.get() + 1);
        BIOME
    }
}

fn draw_transient(k: &mut Kit, state: u32) -> (Placed, u32) {
    let reads = Cell::new(0);
    clear(&mut k.r);
    k.r.push_transient(std::iter::once(([0, 64, 0], state)), [0, 0], &|_, _, _| (15, 15), &counting(&reads));
    (placed(&k.r), reads.get())
}

fn draw_falling(k: &mut Kit, state: u32) -> (Placed, u32) {
    let names = k.r.source.registry("minecraft:entity_type").map(|r| r.entries.clone()).unwrap_or_default();
    let kind = names.iter().position(|n| n == "minecraft:falling_block").expect("falling_block") as i32;
    let mut all = crate::entities::Entities { type_names: names, ..Default::default() };
    let add = rc_proto_v777::entity::AddEntity {
        id: 7,
        uuid: 1007,
        kind,
        pos: [0.5, 64.0, 0.5],
        velocity: [0.0; 3],
        pitch: 0.0,
        yaw: 0.0,
        head_yaw: 0.0,
        data: state as i32,
    };
    all.apply(rc_client::EntityEvent::Add(Box::new(add)));
    let e = all.map.remove(&7).expect("entity added");
    let reads = Cell::new(0);
    let biome = counting(&reads);
    let world = ShadowWorld { state: &|_, _, _| 0, brightness: &|_, _, _| 15, ambient: 0.0, biome_tints: &biome, piglins_zombify: &|_| true };
    k.r.prepare(
        std::iter::once(&e),
        0.0,
        [0, 0],
        [0.5, 65.0, 5.5],
        &|_, _, _| (15, 15),
        &crate::render::FrameVisibility::everything(),
        None,
        &world,
    );
    (placed(&k.r), reads.get())
}

/// Piston-moved block at (0, 64, 0) carrying `moved`, at the start of its course.
fn draw_pushed(k: &mut Kit, moved: u32, extending: bool, source: bool) -> (Placed, u32) {
    let mut bes = BlockEntities::new(k.r.source.clone());
    let moving = state_with(k, "moving_piston", &[("facing", "east")]);
    bes.on_block_change([0, 64, 0], 0, moving);
    bes.set_mover([0, 64, 0], rc_sim::MovingBlock { moved, dir: 5, extending, source });
    let reads = Cell::new(0);
    let biome = counting(&reads);
    clear(&mut k.r);
    let frame = BlockFrame {
        pt: 0.0,
        origin: [0, 0],
        cam: [0.5, 65.0, 5.5],
        game_time: 0,
        min_y: -64,
        light: &|_, _, _| (15, 15),
        visible: &crate::render::FrameVisibility::everything(),
        items: None,
        render_distance: 12,
        top: 320,
        state: &|_, _, _| 0,
        viewer: [0.5, 64.0, 3.5],
        scoping: false,
        scoped_view: false,
        biome_tints: &biome,
        cracked: &[],
    };
    k.r.push_block_entities(&bes, &frame);
    (placed(&k.r), reads.get())
}

/// Draws with both paths; returns the eager frame after checking that the lazy one is the same
/// and that the lazy one read the biome only for a tinted state. `blocks`: blocks drawn, each read
/// once.
fn same_both_ways(
    k: &mut Kit,
    what: &str,
    tinted: bool,
    blocks: u32,
    draw: &dyn Fn(&mut Kit) -> (Placed, u32),
) -> Placed {
    // Kept faces read the biome once more when it differs from the one they were made with.
    k.r.opt.moving_block_faces_kept = false;
    k.r.opt.block_tint_lazy = false;
    let (eager, eager_reads) = draw(k);
    k.r.opt.block_tint_lazy = true;
    let (lazy, lazy_reads) = draw(k);
    assert!(!eager.0.is_empty(), "{what}: nothing drawn");
    assert_eq!(eager_reads, blocks, "{what}: eager path reads the biome once per block");
    assert_eq!(lazy_reads, blocks * u32::from(tinted), "{what}: lazy path reads the biome only when tinted");
    assert_eq!(lazy, eager, "{what}: instances differ between the lazy and eager paths");
    eager
}

/// RGBA instance colours of a biome colour, under each shading of the directions.
fn shaded(tint: u32) -> [u32; 6] {
    rc_mesh::wire::SHADE_DEFAULT.map(|shade| {
        let c = rc_mesh::blocks::vertex_color(255, shade, tint);
        (c >> 16 & 0xff) | (c & 0xff00) | (c & 0xff) << 16 | (c & 0xff00_0000)
    })
}

fn colours(p: &Placed) -> Vec<u32> {
    p.0.iter().map(|(_, _, _, b)| bytemuck::pod_read_unaligned::<Instance>(b).color).collect()
}

#[test]
fn moving_blocks_same_with_lazy_biome_tint() {
    let Some(mut k) = kit() else { return };
    let tinted_cases: [(&str, &[(&str, &str)]); 6] = [
        ("grass_block", &[("snowy", "false")]),
        ("oak_leaves", &[]),
        ("vine", &[("north", "true")]),
        ("leaf_litter", &[("segment_amount", "4")]),
        ("water_cauldron", &[("level", "3")]),
        ("sugar_cane", &[]),
    ];
    let untinted_cases: [(&str, &[(&str, &str)]); 4] =
        [("stone", &[]), ("lily_pad", &[]), ("sand", &[]), ("piston", &[("facing", "east"), ("extended", "true")])];
    let mut slots_seen = [false; 4];
    let lazy_was = k.r.opt.block_tint_lazy;
    for (block, props) in tinted_cases.iter().chain(&untinted_cases) {
        let s = state_with(&k, block, props);
        let slots = biome_slots(&k, s);
        let tinted = !slots.is_empty();
        assert_eq!(tinted, tinted_cases.iter().any(|c| c.0 == *block), "{block}: biome tint kinds {slots:?}");
        for &i in &slots {
            slots_seen[i] = true;
        }
        let frames = [
            same_both_ways(&mut k, &format!("transient {block}"), tinted, 1, &|k| draw_transient(k, s)),
            same_both_ways(&mut k, &format!("falling {block}"), tinted, 1, &|k| draw_falling(k, s)),
            same_both_ways(&mut k, &format!("pushed {block}"), tinted, 1, &|k| draw_pushed(k, s, true, false)),
        ];
        for f in &frames {
            let c = colours(f);
            if tinted {
                let shown = |&i: &usize| shaded(BIOME[i]).iter().any(|v| c.contains(v));
                assert!(slots.iter().any(shown), "{block}: biome colour missing in {c:x?}");
            } else {
                let absent = |&b: &u32| shaded(b).iter().all(|v| !c.contains(v));
                assert!(BIOME.iter().all(absent), "{block}: biome colour on an untinted state");
            }
        }
    }
    assert_eq!(slots_seen, [true; 4], "grass, foliage, dry foliage and water each covered");
    // Piston head (extending source) and retracting base with its stationary extended base.
    let head = state_with(&k, "piston_head", &[("facing", "east"), ("type", "sticky"), ("short", "false")]);
    let base = state_with(&k, "sticky_piston", &[("facing", "east"), ("extended", "false")]);
    assert!(k.r.piston_states.head_of(head).is_some() && k.r.piston_states.base(base).is_some(), "piston states");
    same_both_ways(&mut k, "piston head", false, 1, &|k| draw_pushed(k, head, true, true));
    let retracting = same_both_ways(&mut k, "retracting base", false, 2, &|k| draw_pushed(k, base, false, true));
    assert!(retracting.1.len() >= 2, "head and base both drawn");
    k.r.opt.block_tint_lazy = lazy_was;
}

/// `MOVING_BLOCK_FACES_KEPT`: a moving block drawn from its kept faces is the one the full path draws,
/// also after a change of the light of any cell around it, of the biome, of the look, of its place or
/// of the camera, whether the write epoch of the world is known or not.
#[test]
fn kept_faces_follow_the_light_the_tint_and_the_look() {
    let Some(mut k) = kit() else { return };
    let states = [
        state_with(&k, "stone", &[]),
        state_with(&k, "grass_block", &[("snowy", "false")]),
        state_with(&k, "oak_leaves", &[]),
        state_with(&k, "piston_head", &[("facing", "east")]),
        state_with(&k, "slime_block", &[]),
        state_with(&k, "glowstone", &[]),
    ];
    // A change of the frame: light of one cell of the 27, colour of the biome, look, height.
    let mut frames: Vec<(Option<usize>, u32, TerrainLook, f32)> = vec![(None, 1, TerrainLook::default(), 0.0); 2];
    frames.extend((0..27).map(|i| (Some(i), 1, TerrainLook::default(), 0.25)));
    frames.push((None, 2, TerrainLook::default(), 0.5));
    frames.push((None, 2, TerrainLook { smooth: false, ..Default::default() }, 0.5));
    frames.push((None, 2, TerrainLook { cutout_leaves: false, ..Default::default() }, 0.5));
    frames.push((None, 2, TerrainLook { shade: [0.5; 6], ..Default::default() }, 0.5));
    let mut kept_somewhere = 0;
    for state in states {
        for (n, &(dark, biome, look, height)) in frames.iter().enumerate() {
            k.r.world_epoch = (n % 3 != 2).then_some(n as u64);
            let light = |x: i32, y: i32, z: i32| {
                let here = (x - 2 + (y - 63) * 3 + (z - 2) * 9) as usize;
                if dark == Some(here) { (3, 1) } else { (7, 15) }
            };
            k.r.terrain_look = look;
            let block = objects::MovingBlock {
                state,
                pose: Mat4::from_translation(Vec3::new(3.0, 64.0 + height, 3.0)),
                cell: [3, 64, 3],
                seed_cell: [3, 64, 3],
            };
            let mut draw = |kept: bool, turn: f32| {
                // The faces that blend change order with the camera.
                k.r.eye = Vec3::new(3.5 + 4.0 * turn.sin(), 64.0 + 3.0 * turn.cos(), 3.5 + 4.0 * turn.cos());
                k.r.opt.moving_block_faces_kept = kept;
                clear(&mut k.r);
                assert!(k.r.push_moving_block(&block, &light, || [biome * 0x11_1111; 4]), "nothing drawn");
                placed(&k.r)
            };
            for frame in 0..4 {
                let turn = (n * 4 + frame) as f32;
                let full = draw(false, turn);
                assert_eq!(draw(true, turn), full, "state {state}, dark cell {dark:?}: frame {frame}");
            }
        }
        kept_somewhere += k.r.objects.moving_faces.kept_count();
    }
    assert!(kept_somewhere > 0, "nothing was kept");
    // Blocks that stopped are forgotten.
    for _ in 0..130 {
        k.r.objects.moving_faces.begin_frame();
    }
    assert_eq!(k.r.objects.moving_faces.kept_count(), 0);
}

/// Faces that turn their back on the camera are left out of a block that blends, never one that can be
/// seen: from above, a slime block keeps the tops of its two cubes and not their bottoms; close to
/// the plane of a face, the face stays. The normals point outwards, as the culling of the pipeline wants.
#[test]
fn only_the_backs_of_blending_faces_are_left_out() {
    let Some(mut k) = kit() else { return };
    let state = state_with(&k, "slime_block", &[]);
    let models = k.r.objects.block_models().expect("models");
    let mut faces = Vec::new();
    models.select(state, [0; 3], [0; 3], &mut faces);
    for &q in &faces {
        let quad = &models.quads[q as usize];
        assert!(objects::moving_face_normal(quad).dot(Vec3::from(quad.dir.normal())) > 0.99, "face {q}");
    }
    let block = objects::MovingBlock { state, pose: Mat4::IDENTITY, cell: [0; 3], seed_cell: [0; 3] };
    let mut sent = |eye: Vec3| {
        k.r.eye = eye;
        clear(&mut k.r);
        assert!(k.r.push_moving_block(&block, &|_, _, _| (15, 15), || BIOME));
        placed(&k.r).0.len()
    };
    let all = faces.len();
    assert_eq!(all, 12, "two cubes");
    // Above the middle: the two bottoms only, the sides being less than half a block away.
    for _ in 0..2 {
        assert_eq!(sent(Vec3::new(0.5, 5.0, 0.5)), all - 2);
        // Off a corner: three faces of each cube.
        assert_eq!(sent(Vec3::new(5.0, 5.0, 5.0)), all / 2);
        // Inside, everything stays within the margin.
        assert_eq!(sent(Vec3::splat(0.5)), all);
    }
}
