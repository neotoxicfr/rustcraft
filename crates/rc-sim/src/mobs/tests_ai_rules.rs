//! Singleplayer AI: attribute bounds, visibility, pursuit without a path, zombie goals,
//! flee, cats, enderman, villager raids, jockeys, melee range.
//! The "world" tests require the test world (`RUSTCRAFT_SOLO_WORLD`, zone 200..231).

use super::goals::surface_goals::{Mtb, SGoal};
use super::goals::{Goal, Who};
use super::illagers::goals::IGoal;
use super::jrand::JRand;
use super::mob::{Ent, Mob};
use super::nav::PathType;
use super::species::Kind;
use crate::blocks::probe::{Probe, state_string};
use crate::player::Stack;
use rc_proto::nbt::Nbt;

fn probe(tag: &str, difficulty: &str) -> Option<Probe> {
    let (world, data) = (crate::tests::test_world(), rc_testdata::version_data());
    let (Some(world), Some(data)) = (world.clone(), data) else {
        eprintln!("test world {world:?} or data missing: test skipped");
        return None;
    };
    let dir = super::tests::prep(&world, tag, 0, difficulty, &[]);
    let mut p = Probe::open(&dir, std::sync::Arc::new(data));
    p.run("fill 200 -60 200 231 -60 231 minecraft:stone\nfill 200 -59 200 231 -45 231 minecraft:air\nplayer 216.5 -59 202.5 0 0\n");
    if state_string(&p.s, p.s.get([216, -60, 216])) != "minecraft:stone" {
        eprintln!("zone 200..231 missing from the copy");
        return None;
    }
    p.s.game_mode = 0;
    p.s.loaded = true;
    Some(p)
}

fn spawn(p: &mut Probe, k: Kind, pos: [f64; 3]) -> i32 {
    let mut m = p.s.new_mob(k, pos, 0.0);
    let mut g = super::spawn::Group::default();
    p.s.finalize_spawn(&mut m, super::spawn::Reason::SpawnEgg, &mut g);
    let id = m.id;
    p.s.add_mob(m);
    id
}

/// Mob taken out of the list (as during its tick).
fn take(p: &mut Probe, id: i32) -> (usize, Box<Mob>) {
    let i = p.s.mob_index(id).expect("mob");
    (i, p.s.mobs.list.take(i).expect("mob"))
}

// ---------- Without a world ----------

/// Value brought back within the registry bounds; NaN gives the minimum; default of the jump in
/// single precision.
#[test]
fn attribute_bounds() {
    let mut m = Mob::new(Kind::Zombie, 1, 1, [0.0; 3], 0.0, JRand::new(1));
    // Very strong slowness: −150 % of the total → speed 0, not negative.
    m.attrs.speed.set_mod("minecraft:effect.slowness", -1.5, 2);
    assert_eq!(m.attrs.speed.value(), 0.0);
    m.attrs.max_health.base = 0.0;
    assert_eq!(m.attrs.max_health.value(), 1.0);
    m.attrs.follow.base = 5000.0;
    assert_eq!(m.attrs.follow.value(), 2048.0);
    m.attrs.knockback_resistance.base = f64::NAN;
    assert_eq!(m.attrs.knockback_resistance.value(), -2.0);
    assert_eq!(m.attrs.jump.base, 0.41999998688697815);
    assert_eq!(m.attrs.gravity.value(), 0.08);
}

/// Zombie goals in the game's order: spear (2), melee (3), village crossing (6), and last
/// door breaking (1), active only with the ability; read from the NBT.
#[test]
fn zombie_goals_and_doors() {
    let mut z = Mob::new(Kind::Zombie, 1, 1, [0.0; 3], 0.0, JRand::new(1));
    let nbt = Nbt::Compound(vec![("CanBreakDoors".into(), Nbt::Byte(1))]);
    super::variants::load_extra(&mut z, &nbt);
    assert!(z.can_break_doors && z.nav.can_open_doors);
    let mut out = Nbt::Compound(Vec::new());
    super::variants::save_extra(&z, &mut out);
    assert_eq!(crate::nbtio::int(&out, "CanBreakDoors"), Some(1));
    super::brains::set_can_break_doors(&mut z, false);
    assert!(!z.can_break_doors && !z.nav.can_open_doors);
}

