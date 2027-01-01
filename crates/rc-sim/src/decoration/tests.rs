//! Decorations on a copy of the test world (`RUSTCRAFT_SOLO_WORLD`): placement, survival, breaking,
//! frames, armor stands, cushions, network data. World absent: tests ignored.

use rc_proto::nbt::Nbt;
use rc_packets::entity::Meta;

use super::DKind;
use crate::blocks::Dir;
use crate::blocks::probe::Probe;
use crate::nbtio;
use crate::other_dimension_send_tests::run;
use crate::player::Stack;
use crate::tests_g3f13::{finish, open};

const BASE: &str = "fill 96 -60 96 115 -60 115 minecraft:stone\nfill 96 -59 96 115 -45 115 minecraft:air\n";

pub(super) fn probe(tag: &str) -> Option<(Probe, std::path::PathBuf)> {
    let (world, data) = (crate::tests::test_world()?, rc_testdata::version_data()?);
    let dir = crate::tests::fresh_copy(&world, tag);
    let mut p = Probe::open(&dir, std::sync::Arc::new(data));
    p.run(BASE);
    p.s.pos = [104.5, -59.0, 104.5];
    p.s.yaw = 0.0;
    p.s.pitch = 0.0;
    p.s.loaded = true;
    p.s.game_mode = 0;
    p.s.life.vit.dead = false;
    for i in 0..p.s.slots.len() {
        p.s.slots[i] = None;
    }
    p.s.life.drops.clear();
    Some((p, dir))
}

pub(super) fn done(p: Probe, dir: std::path::PathBuf) {
    drop(p);
    let _ = std::fs::remove_dir_all(dir);
}

pub(super) fn hold(p: &mut Probe, id: &str, n: i32) {
    let h = 36 + p.s.held as usize;
    p.s.slots[h] = Some(Stack { id: id.to_owned(), count: n, components: None });
}

/// Decorations present (identifier, compound).
pub(super) fn decos(p: &Probe, k: DKind) -> Vec<(i32, Nbt)> {
    p.s.entities
        .values()
        .flat_map(|l| l.iter())
        .filter(|(_, e)| super::kind_of(e) == Some(k))
        .cloned()
        .collect()
}

pub(super) fn dropped(p: &Probe, id: &str) -> i32 {
    p.s.life.drops.iter().filter(|d| d.stack.id == id && !d.is_removed()).map(|d| d.stack.count).sum()
}

pub(super) fn ticks(p: &mut Probe, n: i32) {
    for _ in 0..n {
        p.s.time += 1;
        p.s.deco_tick();
    }
}

pub(super) fn meta_of(p: &Probe, id: i32) -> Vec<(u8, Meta)> {
    p.take_events()
        .into_iter()
        .filter_map(|e| match e {
            rc_client::Event::Entity(rc_client::EntityEvent::Data { id: i, values }) if i == id => Some(values),
            _ => None,
        })
        .flatten()
        .collect()
}

/// Painting on a one-block wall: only a 1 × 1 variant holds; game compound (face,
/// hanging block, center), appearance at the corner of the block with the 3D direction; the wall removed, it
/// drops as an item at the next check (101 ticks), not before.
#[test]
fn painting_placed_survives_and_pops() {
    let Some((mut p, dir)) = probe("deco-painting") else { return };
    p.run("setblock 106 -58 104 minecraft:stone");
    hold(&mut p, "minecraft:painting", 2);
    p.take_events();
    // West face of the block: the painting looks west, hung at 105 -58 104.
    p.s.use_item_on_block([106, -58, 104], Dir::West, [0.0, 0.5, 0.5]);
    let list = decos(&p, DKind::Painting);
    assert_eq!(list.len(), 1, "painting not placed");
    let (id, e) = &list[0];
    assert_eq!(nbtio::int(e, "facing"), Some(1), "2D facing west");
    assert_eq!(e.get("block_pos"), Some(&Nbt::IntArray(vec![105, -58, 104])));
    let (w, h) = p.s.painting_size(e);
    assert_eq!((w, h), (1, 1), "only a 1 × 1 variant holds on a block");
    assert!(p.s.p_tag("minecraft:painting_variant", "minecraft:placeable", e.get("variant").and_then(Nbt::as_str).unwrap()));
    let pos = nbtio::f64s::<3>(e.get("Pos")).unwrap();
    assert_eq!(pos, [105.0 + 0.5 + 0.46875, -57.5, 104.5], "center of the painting against the wall");
    assert_eq!(p.s.slots[36 + p.s.held as usize].as_ref().map(|s| s.count), Some(1), "item consumed");
    let add = p.take_events().into_iter().find_map(|ev| match ev {
        rc_client::Event::Entity(rc_client::EntityEvent::Add(a)) if a.id == *id => Some(a),
        _ => None,
    });
    let add = add.expect("appearance announced");
    assert_eq!(add.pos, [105.0, -58.0, 104.0], "corner of the hanging block");
    assert_eq!(add.data, Dir::West as i32, "3D direction");
    // On the floor: refused (painting only on a wall).
    p.s.use_item_on_block([104, -60, 106], Dir::Up, [0.5, 1.0, 0.5]);
    assert_eq!(decos(&p, DKind::Painting).len(), 1);
    // Wall removed: nothing before the check, then the item drops.
    p.run("setblock 106 -58 104 minecraft:air");
    ticks(&mut p, 100);
    assert_eq!(decos(&p, DKind::Painting).len(), 1, "checked too early");
    ticks(&mut p, 1);
    assert!(decos(&p, DKind::Painting).is_empty(), "painting without support stayed hung");
    assert_eq!(dropped(&p, "minecraft:painting"), 1, "painting item dropped");
    done(p, dir);
}

