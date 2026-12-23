//! Right click foreseen by the client: the arm, the hand, the inventory and the stacks it uses at
//! once. What a block answers and what an item does to it are tested with the server's rules
//! (`rc_sim`, same mission).

use rc_proto_v777::item::ItemStack;

use crate::entities::{Entities, Entity};
use crate::interact::click_blocks::{HeldStack, dragon_part_in, frame_signal, lodestone_bytes, transformers};
use crate::interact::riptide::TridentUse;
use crate::interact::{hand_dips, swing_ticks};
use crate::inventory::PlayerInventory;
use crate::item_use::UseIds;
use crate::stack::ComponentIds;

fn stack(item: i32, count: i32) -> ItemStack {
    ItemStack { item, count, added: Vec::new(), removed: Vec::new() }
}

/// A swing of six ticks shows its whole course, the arm one tick at the end of it, then rests;
/// it may start again once past its first half, or before its first tick.
#[test]
fn an_arm_swings_over_its_whole_course() {
    let mut ents = Entities::default();
    ents.map.insert(1, crate::debug_render::tests::test_entity("zombie"));
    let start = |ents: &mut Entities, kind: i32| ents.map.get_mut(&1).expect("zombie").start_swing(0, kind, 6);
    let next = |ents: &mut Entities| {
        ents.tick();
        ents.map[&1].swing_anim.1
    };
    start(&mut ents, 1);
    let course: Vec<f32> = (0..9).map(|_| next(&mut ents)).collect();
    let sixth = |n: i32| n as f32 / 6.0;
    assert_eq!(course, [0.0, sixth(1), sixth(2), sixth(3), sixth(4), sixth(5), 1.0, 0.0, 0.0]);

    // Asked again each tick (held button): refused until the fourth tick is past.
    start(&mut ents, 1);
    let mut held = Vec::new();
    for _ in 0..6 {
        held.push(next(&mut ents));
        start(&mut ents, 1);
    }
    assert_eq!(held, [0.0, sixth(1), sixth(2), sixth(3), 0.0, sixth(1)]);
    // Another kind of swing starts from the arm at rest.
    for _ in 0..4 {
        next(&mut ents);
    }
    start(&mut ents, 2);
    assert_eq!(ents.map[&1].swing_anim, (0.0, 0.0));
}

/// Haste and conduit power shorten the swing by a tick per level, mining fatigue makes it two
/// ticks longer per level, unless one of the first two is there.
#[test]
fn effects_change_how_long_the_arm_swings() {
    assert_eq!(swing_ticks(6, None, None), 6);
    assert_eq!(swing_ticks(6, Some(1), None), 4);
    assert_eq!(swing_ticks(6, None, Some(2)), 12);
    assert_eq!(swing_ticks(6, Some(0), Some(3)), 5);
}

/// The hand dips when something is left of the stack it used, or in creative; not for the last
/// unit, nor for a click that used nothing, nor for a stack turned into another.
#[test]
fn the_hand_dips_when_the_stack_was_used() {
    let (three, two) = (stack(1, 3), stack(1, 2));
    assert!(hand_dips(Some(&three), Some(&two), false));
    assert!(hand_dips(Some(&three), Some(&three), true));
    assert!(!hand_dips(Some(&three), Some(&three), false), "nothing used");
    assert!(!hand_dips(Some(&stack(1, 1)), None, false), "the last one");
    assert!(!hand_dips(Some(&stack(1, 1)), Some(&stack(2, 1)), false), "a bucket filled");
    assert!(!hand_dips(None, None, true), "bare hand in creative");
}

/// A right click on an entity needs it within the interaction range, measured to its box, the
/// range itself excluded: a spear aims further, and its click then readies it.
#[test]
fn an_entity_is_clicked_within_the_interaction_range() {
    let at = |x: f64| ([x, -1.0, -0.5], [x + 1.0, 1.0, 0.5]);
    let near = |x: f64| crate::pick::box_within([0.0; 3], at(x), 3.0);
    assert_eq!([near(2.99), near(3.0), near(3.5)], [true, false, false]);
    assert!(crate::pick::box_within([0.5, 0.0, 0.0], at(0.0), 3.0), "eyes in the box");
}