/// Villager packages: pre-raid (bell, meeting, return), raid (sky, celebration, hiding),
/// hiding (counter, search).
#[test]
fn villager_raid_packages() {
    use super::villager::behave::{Beh, Trig, packages};
    use super::villager::brain::{Act, Node};
    let v = packages(false, 0);
    let has = |a: Act, f: &dyn Fn(&Node) -> bool| v.iter().any(|(_, act, n)| *act == a && f(n));
    assert!(has(Act::PreRaid, &|n| matches!(n, Node::O { t: Trig::RingBell, .. })));
    assert!(has(Act::PreRaid, &|n| matches!(n, Node::O { t: Trig::ResetRaid, .. })));
    assert!(has(Act::Raid, &|n| matches!(n, Node::B { b: Beh::Celebrate { .. }, .. })));
    assert!(has(Act::Raid, &|n| matches!(n, Node::O { t: Trig::IfRaid { victory: false, .. }, .. })));
    assert!(has(Act::Hide, &|n| matches!(n, Node::O { t: Trig::SetHidden { stay: 300, close: 3, .. }, .. })));
    assert!(has(Act::Hide, &|n| matches!(n, Node::O { t: Trig::LocateHiding { radius: 32, close: 2, .. }, .. })));
}

// ---------- With a world ----------

/// Invisible player without armour: range × 0.07 (spotted at 2 blocks instead of 35); piglin
/// head: ×0.5 for the piglin, no effect on the zombie.
#[test]
fn visibility_invisible_and_heads() {
    let Some(mut p) = probe("mob-visibility", "normal") else { return };
    let z = spawn(&mut p, Kind::Zombie, [216.5, -59.0, 212.5]);
    let (i, mut zm) = take(&mut p, z);
    assert!(p.s.targeting_ok(&mut zm, Ent::Player, true, 35.0, false, true), "spotted without effect");
    p.s.give_player_effect("minecraft:invisibility", 600, 0);
    let v = p.s.visibility(Ent::Player, &zm);
    assert!((v - 0.7 * f64::from(0.1f32)).abs() < 1e-12, "visibility {v}");
    assert!(!p.s.targeting_ok(&mut zm, Ent::Player, true, 35.0, false, true), "invisible spotted at 10 blocks");
    // Four armour pieces: 0.7.
    for (slot, id) in [
        (5, "minecraft:iron_helmet"),
        (6, "minecraft:iron_chestplate"),
        (7, "minecraft:iron_leggings"),
        (8, "minecraft:iron_boots"),
    ] {
        p.s.slots[slot] = Some(Stack { id: id.into(), count: 1, components: None });
    }
    assert!((p.s.visibility(Ent::Player, &zm) - 0.7).abs() < 1e-9);
    p.s.mobs.list.put(i, zm);
    // Piglin head worn, without invisibility.
    p.s.life.fx = Default::default();
    for slot in 5..9 {
        p.s.slots[slot] = None;
    }
    p.s.slots[5] = Some(Stack { id: "minecraft:piglin_head".into(), count: 1, components: None });
    let pig = Mob::new(Kind::Piglin, 99, 99, [216.5, -59.0, 206.5], 0.0, JRand::new(3));
    let zom = Mob::new(Kind::Zombie, 98, 98, [216.5, -59.0, 206.5], 0.0, JRand::new(3));
    assert_eq!(p.s.visibility(Ent::Player, &pig), 0.5);
    assert_eq!(p.s.visibility(Ent::Player, &zom), 1.0);
}

/// Pursuit of an entity without a path: the old path stays followed.
#[test]
fn pursuit_without_path_keeps_the_trail() {
    let Some(mut p) = probe("pursuit-trail", "normal") else { return };
    let z = spawn(&mut p, Kind::Zombie, [205.5, -59.0, 205.5]);
    let (i, mut zm) = take(&mut p, z);
    zm.on_ground = true;
    assert!(p.s.move_to_pos(&mut zm, [215.5, -59.0, 205.5], 1.0));
    let before = zm.nav.path.clone().expect("path");
    // Target in a missing chunk: no path possible.
    assert!(!p.s.move_to_entity(&mut zm, [100_000.5, -59.0, 0.5], 1.0));
    let after = zm.nav.path.clone().expect("path cleared");
    assert_eq!(format!("{after:?}"), format!("{before:?}"));
    p.s.mobs.list.put(i, zm);
}

