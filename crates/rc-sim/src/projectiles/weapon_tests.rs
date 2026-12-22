//! The player's weapons and thrown items: a rocket placed on a block (cooldown, remainder, point
//! hit), a release after the item in hand changed, the crossbow's charge, the trident's spin
//! attack (zone swept, targets, wear, lift from the ground), the glider's presence and wear.

use std::path::PathBuf;
use std::sync::Arc;

use rc_client::Event;
use rc_proto::nbt::Nbt;
use rc_proto_v777::play::SoundRef;

use super::weapons::USE_DURATION;
use crate::blocks::probe::Probe;
use crate::items::set_component;
use crate::mobs::species::Kind;
use crate::player::{OFF_HAND_SLOT, Stack};

/// Top face of a dirt block, two blocks from the player.
const BLOCK: [i32; 3] = [4, -61, 4];
const TOP: [f32; 3] = [0.5, 1.0, 0.5];

fn open(tag: &str) -> (Probe, PathBuf) {
    let data = Arc::new(rc_testdata::version_data().expect("version data 26.3 missing"));
    let dir = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-weapons-{tag}-{}", std::process::id())));
    let mut w = crate::newworld::NewWorld::new("weapons");
    w.preset = crate::newworld::Preset::Flat;
    w.seed = 0;
    w.generate_structures = false;
    crate::newworld::create_world(&dir, &data, &w).expect("world creation");
    let mut p = Probe::open(&dir, data);
    p.s.pos = [4.5, -60.0, 6.5];
    p.s.last_good = p.s.pos;
    p.s.loaded = true;
    p.s.on_ground = true;
    p.s.game_mode = 0;
    p.s.life.vit.health = 20.0;
    p.s.life.vit.dead = false;
    p.s.slots.iter_mut().for_each(|s| *s = None);
    p.run("fill 0 -61 0 15 -61 15 minecraft:dirt\n"); // loads the chunk
    (p, dir)
}

fn stack(id: &str, count: i32) -> Stack {
    Stack { id: id.into(), count, components: None }
}

