//! Mounts on a fresh flat world, with other players around: a mount inventory open for two
//! players, a llama's spit on a guest of the local network, the trader's llama's targets, the
//! llama a caravan joins, the drop chances saved, the step sounds. The 26.3 data cache and the
//! client jar are required (absent: FAILURE).

use rc_client::Event;
use rc_proto_v777::play::SoundRef;

use super::super::jrand::JRand;
use super::super::mob::{Ent, Mob};
use super::super::species::Kind;
use super::{BODY, SADDLE};
use crate::blocks::probe::Probe;
use crate::other_dimension_send_tests::new_world;
use crate::server::Server;

/// Feet height of a mob standing on the flat ground.
const GROUND: f64 = -60.0;

/// Flat world, the chunks within two of the origin complete (its entities tick).
fn world(tag: &str) -> Probe {
    let (mut p, _dir) = new_world(tag);
    let around: Vec<(i32, i32)> = (-2..=2).flat_map(|x| (-2..=2).map(move |z| (x, z))).collect();
    p.s.load_now(&around);
    let _ = p.take_events();
    p
}

/// Puts a mob without AI in the world, `setup` applied first.
fn put(p: &mut Probe, kind: Kind, pos: [f64; 3], setup: impl FnOnce(&mut Mob)) -> i32 {
    let mut m = p.s.new_mob(kind, pos, 0.0);
    m.no_ai = true;
    setup(&mut m);
    let id = m.id;
    p.s.add_mob(m);
    id
}

/// Runs `f` on a mob taken out of the list, as during its tick.
fn with_mob<T>(s: &mut Server, id: i32, f: impl FnOnce(&mut Server, &mut Mob) -> T) -> T {
    let i = s.mob_index(id).expect("mob");
    let mut m = s.mobs.list.take(i).expect("mob");
    let r = f(s, &mut m);
    s.mobs.list.put(i, m);
    r
}

// ---------- Targets of the trader's llama ----------

/// Target of the trader's llama after `ticks` ticks of it, stopping at the first one found.
fn target_within(p: &mut Probe, llama: i32, ticks: usize) -> Option<Ent> {
    (0..ticks).find_map(|_| {
        with_mob(&mut p.s, llama, |s, m| {
            s.tick_mob(m);
            m.target
        })
    })
}

/// The trader's llama leaves a zombified piglin alone, like the game, and aims at a zombie.
/// Before: every species of the zombie tag was a target.
#[test]
fn a_trader_llama_ignores_zombified_piglins() {
    let mut p = world("trader-llama-targets");
    let llama = put(&mut p, Kind::TraderLlama, [0.5, GROUND, 0.5], |m| {
        m.no_ai = false;
        m.rng = JRand::new(11);
    });
    p.s.pos = [20.5, GROUND, 20.5];
    let piglin = put(&mut p, Kind::ZombifiedPiglin, [4.5, GROUND, 0.5], |_| {});
    // One search in ten ticks at most: a target it may have is found long before.
    assert_eq!(target_within(&mut p, llama, 400), None, "target taken with only zombified piglin {piglin} around");
    let zombie = put(&mut p, Kind::Zombie, [0.5, GROUND, 4.5], |_| {});
    assert_eq!(target_within(&mut p, llama, 400), Some(Ent::Mob(zombie)), "zombie not aimed at");
}

// ---------- Save ----------

/// Every drop chance of a mount comes back from its save. Before: as soon as the saddle or the
/// armor was sure to drop, the other chances were lost (`body:0f` dropped at 8.5 % again).
#[test]
fn drop_chances_of_a_mount_survive_the_save() {
    let horse = || Mob::new(Kind::Horse, 1, 0, [0.0; 3], 0.0, JRand::new(1));
    let mut m = horse();
    m.drop_chance[SADDLE] = 2.0;
    m.drop_chance[BODY] = 0.0;
    m.drop_chance[0] = 0.5;
    let mut back = horse();
    back.load(&m.save());
    assert_eq!(back.drop_chance, m.drop_chance);
}

// ---------- Step sounds ----------

/// Sounds sent by one step of horse `id` on block `on`: name, volume, pitch.
fn step(p: &mut Probe, id: i32, on: [i32; 3]) -> Vec<(String, f32, f32)> {
    let _ = p.take_events();
    assert!(with_mob(&mut p.s, id, |s, m| s.mount_step_sound(m, on)), "step not handled by the mount");
    let events = p.take_events();
    let registry = p.s.data.registry("minecraft:sound_event").expect("sound registry");
    let sounds = events.iter().filter_map(|e| match e {
        Event::Sound(s) => Some(match &s.sound {
            SoundRef::Id(i) => (registry.entries[*i as usize].clone(), s.volume, s.pitch),
            SoundRef::Named(n) => (n.clone(), s.volume, s.pitch),
        }),
        _ => None,
    });
    sounds.collect()
}

/// Steps of a riderless horse: wood rings, stone does not, snow on top hides what it covers (its
/// own volume and pitch), no sound on a liquid.
#[test]
fn horse_steps_sound_like_the_ground() {
    let mut p = world("horse-steps");
    let horse = put(&mut p, Kind::Horse, [2.5, GROUND, 2.5], |_| {});
    let on = [2, -61, 2];
    let mut on_ground = |ground: &str, above: &str| {
        p.run(&format!("setblock 2 -61 2 {ground}\nsetblock 2 -60 2 {above}"));
        step(&mut p, horse, on)
    };
    let heard = |name: &str, volume: f32, pitch: f32| vec![(name.to_owned(), volume * 0.15, pitch)];
    assert_eq!(on_ground("minecraft:oak_planks", "minecraft:air"), heard("minecraft:entity.horse.step_wood", 1.0, 1.0));
    assert_eq!(
        on_ground("minecraft:diamond_block", "minecraft:air"),
        heard("minecraft:entity.horse.step", 1.0, 1.5),
        "metal keeps its higher pitch"
    );
    assert_eq!(
        on_ground("minecraft:oak_planks", "minecraft:snow"),
        heard("minecraft:entity.horse.step", 1.0, 1.0),
        "snow over wood"
    );
    assert_eq!(on_ground("minecraft:water", "minecraft:air"), Vec::new(), "liquid");
}