/// Sulfur spike: caution like the stalactite (speleothem tag).
#[test]
fn sulfur_spike_is_cautious() {
    let Some(mut p) = probe("spike-caution", "normal") else { return };
    p.run("setblock 210 -59 210 minecraft:sulfur_spike\nsetblock 212 -59 210 minecraft:pointed_dripstone\n");
    let z = spawn(&mut p, Kind::Zombie, [205.5, -59.0, 205.5]);
    let (i, zm) = take(&mut p, z);
    let view = p.s.mob_view(&zm);
    for q in [[210, -59, 210], [212, -59, 210]] {
        let t = super::nav::static_path_type(&p.s, &view, q);
        assert_eq!(t, PathType::DamageCautious, "{q:?}");
    }
    assert!(!p.s.pathfindable_land([210, -59, 210]));
    p.s.mobs.list.put(i, zm);
}

/// In Peaceful, the wild cat does not flee the player (combat conditions).
#[test]
fn wild_cat_does_not_flee_in_peaceful() {
    let Some(mut p) = probe("peaceful-cat", "peaceful") else { return };
    let c = spawn(&mut p, Kind::Cat, [216.5, -59.0, 206.5]);
    let (i, mut cm) = take(&mut p, c);
    cm.on_ground = true;
    let mut g = Goal::Avoid { who: Who::Player, max: 16.0, walk: 0.8, sprint: 1.33, from: None, path: None };
    for _ in 0..20 {
        assert!(!p.s.goal_can_use(&mut g, &mut cm), "flee in Peaceful");
    }
    p.s.mobs.list.put(i, cm);
    // Control: in Normal, the same flee starts.
    let Some(mut p) = probe("normal-cat", "normal") else { return };
    let c = spawn(&mut p, Kind::Cat, [216.5, -59.0, 206.5]);
    let (_, mut cm) = take(&mut p, c);
    cm.on_ground = true;
    let mut g = Goal::Avoid { who: Who::Player, max: 16.0, walk: 0.8, sprint: 1.33, from: None, path: None };
    assert!((0..50).any(|_| p.s.goal_can_use(&mut g, &mut cm)), "no flee in Normal");
}

/// Following the owner: water costs nothing during the goal, then its penalty returns.
#[test]
fn owner_following_swims() {
    let Some(mut p) = probe("owner-follow", "normal") else { return };
    let w = spawn(&mut p, Kind::Wolf, [216.5, -59.0, 220.5]);
    let (i, mut wm) = take(&mut p, w);
    let before = super::nav::mob_malus(&wm, PathType::Water);
    assert_eq!(before, 8.0);
    let mut g = Goal::FollowOwner { speed: 1.0, start: 10.0, stop: 2.0, recalc: 0, old_water: 0.0 };
    p.s.goal_start(&mut g, &mut wm);
    assert_eq!(super::nav::mob_malus(&wm, PathType::Water), 0.0);
    p.s.goal_stop(&mut g, &mut wm);
    assert_eq!(super::nav::mob_malus(&wm, PathType::Water), 8.0);
    p.s.mobs.list.put(i, wm);
}

/// Tamed cat: sits on a lit furnace (not an unlit one).
#[test]
fn cat_sits_on_lit_furnace() {
    let Some(mut p) = probe("cat-goals", "normal") else { return };
    p.run("setblock 212 -59 210 minecraft:furnace[lit=false]\n");
    let c = spawn(&mut p, Kind::Cat, [210.5, -59.0, 210.5]);
    let (i, mut cm) = take(&mut p, c);
    cm.tame = true;
    let mut g = Goal::Surf(SGoal::move_to_block(Mtb::CatSit, 0.8, 8, 1, 0));
    assert!(!p.s.goal_can_use(&mut g, &mut cm), "unlit furnace accepted");
    p.s.mobs.list.put(i, cm);
    p.run("setblock 212 -59 210 minecraft:furnace[lit=true]\n");
    let (i, mut cm) = take(&mut p, c);
    let mut g = Goal::Surf(SGoal::move_to_block(Mtb::CatSit, 0.8, 8, 1, 0));
    assert!(p.s.goal_can_use(&mut g, &mut cm), "lit furnace refused");
    let Goal::Surf(SGoal::MoveToBlock { pos, .. }) = g else { unreachable!() };
    assert_eq!(pos, [212, -59, 210]);
    p.s.mobs.list.put(i, cm);
}

