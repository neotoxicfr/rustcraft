//! Hoppers on double chests, bookshelves and shelves; dispensers on mobs, stands and rails; what a
//! mob wears shown to the players around. Fresh flat world; the 26.3 data cache and the client jar
//! are required (absent: FAILURE).

use rc_client::{EntityEvent, Event};
use rc_proto::nbt::Nbt;
use rc_packets::play::SoundRef;

use crate::blocks::P;
use crate::blocks::probe::Probe;
use crate::minecart::{CKind, Cart};
use crate::mobs::jrand::JRand;
use crate::mobs::mob::{Ent, Mob, Passenger};
use crate::mobs::mounts::{BODY, FLAG_TAME, SADDLE};
use crate::mobs::recent::vibration::Src;
use crate::mobs::species::Kind;
use crate::other_dimension_send_tests::{new_world, run};
use crate::player::Stack;

/// First layer of air of the flat world.
const Y: i32 = -60;
const G: f64 = -60.0;
/// The dispenser of the tests, facing east, the cell in front of it and the middle of that cell.
const DISPENSER: P = [5, Y, 5];
const FRONT: P = [6, Y, 5];
const IN_FRONT: [f64; 3] = [6.5, G, 5.5];

/// The player alone in the middle of the world, no mob but those of the test.
fn world(tag: &str) -> Probe {
    let (mut p, _dir) = new_world(tag);
    run(&mut p, "gamerule minecraft:spawn_mobs false");
    p.s.on_ground = true;
    p.s.life.vit.health = 20.0;
    p.s.held = 0;
    p.s.mobs.rng = JRand::new(4);
    p
}

/// The same with a dispenser facing east.
fn dispenser_world(tag: &str) -> Probe {
    let mut p = world(tag);
    set(&mut p, DISPENSER, "minecraft:dispenser[facing=east]");
    p
}

fn set(p: &mut Probe, at: P, block: &str) {
    run(p, &format!("setblock {} {} {} {block}", at[0], at[1], at[2]));
}

fn stack(id: &str, count: i32) -> Stack {
    Stack { id: id.into(), count, components: None }
}

/// The container at `at` emptied, then filled with `items` (slot, item).
fn put(p: &mut Probe, at: P, items: &[(usize, Stack)]) {
    let mut slots = p.s.slots(at);
    slots.iter_mut().for_each(|s| *s = None);
    for (i, item) in items {
        slots[*i] = Some(item.to_nbt(None));
    }
    p.s.store_slots(at, &slots);
}

/// Item and count of slot `i` of the container at `at`.
fn slot(p: &Probe, at: P, i: usize) -> Option<(String, i32)> {
    p.s.slots(at)[i].as_ref().and_then(Stack::from_nbt).map(|s| (s.id, s.count))
}

fn holds(id: &str, count: i32) -> Option<(String, i32)> {
    Some((id.to_owned(), count))
}

/// One try of the hopper at `at`, its waiting time over.
fn hopper(p: &mut Probe, at: P) -> bool {
    if let Some(h) = p.s.bs.hoppers.get_mut(&at) {
        h.1 = 0;
    }
    p.s.hopper_try_move(at, None)
}

fn property(p: &Probe, at: P, name: &str) -> String {
    p.s.view().get_named(p.s.get(at), name).expect("block property").to_owned()
}

/// Positions of the game events of this name since the log was last emptied.
fn heard(p: &Probe, event: &str) -> Vec<[f64; 3]> {
    p.s.mobs.rec.vib.log.iter().filter(|e| e.0 == event).map(|e| e.1).collect()
}

fn center(at: P) -> [f64; 3] {
    at.map(|v| f64::from(v) + 0.5)
}

fn ticks(p: &mut Probe, n: i32) {
    for _ in 0..n {
        p.s.game_tick();
        p.s.tick += 1;
    }
}

/// A grown mob of this kind at `at`, arranged by `setup`, its random started from a fixed seed.
fn mob(p: &mut Probe, kind: Kind, at: [f64; 3], setup: impl FnOnce(&mut Mob)) -> i32 {
    let mut m = p.s.new_mob(kind, at, 0.0);
    m.rng = JRand::new(4);
    m.no_ai = true;
    setup(&mut m);
    let id = m.id;
    p.s.add_mob(m);
    id
}

fn seen(p: &Probe, id: i32) -> &Mob {
    p.s.mob_ref(id).expect("mob")
}

fn with_mob<T>(p: &mut Probe, id: i32, f: impl FnOnce(&mut crate::server::Server, &mut Mob) -> T) -> T {
    let i = p.s.mob_index(id).expect("mob");
    let mut m = p.s.mobs.list.take(i).expect("mob");
    let r = f(&mut p.s, &mut m);
    p.s.mobs.list.put(i, m);
    r
}

/// Every mob of the world gone.
fn clear(p: &mut Probe) {
    p.s.mobs.list.iter_mut().for_each(|m| m.removed = true);
}

/// The armor stand in front of the dispenser.
fn stand_in_front(p: &Probe) -> i32 {
    let from = FRONT.map(f64::from);
    let cell = rc_physics::Aabb { min: from, max: from.map(|v| v + 1.0) };
    p.s.deco_touching(&cell, false).first().expect("armor stand").0
}

fn primed_tnt(p: &Probe) -> usize {
    p.s.bs.entities.list.iter().filter(|e| matches!(e.kind, crate::blocks::entities::EntKind::Tnt(..))).count()
}

/// What a shot of the dispenser did.
struct Shot {
    /// Clicks (1000 done, 1001 refused) and smokes (2000), in order.
    events: Vec<i32>,
    /// What is left of the item in its slot.
    left: Option<Stack>,
    /// Items on the ground.
    thrown: Vec<(String, i32)>,
    /// Sounds an entity made: entity, name, category.
    sounds: Vec<(i32, String, i32)>,
    /// Sounds made at a place: name, volume.
    placed_sounds: Vec<(String, f32)>,
}

/// Smoke then click of a behaviour that worked (26.4.1).
const DONE: [i32; 2] = [2000, 1000];
/// Click then smoke of an item none of whose behaviours worked.
const REFUSED: [i32; 2] = [1001, 2000];
/// The smoke alone, of a behaviour with a sound of its own.
const OWN_SOUND: [i32; 1] = [2000];

