//! Tests of family F11: info sheets, panda genes, Manhattan traversal, bamboo search
//! order, anger, construction (goal draws), metadata and NBT.

use rc_packets::entity::Meta;

use super::super::jrand::JRand;
use super::super::mob::Mob;
use super::super::species::{Category, Kind};
use super::{bee, fox, panda};

fn mob(kind: Kind) -> Mob {
    let mut m = Mob::new(kind, 7, 1, [0.5, 64.0, 0.5], 0.0, JRand::new(42));
    m.define_data();
    m
}

#[test]
fn info_sheets() {
    for (k, n, w, h, hp) in [
        (Kind::Bee, "minecraft:bee", 0.55, 0.5, 10.0),
        (Kind::Fox, "minecraft:fox", 0.6, 0.7, 10.0),
        (Kind::Panda, "minecraft:panda", 1.3, 1.25, 20.0),
    ] {
        let i = k.info();
        assert_eq!(i.name, n);
        assert_eq!((i.width, i.height, i.health), (w, h, hp));
        assert_eq!(i.category, Category::Creature);
        assert_eq!(Kind::from_name(n), Some(k));
        assert!(k.is_animal() && k.ageable());
    }
    assert_eq!(Kind::Fox.info().follow, 32.0);
    assert_eq!(Kind::Panda.info().attack, 6.0);
    assert_eq!(Kind::Bee.info().volume, 0.4);
    assert_eq!(Kind::Panda.food_tag(), Some("minecraft:panda_food"));
    // Babies: bee ½, fox 0.6, panda ½ (own eyes).
    assert_eq!(super::super::species::dims(Kind::Fox, true), (0.6 * 0.6, 0.7 * 0.6, 0.343_75));
    assert_eq!(super::super::species::dims(Kind::Panda, true).2, 0.281_25);
}

#[test]
fn panda_genes() {
    // Gene of each of the sixteen draws, read by a second generator in step with the first.
    use panda::{AGGRESSIVE, BROWN, LAZY, NORMAL, PLAYFUL, WEAK, WORRIED};
    let genes = [
        LAZY, WORRIED, PLAYFUL, WEAK, AGGRESSIVE, WEAK, WEAK, WEAK, WEAK, BROWN, BROWN, NORMAL, NORMAL, NORMAL, NORMAL,
        NORMAL,
    ];
    let mut seen = [false; 16];
    let (mut r, mut draws) = (JRand::new(1), JRand::new(1));
    for _ in 0..1_000 {
        let n = draws.next_int_bound(16) as usize;
        assert_eq!(panda::random_gene(&mut r), genes[n], "draw {n}");
        seen[n] = true;
    }
    assert_eq!(seen, [true; 16]);
    // Recessives expressed only when double.
    assert_eq!(panda::variant(panda::BROWN, panda::NORMAL), panda::NORMAL);
    assert_eq!(panda::variant(panda::BROWN, panda::BROWN), panda::BROWN);
    assert_eq!(panda::variant(panda::LAZY, panda::BROWN), panda::LAZY);
    let mut m = mob(Kind::Panda);
    m.wild.main_gene = panda::WEAK;
    m.wild.hidden_gene = panda::WEAK;
    panda::set_attributes(&mut m);
    assert_eq!(m.max_health(), 10.0);
    m.wild.main_gene = panda::LAZY;
    panda::set_attributes(&mut m);
    assert_eq!(m.movement_speed(), f64::from(0.07f32));
}

#[test]
fn panda_heredity() {
    let mut a = mob(Kind::Panda);
    a.wild.main_gene = panda::AGGRESSIVE;
    a.wild.hidden_gene = panda::AGGRESSIVE;
    let mut b = mob(Kind::Panda);
    b.wild.main_gene = panda::PLAYFUL;
    b.wild.hidden_gene = panda::PLAYFUL;
    let mut agg = 0;
    for seed in 0..200 {
        let mut baby = Mob::new(Kind::Panda, 9, 2, [0.0; 3], 0.0, JRand::new(seed));
        panda::genes_from_parents(&mut baby, &mut a, Some(&mut b));
        let g = [baby.wild.main_gene, baby.wild.hidden_gene];
        // One gene from each parent, except mutation (1 in 32).
        if g.contains(&panda::AGGRESSIVE) && g.contains(&panda::PLAYFUL) {
            agg += 1;
        }
    }
    assert!(agg > 150, "heredity: {agg}");
}