/// Frame on the floor: item placed (consumed), turned by an eighth; the first hit knocks off
/// the item alone, the second breaks the frame (frame item dropped).
#[test]
fn item_frame_holds_rotates_and_breaks() {
    let Some((mut p, dir)) = probe("deco-frame") else { return };
    hold(&mut p, "minecraft:item_frame", 1);
    p.s.use_item_on_block([105, -60, 105], Dir::Up, [0.5, 1.0, 0.5]);
    let list = decos(&p, DKind::Frame);
    assert_eq!(list.len(), 1, "frame not placed");
    let (id, e) = list[0].clone();
    assert_eq!(nbtio::int(&e, "Facing"), Some(1), "frame turned upwards");
    assert_eq!(nbtio::f32s::<2>(e.get("Rotation")), Some([0.0, -90.0]));
    assert!(p.s.slots[36 + p.s.held as usize].is_none(), "frame consumed");
    hold(&mut p, "minecraft:diamond", 3);
    p.take_events();
    assert!(p.s.deco_interact(id, 0, [0.0; 3], false));
    let e = decos(&p, DKind::Frame)[0].1.clone();
    assert_eq!(e.get("Item").and_then(Stack::from_nbt).map(|s| (s.id, s.count)), Some(("minecraft:diamond".into(), 1)));
    assert_eq!(p.s.slots[36 + p.s.held as usize].as_ref().map(|s| s.count), Some(2));
    assert!(meta_of(&p, id).iter().any(|(i, m)| *i == 9 && matches!(m, Meta::Item(Some(_)))), "item sent");
    assert!(p.s.deco_interact(id, 0, [0.0; 3], false));
    assert_eq!(nbtio::int(&decos(&p, DKind::Frame)[0].1, "ItemRotation"), Some(1));
    assert!(p.s.deco_attacked(id));
    assert_eq!(decos(&p, DKind::Frame).len(), 1, "the frame stays on the first hit");
    assert_eq!(dropped(&p, "minecraft:diamond"), 1);
    assert!(p.s.deco_attacked(id));
    assert!(decos(&p, DKind::Frame).is_empty());
    assert_eq!(dropped(&p, "minecraft:item_frame"), 1);
    done(p, dir);
}

/// A painting is not hung across the world border; wholly inside, it holds.
#[test]
fn a_painting_is_not_hung_across_the_border() {
    let Some((mut p, dir)) = probe("deco-painting-border") else { return };
    p.run("fill 106 -58 103 106 -57 106 minecraft:stone\n");
    let src = p.s.server_source();
    assert!(p.s.perform(src, "worldborder center 100.0 100.0").0);
    let variant = ("minecraft:painting/variant".to_owned(), Nbt::String("minecraft:fighters".into()));
    // Four blocks wide, from z = 103 to z = 107: the first border ends at 106, the second at 107.
    for (size, hung) in [(12, 0), (14, 1)] {
        let src = p.s.server_source();
        assert!(p.s.perform(src, &format!("worldborder set {size}")).0);
        let components = Some(Nbt::Compound(vec![variant.clone()]));
        p.s.slots[36 + p.s.held as usize] = Some(Stack { id: "minecraft:painting".into(), count: 1, components });
        p.s.use_item_on_block([106, -58, 104], Dir::West, [0.0, 0.5, 0.5]);
        assert_eq!(decos(&p, DKind::Painting).len(), hung, "border of {size}");
    }
    done(p, dir);
}

/// Armor stand: placed on top, turned by an eighth of a turn; helmet placed on click;
/// a hit makes it wobble (event 32), a second within 5 ticks breaks it (stand and
/// helmet dropped).
#[test]
fn armor_stand_equips_and_breaks_in_two_hits() {
    let Some((mut p, dir)) = probe("deco-stand") else { return };
    p.s.yaw = 30.0;
    hold(&mut p, "minecraft:armor_stand", 1);
    p.s.use_item_on_block([106, -60, 106], Dir::Up, [0.5, 1.0, 0.5]);
    let list = decos(&p, DKind::Stand);
    assert_eq!(list.len(), 1, "stand not placed");
    let (id, e) = list[0].clone();
    assert_eq!(nbtio::f64s::<3>(e.get("Pos")), Some([106.5, -59.0, 106.5]));
    // 30 − 180 = −150 → rounded to the eighth: −135.
    assert_eq!(nbtio::f32s::<2>(e.get("Rotation")), Some([-135.0, 0.0]));
    // Second placement at the same spot: refused (entity in the box).
    hold(&mut p, "minecraft:armor_stand", 1);
    p.s.use_item_on_block([106, -60, 106], Dir::Up, [0.5, 1.0, 0.5]);
    assert_eq!(decos(&p, DKind::Stand).len(), 1);
    hold(&mut p, "minecraft:diamond_helmet", 1);
    assert!(p.s.deco_interact(id, 0, [0.0, 1.8, 0.0], false));
    let e = decos(&p, DKind::Stand)[0].1.clone();
    assert_eq!(e.get("equipment").and_then(|q| q.get("head")).and_then(Stack::from_nbt).map(|s| s.id), Some("minecraft:diamond_helmet".into()));
    assert!(p.s.slots[36 + p.s.held as usize].is_none(), "helmet passed to the stand");
    p.take_events();
    // Whatever the saved world's age: in its first 5 ticks the first hit already breaks a stand.
    p.s.time = 1_000;
    p.s.mobs.attack_ticker = 100;
    assert!(p.s.deco_attacked(id));
    let shook = p.take_events().iter().any(|ev| {
        matches!(ev, rc_client::Event::Entity(rc_client::EntityEvent::Event { id: i, event: 32 }) if *i == id)
    });
    assert!(shook, "event 32 missing");
    assert_eq!(decos(&p, DKind::Stand).len(), 1, "broken on the first hit");
    p.s.time += 3;
    p.s.mobs.attack_ticker = 100;
    assert!(p.s.deco_attacked(id));
    assert!(decos(&p, DKind::Stand).is_empty(), "not broken on the second hit");
    assert_eq!(dropped(&p, "minecraft:armor_stand"), 1);
    assert_eq!(dropped(&p, "minecraft:diamond_helmet"), 1);
    done(p, dir);
}