/// The dispenser shoots `item`, alone in it.
fn shoot(p: &mut Probe, item: Stack) -> Shot {
    p.s.life.drops.clear();
    put(p, DISPENSER, &[(0, item)]);
    let _ = p.take_events();
    p.s.mobs.rec.vib.log.clear();
    let state = p.s.get(DISPENSER);
    p.s.dispense_from(state, DISPENSER);
    let (mut events, mut sounds, mut placed_sounds) = (Vec::new(), Vec::new(), Vec::new());
    for e in p.take_events() {
        match e {
            Event::LevelEvent { kind: kind @ (1000 | 1001 | 2000), .. } => events.push(kind),
            Event::Sound(s) => {
                let SoundRef::Id(id) = s.sound else { continue };
                let name = p.s.data.registry("minecraft:sound_event").expect("sounds").entries[id as usize].clone();
                match s.entity {
                    Some(entity) => sounds.push((entity, name, s.category)),
                    None => placed_sounds.push((name, s.volume)),
                }
            }
            _ => {}
        }
    }
    let left = p.s.slots(DISPENSER)[0].as_ref().and_then(Stack::from_nbt);
    let thrown = p.s.life.drops.iter().map(|d| (d.stack.id.clone(), d.stack.count)).collect();
    Shot { events, left, thrown, sounds, placed_sounds }
}

fn wear(s: &Option<Stack>) -> i64 {
    s.as_ref().and_then(|s| crate::items::component(s, "minecraft:damage")).and_then(Nbt::as_i64).unwrap_or(0)
}

// ---------- Hoppers and containers ----------

/// A double chest fills from its right half, the upper rows of its screen, whichever half the
/// hopper is over; a half left alone by a block changed in silence keeps to its own 27 slots.
/// Before: the half under the hopper first, then the block next to it whatever it was.
#[test]
fn hopper_fills_a_double_chest_from_the_top_row() {
    let mut p = world("m04-double-chest");
    let (left, right) = ([5, Y, 5], [6, Y, 5]);
    set(&mut p, left, "minecraft:chest[facing=north,type=left]");
    set(&mut p, right, "minecraft:chest[facing=north,type=right]");
    assert_eq!((property(&p, left, "type"), property(&p, right, "type")), ("left".into(), "right".into()), "setup");
    let over = |half: P| [half[0], half[1] + 1, half[2]];
    set(&mut p, over(left), "minecraft:hopper[facing=down]");
    set(&mut p, over(right), "minecraft:hopper[facing=down]");
    put(&mut p, over(left), &[(0, stack("minecraft:diamond", 1))]);
    assert!(hopper(&mut p, over(left)));
    assert_eq!(slot(&p, right, 0), holds("minecraft:diamond", 1), "the first slot of the screen");
    assert_eq!(slot(&p, left, 0), None, "the half under the hopper");
    // Out of it, the same order: the right half is emptied first.
    let under = [left[0], left[1] - 1, left[2]];
    set(&mut p, under, "minecraft:hopper[facing=down]");
    put(&mut p, left, &[(0, stack("minecraft:coal", 1))]);
    assert!(hopper(&mut p, under));
    assert_eq!(slot(&p, under, 0), holds("minecraft:diamond", 1), "taken from the right half");
    // The left half becomes a barrel without telling its neighbour.
    set(&mut p, left, "minecraft:barrel strict");
    assert_eq!(property(&p, right, "type"), "right", "setup: the half does not know");
    let full: Vec<(usize, Stack)> = (0..27).map(|i| (i, stack("minecraft:stone", 64))).collect();
    put(&mut p, right, &full);
    put(&mut p, over(right), &[(0, stack("minecraft:diamond", 1))]);
    assert!(!hopper(&mut p, over(right)), "a full half took an item");
    assert_eq!(slot(&p, left, 0), None, "the item went to the barrel next to it");
}

/// Both halves of a double chest tell their comparators that the content changed, whichever got
/// the item. Before: only the comparator behind the half that got it.
#[test]
fn comparators_behind_both_halves_see_a_hopper_transfer() {
    let mut p = world("m04-comparators");
    let (left, right) = ([5, Y, 5], [6, Y, 5]);
    set(&mut p, left, "minecraft:chest[facing=north,type=left]");
    set(&mut p, right, "minecraft:chest[facing=north,type=right]");
    let behind = [[5, Y, 6], [6, Y, 6]];
    for at in behind {
        set(&mut p, at, "minecraft:comparator[facing=north]");
    }
    ticks(&mut p, 4);
    assert!(behind.iter().all(|&at| property(&p, at, "powered") == "false"), "setup: empty chest");
    let above = [left[0], left[1] + 1, left[2]];
    set(&mut p, above, "minecraft:hopper[facing=down]");
    put(&mut p, above, &[(0, stack("minecraft:diamond", 1))]);
    assert!(hopper(&mut p, above));
    ticks(&mut p, 4);
    for at in behind {
        assert_eq!(property(&p, at, "powered"), "true", "comparator at {at:?}");
    }
}

/// A hopper puts one book in each free slot of a chiseled bookshelf, whose front shows it, and
/// nothing else; one below takes them out. Before: a bookshelf was not a container for them.
#[test]
fn hopper_fills_and_empties_a_chiseled_bookshelf() {
    let mut p = world("m04-bookshelf");
    let (below, shelf, above) = ([5, Y, 5], [5, Y + 1, 5], [5, Y + 2, 5]);
    set(&mut p, shelf, "minecraft:chiseled_bookshelf[facing=north]");
    set(&mut p, above, "minecraft:hopper[facing=down]");
    let occupied = |p: &Probe| -> Vec<usize> {
        (0..6).filter(|i| property(p, shelf, &format!("slot_{i}_occupied")) == "true").collect()
    };
    put(&mut p, above, &[(0, stack("minecraft:stone", 1)), (1, stack("minecraft:book", 3))]);
    assert!(hopper(&mut p, above) && hopper(&mut p, above), "books refused");
    assert_eq!((slot(&p, shelf, 0), slot(&p, shelf, 1)), (holds("minecraft:book", 1), holds("minecraft:book", 1)));
    assert_eq!(occupied(&p), [0, 1], "books shown");
    assert_eq!(slot(&p, above, 0), holds("minecraft:stone", 1), "the stone stays in the hopper");
    set(&mut p, below, "minecraft:hopper[facing=down]");
    assert!(hopper(&mut p, below), "no book taken from below");
    assert_eq!((slot(&p, below, 0), occupied(&p)), (holds("minecraft:book", 1), vec![1]), "first book out");
    // Full: the seventh book waits.
    let books: Vec<(usize, Stack)> = (0..6).map(|i| (i, stack("minecraft:book", 1))).collect();
    put(&mut p, shelf, &books);
    assert!(!hopper(&mut p, above), "a full bookshelf took a book");
}