/// Enderman: takes a holdable block (default state carried), puts it down later; the carried block
/// is written and read back.
#[test]
fn enderman_takes_and_places() {
    let Some(mut p) = probe("enderman-goals", "normal") else { return };
    p.run("fill 210 -60 210 214 -60 214 minecraft:grass_block\n");
    let e = spawn(&mut p, Kind::Enderman, [212.5, -59.0, 212.5]);
    let (i, mut em) = take(&mut p, e);
    for _ in 0..400 {
        if em.carried.is_some() {
            break;
        }
        // Height drawn 0..3: the grass blocks are under the feet, the enderman goes down one block.
        em.set_pos_axis(1, -60.0);
        p.s.enderman_take_tick(&mut em);
    }
    let grass = p.s.default_state("minecraft:grass_block");
    assert_eq!(em.carried, Some(grass));
    let mut out = Nbt::Compound(Vec::new());
    p.s.enderman_save_carried(&em, &mut out);
    let mut back = em.clone();
    back.carried = None;
    p.s.enderman_load_carried(&mut back, &out);
    assert_eq!(back.carried, Some(grass));
    em.set_pos_axis(1, -59.0);
    for _ in 0..400 {
        if em.carried.is_none() {
            break;
        }
        p.s.enderman_leave_tick(&mut em);
    }
    assert!(em.carried.is_none(), "block never placed");
    p.s.mobs.list.put(i, em);
}

/// Jockeys: skeleton on spider; new chicken under a baby zombie.
#[test]
fn jockeys() {
    let Some(mut p) = probe("jockeys", "normal") else { return };
    let mut sp = p.s.new_mob(Kind::Spider, [210.5, -59.0, 210.5], 0.0);
    p.s.spider_skeleton_jockey(&mut sp, super::spawn::Reason::SpawnEgg);
    let rider = sp.mount.passengers.first().copied();
    let Some(crate::mobs::mob::Passenger::Mob(sk)) = rider else { panic!("no rider: {rider:?}") };
    let skm = p.s.mob_ref(sk).expect("skeleton added");
    assert_eq!((skm.kind, skm.mount.vehicle), (Kind::Skeleton, Some(sp.id)));
    let mut made = false;
    for _ in 0..3000 {
        let mut z = p.s.new_mob(Kind::Zombie, [220.5, -59.0, 220.5], 0.0);
        let mut g = super::spawn::Group { zombie_baby: Some(true), ..Default::default() };
        p.s.finalize_spawn(&mut z, super::spawn::Reason::SpawnEgg, &mut g);
        if let Some(v) = z.mount.vehicle {
            let c = p.s.mob_ref(v).expect("chicken");
            assert!(c.kind == Kind::Chicken && c.chicken_jockey);
            made = true;
            break;
        }
    }
    assert!(made, "no chicken jockey in 3000 attempts");
}

/// Melee range of the held item (`attack_range`): 2..4 blocks for the mob.
#[test]
fn item_melee_range() {
    let Some(mut p) = probe("melee-range", "normal") else { return };
    let z = spawn(&mut p, Kind::Zombie, [216.5, -59.0, 205.5]);
    let (i, mut zm) = take(&mut p, z);
    let comps = Nbt::Compound(vec![(
        "minecraft:attack_range".into(),
        Nbt::Compound(vec![("min_reach".into(), Nbt::Float(2.0)), ("max_reach".into(), Nbt::Float(4.0))]),
    )]);
    zm.equipment[0] = Some(Stack { id: "minecraft:stick".into(), count: 1, components: Some(comps) });
    // Player at 3 blocks (boxes 2.4 apart): within range; right against: under the minimum range.
    p.run("player 216.5 -59 202.5 0 0\n");
    assert!(p.s.within_melee(&zm, Ent::Player));
    p.run("player 216.5 -59 205.0 0 0\n");
    assert!(!p.s.within_melee(&zm, Ent::Player));
    zm.equipment[0] = None;
    assert!(p.s.within_melee(&zm, Ent::Player));
    p.s.mobs.list.put(i, zm);
}