fn compound(fields: Vec<(&str, Nbt)>) -> Nbt {
    Nbt::Compound(fields.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
}

/// `s` with a 5 s cooldown and a diamond as its remainder.
fn with_use_effects(mut s: Stack) -> Stack {
    set_component(&mut s, "minecraft:use_cooldown", compound(vec![("seconds", Nbt::Float(5.0))]));
    set_component(&mut s, "minecraft:use_remainder", compound(vec![("id", Nbt::String("minecraft:diamond".into()))]));
    s
}

fn main_hand(p: &Probe) -> usize {
    36 + p.s.held as usize
}

fn on_cooldown(p: &Probe, group: &str) -> bool {
    let now = p.s.proj_player.ticks;
    p.s.proj_player.cooldowns.iter().any(|c| c.0 == group && c.2 > now)
}

fn wear(s: Option<&Stack>) -> i64 {
    s.and_then(|s| crate::items::component(s, "minecraft:damage")).and_then(Nbt::as_i64).unwrap_or(0)
}

/// A rocket whose cooldown runs is not placed; once it has run out, the next click places it.
#[test]
fn a_rocket_on_cooldown_is_not_placed() {
    let (mut p, _dir) = open("rocket-cooldown");
    let slot = main_hand(&p);
    p.s.slots[slot] = Some(stack("minecraft:firework_rocket", 3));
    p.s.add_cooldown("minecraft:firework_rocket", 10);
    assert!(!p.s.proj_use_on(0, BLOCK, 1, TOP), "rocket placed during its cooldown");
    assert_eq!((p.s.proj.list.len(), p.s.slots[slot].as_ref().map(|s| s.count)), (0, Some(3)));
    p.s.proj_player.ticks += 10;
    assert!(p.s.proj_use_on(0, BLOCK, 1, TOP), "rocket refused after its cooldown");
    assert_eq!((p.s.proj.list.len(), p.s.slots[slot].as_ref().map(|s| s.count)), (1, Some(2)));
}

/// The last rocket placed leaves its remainder in the hand and starts its cooldown; in creative
/// the rocket stays and only the cooldown starts.
#[test]
fn a_placed_rocket_leaves_its_remainder_and_its_cooldown() {
    let (mut p, _dir) = open("rocket-remainder");
    let slot = main_hand(&p);
    for (mode, left) in [(0, "minecraft:diamond"), (1, "minecraft:firework_rocket")] {
        p.s.game_mode = mode;
        p.s.proj_player.cooldowns.clear();
        p.s.slots[slot] = Some(with_use_effects(stack("minecraft:firework_rocket", 1)));
        assert!(p.s.proj_use_on(0, BLOCK, 1, TOP), "rocket not placed");
        assert_eq!(p.s.slots[slot].as_ref().map(|s| (s.id.as_str(), s.count)), Some((left, 1)), "mode {mode}");
        assert!(on_cooldown(&p, "minecraft:firework_rocket"), "no cooldown, mode {mode}");
    }
}

/// A use on a block whose point hit is not a number is refused whole, like one too far from the
/// block: no rocket enters the world at such a position, none is used up.
#[test]
fn a_point_hit_that_is_not_a_number_places_nothing() {
    let (mut p, _dir) = open("rocket-nan");
    let slot = main_hand(&p);
    p.s.slots[slot] = Some(stack("minecraft:firework_rocket", 3));
    for axis in 0..3 {
        let mut at = TOP;
        at[axis] = f32::NAN;
        p.s.on_use_item_on(0, BLOCK, 1, at, false, 1);
    }
    assert_eq!((p.s.proj.list.len(), p.s.slots[slot].as_ref().map(|s| s.count)), (0, Some(3)));
    p.s.on_use_item_on(0, BLOCK, 1, TOP, false, 2);
    assert_eq!(p.s.proj.list.len(), 1, "valid point refused");
    assert!(p.s.proj.list[0].pos.iter().all(|c| c.is_finite()));
}

/// A bow put in the hand in place of a steak being eaten does not inherit the time counted for
/// the steak: released before the next tick, it shoots nothing.
#[test]
fn a_bow_taking_the_place_of_the_item_in_use_does_not_shoot() {
    let (mut p, _dir) = open("release-swapped");
    let slot = main_hand(&p);
    p.s.life.vit.food = 10;
    p.s.slots[slot] = Some(stack("minecraft:cooked_beef", 1));
    p.s.slots[9] = Some(stack("minecraft:arrow", 5));
    p.s.on_use_item(0);
    assert!(p.s.life.vit.using.is_some(), "use not started");
    p.s.slots[slot] = Some(stack("minecraft:bow", 1));
    assert!(!p.s.proj_release(), "release handled as the bow's");
    p.s.on_hand_action(5);
    assert!(p.s.life.vit.using.is_none(), "use not ended");
    assert!(p.s.proj.list.is_empty(), "arrow shot by a bow never drawn");
    assert_eq!(p.s.slots[9].as_ref().map(|s| s.count), Some(5));
}

/// Charge of a plain crossbow (25 ticks): the start sound at 5, the middle one at 13, the loading
/// and its sound at 25, each once however long the use lasts.
#[test]
fn a_crossbow_charge_sounds_and_loads_once() {
    let (mut p, _dir) = open("crossbow-charge");
    let slot = main_hand(&p);
    p.s.slots[slot] = Some(stack("minecraft:crossbow", 1));
    p.s.slots[9] = Some(stack("minecraft:arrow", 5));
    assert!(p.s.proj_use_item(0));
    let ids = ["start", "middle", "end"].map(|k| {
        let name = format!("minecraft:item.crossbow.loading_{k}");
        p.s.sound_id(&name).unwrap_or_else(|| panic!("unknown sound {name}"))
    });
    let _ = p.take_events();
    let mut heard = Vec::new();
    for held in 1..=40 {
        p.s.life.vit.using = Some((0, USE_DURATION - held));
        p.s.proj_use_tick();
        for e in p.take_events() {
            if let Event::Sound(s) = e
                && let Some(k) = ids.iter().position(|id| s.sound == SoundRef::Id(*id))
            {
                heard.push((held, k));
            }
        }
    }
    assert_eq!(heard, [(5, 0), (13, 1), (25, 2)], "(tick, sound)");
    assert_eq!(p.s.slots[9].as_ref().map(|s| s.count), Some(4), "one arrow loaded");
    let loaded = p.s.slots[slot].as_ref().map(crate::server::Server::charged).expect("crossbow gone");
    assert_eq!(loaded.len(), 1);
}

/// The spin attack hits what its tick sweeps, not only what the player's box touches where it
/// stands: a mob halfway through a 4-block step is hit and stops the spin. Behind a wall that
/// Any living entity takes the hit and stops the spin: a mob that is dying (the hit then does
/// A trident launched from the off hand wears itself with its hit, not the tool in the main hand,
/// Elytra wear at the 20th tick of the flight and every 20 ticks, not one tick early.
#[test]
fn a_glider_wears_at_the_20th_tick_of_the_flight() {
    let (mut p, _dir) = open("glider-wear");
    p.s.slots[6] = Some(stack("minecraft:elytra", 1));
    p.s.on_ground = false;
    p.s.start_fall_flying();
    assert!(p.s.proj_player.fall_flying, "flight not started");
    let mut worn_at = Vec::new();
    for tick in 1..=60 {
        let before = wear(p.s.slots[6].as_ref());
        p.s.fall_flying_tick();
        if wear(p.s.slots[6].as_ref()) != before {
            worn_at.push(tick);
        }
    }
    assert_eq!(worn_at, [20, 40, 60]);
}

/// The glider component decides: removed from elytra by the stack's patch, no flight; put on
/// another piece of equipment, a flight.
#[test]
fn the_glider_component_decides_the_flight() {
    let (mut p, _dir) = open("glider-component");
    p.s.on_ground = false;
    let mut plain = stack("minecraft:elytra", 1);
    plain.components = Some(compound(vec![("!minecraft:glider", Nbt::Compound(Vec::new()))]));
    let mut helmet = stack("minecraft:iron_helmet", 1);
    set_component(&mut helmet, "minecraft:glider", Nbt::Compound(Vec::new()));
    for (slot, s, flies) in [(6, plain, false), (5, helmet, true), (5, stack("minecraft:iron_helmet", 1), false)] {
        p.s.slots.iter_mut().for_each(|s| *s = None);
        p.s.proj_player.fall_flying = false;
        p.s.slots[slot] = Some(s);
        p.s.start_fall_flying();
        assert_eq!(p.s.proj_player.fall_flying, flies, "slot {slot}");
    }
}