/// A dropper puts its item on the shelf in front, which gives off its activation. Before: the item
/// fell on the ground.
#[test]
fn dropper_puts_an_item_on_a_shelf() {
    let mut p = world("m04-shelf");
    set(&mut p, DISPENSER, "minecraft:dropper[facing=east]");
    set(&mut p, FRONT, "minecraft:oak_shelf[facing=west]");
    let shot = shoot(&mut p, stack("minecraft:stone", 2));
    assert_eq!((slot(&p, FRONT, 0), slot(&p, FRONT, 1)), (holds("minecraft:stone", 1), None));
    assert_eq!((shot.left.map(|s| s.count), shot.thrown.len()), (Some(1), 0), "one item moved, none on the ground");
    assert_eq!(heard(&p, "minecraft:block_activate"), [center(FRONT)]);
}

/// A dispenser or a dropper still sealed by its loot table draws its loot when it is triggered.
/// Before: it clicked empty.
#[test]
fn sealed_dispenser_draws_its_loot_when_triggered() {
    let mut p = world("m04-sealed");
    for block in ["dispenser", "dropper"] {
        let table = "{LootTable:\"minecraft:chests/jungle_temple_dispenser\",LootTableSeed:1L}";
        set(&mut p, DISPENSER, &format!("minecraft:{block}[facing=east]{table}"));
        p.s.life.drops.clear();
        let _ = p.take_events();
        let state = p.s.get(DISPENSER);
        p.s.dispense_from(state, DISPENSER);
        let refused = p.take_events().iter().any(|e| matches!(e, Event::LevelEvent { kind: 1001, .. }));
        assert!(!refused, "{block}: fired empty");
        let be = p.s.be_get(DISPENSER).expect("block entity");
        assert!(be.get("LootTable").is_none(), "{block}: still sealed");
        assert!(p.s.slots(DISPENSER).iter().any(Option::is_some), "{block}: no loot");
        set(&mut p, DISPENSER, "minecraft:air");
    }
}

// ---------- Dispenser rules ----------

fn carts(p: &Probe) -> Vec<&Cart> {
    p.s.carts.list.iter().flatten().filter(|c| !c.removed).map(|c| &**c).collect()
}

/// A minecart is put on the rail in front, higher on a slope, or on the rail a block lower over
/// air; without a rail it is thrown like any other item. Its
/// entity data counts when it is of its type, a command block minecart's never does without an
/// operator. Before: always thrown.
#[test]
fn dispenser_places_minecarts() {
    let mut p = dispenser_world("m04-carts");
    let near = |a: [f64; 3], b: [f64; 3]| (0..3).all(|k| (a[k] - b[k]).abs() < 1.0e-9);
    let all = [
        ("minecart", CKind::Rideable),
        ("chest_minecart", CKind::Chest),
        ("furnace_minecart", CKind::Furnace),
        ("tnt_minecart", CKind::Tnt),
        ("hopper_minecart", CKind::Hopper),
        ("command_block_minecart", CKind::Command),
    ];
    set(&mut p, FRONT, "minecraft:rail[shape=east_west]");
    for (item, kind) in all {
        p.s.carts.list.clear();
        let shot = shoot(&mut p, stack(&format!("minecraft:{item}"), 1));
        let placed = carts(&p);
        assert_eq!((shot.events, shot.thrown.len(), shot.left), (DONE.to_vec(), 0, None), "{item}");
        assert_eq!((placed.len(), placed[0].kind, placed[0].yaw), (1, kind, 0.0), "{item}");
        assert!(near(placed[0].pos, [6.625, G + 0.1, 5.5]), "{item}: {:?}", placed[0].pos);
        assert!(heard(&p, "minecraft:entity_place").is_empty(), "{item}: a dispenser places it in silence");
    }
    // The items' own data.
    let given = |p: &Probe, text: &str| p.s.item_input(text, 1).expect("item");
    for (text, kept) in [
        ("minecraft:chest_minecart[entity_data={id:\"minecraft:chest_minecart\",Invulnerable:1b}]", true),
        // An id written without its namespace names the same type.
        ("minecraft:chest_minecart[entity_data={id:\"chest_minecart\",Invulnerable:1b}]", true),
        // The data names the minecart that is placed, whatever the item (since 26.4.1).
        ("minecraft:chest_minecart[entity_data={id:\"minecraft:minecart\",Invulnerable:1b}]", true),
        (
            "minecraft:command_block_minecart[entity_data={id:\"minecraft:command_block_minecart\",Invulnerable:1b}]",
            false,
        ),
    ] {
        p.s.carts.list.clear();
        let item = given(&p, text);
        shoot(&mut p, item);
        assert_eq!(carts(&p)[0].invulnerable, kept, "{text}");
        assert_eq!(carts(&p)[0].kind == CKind::Rideable, text.contains("id:\"minecraft:minecart"), "{text}");
    }
    // On a slope, then over air with the rail below (the dispenser one block higher).
    p.s.carts.list.clear();
    set(&mut p, FRONT, "minecraft:rail[shape=ascending_east] strict");
    shoot(&mut p, stack("minecraft:minecart", 1));
    assert!(near(carts(&p)[0].pos, [6.625, G + 0.6, 5.5]), "slope: {:?}", carts(&p)[0].pos);
    p.s.carts.list.clear();
    let below = [6, Y - 1, 5];
    set(&mut p, FRONT, "minecraft:air");
    set(&mut p, [6, Y - 2, 5], "minecraft:stone");
    set(&mut p, below, "minecraft:rail[shape=east_west]");
    shoot(&mut p, stack("minecraft:minecart", 1));
    assert!(near(carts(&p)[0].pos, [6.625, G - 0.9, 5.5]), "rail below: {:?}", carts(&p)[0].pos);
    // No rail.
    p.s.carts.list.clear();
    set(&mut p, below, "minecraft:stone");
    let shot = shoot(&mut p, stack("minecraft:minecart", 2));
    assert!(carts(&p).is_empty(), "a minecart without a rail");
    assert_eq!(shot.thrown, [("minecraft:minecart".to_owned(), 1)]);
    assert_eq!((shot.events, shot.left.map(|s| s.count)), (DONE.to_vec(), Some(1)), "one click, one smoke");
}

