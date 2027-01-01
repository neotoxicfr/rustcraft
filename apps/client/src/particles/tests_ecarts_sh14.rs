//! What the shaders of packs get of the particles, and what they look like in the game: corners of each orientation, wake
//! of the dolphins that does not blend, images found by their names.

use super::tests::engine;
use super::*;
use crate::pack_shaders::tests::{installed, witness_pack};

impl Particles {
    /// Shows only these, of this age, the same each time.
    pub(crate) fn show_only(&mut self, born: &[(Kind, Options, [f64; 3], i32)]) {
        self.clear();
        (self.rng, self.spell) = (Rng(7), Rng(5));
        for (kind, options, pos, age) in born {
            assert!(self.spawn_direct(*kind, options, *pos, [0.0; 3]), "{kind:?}");
            self.pending.last_mut().expect("just born").age = *age;
        }
        self.quads.append(&mut self.pending);
    }
}

/// East and 60 degrees down: right is south, the top of the image leans to the east.
const AXES: [Vec3; 2] = [Vec3::Z, Vec3::new(0.866_025_4, 0.5, 0.0)];

#[track_caller]
fn assert_corners(orientation: u32, roll: f32, expected: [[f32; 3]; 4]) {
    let pos = [10.0, 20.0, 30.0];
    let particle = Inst { pos, size: 2.0, uv: [0.0; 4], color: 0, light: 0, roll, tex: orientation };
    let found = particle.corners(AXES).map(|corner| (corner - Vec3::from(pos)) / 2.0);
    let near = found.iter().zip(expected).all(|(a, b)| a.abs_diff_eq(Vec3::from(b), 1e-3));
    assert!(near, "{found:?}, not {expected:?}");
}

/// From the right and the bottom of the image, then its right and top, left and top, left and bottom.
#[test]
fn the_corners_of_a_particle_are_the_game_s() {
    let (a, b) = (0.866_025_4, 0.5);
    let facing = [[-a, -b, 1.0], [a, b, 1.0], [a, b, -1.0], [-a, -b, -1.0]];
    assert_corners(0, 0.0, facing);
    // A quarter of a turn: each corner takes the place of the next one.
    let [first, second, third, fourth] = facing;
    assert_corners(0, PI / 2.0, [second, third, fourth, first]);
    // Shriek: two planes that lean, back to back.
    assert_corners(1 << 29, 0.0, [[1.0, -b, a], [1.0, b, -a], [-1.0, b, -a], [-1.0, -b, a]]);
    assert_corners(2 << 29, 0.0, [[-1.0, -b, a], [-1.0, b, -a], [1.0, b, -a], [1.0, -b, a]]);
    // Upright, whatever the pitch of the camera.
    assert_corners(3 << 29, 0.0, [[0.0, -1.0, 1.0], [0.0, 1.0, 1.0], [0.0, 1.0, -1.0], [0.0, -1.0, -1.0]]);
    // Signal that goes level, without sway: two planes that lie, back to back.
    let level = 8192 << 14 | 8192;
    assert_corners(4 << 29 | level, 0.0, [[1.0, 0.0, 1.0], [1.0, 0.0, -1.0], [-1.0, 0.0, -1.0], [-1.0, 0.0, 1.0]]);
    assert_corners(5 << 29 | level, 0.0, [[-1.0, 0.0, 1.0], [-1.0, 0.0, -1.0], [1.0, 0.0, -1.0], [1.0, 0.0, 1.0]]);
}

