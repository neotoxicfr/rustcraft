//! Clicks and care on the mobs: what a click on a mob does, whom it swings the arm for, and what it
//! leaves behind. Fresh flat world; the 26.3 data cache and the client jar are required (absent:
//! FAILURE).

use rc_client::{EntityEvent, Event};
use rc_data::PropKey;
use rc_proto::nbt::Nbt;
use rc_proto_v777::entity::Meta;

use crate::blocks::probe::Probe;
use crate::mobs::effects::Effect;
use crate::mobs::jrand::JRand;
use crate::mobs::mob::{Ent, Mob};
use crate::mobs::mounts::{BODY, FLAG_TAME};
use crate::mobs::recent::vibration::Src;
use crate::mobs::species::Kind;
use crate::other_dimension_send_tests::{new_world, run};
use crate::player::Stack;

/// First layer of air of the flat world.
const G: f64 = -60.0;

/// The player alone in the middle of the world, looking at nothing.
fn world(tag: &str) -> Probe {
    let (mut p, _dir) = new_world(tag);
    p.s.on_ground = true;
    p.s.life.vit.health = 20.0;
    p.s.held = 0;
    p
}

fn stack(id: &str, count: i32) -> Option<Stack> {
    Some(Stack { id: id.into(), count, components: None })
}

/// A grown mob of this kind two blocks in front of the player, arranged by `setup`, its random
/// started from a fixed seed.
fn mob(p: &mut Probe, kind: Kind, setup: impl FnOnce(&mut Mob)) -> i32 {
    let mut m = p.s.new_mob(kind, [0.5, G, 2.5], 0.0);
    m.rng = JRand::new(14);
    setup(&mut m);
    let id = m.id;
    p.s.add_mob(m);
    id
}

fn seen(p: &Probe, id: i32) -> &Mob {
    p.s.mob_ref(id).expect("mob")
}

/// Right click on mob `id` with `item` in the main hand; true if it did something.
fn click(p: &mut Probe, id: i32, item: Option<Stack>) -> bool {
    p.s.slots[36] = item;
    p.s.player_interact(id, 0)
}

/// Young born from `eggs` spawn eggs used on a parent arranged by `setup` (the player in creative),
/// in the state they appear in; the parent goes away afterwards.
fn young(p: &mut Probe, kind: Kind, eggs: usize, setup: impl FnOnce(&mut Mob)) -> Vec<Mob> {
    p.s.game_mode = 1;
    p.s.mobs.rng = JRand::new(7);
    let parent = mob(p, kind, setup);
    let egg = format!("{}_spawn_egg", kind.info().name);
    let born = (0..eggs)
        .map(|_| {
            let before = p.s.next_entity;
            assert!(click(p, parent, stack(&egg, 1)), "{kind:?}: egg refused");
            let baby = p.s.mobs.list.iter().find(|o| o.id > before && o.kind == kind).expect("young").clone();
            assert!(baby.is_baby(), "{kind:?}: not a young one");
            baby
        })
        .collect();
    p.s.mobs.list.get_mut(p.s.mob_index(parent).expect("parent")).expect("parent").removed = true;
    born
}