/// Goals set by the server: zombie (spear 2, crossing 6, doors 1 last), wolf (llama 3),
/// trader (7 flees), creeper (ocelot then cat).
#[test]
fn goal_lists() {
    let Some(mut p) = probe("goal-lists", "normal") else { return };
    let z = spawn(&mut p, Kind::Zombie, [210.5, -59.0, 210.5]);
    let zm = p.s.mob_ref(z).unwrap();
    let g: Vec<(i32, &Goal)> = zm.goals.goals.iter().map(|w| (w.prio, &w.goal)).collect();
    assert!(g.iter().any(|(pr, x)| *pr == 2 && matches!(x, Goal::Spear(_))));
    assert!(g.iter().any(|(pr, x)| *pr == 6 && matches!(x, Goal::Ill(IGoal::VillageWalk { .. }))));
    assert!(matches!(g.last(), Some((1, Goal::Ill(IGoal::BreakDoor { zombie: true, .. })))));
    let w = spawn(&mut p, Kind::Wolf, [212.5, -59.0, 210.5]);
    let wm = p.s.mob_ref(w).unwrap();
    assert!(
        wm.goals
            .goals
            .iter()
            .any(|x| x.prio == 3 && matches!(x.goal, Goal::Avoid { who: Who::Exact(Kind::Llama), .. }))
    );
    let t = spawn(&mut p, Kind::WanderingTrader, [214.5, -59.0, 210.5]);
    let tm = p.s.mob_ref(t).unwrap();
    assert_eq!(tm.goals.goals.iter().filter(|x| matches!(x.goal, Goal::Avoid { .. })).count(), 7);
    let c = spawn(&mut p, Kind::Creeper, [216.5, -59.0, 210.5]);
    let cm = p.s.mob_ref(c).unwrap();
    let av: Vec<Who> = cm
        .goals
        .goals
        .iter()
        .filter_map(|x| if let Goal::Avoid { who, .. } = x.goal { Some(who) } else { None })
        .collect();
    assert_eq!(av, vec![Who::Exact(Kind::Ocelot), Who::Cat]);
    let e = spawn(&mut p, Kind::Enderman, [218.5, -59.0, 210.5]);
    let em = p.s.mob_ref(e).unwrap();
    assert!(em.goals.goals.iter().any(|x| x.prio == 10 && matches!(x.goal, Goal::EndermanLeave)));
    assert!(em.goals.goals.iter().any(|x| x.prio == 11 && matches!(x.goal, Goal::EndermanTake)));
}

/// The drowned (amphibious navigation, therefore "on the ground" for the game) keeps the ability to break
/// doors: read from the NBT, rewritten, kept by `set_can_break_doors`.
#[test]
fn drowned_breaks_doors() {
    let mut d = Mob::new(Kind::Drowned, 1, 1, [0.0; 3], 0.0, JRand::new(1));
    assert!(d.nav.amphibious);
    let nbt = Nbt::Compound(vec![("CanBreakDoors".into(), Nbt::Byte(1))]);
    super::variants::load_extra(&mut d, &nbt);
    assert!(d.can_break_doors && d.nav.can_open_doors);
    let mut out = Nbt::Compound(Vec::new());
    super::variants::save_extra(&d, &mut out);
    assert_eq!(crate::nbtio::int(&out, "CanBreakDoors"), Some(1));
}

// ---------- With a generated flat world ----------

/// Air a creeper (a mob that drowns, unlike the undead) has left after `ticks` ticks sunk at the
/// bottom of a pool, `helmet` on its head. The mob's own random generator is seeded, the AI off: nothing else draws from it.
fn air_after_sinking(tag: &str, helmet: Option<Stack>, ticks: u32) -> i32 {
    let (mut p, _dir) = crate::tests_g3f13::open(tag);
    crate::bench_kit::cmd(&mut p, "fill 40 -60 40 44 -48 44 minecraft:water");
    let mut m = p.s.new_mob(Kind::Creeper, [42.5, -60.0, 42.5], 0.0);
    m.rng = JRand::new(7);
    m.no_ai = true;
    m.persistent = true;
    m.equipment[5] = helmet;
    let id = m.id;
    p.s.add_mob(m);
    for _ in 0..ticks {
        p.s.game_tick();
        p.s.tick += 1;
    }
    p.s.mob_ref(id).expect("the creeper").air
}