/// A birth draws one gene from each parent on that parent's own random: the partner's moves on
/// too. Sabotage verified (failure): the gene drawn on a copy of the partner, as before.
#[test]
fn panda_birth_draws_on_both_parents_random() {
    let (mut p, dir) = crate::tests_g3f13::open("panda-birth");
    let s = &mut p.s;
    let mut m = s.new_mob(Kind::Panda, [0.5, -60.0, 0.5], 0.0);
    let partner = s.new_mob(Kind::Panda, [2.5, -60.0, 0.5], 0.0);
    let id = partner.id;
    s.add_mob(partner);
    let mut expected = s.mob_ref(id).expect("partner").rng;
    expected.next_bool();
    s.breed(&mut m, id);
    let mut after = s.mob_ref(id).expect("partner").rng;
    assert_eq!(after.next_long(), expected.next_long(), "one draw on the partner's random");
    crate::tests_g3f13::finish(p, dir);
}

#[test]
fn manhattan_traversal() {
    let l: Vec<[i32; 3]> = bee::manhattan_box([0, 0, 0], 1, 1, 1).collect();
    assert_eq!(l[0], [0, 0, 0]);
    // Depth 1: x = −1, then y = −1 (z 0), y = 0 (z ±1), y = 1, then x = 0…
    assert_eq!(&l[1..4], &[[-1, 0, 0], [0, -1, 0], [0, 0, 1]]);
    assert_eq!(l[4], [0, 0, -1]);
    assert_eq!(l.len(), 27);
}

/// Flower search positions one by one: nothing allocated, and the order of the nested loops that
/// listed them all beforehand. Sabotage verified (failure): the whole list built first.
#[test]
fn manhattan_traversal_keeps_its_order_without_a_list() {
    let boxes: [([i32; 3], [i32; 3]); 3] = [([3, 64, -7], [5, 5, 5]), ([0, 0, 0], [3, 1, 2]), ([-9, 2, 4], [0, 2, 0])];
    for (o, [rx, ry, rz]) in boxes {
        let mut listed = Vec::new();
        for depth in 0..=rx + ry + rz {
            for x in -rx.min(depth)..=rx.min(depth) {
                let max_y = ry.min(depth - x.abs());
                for y in -max_y..=max_y {
                    let z = depth - x.abs() - y.abs();
                    if z <= rz {
                        listed.push([o[0] + x, o[1] + y, o[2] + z]);
                        if z != 0 {
                            listed.push([o[0] + x, o[1] + y, o[2] - z]);
                        }
                    }
                }
            }
        }
        let volume = (2 * rx + 1) * (2 * ry + 1) * (2 * rz + 1);
        assert_eq!(listed.len(), volume as usize, "every position once");
        let before = crate::test_alloc::allocations();
        let same = bee::manhattan_box(o, rx, ry, rz).eq(listed.iter().copied());
        assert_eq!(crate::test_alloc::allocations(), before, "allocations of a whole traversal");
        assert!(same, "order from {o:?}, radii {rx} {ry} {rz}");
    }
}

/// A hive at the other end of the integers (edited or damaged save) is far, not near: the squared
/// distance wrapped to a negative number. The limit itself stays excluded.
#[test]
fn a_hive_at_the_end_of_the_integers_is_far() {
    let m = mob(Kind::Bee);
    assert_eq!(m.block_pos(), [0, 64, 0]);
    for far in [[i32::MIN, 64, i32::MIN], [i32::MIN, i32::MIN, i32::MIN], [i32::MAX, 64, i32::MIN]] {
        assert!(!bee::closer_than(&m, far, 48), "{far:?} seen as near");
        assert!(bee::too_far(&m, far));
    }
    assert!(bee::closer_than(&m, [47, 64, 9], 48));
    assert!(!bee::closer_than(&m, [48, 64, 0], 48), "48 blocks away: not closer than 48");
}

/// Occupants of the hive at `at` (health, ticks spent inside), in their stored order.
fn stored_bees(s: &crate::server::Server, at: [i32; 3]) -> Vec<(f32, i64)> {
    let bees = s.block_entity(at).and_then(|b| b.get("bees"));
    let one = |b: &rc_proto::nbt::Nbt| {
        let health = b.get("entity_data").and_then(|e| crate::nbtio::float(e, "Health"));
        (health.expect("health"), crate::nbtio::int(b, "ticks_in_hive").expect("ticks"))
    };
    crate::nbtio::list(bees).iter().map(one).collect()
}