/// The game draws the wake of a dolphin with its opaque particles, though its opacity goes from 0.3 to 1: it hides what
/// is behind. The ink of a squid and a shriek, translucent by kind, blend.
#[test]
fn the_wake_of_a_dolphin_does_not_blend() {
    let data = rc_data::VersionData::default();
    let phys = rc_physics::Tables::new(&data);
    let grid = ChunkGrid::new(2);
    let w = TickWorld { grid: &grid, min_y: 0, height: 16, phys: &phys, player: None, scope: None };
    let everything = crate::render::FrameVisibility::everything();
    let mut p = engine(&data);
    let kinds = [K::Dolphin, K::Ash, K::SquidInk, K::Shriek];
    p.show_only(&kinds.map(|kind| (kind, Options::default(), [8.0; 3], 2)));
    assert!(p.quads[0].rgba[3] < 1.0 && !p.quads[0].translucent, "{:?}", p.quads[0].rgba);
    let (mut opaque, mut trans, mut packs) = (Vec::new(), Vec::new(), ForPacks::default());
    let lists = InstanceLists { opaque: &mut opaque, trans: &mut trans, layers: &[], for_packs: Some(&mut packs) };
    p.fill_instances(lists, &w, [8.0; 3], 0.5, ParticleCull::LikeEntities(&everything), LightPaths::from_switches());
    // The shriek is two planes.
    assert_eq!((opaque.len(), trans.len()), (2, 3));
    assert_eq!(packs.shown.each_ref().map(Vec::len), [2, 3]);
}

/// Without a pack that draws the particles no name is kept. With one, each image is in the atlas where it is looked for;
/// only our own checkerboards are nowhere: the atlases have theirs.
#[test]
fn the_images_are_found_by_their_names() {
    let Some(install) = installed() else { return };
    let folder = witness_pack(&install, "particle-names");
    let data = std::sync::Arc::new(rc_data::load_or_prepare(rc_data::game::VERSION, |_| {}).expect("game data"));
    let load = |packs: &[std::path::PathBuf]| {
        let lang = crate::resources::LanguageToLoad { code: "en_us", in_use: None };
        let atlases = crate::pack_shaders::atlas::settings(&Default::default(), 8192);
        let options = crate::resources::LoadOptions { lang, atlases, reload: crate::pack_shaders::USUAL };
        crate::resources::load(&data, packs, &options, &Default::default(), &mut |_| {}).expect("resources")
    };
    assert_eq!(load(&[]).particle_assets.names.capacity(), 0);

    let loaded = load(&[folder]);
    let ParticleAssets { rects, names, particle_sprites, blocks, .. } = &loaded.particle_assets;
    assert_eq!(names.len(), rects.len() + loaded.models.texture_names.len());
    assert!(blocks.iter().filter(|b| b.tex != u32::MAX).all(|b| rects.len() + (b.tex as usize) < names.len()));
    let atlases = &loaded.pack_images.as_ref().expect("images for the packs").atlases;
    let held = |atlas: &str, name: &String| atlases[atlas].sprites.contains_key(name);
    let (of_particles, others) = names.split_at(*particle_sprites);
    let lost = of_particles.iter().filter(|name| !held("minecraft:particles", name));
    let lost =
        lost.chain(others.iter().filter(|name| !held("minecraft:items", name) && !held("minecraft:blocks", name)));
    let mut lost: Vec<&String> = lost.collect();
    lost.sort();
    lost.dedup();
    assert_eq!(lost, ["", rc_assets::model::MISSING_TEXTURE]);
    assert!(of_particles.len() > 100 && others.len() > 1000);
}

/// The kinds that blend, whatever their image; those of blocks and items follow it.
#[test]
fn the_kinds_that_blend_are_the_game_s() {
    let blend = "cloud sneeze entity_effect effect instant_effect witch campfire_cosy_smoke campfire_signal_smoke \
        totem_of_undying end_rod flash sculk_charge sculk_charge_pop shriek vault_connection trial_omen raid_omen firefly \
        firework squid_ink glow_squid_ink soul sculk_soul infested noxious_gas vibration";
    let blend: Vec<&str> = blend.split_whitespace().collect();
    let target = rc_packets::entity::VibDest::Block([0; 3]);
    let options =
        Options { state: 1, item: 0, vib: Some((target, 9)), trail: Some(([0.0; 3], 5)), ..Default::default() };
    let mut p = engine(&rc_data::VersionData::default());
    for &(kind, name) in KINDS {
        p.clear();
        p.spawn_direct(kind, &options, [8.0; 3], [0.0; 3]);
        assert!(p.pending.iter().all(|q| q.translucent == blend.contains(&name)), "{name}");
    }
}