/// An item received goes on the stacks of the same item (hand, off hand, hot bar, then the rest),
/// and only then in an empty slot; the hot bar pops.
#[test]
fn an_item_received_joins_its_stacks() {
    let mut inv = PlayerInventory::default();
    inv.menu[36] = Some(stack(1, 64));
    inv.menu[38] = Some(stack(7, 63));
    inv.menu[45] = Some(stack(7, 62));
    inv.menu[9] = Some(stack(7, 1));
    inv.add(stack(7, 4), 2, 64);
    let count = |inv: &PlayerInventory, slot: usize| inv.menu[slot].as_ref().map_or(0, |s| s.count);
    assert_eq!([count(&inv, 38), count(&inv, 45), count(&inv, 9), count(&inv, 37)], [64, 64, 2, 0]);
    assert_eq!((inv.pop[2], inv.pop[1]), (5, 0));
    inv.add(stack(8, 1), 2, 1);
    inv.add(stack(8, 1), 2, 1);
    assert_eq!([count(&inv, 37), count(&inv, 39)], [1, 1], "unstackable ones each take a slot");
}

/// Armor changes places with what was worn; one of a stack leaves the stack in hand; the same
/// one is refused.
#[test]
fn armor_changes_places_with_what_was_worn() {
    const HELD: usize = 36;
    const HEAD: usize = 5;
    let with = |held: ItemStack, worn: Option<ItemStack>| {
        let mut inv = PlayerInventory::default();
        (inv.menu[HELD], inv.menu[HEAD]) = (Some(held), worn);
        inv
    };
    let mut inv = with(stack(1, 1), Some(stack(2, 1)));
    assert!(inv.put_on(HELD, HEAD, false, 0, 1));
    assert_eq!((&inv.menu[HELD], &inv.menu[HEAD]), (&Some(stack(2, 1)), &Some(stack(1, 1))));

    let mut inv = with(stack(1, 1), None);
    assert!(inv.put_on(HELD, HEAD, false, 0, 1));
    assert_eq!((&inv.menu[HELD], &inv.menu[HEAD]), (&None, &Some(stack(1, 1))));

    let mut inv = with(stack(1, 1), None);
    assert!(inv.put_on(HELD, HEAD, true, 0, 1));
    assert_eq!(inv.menu[HELD], Some(stack(1, 1)), "kept in creative");

    let mut inv = with(stack(1, 3), Some(stack(2, 1)));
    assert!(inv.put_on(HELD, HEAD, false, 0, 1));
    assert_eq!((&inv.menu[HELD], &inv.menu[HEAD]), (&Some(stack(1, 2)), &Some(stack(1, 1))));
    assert_eq!(inv.menu[37], Some(stack(2, 1)), "worn one put away");

    let mut inv = with(stack(1, 1), Some(stack(1, 1)));
    assert!(!inv.put_on(HELD, HEAD, false, 0, 1));
}

/// A slice of cake feeds the player at once, within the bounds of the two gauges.
#[test]
fn a_slice_of_cake_feeds_at_once() {
    let mut hud = crate::hud::Hud::default();
    hud.set_health(20.0, 17, 5.0);
    hud.eat(2, 0.4);
    hud.eat(2, 0.4);
    assert_eq!(hud.food_level(), 20);
}