/// An armor stand is put up in front, facing the way the dispenser does, with the sound of its
/// placement and its item's name.
#[test]
fn dispenser_places_an_armor_stand() {
    let mut p = dispenser_world("m04-stand");
    let item = p.s.item_input("minecraft:armor_stand[custom_name=\"Guard\"]", 2).expect("item");
    let shot = shoot(&mut p, item);
    assert_eq!((shot.events, shot.thrown.len(), shot.left.map(|s| s.count)), (DONE.to_vec(), 0, Some(1)));
    assert_eq!(shot.placed_sounds, [("minecraft:entity.armor_stand.place".to_owned(), 0.75)]);
    let e = p.s.deco_nbt(stand_in_front(&p)).expect("armor stand");
    assert_eq!(e.get("id").and_then(Nbt::as_str), Some("minecraft:armor_stand"));
    assert_eq!(crate::nbtio::f64s::<3>(e.get("Pos")), Some(IN_FRONT));
    assert_eq!(e.get("Rotation"), Some(&Nbt::List(vec![Nbt::Float(270.0), Nbt::Float(0.0)])), "facing east");
    assert!(e.get("CustomName").is_some(), "name of the item");
    assert!(heard(&p, "minecraft:entity_place").is_empty());
}

/// Entity data that names its type without the namespace counts like the full name: for the armor
/// stand and the mob of an egg a dispenser places, and in what the client is told of the item.
/// Before: a stand without its data, no mob, an item the client got without the component.
#[test]
fn entity_data_may_leave_out_the_namespace() {
    let mut p = dispenser_world("m04-short-id");
    let item = p.s.item_input("minecraft:armor_stand[entity_data={id:\"armor_stand\",ShowArms:1b}]", 1).expect("item");
    shoot(&mut p, item);
    let stand = p.s.deco_nbt(stand_in_front(&p)).expect("armor stand");
    assert_eq!(stand.get("ShowArms").and_then(Nbt::as_i64), Some(1), "data of the stand");
    assert_eq!(stand.get("id").and_then(Nbt::as_str), Some("minecraft:armor_stand"));
    let egg = |p: &Probe, id: &str| {
        let text = format!("minecraft:pig_spawn_egg[entity_data={{id:\"{id}\",Invulnerable:1b}}]");
        p.s.item_input(&text, 1).expect("egg")
    };
    let short = egg(&p, "cow");
    let shot = shoot(&mut p, short.clone());
    assert_eq!((shot.events, shot.left), (DONE.to_vec(), None));
    assert!(p.s.mobs.list.iter().any(|m| m.kind == Kind::Cow && m.invulnerable), "no cow with its data");
    let full = egg(&p, "minecraft:cow");
    assert!(p.s.net(Some(&short)).is_some());
    assert_eq!(p.s.net(Some(&short)), p.s.net(Some(&full)), "told to the client");
}

/// A chest goes on the tamed donkey in front, with the donkey's sound, not on a wild one.
#[test]
fn dispenser_puts_a_chest_on_a_tamed_donkey() {
    let mut p = dispenser_world("m04-donkey");
    let donkey = mob(&mut p, Kind::Donkey, IN_FRONT, |_| {});
    let shot = shoot(&mut p, stack("minecraft:chest", 1));
    assert_eq!((shot.events, shot.thrown.len()), (DONE.to_vec(), 1), "wild donkey: thrown");
    with_mob(&mut p, donkey, |_, m| m.mount.set_flag(FLAG_TAME, true));
    let shot = shoot(&mut p, stack("minecraft:chest", 2));
    assert_eq!((shot.events, shot.thrown.len(), shot.left.map(|s| s.count)), (DONE.to_vec(), 0, Some(1)));
    assert_eq!(shot.placed_sounds, [("minecraft:entity.donkey.chest".to_owned(), 1.0)]);
    assert!(seen(&p, donkey).mount.chest, "no chest on the donkey");
    assert_eq!(seen(&p, donkey).mount.inventory.len(), 15, "its slots");
    assert_eq!(shoot(&mut p, stack("minecraft:chest", 1)).thrown.len(), 1, "a second chest is thrown");
}

/// A brush takes a scute from the adult armadillo in front and wears by 16; it stays, unworn, when
/// there is none, and the next one that brushes clicks again (26.3 kept the click of the failure).
#[test]
fn dispenser_brushes_an_armadillo() {
    let mut p = dispenser_world("m04-brush");
    mob(&mut p, Kind::Armadillo, IN_FRONT, |m| m.age = -1000);
    let armadillo = mob(&mut p, Kind::Armadillo, IN_FRONT, |_| {});
    let shot = shoot(&mut p, stack("minecraft:brush", 1));
    assert_eq!((shot.events, shot.thrown), (DONE.to_vec(), vec![("minecraft:armadillo_scute".to_owned(), 1)]));
    assert_eq!(wear(&shot.left), 16);
    assert_eq!(heard(&p, "minecraft:entity_interact"), [seen(&p, armadillo).pos()]);
    clear(&mut p);
    let shot = shoot(&mut p, stack("minecraft:brush", 1));
    assert_eq!((shot.events, shot.thrown.len(), wear(&shot.left)), (REFUSED.to_vec(), 0, 0), "nobody to brush");
    mob(&mut p, Kind::Armadillo, IN_FRONT, |m| m.health = 0.0);
    let shot = shoot(&mut p, stack("minecraft:brush", 1));
    assert_eq!((shot.events, shot.thrown.len(), wear(&shot.left)), (REFUSED.to_vec(), 0, 0), "a dying one");
    mob(&mut p, Kind::Armadillo, IN_FRONT, |_| {});
    let shot = shoot(&mut p, stack("minecraft:brush", 1));
    assert_eq!((shot.events, shot.thrown.len()), (DONE.to_vec(), 1), "brushed");
}