/// The young born from a spawn egg used on a grown mob takes after it in every species, as if the
/// mob had bred with itself. Fails on the code before (a new mob, except for the cow, the pig, the
/// chicken, the cat, the wolf and the sheep).
#[test]
fn an_egg_gives_the_young_its_species_would_breed() {
    let mut p = world("m14-egg");
    let me = p.s.uuid;
    // Horse: coat 4 times out of 9 each parent's, markings 2 times out of 5 each parent's.
    let horses = young(&mut p, Kind::Horse, 30, |m| {
        m.variant = 0x0305;
        m.attrs.jump.base = 0.9;
    });
    let coats = horses.iter().filter(|b| b.variant & 0xFF == 5).count();
    let marks = horses.iter().filter(|b| b.variant >> 8 == 3).count();
    assert!(coats >= 20 && marks >= 18, "coats {coats} and markings {marks} of the parent, of 30");
    assert!(horses.iter().all(|b| (0.8..1.0).contains(&b.attrs.jump.base)), "jumps near the parent's");
    let donkeys = young(&mut p, Kind::Donkey, 5, |m| m.attrs.max_health.base = 22.0);
    assert!(donkeys.iter().all(|b| (19.0..25.0).contains(&b.attrs.max_health.base)), "donkeys' health");
    let llamas = young(&mut p, Kind::TraderLlama, 5, |m| {
        m.variant = 2;
        m.mount.strength = 1;
    });
    assert!(llamas.iter().all(|b| b.variant == 2 && b.persistent && b.mount.strength <= 2), "trader llamas");
    let skeletons = young(&mut p, Kind::SkeletonHorse, 2, |m| m.attrs.max_health.base = 29.0);
    assert!(skeletons.iter().all(|b| b.attrs.max_health.base == 15.0), "a skeleton horse passes nothing on");
    // Surface: the rabbit 19 times out of 20, the mooshroom but once in 1024.
    let rabbits = young(&mut p, Kind::Rabbit, 20, |m| m.variant = 5);
    assert!(rabbits.iter().filter(|b| b.variant == 5).count() >= 15, "salt rabbits");
    assert_eq!(young(&mut p, Kind::Mooshroom, 1, |m| m.variant = 1)[0].variant, 1, "brown mooshroom");
    // Fox: the parent's coat, and it trusts whoever used the egg.
    let fox = young(&mut p, Kind::Fox, 1, |m| m.variant = 1).remove(0);
    assert_eq!((fox.variant, fox.wild.trusted[0]), (1, Some(me)), "snow fox");
    // Panda: both genes come from the parent, but for 1 mutation in 32 each.
    let pandas = young(&mut p, Kind::Panda, 20, |m| (m.wild.main_gene, m.wild.hidden_gene) = (3, 3));
    let genes = pandas.iter().flat_map(|b| [b.wild.main_gene, b.wild.hidden_gene]).filter(|&g| g == 3).count();
    assert!(genes >= 30, "genes of the parent: {genes} of 40");
    // A brain of their own.
    assert!(young(&mut p, Kind::Goat, 6, |m| m.bm.screaming = true).iter().all(|b| b.bm.screaming), "screaming goats");
    let axolotl = young(&mut p, Kind::Axolotl, 1, |m| m.variant = 2).remove(0);
    assert_eq!((axolotl.variant, axolotl.persistent), (2, true), "axolotl");
    assert_eq!(young(&mut p, Kind::Sniffer, 1, |_| {})[0].age, -48000, "a sniffer takes twice as long to grow up");
    let nautilus = young(&mut p, Kind::Nautilus, 1, |m| (m.tame, m.owner) = (true, Some(99))).remove(0);
    assert_eq!((nautilus.tame, nautilus.owner), (true, Some(99)), "nautilus of the parent's owner");
    assert!(young(&mut p, Kind::Hoglin, 1, |_| {})[0].persistent, "hoglin");
    // Villager: the parent's type half of the time, the biome's (plains, 2) otherwise; no profession.
    let villagers = young(&mut p, Kind::Villager, 20, |m| m.villager = [6, 5, 3]);
    let taiga = villagers.iter().filter(|b| b.villager[0] == 6).count();
    assert!((4..=16).contains(&taiga), "villagers of the parent's type: {taiga} of 20");
    assert!(villagers.iter().all(|b| b.villager[1] == 0 && b.x.vdata_final), "no profession");
}