/// A stack names what it makes of blocks in the received registry, whose contents come from the
/// server or, for the known pack, from the game's files.
#[test]
fn a_stack_names_what_it_makes_of_blocks() {
    let Some(d) = rc_testdata::version_data() else { return };
    let (ids, components) = (UseIds::new(&d), ComponentIds::new(&d));
    let own = rc_proto::nbt::Nbt::Compound(vec![("consume_on_use".into(), rc_proto::nbt::Nbt::Byte(1))]);
    let entries = [("minecraft:axe".to_owned(), None), ("pack:polish".to_owned(), Some(own))];
    let read =
        |path: &str| (path == "data/minecraft/block_transformer/axe.json").then(|| br#"{"from": "file"}"#.to_vec());
    let table = transformers(&entries, read);
    let id = components.of("block_transformer").expect("component");
    let of = |added: Vec<(u16, Box<[u8]>)>| {
        let stack = ItemStack { added, ..stack(1, 1) };
        HeldStack { stack: Some(&stack), data: &d, ids: &ids, components: &components }.transformer(&table).cloned()
    };
    assert_eq!(of(vec![(id, [0].into())]), Some(serde_json::json!({"from": "file"})));
    assert_eq!(of(vec![(id, [1].into())]), Some(serde_json::json!({"consume_on_use": 1})));
    assert_eq!(of(vec![(id, [2].into())]), None, "outside the registry");
    assert_eq!(of(Vec::new()), None, "not a tool");
}

/// A compass set on a lodestone is written as the server writes it: dimension, packed position,
/// tracked.
#[test]
fn a_compass_remembers_its_lodestone() {
    let b = lodestone_bytes("minecraft:the_end", [-3, 70, 12]);
    let r = &mut rc_proto::Reader::new(&b);
    assert_eq!(r.u8().ok(), Some(1));
    assert_eq!(rc_proto::read_str(r, 100).ok(), Some("minecraft:the_end"));
    let packed = i64::from_be_bytes(r.take(8).expect("position").try_into().expect("8 bytes"));
    assert_eq!([packed >> 38, packed << 52 >> 52, packed << 26 >> 38], [-3, 70, 12]);
    assert_eq!(r.u8().ok(), Some(1));
}

/// A riptide trident is drawn in water or rain only, any other one anywhere; one about to break
/// never is.
#[test]
fn a_riptide_trident_is_drawn_in_water_only() {
    let may = |strength: f32, about_to_break: bool, wet: bool| TridentUse { strength, about_to_break, wet }.may_ready();
    assert!(may(3.0, false, true));
    assert!(!may(3.0, false, false), "riptide, dry");
    assert!(may(0.0, false, false) && may(0.0, false, true), "a trident that flies off");
    assert!(!may(3.0, true, true) && !may(0.0, true, true), "about to break");
}

/// The release of a riptide trident held ten ticks carries the player with its strength: not
/// earlier, nor dry, nor riding, nor with a trident about to break, nor with one that flies off.
#[test]
fn the_release_of_a_riptide_trident_carries_the_player() {
    let wet = TridentUse { strength: 2.25, about_to_break: false, wet: true };
    assert_eq!([9, 10, 200].map(|held| wet.push(held, false)), [None, Some(2.25), Some(2.25)]);
    assert_eq!(wet.push(10, true), None, "riding");
    assert_eq!(TridentUse { wet: false, ..wet }.push(10, false), None, "dry");
    assert_eq!(TridentUse { about_to_break: true, ..wet }.push(10, false), None, "about to break");
    assert_eq!(TridentUse { strength: 0.0, ..wet }.push(10, false), None, "it flies off");
}

/// A comparator reads the frame of the cell that is turned towards it: nothing without one or
/// with two, 0 for an empty one, 1 to 8 by the rotation of its item.
#[test]
fn a_frame_gives_its_rotation_to_a_comparator() {
    use rc_proto_v777::entity::Meta;
    const AT: [i32; 3] = [4, 70, -3];
    let frame = |at: [i32; 3], face: i32, item: Option<ItemStack>, rotation: i32| {
        let mut e = crate::debug_render::tests::test_entity("item_frame");
        e.pos = at.map(|v| f64::from(v) + 0.5);
        e.meta.insert(8, Meta::Direction(face));
        e.meta.insert(9, Meta::Item(item));
        e.meta.insert(10, Meta::Int(rotation));
        e
    };
    let read =
        |frames: &[Entity]| frame_signal(frames.iter().map(|e| (e, e.bounding_box(&[], &|_| None, false).1)), AT, 2);
    let apple = || Some(stack(1, 1));
    assert_eq!(read(&[]), None);
    assert_eq!(read(&[frame(AT, 2, None, 5)]), Some(0));
    assert_eq!([0, 3, 7].map(|r| read(&[frame(AT, 2, apple(), r)])), [Some(1), Some(4), Some(8)]);
    assert_eq!(read(&[frame(AT, 3, apple(), 3)]), None, "turned away");
    assert_eq!(read(&[frame([4, 70, -4], 2, apple(), 3)]), None, "another cell");
    assert_eq!(read(&[frame(AT, 2, apple(), 3), frame(AT, 2, apple(), 3)]), None, "two of them");
}

/// The wings and the tail of a dragon, far out of its own box, keep a crystal or an armor stand
/// from being put down; other entities have no such parts.
#[test]
fn the_parts_of_a_dragon_are_in_the_way() {
    let mut e = crate::debug_render::tests::test_entity("ender_dragon");
    e.pos = [100.0, 70.0, 100.0];
    e.pos_o = e.pos;
    e.history = vec![[70.0, 0.0, 0.0]; 64];
    let cell = |x: f64, z: f64| rc_physics::Aabb { min: [x, 70.0, z], max: [x + 1.0, 72.0, z + 1.0] };
    assert!(dragon_part_in(&e, &cell(99.5, 93.0)), "its head, seven blocks ahead");
    assert!(!dragon_part_in(&e, &cell(110.0, 100.0)), "beside it");
    e.kind = "zombie".into();
    assert!(!dragon_part_in(&e, &cell(99.5, 93.0)));
}