/// A block a sulfur cube swallows goes into the one in front, TNT included, and flint and steel
/// lights the one that holds TNT. The same item again is thrown, or primed for TNT. Before: the
/// block thrown, the TNT primed next to the cube, fire under it.
#[test]
fn dispenser_feeds_and_lights_a_sulfur_cube() {
    let mut p = dispenser_world("m04-cube");
    let cube = mob(&mut p, Kind::SulfurCube, IN_FRONT, |_| {});
    let body = |p: &Probe| seen(p, cube).equipment[BODY].as_ref().map(|s| (s.id.clone(), s.count));
    let shot = shoot(&mut p, stack("minecraft:magma_block", 2));
    assert_eq!((shot.events, shot.thrown.len(), shot.left.map(|s| s.count)), (DONE.to_vec(), 0, Some(1)));
    assert_eq!(body(&p), holds("minecraft:magma_block", 1), "swallowed");
    assert_eq!(seen(&p, cube).drop_chance[BODY], 2.0, "always given back");
    let shot = shoot(&mut p, stack("minecraft:magma_block", 1));
    assert_eq!((shot.events, shot.thrown), (DONE.to_vec(), vec![("minecraft:magma_block".to_owned(), 1)]), "the same");
    // TNT takes its place: the old block falls, nothing is primed.
    let shot = shoot(&mut p, stack("minecraft:tnt", 1));
    assert_eq!((shot.events, shot.left), (DONE.to_vec(), None));
    assert_eq!(shot.thrown, [("minecraft:magma_block".to_owned(), 1)], "given back");
    assert_eq!((body(&p), primed_tnt(&p)), (holds("minecraft:tnt", 1), 0));
    ticks(&mut p, 1);
    let shot = shoot(&mut p, stack("minecraft:flint_and_steel", 1));
    assert_eq!((shot.events, wear(&shot.left)), (OWN_SOUND.to_vec(), 1));
    let lit = [("minecraft:entity.tnt.primed".to_owned(), 0.4), ("minecraft:item.flintandsteel.use".to_owned(), 1.0)];
    assert_eq!(shot.placed_sounds, lit);
    assert!(seen(&p, cube).is_primed(), "cube not lit");
    assert!(p.s.view().is_air(p.s.get(FRONT)), "fire under the cube");
    // TNT again is refused by the cube: primed in front, as without it.
    let shot = shoot(&mut p, stack("minecraft:tnt", 1));
    assert_eq!((shot.events, primed_tnt(&p)), (DONE.to_vec(), 1), "primed");
    // The rule off keeps the TNT.
    run(&mut p, "gamerule minecraft:tnt_explodes false");
    let shot = shoot(&mut p, stack("minecraft:tnt", 1));
    assert_eq!((shot.events, shot.left.map(|s| s.count)), (REFUSED.to_vec(), Some(1)));
    clear(&mut p);
    // A cube the rule keeps from lighting: the fire goes under it.
    let cube = mob(&mut p, Kind::SulfurCube, IN_FRONT, |m| m.equipment[BODY] = Some(stack("minecraft:tnt", 1)));
    ticks(&mut p, 1);
    let shot = shoot(&mut p, stack("minecraft:flint_and_steel", 1));
    assert_eq!((shot.events, wear(&shot.left)), (OWN_SOUND.to_vec(), 1), "fire lit");
    assert_eq!(p.s.state_name(p.s.get(FRONT)), "minecraft:fire");
    assert!(!seen(&p, cube).is_primed(), "lit against the rule");
    run(&mut p, "gamerule minecraft:tnt_explodes true");
    clear(&mut p);
    mob(&mut p, Kind::SulfurCube, IN_FRONT, |_| {});
    let shot = shoot(&mut p, stack("minecraft:tnt", 1));
    assert_eq!((shot.events, shot.left), (DONE.to_vec(), None), "swallowed");
}

/// Equipment goes to the animal that wears it and to the armor stand in front; a hand without arms
/// and a slot already filled take nothing. Before: only the player was dressed.
#[test]
fn dispenser_saddles_a_pig_and_arms_a_stand() {
    let mut p = dispenser_world("m04-equip");
    let pig = mob(&mut p, Kind::Pig, IN_FRONT, |_| {});
    let shot = shoot(&mut p, stack("minecraft:saddle", 1));
    assert_eq!((shot.events, shot.thrown.len(), shot.left), (DONE.to_vec(), 0, None));
    let m = seen(&p, pig);
    assert_eq!(m.equipment[SADDLE].as_ref().map(|s| s.id.as_str()), Some("minecraft:saddle"));
    assert_eq!((m.drop_chance[SADDLE], m.persistent), (2.0, true), "dropped at its death, never despawns");
    assert_eq!(shoot(&mut p, stack("minecraft:saddle", 1)).thrown.len(), 1, "already saddled");
    clear(&mut p);
    // Horse armor: a tamed horse only.
    let horse = mob(&mut p, Kind::Horse, IN_FRONT, |_| {});
    assert_eq!(shoot(&mut p, stack("minecraft:iron_horse_armor", 1)).thrown.len(), 1, "wild horse");
    with_mob(&mut p, horse, |_, m| m.mount.set_flag(FLAG_TAME, true));
    assert_eq!(shoot(&mut p, stack("minecraft:iron_horse_armor", 1)).thrown.len(), 0, "tamed horse");
    assert!(seen(&p, horse).equipment[BODY].is_some());
    clear(&mut p);
    let wolf = mob(&mut p, Kind::Wolf, IN_FRONT, |_| {});
    run(&mut p, "data merge entity @e[type=wolf,limit=1] {Owner:[I;1,2,3,4]}");
    assert_eq!(shoot(&mut p, stack("minecraft:wolf_armor", 1)).thrown.len(), 1, "wolf armor goes by hand only");
    assert!(seen(&p, wolf).equipment[BODY].is_none());
    clear(&mut p);
    // Armor stand.
    run(&mut p, "summon minecraft:armor_stand 6.5 -60 5.5");
    let stand = stand_in_front(&p);
    let worn = |p: &Probe, slot: &str| {
        let e = p.s.deco_nbt(stand).expect("armor stand");
        e.get("equipment").and_then(|worn| worn.get(slot)).and_then(Stack::from_nbt).map(|s| s.id)
    };
    let shot = shoot(&mut p, stack("minecraft:iron_chestplate", 1));
    assert_eq!((shot.events, shot.thrown.len()), (DONE.to_vec(), 0));
    assert_eq!(worn(&p, "chest").as_deref(), Some("minecraft:iron_chestplate"));
    assert_eq!(shoot(&mut p, stack("minecraft:iron_chestplate", 1)).thrown.len(), 1, "slot already filled");
    assert_eq!(shoot(&mut p, stack("minecraft:shield", 1)).thrown.len(), 1, "no arms, no shield");
    run(&mut p, "data merge entity @e[type=armor_stand,limit=1] {ShowArms:1b}");
    assert_eq!(shoot(&mut p, stack("minecraft:shield", 1)).thrown.len(), 0, "arms");
    assert_eq!(worn(&p, "offhand").as_deref(), Some("minecraft:shield"));
}