/// The species without young keep the egg: nothing is born and none is used up.
#[test]
fn an_egg_on_a_species_without_young_is_kept() {
    let mut p = world("m14-no-young");
    for kind in [Kind::WanderingTrader, Kind::Parrot] {
        let grown = mob(&mut p, kind, |_| {});
        click(&mut p, grown, stack(&format!("{}_spawn_egg", kind.info().name), 3));
        assert_eq!(p.s.mobs.list.iter().filter(|o| o.kind == kind).count(), 1, "{kind:?} born");
        assert_eq!(p.s.slots[36].as_ref().map(|s| s.count), Some(3), "{kind:?}: egg used");
    }
}

/// Who swings the arm for a click that worked.
#[derive(Debug, PartialEq)]
enum Arm {
    /// The player's client foresaw it: the server only tells the others and restarts the charge.
    Foreseen,
    /// The server tells the player too.
    Told,
    /// Nobody.
    Still,
}

/// A click with `item` on mob `id`, the arm at rest and the attack charged.
fn arm_of(p: &mut Probe, id: i32, item: Option<Stack>) -> Arm {
    p.s.mobs.arm = None;
    p.s.mobs.attack_ticker = 50;
    p.take_events();
    assert!(click(p, id, item.clone()), "{item:?} did nothing to {:?}", seen(p, id).kind);
    let me = p.s.player_id;
    let told = |e: &Event| matches!(e, Event::Entity(EntityEvent::Swing { id, .. }) if *id == me);
    let told = p.take_events().iter().any(told);
    match (told, p.s.mobs.attack_ticker) {
        (true, 0) => Arm::Told,
        (false, 0) => Arm::Foreseen,
        (false, 50) => Arm::Still,
        other => panic!("{item:?}: {other:?}"),
    }
}

/// The clicks on a mob whose result only the server knows swing the arm for the player too, those
/// their client foresees do not, and a few are spent without any swing. Fails on the code before
/// (nobody told; swings for the clicks without one).
#[test]
fn the_server_swings_the_arm_for_what_only_it_knows() {
    let mut p = world("m14-arms");
    type Setup = fn(&mut Mob);
    let hurt: Setup = |m| m.health = 1.0;
    let tame_hurt: Setup = |m| {
        m.mount.set_flag(FLAG_TAME, true);
        m.health = 1.0;
    };
    let weak: Setup = |m| {
        crate::mobs::effects::add(&mut m.x.effects, Effect::new("minecraft:weakness", 200, 0));
    };
    let plain: Setup = |_| {};
    let cases: [(Kind, Setup, &str, Arm); 21] = [
        (Kind::Cow, plain, "minecraft:cow_spawn_egg", Arm::Told),
        (Kind::Cow, plain, "minecraft:lead", Arm::Told),
        (Kind::Cow, plain, "minecraft:wheat", Arm::Told),
        (Kind::Cow, |m| m.age = -500, "minecraft:wheat", Arm::Foreseen),
        (Kind::Horse, tame_hurt, "minecraft:sugar", Arm::Told),
        (Kind::Camel, hurt, "minecraft:cactus", Arm::Told),
        (Kind::Camel, plain, "", Arm::Still),
        (Kind::Goat, plain, "minecraft:wheat", Arm::Told),
        (Kind::Strider, plain, "minecraft:warped_fungus", Arm::Told),
        (Kind::Nautilus, plain, "minecraft:pufferfish", Arm::Told),
        (Kind::Panda, |m| m.age = -500, "minecraft:bamboo", Arm::Told),
        (Kind::Panda, plain, "minecraft:bamboo", Arm::Told),
        (Kind::Panda, |m| m.age = 100, "minecraft:bamboo", Arm::Told),
        (Kind::CopperGolem, plain, "minecraft:honeycomb", Arm::Told),
        (Kind::CopperGolem, |m| m.golem.weather = 2, "minecraft:iron_axe", Arm::Told),
        (Kind::SulfurCube, |m| m.set_size(2, true), "minecraft:stone", Arm::Told),
        (Kind::ZombieVillager, weak, "minecraft:golden_apple", Arm::Told),
        (Kind::ZombieVillager, plain, "minecraft:golden_apple", Arm::Still),
        (Kind::Sheep, plain, "minecraft:shears", Arm::Told),
        (Kind::Sheep, |m| m.sheared = true, "minecraft:shears", Arm::Still),
        (Kind::Sheep, plain, "minecraft:red_dye", Arm::Foreseen),
    ];
    for (kind, setup, item, expected) in cases {
        p.s.player_remove_vehicle();
        p.s.pos = [0.5, G, 0.5];
        let id = mob(&mut p, kind, setup);
        let held = if item.is_empty() { None } else { stack(item, 1) };
        let arm = arm_of(&mut p, id, held);
        assert_eq!(arm, expected, "{item} on {kind:?} (age {})", seen(&p, id).age);
        p.s.mobs.list.get_mut(p.s.mob_index(id).expect("mob")).expect("mob").removed = true;
    }
}