/// G5-F04: an armor stand is a living entity: a mace smash on it stops the fall (vertical speed
/// 0.01, level event 2013) and resets the fall distance, so no fall damage on landing; with Wind
/// Burst the player is launched again.
#[test]
fn armor_stand_takes_mace_smash() {
    let Some((mut p, dir)) = probe("deco-stand-mace") else { return };
    hold(&mut p, "minecraft:armor_stand", 1);
    p.s.use_item_on_block([106, -60, 106], Dir::Up, [0.5, 1.0, 0.5]);
    let id = decos(&p, DKind::Stand)[0].0;
    // Whatever the saved world's age: in its first 5 ticks the first hit already breaks a stand.
    p.s.time = 1_000;
    let smash = |p: &mut Probe, mace: Stack| {
        p.s.slots[36 + p.s.held as usize] = Some(mace);
        p.s.equipment_tick();
        p.s.on_ground = false;
        p.s.life.vit.fall = 10.0;
        p.s.mobs.attack_ticker = 100;
        p.s.mobs.player_vel = [0.0; 3];
        p.take_events();
        assert!(p.s.deco_attacked(id));
        p.take_events()
    };
    let ev = smash(&mut p, Stack { id: "minecraft:mace".into(), count: 1, components: None });
    assert_eq!(p.s.life.vit.fall, 0.0, "fall not reset");
    assert_eq!(p.s.mobs.player_vel[1], f64::from(0.01f32), "fall not stopped");
    assert!(ev.iter().any(|e| matches!(e, rc_client::Event::LevelEvent { kind: 2013, .. })), "level event");
    assert_eq!(decos(&p, DKind::Stand).len(), 1, "broken on the first hit");
    p.s.time += 10;
    let mut burst = Stack { id: "minecraft:mace".into(), count: 1, components: None };
    let fields = vec![("minecraft:wind_burst".to_owned(), Nbt::Int(1))];
    crate::items::set_component(&mut burst, "minecraft:enchantments", Nbt::Compound(fields.into_iter().collect()));
    smash(&mut p, burst);
    assert!(p.s.mobs.player_vel[1] > 0.5, "player not launched: {:?}", p.s.mobs.player_vel);
    done(p, dir);
}

/// Cushion: placed on top of a block with the item's color; refused on a side;
/// anchor removed, it drops as an item at the check; network data: color (index 8).
#[test]
fn cushion_needs_an_anchor() {
    let Some((mut p, dir)) = probe("deco-cushion") else { return };
    p.run("setblock 106 -59 104 minecraft:stone");
    hold(&mut p, "minecraft:red_cushion", 1);
    p.s.use_item_on_block([106, -59, 104], Dir::West, [0.0, 0.5, 0.5]);
    assert!(decos(&p, DKind::Cushion).is_empty(), "placed on a side");
    p.take_events();
    p.s.use_item_on_block([106, -59, 104], Dir::Up, [0.5, 1.0, 0.5]);
    let list = decos(&p, DKind::Cushion);
    assert_eq!(list.len(), 1, "cushion not placed");
    let (id, e) = list[0].clone();
    assert_eq!(e.get("color").and_then(Nbt::as_str), Some("red"));
    assert_eq!(nbtio::f64s::<3>(e.get("Pos")), Some([106.5, -58.0, 104.5]));
    assert!(meta_of(&p, id).iter().any(|(i, m)| *i == 8 && *m == Meta::Variant(14, 43)), "color sent");
    p.run("setblock 106 -59 104 minecraft:air");
    ticks(&mut p, 101);
    assert!(decos(&p, DKind::Cushion).is_empty(), "cushion without anchor stayed");
    assert_eq!(dropped(&p, "minecraft:red_cushion"), 1);
    done(p, dir);
}

/// Lightning on a cushion: destroyed at once, its item dropped invulnerable for 20 ticks, so the
/// bolt's next strike cannot burn it, as in the game. Before, lightning left cushions alone.
#[test]
fn cushion_struck_by_lightning_drops_an_item_the_bolt_spares() {
    let Some((mut p, dir)) = probe("deco-cushion-lightning") else { return };
    hold(&mut p, "minecraft:red_cushion", 1);
    p.s.use_item_on_block([106, -60, 104], Dir::Up, [0.5, 1.0, 0.5]);
    assert_eq!(decos(&p, DKind::Cushion).len(), 1, "cushion placed");
    p.s.pos = [100.5, -59.0, 112.5];
    p.s.spawn_lightning([106.5, -59.0, 104.5], false);
    // An orb at rest beside it, and one (of another value, so not merged) whose fire counter was
    // saved below 0.
    p.s.spawn_orbs([106.5, -59.0, 104.5], 3);
    p.s.spawn_orbs([106.5, -59.0, 104.5], 7);
    let orbs = p.s.life.orbs.len();
    p.s.life.orbs[orbs - 1].fire = -1;
    // First tick: the cushion is struck; second: the bolt strikes again what stands there.
    p.s.bolts_tick();
    assert!(decos(&p, DKind::Cushion).is_empty(), "cushion struck");
    // Each strike adds a fire tick, as for any entity, and a counter brought to 0 lights 8 s of
    // fire; the 5 points then destroy the orbs. Before, items and orbs took the damage only.
    let struck: Vec<(i32, bool)> = p.s.life.orbs[orbs - 2..orbs].iter().map(|o| (o.fire, o.is_removed())).collect();
    assert_eq!(struck, [(1, true), (160, true)], "orb at rest; orb saved at -1");
    p.s.bolts_tick();
    assert_eq!(dropped(&p, "minecraft:red_cushion"), 1, "item burnt by the bolt");
    let item = p.s.life.drops.iter().find(|d| d.stack.id == "minecraft:red_cushion").expect("item");
    assert_eq!(item.common.invulnerable_time, 20, "invulnerable for 20 ticks (no item tick yet)");
    // A dropped item rests at 0: the second strike leaves it 1 tick of fire, never 8 s.
    assert_eq!(item.fire, 1, "one strike on the dropped item");
    done(p, dir);
}