/// Armor goes to a mob only when it picks items up; to the players in front, the guests of the
/// local network included. Before: never to a mob nor to a guest.
#[test]
fn dispenser_armor_needs_a_mob_that_picks_up() {
    let mut p = dispenser_world("m04-armor");
    let zombie = mob(&mut p, Kind::Zombie, IN_FRONT, |m| m.can_pickup = false);
    assert_eq!(shoot(&mut p, stack("minecraft:iron_helmet", 1)).thrown.len(), 1, "a zombie that picks nothing up");
    with_mob(&mut p, zombie, |_, m| m.can_pickup = true);
    let shot = shoot(&mut p, stack("minecraft:iron_helmet", 1));
    assert_eq!((shot.events, shot.thrown.len()), (DONE.to_vec(), 0));
    assert_eq!(seen(&p, zombie).equipment[5].as_ref().map(|s| s.id.as_str()), Some("minecraft:iron_helmet"));
    clear(&mut p);
    let _net = crate::mobs::tests_spawn_paths::add_guest_with_packets(&mut p.s, "Guest", IN_FRONT);
    let shot = shoot(&mut p, stack("minecraft:iron_helmet", 1));
    assert_eq!((shot.events, shot.thrown.len()), (DONE.to_vec(), 0), "guest");
    let guest = p.s.lan.as_ref().and_then(|l| l.guests[0].ctx.as_deref()).expect("guest");
    assert_eq!(guest.slots[5].as_ref().map(|s| s.id.as_str()), Some("minecraft:iron_helmet"));
    assert!(p.s.slots[5].is_none(), "the host was dressed");
}

/// Shears shear every mob that can be, with their sound among the blocks' (a sulfur cube keeps its
/// own voice), one point of wear and the event at the cell. Before: the sheep only.
#[test]
fn dispenser_shears_every_shearable_mob() {
    let mut p = dispenser_world("m04-shears");
    let block = |id: &str| Some(stack(id, 1));
    type Setup = Box<dyn Fn(&mut Mob)>;
    let nothing = || -> Setup { Box::new(|_| {}) };
    let cases: [(Kind, Setup, &str, i32, &str); 6] = [
        (Kind::Sheep, nothing(), "wool", 4, "sheep.shear"),
        (Kind::Mooshroom, nothing(), "mushroom", 4, "mooshroom.shear"),
        (Kind::SnowGolem, nothing(), "carved_pumpkin", 4, "snow_golem.shear"),
        (Kind::Bogged, nothing(), "mushroom", 4, "bogged.shear"),
        (
            Kind::CopperGolem,
            Box::new(move |m| m.equipment[7] = block("minecraft:poppy")),
            "poppy",
            4,
            "copper_golem.shear",
        ),
        (
            Kind::SulfurCube,
            Box::new(move |m| m.equipment[BODY] = block("minecraft:tnt")),
            "tnt",
            0,
            "sulfur_cube.eject",
        ),
    ];
    for (kind, setup, loot, category, sound) in cases {
        let id = mob(&mut p, kind, IN_FRONT, |m| setup(m));
        let shot = shoot(&mut p, stack("minecraft:shears", 1));
        assert_eq!((shot.events, wear(&shot.left)), (DONE.to_vec(), 1), "{kind:?}");
        assert!(
            !shot.thrown.is_empty() && shot.thrown.iter().all(|(i, _)| i.ends_with(loot)),
            "{kind:?}: {:?}",
            shot.thrown
        );
        assert_eq!(heard(&p, "minecraft:shear"), [center(FRONT)], "{kind:?}");
        if category != 0 {
            let name = format!("minecraft:entity.{sound}");
            assert!(shot.sounds.contains(&(id, name, category)), "{kind:?}: {:?}", shot.sounds);
        }
        if kind == Kind::Mooshroom {
            assert!(p.s.mobs.list.iter().any(|m| m.kind == Kind::Cow && !m.removed), "no cow left");
        } else {
            let again = shoot(&mut p, stack("minecraft:shears", 1));
            assert_eq!((again.events, wear(&again.left)), (REFUSED.to_vec(), 0), "{kind:?}: sheared twice");
        }
        clear(&mut p);
    }
    // Neither a baby, nor an antenna that holds nothing to shear.
    mob(&mut p, Kind::Mooshroom, IN_FRONT, |m| m.age = -1000);
    mob(&mut p, Kind::CopperGolem, IN_FRONT, |m| m.equipment[7] = Some(stack("minecraft:stone", 1)));
    assert_eq!(shoot(&mut p, stack("minecraft:shears", 1)).events, REFUSED);
}

// ---------- What the players see and hear ----------

/// Equipment of entity `id` told to the client: slot and whether it holds something.
fn shown(p: &Probe, id: i32) -> Vec<(u8, bool)> {
    let events = p.take_events();
    let told = events.iter().filter_map(|e| match e {
        Event::Entity(EntityEvent::Equipment { id: i, slots }) if *i == id => Some(slots),
        _ => None,
    });
    told.flatten().map(|(slot, item)| (*slot, item.is_some())).collect()
}