/// Clicks heard: (event, by the player).
fn heard(p: &mut Probe) -> Vec<bool> {
    let log = std::mem::take(&mut p.s.mobs.rec.vib.log);
    let clicks = log.into_iter().filter(|e| e.0 == "minecraft:entity_interact");
    clicks.map(|e| matches!(e.2, Some(Src::Living(Ent::Player)))).collect()
}

/// Every click that does something to a mob is heard as the player's; a block swallowed by a sulfur
/// cube also as the cube's; a lead tied to a mob is not. A sculk sensor nearby goes off. Fails on
/// the code before (silence).
#[test]
fn clicks_on_mobs_are_heard() {
    let mut p = world("m14-heard");
    let sheep = mob(&mut p, Kind::Sheep, |_| {});
    let sensor = [3, G as i32, 3];
    run(&mut p, "setblock 3 -60 3 minecraft:sculk_sensor");
    heard(&mut p);
    assert!(click(&mut p, sheep, stack("minecraft:red_dye", 1)));
    assert_eq!(heard(&mut p), [true], "sheep dyed");
    let phase = |p: &Probe| p.s.view().get(p.s.get(sensor), PropKey::SculkSensorPhase).map(str::to_owned);
    let went_off = (0..10).any(|_| {
        p.tick();
        phase(&p).as_deref() == Some("active")
    });
    assert!(went_off, "sensor: {:?}", phase(&p));
    heard(&mut p);
    assert!(click(&mut p, sheep, stack("minecraft:sheep_spawn_egg", 1)));
    assert_eq!(heard(&mut p), [true], "egg");
    assert!(click(&mut p, sheep, stack("minecraft:lead", 1)));
    assert_eq!(heard(&mut p), [false; 0], "lead tied");
    let cube = mob(&mut p, Kind::SulfurCube, |m| m.set_size(2, true));
    assert!(click(&mut p, cube, stack("minecraft:stone", 1)));
    assert_eq!(heard(&mut p), [false, true], "block swallowed");
}

/// A stew fed to a wolf leaves its bowl, whether it heals it or puts it in love; nothing changes in
/// creative. Fails on the code before (the bowl was lost).
#[test]
fn stew_fed_to_a_wolf_leaves_a_bowl() {
    let mut p = world("m14-stew");
    let me = p.s.uuid;
    let wolf = mob(&mut p, Kind::Wolf, |m| (m.tame, m.owner, m.health) = (true, Some(me), 2.0));
    let stew = || stack("minecraft:rabbit_stew", 1);
    let held = |p: &Probe| p.s.slots[36].as_ref().map(|s| (s.id.clone(), s.count));
    let bowl = Some(("minecraft:bowl".to_owned(), 1));
    assert!(click(&mut p, wolf, stew()));
    assert!(seen(&p, wolf).health > 2.0, "not healed");
    assert_eq!(held(&p), bowl, "healed");
    let i = p.s.mob_index(wolf).expect("wolf");
    let full = seen(&p, wolf).max_health();
    p.s.mobs.list.get_mut(i).expect("wolf").health = full;
    assert!(click(&mut p, wolf, stew()));
    assert!(seen(&p, wolf).is_in_love(), "not in love");
    assert_eq!(held(&p), bowl, "in love");
    p.s.game_mode = 1;
    p.s.mobs.list.get_mut(i).expect("wolf").health = 2.0;
    assert!(click(&mut p, wolf, stew()));
    assert_eq!(held(&p), Some(("minecraft:rabbit_stew".to_owned(), 1)), "creative");
}

