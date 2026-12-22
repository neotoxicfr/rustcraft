//! Copper golem: its exchanges with a chest (sealed loot, double chest, comparators). The golem is driven tick by tick in front of the
//! chest, without walking. Fresh flat world; the 26.3 data cache is required (the tests fail
//! without it).

use std::sync::Arc;

use super::*;
use crate::blocks::probe::{Probe, state_string};
use crate::nbtio;

type P = [i32; 3];

const Y: i32 = -60;
/// Halves of the double chests (facing north): the golem stands in front of the left one, the
/// container starts with the right one.
const LEFT: P = [4, Y, 4];
const RIGHT: P = [5, Y, 4];
const COBBLE: &str = "minecraft:cobblestone";
/// Ticks of a whole exchange: the chest chosen, then the 60 ticks of the interaction.
const EXCHANGE: i32 = 61;

struct World {
    p: Probe,
}

fn world(tag: &str) -> World {
    let data = Arc::new(rc_testdata::version_data().expect("26.3 data cache missing"));
    let dir = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-coppergolem-{tag}-{}", std::process::id())));
    let mut w = crate::newworld::NewWorld::new(tag);
    w.seed = 7;
    w.preset = crate::newworld::Preset::Flat;
    w.allow_commands = true;
    w.generate_structures = false;
    crate::newworld::create_world(&dir, &data, &w).expect("world creation");
    let mut p = Probe::open(&dir, data);
    let want: Vec<(i32, i32)> = (-1..=1).flat_map(|x| (-1..=1).map(move |z| (x, z))).collect();
    p.s.ensure_loaded(&want);
    let t = std::time::Instant::now();
    while !want.iter().all(|c| p.s.chunks.get(c).is_some_and(Option::is_some)) {
        assert!(t.elapsed().as_secs() < 300, "anti-hang guard: flat world generation stuck for 300 s");
        p.s.poll_gen();
        std::thread::yield_now();
    }
    p.s.pos = [-8.5, f64::from(Y), -8.5];
    p.s.game_mode = 0;
    p.s.loaded = true;
    World { p }
}

impl World {
    fn set(&mut self, at: P, state: &str) {
        self.p.run(&format!("setblock {} {} {} {state}\n", at[0], at[1], at[2]));
    }

    /// Double chest of block `name` over `LEFT` and `RIGHT`.
    fn double_chest(&mut self, name: &str) {
        self.set(LEFT, &format!("{name}[facing=north,type=left]"));
        self.set(RIGHT, &format!("{name}[facing=north,type=right]"));
    }

    fn put(&mut self, at: P, slot: usize, n: i32) {
        let mut items = self.p.s.half_items(at);
        items[slot] = Some(cobble(n));
        self.p.s.write_half(at, &items);
    }

    /// Counts per slot of cobblestone in the half at `at` (0: empty or something else).
    fn cobble_in(&self, at: P) -> Vec<i32> {
        let count = |s: Option<Stack>| s.filter(|s| s.id == COBBLE).map_or(0, |s| s.count);
        self.p.s.half_items(at).into_iter().map(count).collect()
    }

    fn seal(&mut self, at: P) {
        let be = self.p.s.be_get_mut(at).expect("chest block entity");
        nbtio::set(be, "LootTable", Nbt::String("minecraft:chests/simple_dungeon".into()));
        nbtio::set(be, "LootTableSeed", Nbt::Long(1));
    }

    fn sealed(&self, at: P) -> bool {
        self.p.s.block_entity(at).is_some_and(|be| be.get("LootTable").is_some())
    }

    /// Golem ready to sort, standing in front of `LEFT` (kept out of the world's list).
    fn golem(&mut self, hand: i32) -> Mob {
        let at = [f64::from(LEFT[0]) + 0.5, f64::from(Y), f64::from(LEFT[2]) - 0.5];
        let mut m = self.p.s.new_mob(Kind::CopperGolem, at, 0.0);
        m.golem.brain.transport_cd = None;
        m.equipment[0] = (hand > 0).then(|| cobble(hand));
        m
    }

    fn transport(&mut self, m: &mut Mob, ticks: i32) {
        for _ in 0..ticks {
            self.p.s.transport_tick(m);
        }
    }
}

fn cobble(count: i32) -> Stack {
    Stack { id: COBBLE.into(), count, components: None }
}

fn held(m: &Mob) -> i32 {
    m.equipment[0].as_ref().map_or(0, |s| s.count)
}

