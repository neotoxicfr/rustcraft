//! Which particles blend: the wake of the dolphins does not.

use super::tests::engine;
use super::*;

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
    let (mut opaque, mut trans) = (Vec::new(), Vec::new());
    let lists = InstanceLists { opaque: &mut opaque, trans: &mut trans, layers: &[] };
    p.fill_instances(lists, &w, [8.0; 3], 0.5, ParticleCull::LikeEntities(&everything), LightPaths::from_switches());
    // The shriek is two planes.
    assert_eq!((opaque.len(), trans.len()), (2, 3));
}

/// The kinds that blend, whatever their image; those of blocks and items follow it.
#[test]
fn the_kinds_that_blend_are_the_game_s() {
    let blend = "cloud sneeze entity_effect effect instant_effect witch campfire_cosy_smoke campfire_signal_smoke \
        totem_of_undying end_rod flash sculk_charge sculk_charge_pop shriek vault_connection trial_omen raid_omen firefly \
        firework squid_ink glow_squid_ink soul sculk_soul infested noxious_gas vibration";
    let blend: Vec<&str> = blend.split_whitespace().collect();
    let target = rc_proto_v777::entity::VibDest::Block([0; 3]);
    let options =
        Options { state: 1, item: 0, vib: Some((target, 9)), trail: Some(([0.0; 3], 5)), ..Default::default() };
    let mut p = engine(&rc_data::VersionData::default());
    for &(kind, name) in KINDS {
        p.clear();
        p.spawn_direct(kind, &options, [8.0; 3], [0.0; 3]);
        assert!(p.pending.iter().all(|q| q.translucent == blend.contains(&name)), "{name}");
    }
}