/// The off hand never takes an allay's item back: a click with something in the main hand and
/// nothing in the other leaves it its item. Fails on the code before (item taken back).
#[test]
fn allay_keeps_its_item_when_the_other_hand_is_empty() {
    let mut p = world("m14-allay");
    let allay = mob(&mut p, Kind::Allay, |m| m.equipment[0] = stack("minecraft:diamond", 1));
    assert!(!click(&mut p, allay, stack("minecraft:stone", 1)), "main hand full");
    p.s.slots[45] = None;
    assert!(!p.s.player_interact(allay, 1), "empty off hand");
    assert!(seen(&p, allay).equipment[0].is_some(), "item gone");
    assert!(click(&mut p, allay, None), "empty main hand");
    assert!(seen(&p, allay).equipment[0].is_none(), "item kept");
}

/// A birth gives a single orb of its whole value, 1 to 7, never split nor merged with another.
/// Fails on the code before (a value of 2, 4, 5 or 6 split into several orbs).
#[test]
fn a_birth_gives_a_single_orb() {
    let mut p = world("m14-orb");
    let partner = mob(&mut p, Kind::Cow, |_| {});
    let i = p.s.mob_index(partner).expect("cow");
    let mut m = p.s.new_mob(Kind::Cow, [1.5, G, 2.5], 0.0);
    m.rng = JRand::new(14);
    let mut values = Vec::new();
    for _ in 0..20 {
        p.s.life.orbs.clear();
        m.in_love = 600;
        p.s.mobs.list.get_mut(i).expect("cow").in_love = 600;
        p.s.breed(&mut m, partner);
        let orbs: Vec<_> = p.s.life.orbs.iter().map(|o| (o.value, o.count)).collect();
        assert!(matches!(orbs[..], [(1..=7, 1)]), "orbs of a birth: {orbs:?}");
        values.push(orbs[0].0);
    }
    assert!(values.iter().any(|v| [2, 4, 5, 6].contains(v)), "setup: only values of a single orb {values:?}");
}

/// The reach of a click on a mob goes from the eyes to its box, follows the player's reach, and
/// stops at the world border. Fails on the code before (8 blocks from feet to feet, nothing else).
#[test]
fn click_reach_uses_eyes_and_box() {
    let mut p = world("m14-reach");
    let tag = || {
        let name = Nbt::String("Up".into());
        let components = Some(Nbt::Compound(vec![("minecraft:custom_name".into(), name)]));
        Some(Stack { id: "minecraft:name_tag".into(), count: 1, components })
    };
    // Eight blocks and a half from the feet, five and a half from the eyes to its back.
    let ghast = mob(&mut p, Kind::HappyGhast, |m| m.set_pos([0.5, -57.5, 4.5]));
    p.s.pos = [0.5, -50.0, 0.5];
    assert!(click(&mut p, ghast, tag()), "back of a ghast");
    p.s.pos = [0.5, G, 0.5];
    let cow = mob(&mut p, Kind::Cow, |m| m.set_pos([0.5, G, 5.5]));
    let bucket = || stack("minecraft:bucket", 1);
    assert!(click(&mut p, cow, bucket()), "cow at five blocks");
    run(&mut p, "worldborder set 9");
    assert!(!click(&mut p, cow, bucket()), "cow past the border");
    run(&mut p, "worldborder set 1000");
    assert!(click(&mut p, cow, bucket()), "border gone");
    let mut me = p.s.player_source();
    me.level = 4;
    assert!(p.s.perform(me, "attribute @s minecraft:entity_interaction_range base set 1").0, "attribute");
    assert!(!click(&mut p, cow, bucket()), "cow at five blocks with a reach of one");
}