/// A stack put into one half of a double chest, then picked up from it, updates the comparator
/// reading the other half.
#[test]
fn exchanges_update_the_comparators_of_both_halves() {
    let mut w = world("comparator");
    let comparator = [LEFT[0] - 1, Y, LEFT[2]];
    let powered = |w: &mut World| {
        for _ in 0..5 {
            w.p.tick();
        }
        state_string(&w.p.s, w.p.s.get(comparator)).contains("powered=true")
    };
    w.double_chest("minecraft:chest");
    w.set(comparator, "minecraft:comparator[facing=east]");
    assert!(!powered(&mut w));
    let mut m = w.golem(16);
    w.transport(&mut m, EXCHANGE);
    assert_eq!((held(&m), w.cobble_in(RIGHT)[0]), (0, 16));
    assert!(powered(&mut w), "comparator not told about the stack put down");

    w.double_chest("minecraft:copper_chest");
    w.put(RIGHT, 0, 16);
    w.p.s.container_changed(LEFT);
    assert!(powered(&mut w));
    let mut m = w.golem(0);
    w.transport(&mut m, EXCHANGE);
    assert_eq!((held(&m), w.cobble_in(RIGHT)[0]), (16, 0));
    assert!(!powered(&mut w), "comparator not told about the stack picked up");
}

/// Sealed loot is drawn when the golem looks into the chest: a sealed copper chest is not empty,
/// and a sealed chest does not take a stack its loot has none of.
#[test]
fn sealed_loot_is_drawn_before_the_exchange() {
    let mut w = world("loot");
    w.set(LEFT, "minecraft:copper_chest[facing=north]");
    w.seal(LEFT);
    let mut m = w.golem(0);
    w.transport(&mut m, EXCHANGE - 1);
    assert_eq!(m.golem.brain.transport.interaction, Some(0), "sealed chest taken for an empty one");
    w.transport(&mut m, 1);
    assert!(m.equipment[0].is_some(), "nothing picked up from the loot");
    assert!(!w.sealed(LEFT));

    w.set(LEFT, "minecraft:chest[facing=north]");
    w.seal(LEFT);
    let mut m = w.golem(16);
    w.transport(&mut m, EXCHANGE - 1);
    assert_eq!(m.golem.brain.transport.interaction, Some(3), "sealed chest taken for an empty one");
    w.transport(&mut m, 1);
    assert_eq!((held(&m), w.cobble_in(LEFT).iter().sum::<i32>()), (16, 0));
}

/// The first half has what the golem looks for: the loot of the second one stays sealed.
#[test]
fn second_half_stays_sealed_when_the_first_is_enough() {
    let mut w = world("halfloot");
    w.double_chest("minecraft:copper_chest");
    w.put(RIGHT, 0, 20);
    w.seal(LEFT);
    let mut m = w.golem(0);
    w.transport(&mut m, EXCHANGE);
    assert_eq!((held(&m), w.cobble_in(RIGHT)[0]), (16, 4));
    assert!(w.sealed(LEFT), "loot of the second half drawn");
}

/// Like the game, the exchange goes on with the container as it was when the chest was chosen: an
/// obstructed other half still takes the stack (it starts with that half), and what goes into a
/// broken other half is lost.
#[test]
fn exchange_keeps_the_halves_of_the_chosen_chest() {
    let mut w = world("halves");
    w.double_chest("minecraft:chest");
    let above = [RIGHT[0], Y + 1, RIGHT[2]];
    let mut m = w.golem(16);
    w.transport(&mut m, 10);
    w.set(above, "minecraft:stone");
    w.transport(&mut m, EXCHANGE - 10);
    assert_eq!((held(&m), w.cobble_in(RIGHT)[0], w.cobble_in(LEFT)[0]), (0, 16, 0), "other half obstructed");

    w.set(above, "minecraft:air");
    w.double_chest("minecraft:chest");
    let mut m = w.golem(8);
    w.transport(&mut m, 10);
    w.set(RIGHT, "minecraft:air");
    w.transport(&mut m, EXCHANGE - 10);
    assert_eq!((held(&m), w.cobble_in(LEFT)[0]), (0, 0), "other half broken");
    assert!(w.p.s.block_entity(RIGHT).is_none(), "block entity made up for the broken half");
}

/// Slots are filled in order, like the game: an empty slot takes the whole stack even if a later
/// one holds the same item.
#[test]
fn first_empty_slot_goes_before_a_later_matching_stack() {
    let mut w = world("order");
    w.set(LEFT, "minecraft:chest[facing=north]");
    w.put(LEFT, 1, 10);
    let mut m = w.golem(16);
    w.transport(&mut m, EXCHANGE);
    assert_eq!((held(&m), &w.cobble_in(LEFT)[..2]), (0, &[16, 10][..]));
}

/// Like the game, only the lock of the half the golem goes to counts.
#[test]
fn lock_of_the_other_half_is_ignored() {
    let mut w = world("lock");
    w.double_chest("minecraft:copper_chest");
    w.put(RIGHT, 0, 20);
    let lock = Nbt::Compound(vec![("items".into(), Nbt::String("minecraft:stick".into()))]);
    nbtio::set(w.p.s.be_get_mut(RIGHT).expect("chest block entity"), "lock", lock);
    let mut m = w.golem(0);
    w.transport(&mut m, EXCHANGE);
    assert_eq!(held(&m), 16);
}