/// Lightning on decorations as the game gives it: a mannequin, a living entity, gets one more
/// fire tick then 5 points of lightning damage; an armor stand and an item frame have no
/// lightning reaction (nor paintings and lead knots). A mannequin saved at −1 fire catches 8 s of fire and burns:
/// shown burning to the clients, one point every 20 ticks once the lightning's hurt cooldown is
/// over, then shown out at 0; the one at rest burns for its single tick, never shown. Before,
/// lightning left mannequins alone.
#[test]
fn lightning_strikes_mannequins_and_spares_armor_stands() {
    let Some((mut p, dir)) = probe("deco-lightning") else { return };
    let mut src = p.s.player_source();
    src.level = 4;
    // No rain to put the fire out, and no fire blocks from the bolt (easy difficulty; the
    // command is refused when the world is already easy).
    let _ = p.s.perform(src.clone(), "difficulty easy");
    assert!(p.s.level.difficulty_id() < 2, "the bolt would set blocks on fire");
    for c in [
        "weather clear",
        "summon minecraft:mannequin 104.5 -59 104.5",
        "summon minecraft:mannequin 105.5 -59 104.5 {Fire:-1s}",
        "summon minecraft:armor_stand 104.5 -59 105.5",
        "summon minecraft:item_frame 103.5 -59.0 105.5 {Facing:1b,block_pos:[I;103,-59,105]}",
    ] {
        let (ok, _) = p.s.perform(src.clone(), c);
        assert!(ok, "command refused: {c}");
    }
    let spared = |p: &Probe| (decos(p, DKind::Stand), decos(p, DKind::Frame));
    let spared_before = spared(&p);
    assert_eq!((spared_before.0.len(), spared_before.1.len()), (1, 1), "armor stand and frame summoned");
    p.s.pos = [100.5, -59.0, 112.5];
    p.s.spawn_lightning([104.5, -59.0, 104.5], false);
    p.s.bolts_tick();
    let mannequin = |p: &Probe, x: f64| {
        let all = decos(p, DKind::Mannequin);
        let (id, e) = all.into_iter().find(|(_, e)| nbtio::f64s::<3>(e.get("Pos")).is_some_and(|q| q[0] == x)).expect("mannequin");
        let health = match e.get("Health") {
            Some(Nbt::Float(h)) => *h,
            _ => 20.0,
        };
        (id, super::mannequin::fire_ticks(&e), health)
    };
    let (rested, burning) = (mannequin(&p, 104.5), mannequin(&p, 105.5));
    assert_eq!((rested.1, rested.2), (1, 15.0), "mannequin at rest: one fire tick, 5 points");
    assert_eq!((burning.1, burning.2), (160, 15.0), "mannequin saved at -1: 8 s of fire, 5 points");
    assert_eq!(spared(&p), spared_before, "armor stand and frame untouched");
    let _ = p.take_events();
    ticks(&mut p, 161);
    let shown: Vec<Meta> = meta_of(&p, burning.0).into_iter().filter(|(i, _)| *i == 0).map(|(_, v)| v).collect();
    assert_eq!(shown, [Meta::Byte(1), Meta::Byte(0)], "shown burning, then out");
    // Hurt at 160 (refused: the lightning's cooldown), then at 140, 120 … 20: seven points.
    assert_eq!((mannequin(&p, 105.5).1, mannequin(&p, 105.5).2), (0, 8.0), "burnt out after 8 s");
    assert_eq!((mannequin(&p, 104.5).1, mannequin(&p, 104.5).2), (0, 15.0), "the one at rest burnt one tick");
    done(p, dir);
}

/// Bench (`cargo test --release -p rc-sim --lib -- --ignored bench_living_decoration_fire_tick --nocapture`):
/// cost per tick of the fire counter of a mannequin and of an armor stand at rest (the usual
/// case: one field read, what every stand pays each tick since stands burn too) and of a
/// burning mannequin (countdown, flag, rain test, write back).
#[test]
#[ignore]
fn bench_living_decoration_fire_tick() {
    let Some((mut p, dir)) = probe("deco-fire-bench") else { return };
    let mut src = p.s.player_source();
    src.level = 4;
    for c in [
        "weather clear",
        "summon minecraft:mannequin 104.5 -59 104.5",
        "summon minecraft:armor_stand 106.5 -59 104.5 {ShowArms:1b,CustomName:\"stand\"}",
    ] {
        let (ok, _) = p.s.perform(src.clone(), c);
        assert!(ok, "command refused: {c}");
    }
    let i = p.s.deco.live.iter().position(|l| l.kind == DKind::Mannequin).expect("mannequin");
    let stand = p.s.deco.live.iter().position(|l| l.kind == DKind::Stand).expect("armor stand");
    let n = 2_000_000u32;
    for (what, k) in [("mannequin", i), ("armor stand", stand)] {
        let t = std::time::Instant::now();
        for _ in 0..n {
            p.s.living_fire_tick(std::hint::black_box(k), k == stand, false);
        }
        eprintln!("{what} fire tick at rest: {:.1} ns", t.elapsed().as_nanos() as f64 / f64::from(n));
    }
    let m = 100_000u32;
    let t = std::time::Instant::now();
    for _ in 0..m {
        // Kept burning between 2 and 19 so no hurt happens: the counter's own work only.
        p.s.deco_edit_at(i, |e| nbtio::set(e, "Fire", Nbt::Short(19)));
        p.s.living_fire_tick(std::hint::black_box(i), false, false);
    }
    eprintln!("mannequin fire tick burning (with a write to set it): {:.1} ns", t.elapsed().as_nanos() as f64 / f64::from(m));
    eprintln!("decoration registry entry: {} bytes", std::mem::size_of::<super::Live>());
    done(p, dir);
}