/// The equipment sheared off a silent mob makes no sound. Fails on the code before.
#[test]
fn shearing_a_silent_wolfs_armor_is_silent() {
    let mut p = world("m14-silent-shears");
    let me = p.s.uuid;
    for silent in [false, true] {
        let wolf = mob(&mut p, Kind::Wolf, |m| {
            (m.tame, m.owner, m.x.silent) = (true, Some(me), silent);
            m.equipment[BODY] = stack("minecraft:wolf_armor", 1);
        });
        p.take_events();
        assert!(click(&mut p, wolf, stack("minecraft:shears", 1)), "shears refused");
        assert!(seen(&p, wolf).equipment[BODY].is_none(), "armor kept");
        let sounds = p.take_events().iter().filter(|e| matches!(e, Event::Sound(_))).count();
        assert_eq!(sounds > 0, !silent, "{sounds} sounds, silent: {silent}");
    }
}

/// A villager struck by lightning in its bed: the witch gets its place in the bed, not the
/// direction of its head; the bed stays taken until a hit puts the witch beside it. Fails on the
/// code before (head turned the same way, bed taken for good).
#[test]
fn a_mob_converted_in_its_sleep_keeps_the_bed() {
    let mut p = world("m14-converted-bed");
    let bed = [0, G as i32, 3];
    run(&mut p, "setblock 0 -60 4 minecraft:red_bed[facing=north,part=foot] strict");
    run(&mut p, "setblock 0 -60 3 minecraft:red_bed[facing=north,part=head] strict");
    let taken = |p: &Probe| p.s.view().get(p.s.get(bed), PropKey::Occupied) == Some("true");
    let mut villager = p.s.new_mob(Kind::Villager, [0.5, G, 2.5], 0.0);
    assert!(p.s.start_sleeping(&mut villager, bed), "setup: asleep");
    villager.head_yaw = 120.0;
    assert!(p.s.villager_struck(&mut villager), "struck");
    let i = p.s.mobs.list.iter().position(|o| o.kind == Kind::Witch).expect("witch");
    let mut witch = p.s.mobs.list.take(i).expect("witch");
    assert!((0.0..std::f32::consts::TAU).contains(&witch.head_yaw), "head at {}", witch.head_yaw);
    assert_eq!(witch.get(14), Some(&Meta::BlockPos(Some(bed))), "place in the bed");
    assert!(taken(&p), "bed freed by the conversion");
    witch.sync_data();
    assert_eq!(witch.get(6), Some(&Meta::Pose(0)), "a converted sleeper stands");
    assert!(p.s.mob_hurt(&mut witch, "minecraft:generic", 1.0, None, None), "hit");
    assert!(!taken(&p), "bed still taken after a hit");
    assert_eq!(witch.get(14), Some(&Meta::BlockPos(None)), "place in the bed kept");
    let beside = [witch.pos()[0] - 0.5, witch.pos()[2] - 3.5].iter().map(|d| d.abs()).fold(0.0, f64::max);
    assert!((0.5..3.0).contains(&beside), "the witch is not beside the bed: {:?}", witch.pos());
    p.s.mobs.list.put(i, witch);
    // The villager itself wakes as soon as it is hit.
    let mut sleeper = p.s.new_mob(Kind::Villager, [0.5, G, 2.5], 0.0);
    assert!(p.s.start_sleeping(&mut sleeper, bed), "setup: asleep again");
    p.s.mob_hurt(&mut sleeper, "minecraft:generic", 1.0, None, None);
    assert!(p.s.npc_sleeping(&sleeper).is_none() && !taken(&p), "a hit villager sleeps on");
}

/// The head of a bed in front of the player, with its foot.
const BED: [i32; 3] = [0, G as i32, 3];