/// What a mob wears or holds is shown to the players already around it when it changes, once,
/// whatever changed it: the game itself, a command. Before: the main hand alone, the other slots
/// only at some of their changes.
#[test]
fn copper_golem_shows_its_flower() {
    let mut p = world("m04-shown");
    p.s.view = 8;
    p.s.sent.insert((0, 0)); // the chunk shown to the player
    let golem = mob(&mut p, Kind::CopperGolem, [3.5, G, 3.5], |_| {});
    let zombie = mob(&mut p, Kind::Zombie, [4.5, G, 0.5], |_| {});
    ticks(&mut p, 2);
    assert!(seen(&p, golem).track.paired() && seen(&p, zombie).track.paired(), "setup: seen by the player");
    let _ = p.take_events();
    with_mob(&mut p, golem, |s, m| s.mob_set_item_slot(m, 7, Some(stack("minecraft:poppy", 1))));
    ticks(&mut p, 1);
    assert_eq!(shown(&p, golem), [(7, true)], "flower on its antenna");
    ticks(&mut p, 2);
    assert_eq!(shown(&p, golem), [], "told once");
    p.s.slots[36] = Some(stack("minecraft:shears", 1));
    assert!(p.s.player_interact(golem, 0));
    ticks(&mut p, 1);
    assert_eq!(shown(&p, golem), [(7, false)], "flower sheared");
    run(&mut p, "item replace entity @e[type=zombie,limit=1] armor.head with minecraft:iron_helmet");
    ticks(&mut p, 1);
    assert_eq!(shown(&p, zombie), [(5, true)], "given by a command");
    with_mob(&mut p, zombie, |_, m| m.equipment[0] = Some(stack("minecraft:stone", 1)));
    ticks(&mut p, 1);
    assert_eq!(shown(&p, zombie), [(0, true)], "main hand, once too");
}

/// A sulfur cube sheared by hand gives off the shearing event, and the criterion of a sheared
/// equipment sees the item it held. Before: neither.
#[test]
fn shearing_a_sulfur_cube_by_hand_is_heard_and_counts() {
    let mut p = world("m04-cube-hand");
    let criterion = serde_json::json!({
        "trigger": "minecraft:player_sheared_equipment",
        "conditions": { "item": { "items": "minecraft:tnt" } }
    });
    let raw =
        [("test:sheared".to_owned(), serde_json::json!({ "criteria": { "c": criterion } }))].into_iter().collect();
    p.s.prog.reload(std::sync::Arc::new(crate::progress::Tree::build(raw)));
    let cube = mob(&mut p, Kind::SulfurCube, [0.5, G, 2.5], |m| m.equipment[BODY] = Some(stack("minecraft:tnt", 1)));
    p.s.slots[36] = Some(stack("minecraft:shears", 1));
    p.s.mobs.rec.vib.log.clear();
    assert!(p.s.player_interact(cube, 0));
    assert!(seen(&p, cube).equipment[BODY].is_none(), "not sheared");
    let sheared = p.s.mobs.rec.vib.log.iter().find(|e| e.0 == "minecraft:shear").expect("no shearing event");
    assert_eq!(sheared.2, Some(Src::Living(Ent::Player)), "author of the event");
    assert_eq!(wear(&p.s.slots[36]), 1);
    let done = p.s.prog.tree.index.get("test:sheared").is_some_and(|&i| p.s.prog.done(i));
    assert!(done, "criterion not met");
}

/// A mounted player pushes a full sulfur cube with its mount, from where the mount stands and about
/// half as hard as on foot; carried by a minecart, at the minecart's speed. Before: with its own
/// box, too high above the mount to touch it.
#[test]
fn mounted_player_pushes_a_cube_softly() {
    let mut p = world("m04-push");
    let player = p.s.player_id;
    let horse = mob(&mut p, Kind::Horse, [5.5, G, 5.5], |m| {
        m.equipment[SADDLE] = Some(stack("minecraft:saddle", 1));
        m.mount.passengers = [Passenger::Player(player)].into_iter().collect();
        m.on_ground = true;
    });
    p.s.pos = [5.5, G + 1.0, 5.5];
    p.s.mobs.mounts.riding.vehicle = Some(horse);
    p.s.mobs.mounts.riding.last_good = [5.5, G, 5.5];
    p.s.move_vehicle([5.7, G, 5.5], 0.0, 0.0, true);
    let full = |m: &mut Mob| {
        m.equipment[BODY] = Some(stack("minecraft:stone", 1));
        m.on_ground = true;
    };
    let cube = mob(&mut p, Kind::SulfurCube, [6.95, G, 5.5], full);
    p.s.cubes_player_touch();
    let pushed = seen(&p, cube).vel;
    let expected = 0.2 * 2.0 * f64::from(0.16f32);
    assert!((pushed[0] - expected).abs() < 1.0e-6, "pushed at {pushed:?}, expected {expected}");
    // In a minecart it does not steer.
    clear(&mut p);
    p.s.mobs.mounts.riding.vehicle = None;
    let mut cart = Cart::new(CKind::Rideable, 900_000, [9.5, G, 9.5]);
    cart.known_speed = [0.3, 0.0, 0.0];
    cart.passengers = [Passenger::Player(player)].into_iter().collect();
    p.s.cart_add(cart);
    p.s.pcart.vehicle = Some(900_000);
    p.s.pos = [9.5, G + 0.1, 9.5];
    let cube = mob(&mut p, Kind::SulfurCube, [10.7, G, 9.5], full);
    p.s.cubes_player_touch();
    let pushed = seen(&p, cube).vel;
    let expected = 0.3 * 2.0 * f64::from(0.16f32);
    assert!((pushed[0] - expected).abs() < 1.0e-6, "minecart: pushed at {pushed:?}, expected {expected}");
}

/// On foot, the push follows the movement received from the client: a teleport is not a run-up.
/// Before: the change of position, a teleport pushing as hard as can be.
#[test]
fn a_teleported_player_does_not_push_a_cube() {
    let mut p = world("m04-push-foot");
    p.s.pos = [50.5, G, 50.5];
    p.s.proj_player.known_move = [0.0; 3];
    p.s.cubes_player_touch();
    p.s.pos = [5.5, G, 5.5];
    let cube = mob(&mut p, Kind::SulfurCube, [6.6, G, 5.5], |m| m.equipment[BODY] = Some(stack("minecraft:stone", 1)));
    p.s.cubes_player_touch();
    assert_eq!(seen(&p, cube).vel, [0.0; 3], "pushed by a teleport");
    p.s.proj_player.known_move = [0.2, 0.0, 0.0];
    p.s.cubes_player_touch();
    let expected = 0.2 * 2.0 * f64::from(0.3f32);
    let pushed = seen(&p, cube).vel;
    assert!((pushed[0] - expected).abs() < 1.0e-6, "pushed at {pushed:?}, expected {expected}");
}

