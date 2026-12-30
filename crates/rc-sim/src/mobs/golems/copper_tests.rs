//! Copper golem: what stops its sorting (lead, chest already open), and its exchanges with a chest
//! (sealed loot, double chest, comparators). The golem is driven tick by tick in front of the
//! chest, without walking. Fresh flat world; the 26.3 data cache is required (the tests fail
//! without it).

use std::sync::Arc;

use super::*;
use crate::blocks::flag;
use crate::blocks::probe::{Probe, state_string};
use crate::mobs::leash::{Anchor, Holder, Leash};
use crate::mobs::villager::brain::DimKey;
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
    let data = Arc::new(rc_testdata::version_data().expect("game data cache missing"));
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

    /// `act` done while the golem is in the world's list, like between two of its ticks.
    fn between_ticks(&mut self, mut m: Mob, act: impl FnOnce(&mut Self)) -> Mob {
        let id = m.id;
        m.persistent = true;
        self.p.s.add_mob(m);
        act(self);
        let slot = self.p.s.mobs.index_of(id).expect("golem in the list");
        *self.p.s.mobs.list.take(slot).expect("golem in its slot")
    }

    /// Blocks set (without side effects) between two ticks of the golem.
    fn set_around(&mut self, m: Mob, blocks: &[(P, &str)]) -> Mob {
        self.between_ticks(m, |w| {
            for (at, state) in blocks {
                w.set(*at, state);
            }
        })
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

fn target(m: &Mob) -> Option<P> {
    m.golem.brain.transport.target.as_ref().map(|t| t.pos)
}

/// A golem on a lead does not start sorting; tied while busy with a chest, it lets go of it and
/// the exchange does not happen.
#[test]
fn lead_stops_the_sorting() {
    let mut w = world("lead");
    w.set(LEFT, "minecraft:copper_chest[facing=north]");
    w.put(LEFT, 0, 20);
    let lead =
        || Some(Leash::new(Some(Holder::Player), Anchor::Uuid(0)));
    let mut m = w.golem(0);
    m.leash = lead();
    brain_tick(&mut w.p.s, &mut m);
    assert!(!m.golem.brain.transport.run.running, "sorting started on a lead");
    m.leash = None;
    for _ in 0..30 {
        brain_tick(&mut w.p.s, &mut m);
    }
    assert_eq!(m.golem.brain.transport.state, TState::Interacting);
    assert_eq!(m.golem.opened_chest, Some(LEFT));
    m.leash = lead();
    brain_tick(&mut w.p.s, &mut m);
    assert!(!m.golem.brain.transport.run.running, "sorting goes on on a lead");
    assert_eq!(m.golem.opened_chest, None, "chest still held");
    for _ in 0..EXCHANGE {
        brain_tick(&mut w.p.s, &mut m);
    }
    assert_eq!((held(&m), w.cobble_in(LEFT)[0]), (0, 20), "exchange done on a lead");
}

/// The antenna's item is cut off when it is in the shears' tag, and only then.
#[test]
fn shears_follow_the_antenna_tag() {
    let mut w = world("shears");
    let dandelion = w.p.s.life.items.id("minecraft:dandelion").expect("dandelion");
    w.p.s.life.items.tags.insert("minecraft:shearable_from_copper_golem".into(), vec![dandelion]);
    let mut m = w.golem(0);
    let flower = |id: &str| Some(Stack { id: id.into(), count: 1, components: None });
    m.equipment[7] = flower("minecraft:dandelion");
    assert_eq!(interact(&mut w.p.s, &mut m, 36, "minecraft:shears"), Some(true), "flower of the tag refused");
    assert_eq!(m.equipment[7], None);
    m.equipment[7] = flower("minecraft:poppy");
    assert_eq!(interact(&mut w.p.s, &mut m, 36, "minecraft:shears"), None, "flower out of the tag cut off");
    assert!(m.equipment[7].is_some());
}

/// A chest seen in the Nether does not count as seen at the same place of the overworld.
#[test]
fn seen_chests_are_remembered_with_their_dimension() {
    let mut w = world("dimension");
    w.set(LEFT, "minecraft:copper_chest[facing=north]");
    let mut m = w.golem(0);
    m.golem.brain.visited = vec![GPos { dim: DimKey::of("minecraft:the_nether"), pos: LEFT }];
    m.golem.brain.visited_ttl = 6000;
    w.transport(&mut m, 1);
    assert_eq!(target(&m), Some(LEFT), "chest skipped");
    let here = w.p.s.gpos_here(LEFT);
    assert_eq!(m.golem.brain.visited.last(), Some(&here));
    // Seen here: skipped this time.
    let mut m = w.golem(0);
    m.golem.brain.visited = vec![here];
    m.golem.brain.visited_ttl = 6000;
    w.transport(&mut m, 1);
    assert_eq!(target(&m), None);
}

/// A LAN guest holding the double chest open makes the golem wait; it opens it once the guest has
/// closed it.
#[test]
fn golem_waits_for_a_guest() {
    let mut w = world("guest");
    w.double_chest("minecraft:copper_chest");
    w.put(RIGHT, 0, 20);
    let _input = crate::mobs::tests_spawn_paths::add_guest(&mut w.p.s, "Guest", [4.5, f64::from(Y), 2.5]);
    let mut menu = crate::menus::Menu::container(1, 5, vec![None; 2 * HALF], false);
    (menu.block, menu.block2) = (Some(RIGHT), Some(LEFT));
    let guest_menu = |w: &mut World, menu| {
        w.p.s.lan.as_mut().expect("LAN open").guests[0].ctx.as_mut().expect("guest state").menu = menu;
    };
    guest_menu(&mut w, Some(menu));
    let mut m = w.golem(0);
    w.transport(&mut m, 5);
    assert_eq!(target(&m), Some(LEFT));
    assert_eq!(m.golem.brain.transport.state, TState::Queuing, "the golem does not wait for the guest");
    assert_eq!(m.golem.opened_chest, None);
    guest_menu(&mut w, None);
    w.transport(&mut m, 1);
    assert_eq!(m.golem.brain.transport.state, TState::Interacting);
    assert_eq!(m.golem.opened_chest, Some(LEFT));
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

/// The container is looked up again when the golem uses it: with the other half obstructed there is
/// none, it gives up and keeps its stack; with the other half broken, the one it stands at is left.
#[test]
fn exchange_looks_the_container_up_again() {
    let mut w = world("halves");
    w.double_chest("minecraft:chest");
    let above = [RIGHT[0], Y + 1, RIGHT[2]];
    let mut m = w.golem(16);
    w.transport(&mut m, 10);
    w.set(above, "minecraft:stone");
    w.transport(&mut m, EXCHANGE - 10);
    assert_eq!((held(&m), w.cobble_in(RIGHT)[0], w.cobble_in(LEFT)[0]), (16, 0, 0), "other half obstructed");
    assert_eq!(target(&m), None, "it gives the chest up");

    w.set(above, "minecraft:air");
    w.double_chest("minecraft:chest");
    let mut m = w.golem(8);
    w.transport(&mut m, 10);
    let mut m = w.set_around(m, &[(RIGHT, "minecraft:air")]);
    w.transport(&mut m, EXCHANGE - 10);
    assert_eq!((held(&m), w.cobble_in(LEFT)[0]), (0, 8), "other half broken");
    assert!(w.p.s.block_entity(RIGHT).is_none(), "block entity made up for the broken half");
}

/// The other half broken then placed again during the exchange: the new one counts, the golem takes
/// what was put into it since.
#[test]
fn a_half_placed_again_is_used() {
    let mut w = world("newhalf");
    w.double_chest("minecraft:copper_chest");
    let mut m = w.golem(0);
    w.transport(&mut m, 10);
    let mut m = w.between_ticks(m, |w| {
        w.set(RIGHT, "minecraft:air");
        w.double_chest("minecraft:copper_chest");
        w.put(RIGHT, 0, 20);
    });
    w.transport(&mut m, EXCHANGE - 10);
    assert_eq!((held(&m), w.cobble_in(RIGHT)[0]), (16, 4));
}

/// Tied to a lead while its double chest is broken and a single one placed there: the golem set
/// free looks for a chest again (the new one, already seen, is not chosen) and keeps its stack.
#[test]
fn replaced_chest_is_not_the_chosen_one() {
    let mut w = world("replaced");
    w.double_chest("minecraft:chest");
    let mut m = w.golem(16);
    w.transport(&mut m, 10);
    assert_eq!(target(&m), Some(LEFT));
    w.p.s.transport_stop(&mut m);
    let single = "minecraft:chest[facing=north]";
    let air = "minecraft:air";
    let mut m = w.set_around(m, &[(LEFT, air), (RIGHT, air), (LEFT, single)]);
    w.transport(&mut m, 1);
    assert_eq!((held(&m), target(&m)), (16, None), "broken chest still chosen");
    // Seen chests forgotten with the cooldown: the new chest takes the stack.
    m.golem.brain.transport_cd = None;
    w.transport(&mut m, EXCHANGE);
    assert_eq!((held(&m), w.cobble_in(LEFT)[0]), (0, 16));
}

/// The other half replaced during the exchange by another container, or by another chest: the
/// golem neither takes from it nor puts anything into it. It goes on with the half it stands at: empty,
/// or taking its stack.
#[test]
fn block_replacing_the_other_half_is_left_alone() {
    let mut w = world("otherhalf");
    for block in ["minecraft:barrel", "minecraft:hopper", "minecraft:furnace", "minecraft:chest[facing=south]"] {
        for hand in [0, 16] {
            w.double_chest(if hand > 0 { "minecraft:chest" } else { "minecraft:copper_chest" });
            if hand == 0 {
                w.put(RIGHT, 0, 20);
            }
            let mut m = w.golem(hand);
            w.transport(&mut m, 10);
            assert_eq!(m.golem.brain.transport.state, TState::Interacting);
            let mut m = w.set_around(m, &[(RIGHT, "minecraft:air"), (RIGHT, block)]);
            let items = Nbt::List(vec![cobble(5).to_nbt(Some(1))]);
            nbtio::set(w.p.s.be_get_mut(RIGHT).expect("block entity"), "Items", items);
            let before = w.p.s.block_entity(RIGHT).cloned();
            w.transport(&mut m, EXCHANGE - 10);
            assert_eq!(w.p.s.block_entity(RIGHT), before.as_ref(), "{block} touched, hand {hand}");
            assert_eq!((held(&m), w.cobble_in(LEFT)[0]), (0, hand), "{block}, hand {hand}");
            w.set(RIGHT, "minecraft:air");
            w.set(LEFT, "minecraft:air");
        }
    }
}

/// The other half really broken during the exchange: its contents are on the ground, nothing is
/// left to take from it.
#[test]
fn broken_other_half_is_empty() {
    let mut w = world("brokenhalf");
    w.double_chest("minecraft:copper_chest");
    w.put(RIGHT, 0, 20);
    let mut m = w.golem(0);
    w.transport(&mut m, 10);
    let mut m = w.between_ticks(m, |w| assert!(w.p.s.destroy_block(RIGHT, true, 512)));
    w.transport(&mut m, EXCHANGE - 10);
    assert_eq!((held(&m), w.cobble_in(LEFT)[0]), (0, 0));
}

/// The other half taken away with its contents by `setblock` no longer decides the drop-off: whatever
/// it held, the stack goes into the remaining half.
#[test]
fn contents_of_the_removed_half_do_not_count() {
    let mut w = world("removedhalf");
    let dirt = Stack { id: "minecraft:dirt".into(), count: 1, components: None };
    for contents in [vec![Some(dirt)], vec![Some(cobble(64)); HALF]] {
        w.double_chest("minecraft:chest");
        w.p.s.write_half(RIGHT, &contents);
        let mut m = w.golem(16);
        w.transport(&mut m, 10);
        let mut m = w.set_around(m, &[(RIGHT, "minecraft:air")]);
        w.transport(&mut m, EXCHANGE - 10);
        assert_eq!((held(&m), w.cobble_in(LEFT)[0]), (0, 16));
        w.set(LEFT, "minecraft:air");
    }
}

/// Two golems chose the same chest: neither takes anything from the half taken away.
#[test]
fn nobody_takes_from_a_removed_half() {
    let mut w = world("sharedhalf");
    w.double_chest("minecraft:copper_chest");
    w.put(RIGHT, 0, 20);
    let (mut first, mut second) = (w.golem(0), w.golem(0));
    w.transport(&mut first, 1);
    w.transport(&mut second, 1);
    assert_eq!((target(&first), target(&second)), (Some(LEFT), Some(LEFT)));
    let mut second = Some(second);
    let mut first = w.between_ticks(first, |w| {
        second = second.take().map(|m| w.set_around(m, &[(RIGHT, "minecraft:air")]));
    });
    let mut second = second.expect("second golem");
    w.transport(&mut first, EXCHANGE - 1);
    w.transport(&mut second, EXCHANGE - 1);
    assert_eq!((held(&first), held(&second)), (0, 0));
}

/// Loot still sealed is drawn when the golem looks into the half that holds it; that of a half taken
/// away before is lost.
#[test]
fn sealed_loot_of_a_removed_half_is_lost() {
    let mut w = world("sealedhalf");
    let mut hands = Vec::new();
    for removed in [false, true] {
        w.double_chest("minecraft:copper_chest");
        w.seal(RIGHT);
        let mut m = w.golem(0);
        w.transport(&mut m, 1);
        assert_eq!(target(&m), Some(LEFT));
        assert!(w.sealed(RIGHT), "loot drawn before the golem looks into the chest");
        let blocks = [(RIGHT, "minecraft:air")];
        let mut m = w.set_around(m, if removed { &blocks } else { &[] });
        w.transport(&mut m, EXCHANGE - 1);
        hands.push(m.equipment[0].take());
        w.set(RIGHT, "minecraft:air");
        w.set(LEFT, "minecraft:air");
    }
    assert!(hands[0].is_some(), "nothing picked up from the loot");
    assert!(hands[1].is_none(), "picked up from a half that is gone");
}

/// The end of the exchange no longer tells the comparators around a removed half: one that a strict
/// `setblock` left on stays on.
#[test]
fn exchange_leaves_the_comparators_of_a_removed_half() {
    let mut w = world("removedcomparator");
    let comparator = [RIGHT[0] + 1, Y, RIGHT[2]];
    let powered = |w: &mut World| {
        for _ in 0..5 {
            w.p.tick();
        }
        state_string(&w.p.s, w.p.s.get(comparator)).contains("powered=true")
    };
    w.double_chest("minecraft:copper_chest");
    w.put(RIGHT, 0, 20);
    w.set(comparator, "minecraft:comparator[facing=west]");
    w.p.s.container_changed(RIGHT);
    assert!(powered(&mut w));
    let mut m = w.golem(0);
    w.transport(&mut m, 10);
    let mut m = w.between_ticks(m, |w| {
        let air = w.p.s.air();
        assert!(w.p.s.set_block(RIGHT, air, flag::CLIENTS | 816));
    });
    assert!(powered(&mut w), "comparator told by the strict removal");
    w.transport(&mut m, EXCHANGE - 10);
    assert_eq!(held(&m), 0);
    assert!(powered(&mut w), "comparator told about the exchange");
}

/// A copper chest that oxidises is still the same chest: the exchange goes on.
#[test]
fn oxidising_chest_stays_chosen() {
    let mut w = world("oxidised");
    w.set(LEFT, "minecraft:copper_chest[facing=north]");
    w.put(LEFT, 0, 20);
    let mut m = w.golem(0);
    w.transport(&mut m, 10);
    let mut m = w.set_around(m, &[(LEFT, "minecraft:exposed_copper_chest[facing=north]")]);
    w.transport(&mut m, EXCHANGE - 10);
    assert_eq!((held(&m), w.cobble_in(LEFT)[0]), (16, 4));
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

/// The sensor's buffer serves again from one sweep to the next without leaving anything behind.
#[test]
fn sensor_sorts_the_nearby_living_at_each_sweep() {
    let mut w = world("sensor");
    let mut add = |x: f64| {
        let m = w.p.s.new_mob(Kind::Cow, [x, f64::from(Y), 3.5], 0.0);
        let id = m.id;
        w.p.s.add_mob(m);
        Ent::Mob(id)
    };
    let (far, near) = (add(9.5), add(6.5));
    let mut m = w.golem(0);
    for _ in 0..2 {
        m.golem.brain.sense_living = 0;
        sensors(&mut w.p.s, &mut m);
        assert_eq!(m.golem.brain.nearest, [near, far, Ent::Player]);
        assert!(SENSING.with_borrow(Vec::is_empty));
    }
}