/// Cushion: the player sits on it (seat 0.35 below the top of the cushion… minus the attachment),
/// announced as passenger; sneaking, they get up onto the top of the cushion, re-ride delay of 60.
#[test]
fn cushion_seats_the_player() {
    let Some((mut p, dir)) = probe("deco-seat") else { return };
    hold(&mut p, "minecraft:blue_cushion", 1);
    p.s.use_item_on_block([105, -60, 105], Dir::Up, [0.5, 1.0, 0.5]);
    let (id, _) = decos(&p, DKind::Cushion)[0].clone();
    p.take_events();
    // Sneaking: no seat.
    assert!(p.s.deco_interact(id, 0, [0.0; 3], true));
    assert_eq!(p.s.deco.seat, None);
    assert!(p.s.deco_interact(id, 0, [0.0; 3], false));
    assert_eq!(p.s.deco.seat, Some(id));
    let player = p.s.player_id;
    let mounted = p.take_events().iter().any(|ev| {
        matches!(ev, rc_client::Event::Entity(rc_client::EntityEvent::Passengers { vehicle, passengers })
            if *vehicle == id && passengers == &vec![player])
    });
    assert!(mounted, "passenger not announced");
    p.s.teleport = None;
    ticks(&mut p, 1);
    assert_eq!(p.s.pos, [105.5, -59.0 + 0.25 - 0.6, 105.5], "seated position");
    p.s.sneaking = true;
    ticks(&mut p, 1);
    assert_eq!(p.s.deco.seat, None, "sneaking without getting up");
    assert_eq!(p.s.pos, [105.5, -58.75, 105.5], "placed on the cushion");
    // The forced dismount of the player from their vehicle resets the player's delay to 0 after the 60 of a passenger removal.
    assert_eq!(p.s.mobs.mounts.riding.boarding_cooldown, 0);
    done(p, dir);
}

/// Armor stand on a removed pillar: it falls to the ground (gravity 0.08, drag 0.98)
/// and stays there, resting velocity −0.0784.
#[test]
fn armor_stand_falls_when_its_support_goes() {
    let Some((mut p, dir)) = probe("deco-stand-fall") else { return };
    p.run("fill 106 -59 106 106 -56 106 minecraft:stone");
    hold(&mut p, "minecraft:armor_stand", 1);
    p.s.use_item_on_block([106, -56, 106], Dir::Up, [0.5, 1.0, 0.5]);
    let (id, e) = decos(&p, DKind::Stand)[0].clone();
    assert_eq!(nbtio::f64s::<3>(e.get("Pos")).map(|v| v[1]), Some(-55.0));
    ticks(&mut p, 3);
    assert_eq!(nbtio::f64s::<3>(decos(&p, DKind::Stand)[0].1.get("Pos")).map(|v| v[1]), Some(-55.0), "placed, it does not move");
    p.run("fill 106 -59 106 106 -56 106 minecraft:air");
    ticks(&mut p, 60);
    let e = decos(&p, DKind::Stand).into_iter().find(|(i, _)| *i == id).expect("stand").1;
    assert_eq!(nbtio::f64s::<3>(e.get("Pos")).map(|v| v[1]), Some(-59.0), "not on the ground");
    assert_eq!(nbtio::int(&e, "OnGround"), Some(1));
    assert_eq!(nbtio::motion(e.get("Motion")).map(|v| v[1]), Some(-0.08 * f64::from(0.98f32)));
    done(p, dir);
}

/// Explosion that touches block-like entities: painting broken (item dropped); without that, or
/// direct source in water, it stays. Water at the center does not count (only the direct
/// source), and an explosion by a creative player drops nothing.
#[test]
fn explosion_breaks_hanging_things() {
    use crate::mobs::mob::Ent;
    let Some((mut p, dir)) = probe("deco-boom") else { return };
    p.run("setblock 106 -58 104 minecraft:stone");
    hold(&mut p, "minecraft:painting", 2);
    p.s.use_item_on_block([106, -58, 104], Dir::West, [0.0, 0.5, 0.5]);
    assert_eq!(decos(&p, DKind::Painting).len(), 1);
    p.s.deco_explosion([103.5, -58.0, 104.5], 4.0, "minecraft:explosion", None, false, false);
    assert_eq!(decos(&p, DKind::Painting).len(), 1, "explosion without block-like entities");
    p.s.deco_explosion([103.5, -58.0, 104.5], 4.0, "minecraft:explosion", None, true, true);
    assert_eq!(decos(&p, DKind::Painting).len(), 1, "direct source in water");
    p.run("setblock 103 -58 104 minecraft:water");
    p.s.deco_explosion([103.5, -58.0, 104.5], 4.0, "minecraft:explosion", None, false, true);
    assert!(decos(&p, DKind::Painting).is_empty(), "water at the center, dry source: painting stayed");
    assert_eq!(dropped(&p, "minecraft:painting"), 1);
    // Player author in creative: broken, nothing drops.
    p.run("setblock 103 -58 104 minecraft:air");
    p.s.use_item_on_block([106, -58, 104], Dir::West, [0.0, 0.5, 0.5]);
    assert_eq!(decos(&p, DKind::Painting).len(), 1);
    p.s.game_mode = 1;
    p.s.deco_explosion([103.5, -58.0, 104.5], 4.0, "minecraft:player_explosion", Some(Ent::Player), false, true);
    assert!(decos(&p, DKind::Painting).is_empty());
    assert_eq!(dropped(&p, "minecraft:painting"), 1, "item dropped for a creative author");
    done(p, dir);
}

/// Support in an unloaded neighbouring chunk: the entity is not simulated ("entity ticking"),
/// the painting stays hung instead of reading void.
#[test]
fn hanging_waits_for_loaded_neighbours() {
    let Some((mut p, dir)) = probe("deco-edge") else { return };
    p.run("fill 80 -40 80 127 -40 127 minecraft:air");
    p.run("setblock 112 -58 104 minecraft:stone");
    hold(&mut p, "minecraft:painting", 1);
    p.s.use_item_on_block([112, -58, 104], Dir::West, [0.0, 0.5, 0.5]);
    assert_eq!(decos(&p, DKind::Painting).len(), 1, "painting not placed");
    // The wall's chunk (7, 6) leaves memory; the painting's chunk (6, 6) stays simulated.
    assert!(p.s.chunks.remove(&(7, 6)).is_some());
    ticks(&mut p, 202);
    assert_eq!(decos(&p, DKind::Painting).len(), 1, "painting fell: support read in an absent chunk");
    assert_eq!(dropped(&p, "minecraft:painting"), 0);
    done(p, dir);
}