/// Tick of a hive: every occupant counts its time, those past their minimum leave in order (all
/// stay, still counting, while the front is blocked), the others keep their place and the known
/// flower stays. Nothing is allocated when nobody leaves: the occupants, their whole entity data,
/// were copied twice per tick. Sabotage verified (failure): the list copied before the tick.
#[test]
fn hive_tick_keeps_occupants_in_place_without_copying_them() {
    let (mut p, dir) = crate::tests_g3f13::open("hive-tick");
    let s = &mut p.s;
    let at = [8, -60, 8];
    let bee = |health: i32, ticks: i32, min: i32| {
        format!(
            "{{entity_data:{{id:\"minecraft:bee\",Health:{health}f}},min_ticks_in_hive:{min},ticks_in_hive:{ticks}}}"
        )
    };
    let bees = [bee(1, 599, 600), bee(2, 601, 600), bee(3, 5, 2400)].join(",");
    for c in [
        "time set 1000".to_owned(),
        "setblock 8 -60 9 minecraft:stone".to_owned(),
        format!("setblock 8 -60 8 minecraft:beehive[facing=south]{{bees:[{bees}],flower_pos:[I;4,-60,9]}}"),
    ] {
        let src = s.server_source();
        assert!(s.perform(src, &c).0, "command refused: {c}");
    }
    let outside = |s: &crate::server::Server| -> Vec<f32> {
        s.mobs.list.iter().filter(|m| m.kind == Kind::Bee).map(|m| m.health).collect()
    };
    assert_eq!(stored_bees(s, at), [(1.0, 599), (2.0, 601), (3.0, 5)]);
    s.hive_tick(at);
    assert_eq!(stored_bees(s, at), [(1.0, 600), (2.0, 602), (3.0, 6)], "front blocked: all stay");
    s.set_block([8, -60, 9], 0, 2);
    s.hive_tick(at);
    assert_eq!(stored_bees(s, at), [(1.0, 601), (3.0, 7)], "at its minimum, the first stays one more tick");
    s.hive_tick(at);
    assert_eq!(stored_bees(s, at), [(3.0, 8)]);
    assert_eq!(outside(s), [2.0, 1.0], "bees outside, in their order of exit");

    // A random under which 100 ticks never buzz (the sound sent would allocate).
    let calm = |seed: &i64| {
        let mut r = JRand::new(*seed);
        (0..100).all(|_| r.next_double() >= 0.005)
    };
    s.mobs.rng = JRand::new((0..).find(calm).expect("calm seed"));
    let before = crate::test_alloc::allocations();
    for _ in 0..100 {
        s.hive_tick(at);
    }
    assert_eq!(crate::test_alloc::allocations(), before, "allocations of 100 ticks of an inhabited hive");
    assert_eq!(stored_bees(s, at), [(3.0, 108)]);
    let flower = s.block_entity(at).and_then(|b| b.get("flower_pos"));
    assert!(
        matches!(flower, Some(rc_proto::nbt::Nbt::IntArray(f)) if f[..] == [4, -60, 9]),
        "known flower: {flower:?}"
    );
    crate::tests_g3f13::finish(p, dir);
}

#[test]
fn construction_and_metadata() {
    let mut b = mob(Kind::Bee);
    super::register_goals(&mut b);
    assert!((20..=60).contains(&b.wild.flower_cd));
    assert_eq!(b.goals.goals.len(), 14);
    assert_eq!(b.targets.goals.len(), 3);
    assert_eq!(b.get(19), Some(&Meta::Long(-1)));
    b.wild.set_flag(bee::NECTAR, true);
    b.sync_data();
    assert_eq!(b.get(18), Some(&Meta::Byte(8)));
    let mut f = mob(Kind::Fox);
    super::register_goals(&mut f);
    assert_eq!(f.goals.goals.len(), 21);
    assert_eq!(f.targets.goals.len(), 1);
    fox::set_target_goals(&mut f);
    assert_eq!(f.targets.goals.len(), 4);
    f.variant = 1;
    fox::add_trusted(&mut f, 5);
    fox::add_trusted(&mut f, 6);
    fox::add_trusted(&mut f, 7);
    assert_eq!(f.wild.trusted, [Some(5), Some(7)]);
    f.sync_data();
    assert_eq!(f.get(18), Some(&Meta::Int(1)));
    assert_eq!(f.get(20), Some(&Meta::Entity(Some(5))));
    let mut p = mob(Kind::Panda);
    p.wild.main_gene = panda::BROWN;
    p.sync_data();
    assert_eq!(p.get(21), Some(&Meta::Byte(4)));
    assert!(p.can_pickup && f.can_pickup);
}