fn place_bed(p: &mut Probe) {
    run(p, "setblock 0 -60 4 minecraft:red_bed[facing=north,part=foot] strict");
    run(p, "setblock 0 -60 3 minecraft:red_bed[facing=north,part=head] strict");
}

fn bed_taken(p: &Probe) -> bool {
    p.s.view().get(p.s.get(BED), PropKey::Occupied) == Some("true")
}

/// The witch a villager struck by lightning in its bed became, out of the list.
fn witch_in_bed(p: &mut Probe) -> Mob {
    place_bed(p);
    let mut villager = p.s.new_mob(Kind::Villager, [0.5, G, 2.5], 0.0);
    assert!(p.s.start_sleeping(&mut villager, BED), "setup: asleep");
    assert!(p.s.villager_struck(&mut villager), "struck");
    let i = p.s.mobs.list.iter().position(|o| o.kind == Kind::Witch).expect("witch");
    *p.s.mobs.list.take(i).expect("witch")
}

/// The place a converted sleeper has in its bed goes with the bed, one tick after it is broken; a
/// villager wakes the same way. Fails on the code before (a place kept in a bed that is gone).
#[test]
fn a_sleeper_wakes_when_its_bed_is_gone() {
    let mut p = world("m14-bed-gone");
    let mut witch = witch_in_bed(&mut p);
    witch.pitch = 30.0;
    p.s.tick_mob(&mut witch);
    assert_eq!(witch.sleeping_in(), Some(BED), "woken beside a whole bed");
    assert_eq!(witch.pitch, 0.0, "a sleeper looks straight ahead");
    let mut villager = p.s.new_mob(Kind::Villager, [0.5, G, 2.5], 0.0);
    assert!(p.s.start_sleeping(&mut villager, BED), "setup: asleep");
    run(&mut p, "setblock 0 -60 3 minecraft:air strict");
    for m in [&mut witch, &mut villager] {
        p.s.tick_mob(m);
        assert_eq!(m.sleeping_in(), None, "{:?} asleep in no bed", m.kind);
        assert_eq!(m.get(14), Some(&Meta::BlockPos(None)), "{:?}: place still shown", m.kind);
    }
}

/// The place in the bed is saved with the converted sleeper; read back, it lies on its bed until a
/// hit puts it beside it, bed freed; without a bed it wakes at its first tick. Fails on the code
/// before (place forgotten, bed taken for good).
#[test]
fn a_converted_sleeper_is_saved_with_its_bed() {
    let mut p = world("m14-bed-saved");
    let witch = witch_in_bed(&mut p);
    let saved = p.s.mob_nbt(&witch);
    assert_eq!(saved.get("sleeping_pos"), Some(&Nbt::IntArray(BED.to_vec())), "saved");
    let read_back = |p: &mut Probe| {
        let mut m = p.s.new_mob(Kind::Witch, [0.5, G, 2.5], 0.0);
        p.s.load_mob(&mut m, &saved);
        m.set_pos([3.5, G, 2.5]);
        m.sync_data();
        assert_eq!(m.get(6), Some(&Meta::Pose(2)), "lying");
        assert_eq!(m.get(14), Some(&Meta::BlockPos(Some(BED))), "place read back");
        p.s.tick_mob(&mut m);
        m.sync_data();
        m
    };
    let mut back = read_back(&mut p);
    assert!((back.pos()[0] - 0.5).abs() < 0.5 && (back.pos()[2] - 3.5).abs() < 0.5, "off its bed: {:?}", back.pos());
    assert!(bed_taken(&p));
    assert!(p.s.mob_hurt(&mut back, "minecraft:generic", 1.0, None, None), "hit");
    back.sync_data();
    assert!(!bed_taken(&p), "bed taken for good");
    assert_eq!((back.get(6), back.sleeping_in()), (Some(&Meta::Pose(0)), None), "up");
    assert!(p.s.mob_nbt(&back).get("sleeping_pos").is_none(), "place saved once up");
    run(&mut p, "setblock 0 -60 3 minecraft:air strict");
    let lost = read_back(&mut p);
    assert_eq!((lost.get(6), lost.sleeping_in()), (Some(&Meta::Pose(0)), None), "asleep in no bed");
}