/// Sitting on a cushion: a `/tp` makes them get off (they stay at the arrival point), switching
/// to spectator too (placed on the cushion); a seated player does not take a portal.
#[test]
fn cushion_seat_cleared_by_teleport_and_spectator() {
    let Some((mut p, dir)) = probe("deco-seat-tp") else { return };
    hold(&mut p, "minecraft:blue_cushion", 1);
    p.s.use_item_on_block([105, -60, 105], Dir::Up, [0.5, 1.0, 0.5]);
    let (id, _) = decos(&p, DKind::Cushion)[0].clone();
    assert!(p.s.deco_interact(id, 0, [0.0; 3], false));
    assert_eq!(p.s.deco.seat, Some(id));
    let mut src = p.s.player_source();
    src.level = 4;
    let (ok, _) = p.s.perform(src.clone(), "tp @s 110 -59 110");
    assert!(ok, "teleportation refused");
    assert_eq!(p.s.deco.seat, None, "still seated after /tp");
    p.s.teleport = None;
    ticks(&mut p, 3);
    // Integer coordinates centered on the block (position argument of the game).
    assert_eq!(p.s.pos, [110.5, -59.0, 110.5], "brought back onto the cushion");
    let (ok, _) = p.s.perform(src, "tp @s 105.5 -59 106.5");
    assert!(ok);
    p.s.teleport = None;
    assert!(p.s.deco_interact(id, 0, [0.0; 3], false));
    assert_eq!(p.s.deco.seat, Some(id), "no new seat");
    p.s.set_game_mode(3);
    assert_eq!(p.s.deco.seat, None, "spectator still seated");
    assert_eq!(p.s.pos, [105.5, -58.75, 105.5], "placed on the cushion");
    done(p, dir);
}

/// Frame that arrived with a fresh chunk (End ship): registered, hence breakable.
#[test]
fn generated_frame_is_registered() {
    let Some((mut p, dir)) = probe("deco-gen") else { return };
    p.s.deco_adopt(&[(6, 6)]);
    let frame = Nbt::Compound(vec![
        ("id".into(), Nbt::String("minecraft:item_frame".into())),
        ("Pos".into(), Nbt::List(vec![Nbt::Double(105.5), Nbt::Double(-59.0 + 0.03125), Nbt::Double(105.5)])),
        ("Facing".into(), Nbt::Byte(1)),
        ("block_pos".into(), Nbt::IntArray(vec![105, -59, 105])),
    ]);
    p.s.gen_arrived(vec![((6, 6), vec![frame])], Vec::new(), Vec::new());
    let (id, _) = decos(&p, DKind::Frame)[0].clone();
    assert!(p.s.deco_attacked(id), "generated frame outside the registry");
    assert!(decos(&p, DKind::Frame).is_empty(), "generated frame not broken");
    done(p, dir);
}

/// Name tag on an armor stand: name set (data 2), tag consumed.
#[test]
fn name_tag_names_an_armor_stand() {
    let Some((mut p, dir)) = probe("deco-tag") else { return };
    hold(&mut p, "minecraft:armor_stand", 1);
    p.s.use_item_on_block([106, -60, 106], Dir::Up, [0.5, 1.0, 0.5]);
    let (id, _) = decos(&p, DKind::Stand)[0].clone();
    hold(&mut p, "minecraft:name_tag", 1);
    let name = Nbt::String("Welcome".into());
    crate::items::set_component(p.s.slots[36 + p.s.held as usize].as_mut().unwrap(), "minecraft:custom_name", name.clone());
    p.take_events();
    assert!(p.s.deco_interact(id, 0, [0.0, 1.0, 0.0], false));
    assert_eq!(decos(&p, DKind::Stand)[0].1.get("CustomName"), Some(&name), "name missing");
    assert!(meta_of(&p, id).contains(&(2, Meta::Text(Some(name)))), "name not sent");
    assert!(p.s.slots[36 + p.s.held as usize].is_none(), "tag not consumed");
    done(p, dir);
}

/// Frame behind a conductive block: the comparator reads rotation % 8 + 1 with an item, 0
/// without; each click changes the reading.
#[test]
fn comparator_reads_item_frame() {
    let Some((mut p, dir)) = probe("deco-comparator") else { return };
    p.run("setblock 106 -59 104 minecraft:stone");
    p.run("setblock 105 -59 104 minecraft:comparator[facing=east]");
    hold(&mut p, "minecraft:item_frame", 1);
    p.s.use_item_on_block([106, -59, 104], Dir::East, [1.0, 0.5, 0.5]);
    let (id, _) = decos(&p, DKind::Frame)[0].clone();
    let c = [105, -59, 104];
    let input = |p: &Probe| p.s.comparator_input(c, p.s.get(c));
    assert_eq!(input(&p), 0, "empty frame");
    hold(&mut p, "minecraft:diamond", 1);
    assert!(p.s.deco_interact(id, 0, [0.0; 3], false));
    assert_eq!(input(&p), 1, "item placed, rotation 0");
    assert!(p.s.deco_interact(id, 0, [0.0; 3], false));
    assert!(p.s.deco_interact(id, 0, [0.0; 3], false));
    assert_eq!(input(&p), 3, "rotation 2");
    done(p, dir);
}

/// Mannequin profile: name alone → partial profile (name present, no id or properties, empty
/// appearance); name and id → full profile; empty compound → default, nothing sent.
#[test]
fn mannequin_profile_bytes() {
    let n = super::profile_bytes(&Nbt::String("Notch".into())).unwrap();
    assert_eq!(n, [0, 1, 5, b'N', b'o', b't', b'c', b'h', 0, 0, 0, 0, 0, 0]);
    let full = Nbt::Compound(vec![
        ("name".into(), Nbt::String("A".into())),
        ("id".into(), Nbt::IntArray(vec![0, 0, 0, 7])),
        ("model".into(), Nbt::String("slim".into())),
    ]);
    let mut want = vec![1];
    want.extend_from_slice(&7u128.to_be_bytes());
    want.extend_from_slice(&[1, b'A', 0, 0, 0, 0, 1, 1]);
    assert_eq!(super::profile_bytes(&full).unwrap(), want);
    assert_eq!(super::profile_bytes(&Nbt::Compound(Vec::new())), None);
}