#[test]
fn save_round_trip() {
    let mut b = mob(Kind::Bee);
    b.wild.hive = Some([1, 2, 3]);
    b.wild.set_flag(bee::STUNG, true);
    b.anger_end = 1234;
    b.wild.angry_at = Some(99);
    let e = b.save();
    let mut c = mob(Kind::Bee);
    c.load(&e);
    assert_eq!(c.wild.hive, Some([1, 2, 3]));
    assert!(bee::has_stung(&c));
    assert_eq!((c.anger_end, c.wild.angry_at), (1234, Some(99)));
    let mut f = mob(Kind::Fox);
    f.variant = 1;
    fox::add_trusted(&mut f, 42);
    f.wild.set_flag(fox::SLEEPING, true);
    let e = f.save();
    let mut g = mob(Kind::Fox);
    g.load(&e);
    assert_eq!((g.variant, g.wild.trusted[0]), (1, Some(42)));
    assert!(fox::flag(&g, fox::SLEEPING));
    // Read back: targeting goals set according to the variant.
    assert_eq!(g.targets.goals.len(), 3);
    let mut p = mob(Kind::Panda);
    p.wild.main_gene = panda::AGGRESSIVE;
    p.wild.hidden_gene = panda::WEAK;
    let e = p.save();
    assert_eq!(e.get("MainGene").and_then(rc_proto::nbt::Nbt::as_str), Some("aggressive"));
    let mut q = mob(Kind::Panda);
    q.load(&e);
    assert_eq!((q.wild.main_gene, q.wild.hidden_gene), (panda::AGGRESSIVE, panda::WEAK));
}

/// Diagnostics of the world test prerequisites (displayed, never failing).
#[test]
fn world_test_prerequisites() {
    eprintln!("F11: test world {:?}, data {}", crate::tests::test_world(), rc_testdata::version_data().is_some());
}

#[test]
fn fox_targeting_goals_only_once() {
    // /summon: read-back of the `{id}` compound (red variant) then finalization (snow variant).
    let mut f = mob(Kind::Fox);
    super::register_goals(&mut f);
    let before = f.targets.goals.len();
    super::summon_loaded(&mut f);
    f.variant = 1;
    fox::set_target_goals(&mut f);
    assert_eq!(f.targets.goals.len(), before + 3);
}

#[test]
fn weak_panda_clamps_health_to_maximum() {
    let mut p = mob(Kind::Panda);
    p.wild.main_gene = panda::WEAK;
    p.wild.hidden_gene = panda::WEAK;
    p.health = 20.0;
    panda::set_attributes(&mut p);
    assert_eq!(p.max_health(), 10.0);
    assert_eq!(p.health, 10.0);
}

#[test]
fn effective_thunder_level() {
    let mut w = crate::weather::Weather::read(std::path::Path::new("."));
    w.thunder_level = 1.0;
    w.rain_level = 0.0;
    assert_eq!(w.thunder_eff(), 0.0);
    w.rain_level = 1.0;
    assert_eq!(w.thunder_eff(), 1.0);
}

/// What a fox spits out and what a cat brings in the morning lie in front of them, by the tabulated sines
/// of the game (its values, for these angles).
#[test]
fn items_in_front_of_a_mob_follow_the_tabulated_sines() {
    let (mut p, dir) = crate::tests_g3f13::open("item-in-front");
    let s = &mut p.s;
    let mut m = s.new_mob(Kind::Fox, [8.5, -59.0, 8.5], 0.0);
    (m.yaw, m.pitch) = (37.3, 20.0);
    s.life.drops.clear();
    super::fox::spit_out(s, &m, crate::player::Stack { id: "minecraft:apple".into(), count: 1, components: None });
    let at = s.life.drops.last().expect("spat out").pos;
    assert_eq!(at, [8.5 - 0.569_422_125_816_345_2, -58.0, 8.5 + 0.747_511_744_499_206_5]);

    let mut m = s.new_mob(Kind::Cat, [8.5, -59.0, 8.5], 0.0);
    m.body_yaw = 37.3;
    s.life.drops.clear();
    s.cat_morning_gift(&mut m);
    let (at, cat) = (s.life.drops.last().expect("a gift").pos, m.block_pos().map(f64::from));
    assert_eq!(at, [cat[0] - f64::from(0.605_968_7f32), cat[1], cat[2] + f64::from(0.795_488_5f32)]);
    crate::tests_g3f13::finish(p, dir);
}