/// Respiration on a mob's helmet is a chance, at each tick under water, to keep the point of
/// air; the same helmet without the enchantment loses one point at every tick, and draws
/// nothing. Fails on the code before (a mob lost a point every tick whatever it wore).
#[test]
fn respiration_keeps_a_mobs_air() {
    let helmet = Stack { id: "minecraft:iron_helmet".into(), count: 1, components: None };
    let mut respiring = helmet.clone();
    let level = Nbt::Compound(vec![("minecraft:respiration".into(), Nbt::Int(3))]);
    crate::items::set_component(&mut respiring, "minecraft:enchantments", level);
    let plain = air_after_sinking("mob-air-plain", Some(helmet), 100);
    let kept = air_after_sinking("mob-air-respiration", Some(respiring), 100);
    // Under water from the first tick on: every one of the hundred costs a point.
    assert!(plain <= 205, "the plain helmet's wearer lost too little air: {plain}");
    // Respiration III keeps three points in four: about 75 of the 100 (seeded draws).
    assert!(kept >= plain + 50, "Respiration III left {kept} of the air, the plain helmet {plain}");
}

/// The oxygen bonus is a modeled attribute of a mob: set by a command, saved, read back.
#[test]
fn oxygen_bonus_is_kept_by_a_mob() {
    let mut m = Mob::new(Kind::Zombie, 1, 7, [0.0; 3], 0.0, JRand::new(1));
    assert_eq!(m.attrs.oxygen_attr().value(), 0.0);
    assert!(m.attrs.oxygen.is_none(), "a mob without the bonus pays for the default one");
    let oxygen = m.attrs.by_name_mut("minecraft:oxygen_bonus").expect("modeled");
    oxygen.base = 2.0;
    oxygen.saved = true;
    let saved = m.save();
    let mut n = Mob::new(Kind::Zombie, 2, 8, [0.0; 3], 0.0, JRand::new(1));
    n.load(&saved);
    assert_eq!(n.attrs.oxygen_attr().value(), 2.0);
    assert!(n.attrs.extra.is_empty(), "the oxygen bonus was kept as an unmodeled attribute");
}

/// Writes a structure `id` of one piece covering `bb` into the chunk of its first corner.
fn put_structure(p: &mut Probe, id: &str, bb: [i32; 6]) {
    let (cx, cz) = (bb[0] >> 4, bb[2] >> 4);
    let key = i64::from(cx) & 0xFFFF_FFFF | i64::from(cz) << 32;
    let c = p.s.chunks.get_mut(&(cx, cz)).and_then(|c| c.as_mut()).expect("chunk loaded");
    let piece = Nbt::Compound(vec![("BB".into(), Nbt::IntArray(bb.to_vec()))]);
    let start = Nbt::Compound(vec![("id".into(), Nbt::String(id.into())), ("Children".into(), Nbt::List(vec![piece]))]);
    let structures = Nbt::Compound(vec![
        ("References".into(), Nbt::Compound(vec![(id.into(), Nbt::LongArray(vec![key]))])),
        ("starts".into(), Nbt::Compound(vec![(id.into(), start)])),
    ]);
    crate::nbtio::set(&mut c.root, "structures", structures);
}

/// The cat spawner's second case reads the structure tag `cats_spawn_in` (the witch hut in the
/// game's data), not one fixed structure: a data set that moves a structure in or out of the
/// tag moves its cats with it. Fails on the code before (only the witch hut was ever accepted).
#[test]
fn cats_spawn_in_the_structures_of_the_tag() {
    let (mut p, _dir) = crate::tests_g3f13::open("cat-spawn-structures");
    put_structure(&mut p, "minecraft:swamp_hut", [16, -60, 0, 24, -50, 8]);
    put_structure(&mut p, "minecraft:igloo", [32, -60, 0, 40, -50, 8]);
    let (hut, igloo) = ([20, -55, 4], [36, -55, 4]);
    assert!(p.s.in_cat_spawn_structure(hut), "the witch hut is in the tag of the game's data");
    assert!(!p.s.in_cat_spawn_structure(igloo));
    assert!(!p.s.in_cat_spawn_structure([28, -55, 4]), "between the two: no piece");
    p.s.cmd.locate.tags.insert("minecraft:cats_spawn_in".into(), vec!["minecraft:igloo".into()]);
    assert!(!p.s.in_cat_spawn_structure(hut), "the hut left the tag");
    assert!(p.s.in_cat_spawn_structure(igloo), "the igloo joined it");
}