/// `/summon` of a frame: registered, hence breakable like a placed frame.
#[test]
fn summoned_frame_is_simulated() {
    let Some((mut p, dir)) = probe("deco-summon") else { return };
    let mut src = p.s.player_source();
    src.level = 4;
    let (ok, _) = p.s.perform(src, "summon minecraft:item_frame 105.5 -59.0 105.5 {Facing:1b,block_pos:[I;105,-59,105]}");
    assert!(ok, "summon refused");
    let (id, _) = decos(&p, DKind::Frame)[0].clone();
    assert!(p.s.deco_attacked(id));
    assert!(decos(&p, DKind::Frame).is_empty(), "summoned frame not broken");
    assert_eq!(dropped(&p, "minecraft:item_frame"), 1);
    done(p, dir);
}

/// Mannequin read from the world: hidden layers removed from the mask, description hidden, immobile.
#[test]
fn mannequin_meta_from_nbt() {
    let Some((p, dir)) = probe("deco-mannequin") else { return };
    let e = Nbt::Compound(vec![
        ("id".into(), Nbt::String("minecraft:mannequin".into())),
        ("hidden_layers".into(), Nbt::List(vec![Nbt::String("cape".into()), Nbt::String("hat".into())])),
        ("immovable".into(), Nbt::Byte(1)),
        ("hide_description".into(), Nbt::Byte(1)),
        ("pose".into(), Nbt::String("crouching".into())),
    ]);
    let mut v = Vec::new();
    p.s.deco_meta(&e, &mut v);
    assert!(v.contains(&(16, Meta::Byte(0x7F & !0x41))));
    assert!(v.contains(&(18, Meta::Bool(true))));
    assert!(v.contains(&(19, Meta::Text(None))));
    assert!(v.contains(&(6, Meta::Pose(5))));
    done(p, dir);
}

/// Boxes: 2 × 2 painting shifted half a block left and up, frame with enlarged map.
#[test]
fn hanging_boxes_follow_the_game() {
    let b = super::painting_box([0, 0, 0], Dir::North, 2, 2);
    // North: left = west (−x); wall south of the block (z + 0.5 + 0.46875).
    assert_eq!(b.min, [-1.0, 0.0, 0.5 + 0.46875 - 0.03125]);
    assert_eq!(b.max, [1.0, 2.0, 0.5 + 0.46875 + 0.03125]);
    let f = super::frame_box([0, 0, 0], Dir::Up, true);
    assert_eq!(f.min, [0.0, 0.03125 - 0.03125, 0.0]);
    assert_eq!(f.max, [1.0, 0.0625, 1.0]);
}

/// A decoration removed in play (support gone, broken, blown up) leaves the identifier index and
/// its scores, as with `/kill`. Before, every frame looked up once then broken stayed in the index
/// for the whole session, and its score on the board.
#[test]
fn a_removed_decoration_leaves_the_index_and_the_scoreboard() {
    let (mut p, dir) = open("deco-index-forget");
    run(&mut p, "scoreboard objectives add hits dummy");
    run(&mut p, "summon minecraft:item_frame 20.5 -59.96875 6.5 {Facing:1b,block_pos:[I;20,-60,6]}");
    run(&mut p, "scoreboard players set @e[type=minecraft:item_frame] hits 3");
    let (id, e) = decos(&p, DKind::Frame)[0].clone();
    let uuid = nbtio::uuid(e.get("UUID")).expect("UUID");
    assert_eq!(p.s.kept_index.find_uuid(&p.s.entities, uuid), Some(id));
    assert!(p.s.kept_index.raw_hint(id).is_some(), "setup: frame not indexed");
    assert!(p.s.cmd.scores.has_entries(), "setup: no score");
    p.s.deco_remove(id);
    assert_eq!(p.s.kept_index.raw_hint(id), None, "removed frame still indexed");
    assert!(!p.s.cmd.scores.has_entries(), "score of a removed frame kept");
    finish(p, dir);
}

/// A blast breaks a fixed frame only when a creative player caused it, and nothing drops then; the
/// ordinary frame beside it breaks with its item whoever caused it. The same author breaks what is
/// invulnerable, without loot. Before, any blast destroyed fixed frames and their items, and a
/// creative player's blast spared an invulnerable stand and gave the loot of an invulnerable frame.
#[test]
fn a_fixed_frame_yields_only_to_a_creative_players_blast() {
    use crate::mobs::mob::Ent;
    for borrow in [false, true] {
        let (mut p, dir) = open(&format!("deco-fixed-blast-{borrow}"));
        p.s.deco.switches.explosion_borrow = borrow;
        let frame = |p: &mut Probe, x: i32, kind: &str, protection: &str| {
            let own = format!("Facing:1b,{protection}:1b,block_pos:[I;{x},-60,6],Item:{{id:\"minecraft:diamond\",count:1}}");
            run(p, &format!("summon minecraft:{kind} {x}.5 -59.96875 6.5 {{{own}}}"));
        };
        let blast = |p: &mut Probe, by: Option<Ent>| {
            p.s.deco_explosion([22.5, -59.5, 8.5], 4.0, "minecraft:explosion", by, false, true);
        };
        frame(&mut p, 20, "item_frame", "Fixed");
        frame(&mut p, 21, "glow_item_frame", "Fixed");
        frame(&mut p, 22, "item_frame", "Silent");
        blast(&mut p, None);
        assert_eq!((dropped(&p, "minecraft:item_frame"), dropped(&p, "minecraft:diamond")), (1, 1), "ordinary frame");
        p.s.game_mode = 0;
        blast(&mut p, Some(Ent::Player));
        let fixed: Vec<_> = decos(&p, DKind::Frame).into_iter().chain(decos(&p, DKind::GlowFrame)).collect();
        assert_eq!(fixed.len(), 2, "fixed frames broken (read in place: {borrow})");
        assert!(fixed.iter().all(|(_, e)| e.get("Item").is_some()), "a fixed frame lost its item");

        frame(&mut p, 23, "item_frame", "Invulnerable");
        run(&mut p, "summon minecraft:armor_stand 24.5 -60 6.5 {Invulnerable:1b}");
        p.s.life.drops.clear();
        p.s.game_mode = 1;
        blast(&mut p, Some(Ent::Player));
        let left = [DKind::Frame, DKind::GlowFrame, DKind::Stand].map(|k| decos(&p, k).len());
        assert_eq!(left, [0, 0, 0], "left standing by a creative player's blast (read in place: {borrow})");
        assert!(p.s.life.drops.is_empty(), "loot of a creative player's blast");
        finish(p, dir);
    }
}