/// The block a full cube takes in place of another counts at once: TNT for magma can be lit in the
/// same tick. Before: at the cube's next tick.
#[test]
fn a_cube_that_changes_its_block_can_be_lit_at_once() {
    let mut p = dispenser_world("m04-cube-swap");
    let cube = mob(&mut p, Kind::SulfurCube, IN_FRONT, |_| {});
    shoot(&mut p, stack("minecraft:magma_block", 1));
    ticks(&mut p, 1);
    shoot(&mut p, stack("minecraft:tnt", 1));
    let shot = shoot(&mut p, stack("minecraft:flint_and_steel", 1));
    assert_eq!((shot.events, wear(&shot.left)), (OWN_SOUND.to_vec(), 1));
    let lit = [("minecraft:entity.tnt.primed".to_owned(), 0.4), ("minecraft:item.flintandsteel.use".to_owned(), 1.0)];
    assert_eq!(shot.placed_sounds, lit);
    assert!(seen(&p, cube).is_primed(), "cube not lit");
}

/// The shears are the tool of the loot tables they draw, whoever shears; so is the brush for an
/// armadillo. Before: no tool but for the mooshroom, then none for a player's click.
#[test]
fn loot_sees_the_shears_and_the_brush() {
    let mut p = dispenser_world("m04-tool");
    let cases = [
        (Kind::Sheep, "shearing/sheep", "minecraft:shears"),
        (Kind::SnowGolem, "shearing/snow_golem", "minecraft:shears"),
        (Kind::Bogged, "shearing/bogged", "minecraft:shears"),
        (Kind::Armadillo, "brush/armadillo", "minecraft:brush"),
    ];
    let mut missed = Vec::new();
    for (kind, table, tool) in cases {
        let drawn = serde_json::json!({ "pools": [{
            "rolls": 1,
            "entries": [{ "type": "minecraft:item", "name": "minecraft:diamond" }],
            "condition": { "type": "minecraft:match_tool", "predicate": { "items": tool } }
        }] });
        p.s.life.pack.insert_test_file(&format!("loot_table/{table}"), &drawn.to_string());
        let diamond = [("minecraft:diamond".to_owned(), 1)];
        mob(&mut p, kind, IN_FRONT, |_| {});
        if shoot(&mut p, stack(tool, 1)).thrown != diamond {
            missed.push((table, "dispenser"));
        }
        clear(&mut p);
        let id = mob(&mut p, kind, [0.5, G, 2.5], |_| {});
        p.s.life.drops.clear();
        p.s.slots[36] = Some(stack(tool, 1));
        assert!(p.s.player_interact(id, 0), "{kind:?}");
        let fallen: Vec<_> = p.s.life.drops.iter().map(|d| (d.stack.id.clone(), d.stack.count)).collect();
        if fallen != diamond {
            missed.push((table, "player"));
        }
        clear(&mut p);
    }
    assert_eq!(missed, [], "tables that did not see the tool");
}

/// The other wearers of the dispenser rule: a villager's helmet, a happy ghast's harness, a
/// nautilus' saddle and armor, a mannequin. Before: thrown.
#[test]
fn dispenser_dresses_the_other_wearers() {
    let mut p = dispenser_world("m04-wearers");
    let cases = [
        (Kind::Villager, "minecraft:iron_helmet", 5),
        (Kind::HappyGhast, "minecraft:white_harness", BODY),
        (Kind::Nautilus, "minecraft:saddle", SADDLE),
        (Kind::Nautilus, "minecraft:iron_nautilus_armor", BODY),
    ];
    for (kind, item, slot) in cases {
        let id = mob(&mut p, kind, IN_FRONT, |m| m.mount.set_flag(FLAG_TAME, true));
        let shot = shoot(&mut p, stack(item, 1));
        assert_eq!((shot.events, shot.thrown.len()), (DONE.to_vec(), 0), "{kind:?}, {item}");
        assert_eq!(seen(&p, id).equipment[slot].as_ref().map(|s| s.id.as_str()), Some(item), "{kind:?}");
        clear(&mut p);
    }
    run(&mut p, "summon minecraft:mannequin 6.5 -60 5.5");
    let id = stand_in_front(&p);
    let shot = shoot(&mut p, stack("minecraft:iron_helmet", 1));
    assert_eq!((shot.events, shot.thrown.len()), (DONE.to_vec(), 0), "mannequin");
    let e = p.s.deco_nbt(id).expect("mannequin");
    let head = e.get("equipment").and_then(|worn| worn.get("head")).and_then(Stack::from_nbt);
    assert_eq!(head.map(|s| s.id).as_deref(), Some("minecraft:iron_helmet"));
}

/// What a dispenser puts on an armor stand is shown to the players around it.
#[test]
fn a_stand_dressed_by_a_dispenser_is_shown() {
    let mut p = dispenser_world("m04-stand-shown");
    p.s.view = 8;
    p.s.sent.insert((0, 0));
    run(&mut p, "summon minecraft:armor_stand 6.5 -60 5.5");
    ticks(&mut p, 2);
    let stand = stand_in_front(&p);
    put(&mut p, DISPENSER, &[(0, stack("minecraft:iron_chestplate", 1))]);
    let _ = p.take_events();
    let state = p.s.get(DISPENSER);
    p.s.dispense_from(state, DISPENSER);
    ticks(&mut p, 1);
    assert_eq!(shown(&p, stand), [(4, true)], "chestplate");
}

/// A hopper still sealed by its loot table draws its loot when it moves items. Before: it moved
/// nothing.
#[test]
fn sealed_hopper_draws_its_loot() {
    let mut p = world("m04-sealed-hopper");
    let (chest, above) = ([5, Y, 5], [5, Y + 1, 5]);
    set(&mut p, chest, "minecraft:chest");
    set(&mut p, above, "minecraft:hopper[facing=down]{LootTable:\"minecraft:chests/simple_dungeon\",LootTableSeed:1L}");
    assert!(hopper(&mut p, above), "nothing moved");
    let be = p.s.be_get(above).expect("block entity");
    assert!(be.get("LootTable").is_none(), "still sealed");
    assert!(p.s.slots(chest).iter().any(Option::is_some), "nothing in the chest");
}