/// A villager asleep under a ceiling two blocks above the floor does not suffocate, and neither a
/// player nor a mob against its bed pushes it off. Fails on the code before (hurt, so woken, by the
/// ceiling; pushed).
#[test]
fn a_sleeping_villager_is_left_in_peace() {
    let mut p = world("m14-low-ceiling");
    place_bed(&mut p);
    run(&mut p, "fill -1 -58 2 1 -58 5 minecraft:stone strict");
    let id = mob(&mut p, Kind::Villager, |_| {});
    let i = p.s.mob_index(id).expect("villager");
    let mut villager = p.s.mobs.list.take(i).expect("villager");
    assert!(p.s.start_sleeping(&mut villager, BED), "setup: asleep");
    let wakes = villager.health;
    p.s.tick_mob(&mut villager);
    assert_eq!(villager.health, wakes, "suffocates in its bed");
    assert!(p.s.start_sleeping(&mut villager, BED), "setup: still in bed");
    villager.vel = [0.0; 3];
    p.s.mobs.list.put(i, villager);
    p.s.pos = [0.8, G + 0.5, 3.5];
    p.s.player_pushes_mobs();
    p.s.pos = [8.5, G, 8.5];
    let mut pig = p.s.new_mob(Kind::Pig, [0.2, G + 0.5, 3.5], 0.0);
    p.s.mob_push_entities(&mut pig);
    assert_eq!(seen(&p, id).vel, [0.0; 3], "sleeper pushed");
    assert_eq!(pig.vel, [0.0; 3], "pushed back by a sleeper");
}

/// The player who fed an animal is saved with it and stays known once the love is over; the birth
/// is theirs, or the partner's feeder's when the first one is not in the game. Fails on the code
/// before (forgotten by a save and by the end of love, a parent fed by someone absent counted for
/// the player here).
#[test]
fn who_fed_an_animal_is_remembered() {
    let mut p = world("m14-love-cause");
    let me = p.s.uuid;
    let cow = mob(&mut p, Kind::Cow, |_| {});
    let bred = |p: &Probe| p.s.prog.stats.get("minecraft:custom", "minecraft:animals_bred");
    assert!(!format!("{:?}", p.s.mob_nbt(seen(&p, cow))).contains("LoveCause"), "never fed");
    assert!(click(&mut p, cow, stack("minecraft:wheat", 1)));
    let saved = p.s.mob_nbt(seen(&p, cow));
    assert_eq!(crate::nbtio::uuid(saved.get("LoveCause")), Some(me), "saved");
    let mut back = p.s.new_mob(Kind::Cow, [1.5, G, 2.5], 0.0);
    p.s.load_mob(&mut back, &saved);
    back.reset_love();
    assert_eq!(back.love_cause.as_deref(), Some(&me), "read back, love over");
    let before = bred(&p);
    let birth = |p: &mut Probe, first: Option<u128>, second: Option<u128>| {
        let i = p.s.mob_index(cow).expect("cow");
        p.s.mobs.list.get_mut(i).expect("cow").love_cause = second.map(Box::new);
        back.love_cause = first.map(Box::new);
        p.s.breed(&mut back, cow);
        bred(p) - before
    };
    let mut birth = birth;
    assert_eq!(birth(&mut p, Some(me + 1), None), 0, "fed by someone absent");
    assert_eq!(birth(&mut p, None, None), 0, "love given by a command");
    assert_eq!(birth(&mut p, Some(me + 1), Some(me)), 1, "partner fed by the player");
    assert_eq!(birth(&mut p, Some(me), Some(me)), 2, "both fed by the player");
}