/// A painting read with its block up to 16 blocks from its position is felt where it hangs: saved
/// in chunk 0, hung in chunk 1, it reaches into chunk 2. Before, its position's chunk set it aside.
#[test]
fn a_painting_hung_far_from_its_position_is_felt_where_it_hangs() {
    let (mut p, dir) = open("deco-far-anchor");
    p.s.deco_spawn(Nbt::Compound(vec![
        ("id".into(), Nbt::String("minecraft:painting".into())),
        ("Pos".into(), super::dbl([15.5, -59.5, 6.5])),
        ("facing".into(), Nbt::Byte(0)),
        ("block_pos".into(), Nbt::IntArray(vec![30, -60, 6])),
        ("variant".into(), Nbt::String("minecraft:fighters".into())),
    ]));
    let felt = |x: f64, living: bool| {
        let cell = rc_physics::Aabb { min: [x, -60.0, 6.0], max: [x + 1.0, -59.0, 7.0] };
        p.s.deco_trigger_count(&cell, living)
    };
    // Four blocks wide, turned south: x 29 to 33.
    assert_eq!([28.0, 29.0, 32.0, 33.0].map(|x| felt(x, false)), [0, 1, 1, 0]);
    assert_eq!(felt(32.0, true), 0, "a painting is not living");
    finish(p, dir);
}

/// The saved block of an attached entity counts below 16 blocks from its position; a corrupt one
/// as far as the integers go falls back to the position's block. Before, the squares overflowed:
/// the sum wrapped below zero and the corrupt block passed for a near one.
#[test]
fn a_saved_block_far_away_falls_back_to_the_position() {
    let at = |pos: [f64; 3], block: [i32; 3]| {
        super::block_pos_of(&Nbt::Compound(vec![
            ("Pos".into(), super::dbl(pos)),
            ("block_pos".into(), Nbt::IntArray(block.to_vec())),
        ]))
    };
    assert_eq!(at([0.5; 3], [15, 0, 0]), [15, 0, 0], "15 blocks away");
    assert_eq!(at([0.5; 3], [16, 0, 0]), [0; 3], "16 blocks away");
    assert_eq!(at([0.5; 3], [i32::MAX; 3]), [0; 3]);
    assert_eq!(at([-0.5; 3], [i32::MAX; 3]), [-1; 3]);
    assert_eq!(at([-3.0e9; 3], [i32::MAX; 3]), [i32::MIN; 3]);
}

/// An armor stand is not placed where another player of the same world stands, and its item is
/// kept; a spectator or a player of another world does not matter. Before, only the placing player
/// was looked at.
#[test]
fn an_armor_stand_is_not_placed_inside_another_player() {
    let (mut p, _dir) = crate::other_dimension_send_tests::new_world("deco-stand-guest");
    p.s.pos = [0.5, -60.0, 0.5];
    p.s.game_mode = 0;
    let _guest = crate::mobs::tests_spawn_paths::add_guest_with_packets(&mut p.s, "Guest", [2.5, -60.0, 0.5]);
    let set_guest = |p: &mut Probe, world: &str, game_mode: i32| {
        let c = p.s.lan.as_mut().and_then(|l| l.guests[0].ctx.as_mut()).expect("guest");
        c.client_world = world.into();
        c.game_mode = game_mode;
    };
    let here = p.s.dim.name.clone();
    for (world, game_mode, stands) in [(here.as_str(), 0, 0), (here.as_str(), 3, 1), (crate::dims::NETHER, 0, 1)] {
        set_guest(&mut p, world, game_mode);
        assert_eq!(stands_placed(&mut p), stands, "guest in {world}, game mode {game_mode}");
    }
    p.s.lan_close();
}

/// Any entity keeps an armor stand from being placed: an arrow, primed TNT and a falling block too.
/// Before, these three were not looked at.
#[test]
fn an_armor_stand_is_not_placed_on_a_moving_object() {
    let (mut p, dir) = open("deco-stand-objects");
    for what in ["arrow", "tnt", "falling_block"] {
        run(&mut p, &format!("summon minecraft:{what} 2.5 -59.5 0.5"));
        assert_eq!(stands_placed(&mut p), 0, "placed on {what}");
        p.s.proj.list.clear();
        p.s.bs.entities.list.clear();
        assert_eq!(stands_placed(&mut p), 1, "{what} gone");
    }
    finish(p, dir);
}

/// Armor stands placed by one click on the ground at (2, 0) (0 or 1), the item kept if refused;
/// the stand is taken away again.
fn stands_placed(p: &mut Probe) -> usize {
    hold(p, "minecraft:armor_stand", 1);
    p.s.use_item_on_block([2, -61, 0], Dir::Up, [0.5, 1.0, 0.5]);
    let placed = decos(p, DKind::Stand);
    assert_eq!(p.s.slots[36 + p.s.held as usize].is_none(), !placed.is_empty(), "item consumed only if placed");
    for (id, _) in &placed {
        p.s.deco_remove(*id);
    }
    placed.len()
}
