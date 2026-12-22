//! Tests of family F07 (info sheets, banner, raids, potions; on a fresh flat world: fangs, vex).

use super::super::species::{Kind, dims};
use super::*;
use crate::blocks::probe::Probe;
use crate::tests_g3f13::{finish, open};

#[test]
fn info_sheets_match_the_game() {
    for k in [Kind::Pillager, Kind::Vindicator, Kind::Evoker, Kind::Illusioner] {
        let (w, h, e) = dims(k, false);
        assert_eq!((w, h), (0.6, 1.95));
        assert!((e - 1.6575).abs() < 1e-6, "{k:?} {e}");
        assert!(is_illager(k) && is_raider(k));
    }
    assert_eq!(Kind::Pillager.info().health, 24.0);
    assert_eq!(Kind::Pillager.info().speed, f64::from(0.35f32));
    assert_eq!(Kind::Vindicator.info().follow, 12.0);
    assert_eq!(Kind::Evoker.info().xp, 10);
    assert_eq!(Kind::Illusioner.info().health, 32.0);
    let v = Kind::Vex.info();
    assert_eq!((v.width, v.height, v.eye, v.health, v.attack, v.xp), (0.4, 0.8, 0.518_75, 14.0, 4.0, 3));
    assert!(v.fire_immune);
    let r = Kind::Ravager.info();
    assert_eq!((r.width, r.height, r.health, r.attack, r.step, r.xp), (1.95, 2.2, 100.0, 12.0, 1.0, 20));
    let w = Kind::Witch.info();
    assert_eq!((w.eye, w.health, w.speed), (1.62, 26.0, 0.25));
    assert!(is_raider(Kind::Witch) && !is_illager(Kind::Witch) && !is_raider(Kind::Vex));
    for k in [Kind::Pillager, Kind::Vex, Kind::Ravager, Kind::Witch] {
        assert_eq!(Kind::from_name(k.info().name), Some(k));
        assert!(k.is_monster());
    }
    assert!(!can_be_leader(Kind::Ravager) && !can_be_leader(Kind::Witch) && can_be_leader(Kind::Evoker));
}

#[test]
fn ominous_banner_properties() {
    let b = ominous_banner();
    assert!(is_ominous_banner(&b));
    let mut other = b.clone();
    other.count = 2;
    assert!(!is_ominous_banner(&other));
    let plain = crate::player::Stack { id: "minecraft:white_banner".into(), count: 1, components: None };
    assert!(!is_ominous_banner(&plain));
    let Some(Nbt::List(p)) = b.components.as_ref().and_then(|c| c.get("minecraft:banner_patterns")).cloned() else {
        panic!("patterns")
    };
    assert_eq!(p.len(), 8);
}

#[test]
fn raid_wave_counts() {
    assert_eq!(raids::num_groups(1), 3);
    assert_eq!(raids::num_groups(2), 5);
    assert_eq!(raids::num_groups(3), 7);
    let mut r = raids::test_raid([0, 64, 0], 2);
    assert_eq!((r.num_groups, r.cooldown, r.status), (5, 300, 0));
    // UUID version 4, IETF variant.
    assert_eq!((r.bar >> 76) & 0xF, 4);
    assert_eq!(r.bar >> 62 & 3, 2);
    r.omen = 3;
    assert_eq!(r.enchant_odds(), 0.25);
    r.omen = 1;
    assert_eq!(r.enchant_odds(), 0.0);
}

#[test]
fn potion_colors() {
    // Single color: the effect's color, opaque (common projectile color).
    let color = |p: &str| crate::projectiles::hits::potion_color(&witch::potion_stack("minecraft:splash_potion", p));
    assert_eq!(color("minecraft:poison") as u32, 0xFF87_A363);
    // Without effect: the default colour.
    assert_eq!(color("minecraft:water"), -13_083_194);
}

#[test]
fn plain_text_of_name() {
    assert_eq!(plain_name(&Nbt::String("Johnny".into())), "Johnny");
    let c = Nbt::Compound(vec![
        ("text".into(), Nbt::String("Joh".into())),
        ("extra".into(), Nbt::List(vec![Nbt::String("nny".into())])),
    ]);
    assert_eq!(plain_name(&c), "Johnny");
}

#[test]
fn block_center_checks() {
    assert!(goals::closer_to_center([0, 0, 0], [0.5, 0.5, 9.9], 10.0));
    assert!(!goals::closer_to_center([0, 0, 0], [0.5, 0.5, 10.6], 10.0));
    assert!(raids::test_dist([0.0; 3], [3.0, 4.0, 0.0]) == 25.0);
}

/// The drinking witch only raises her own data (17), never the used-item flag (8).
#[test]
fn drinking_witch_sets_no_used_item_flag() {
    let mut m = super::super::mob::Mob::new(Kind::Witch, 1, 1, [0.0; 3], 0.0, super::super::jrand::JRand::new(1));
    m.define_data();
    m.ill.drinking = true;
    m.use_ticks = 0;
    sync_data(&mut m);
    assert_eq!(m.get(8), Some(&Meta::Byte(0)));
    assert_eq!(m.get(17), Some(&Meta::Bool(true)));
    let mut p = super::super::mob::Mob::new(Kind::Pillager, 2, 2, [0.0; 3], 0.0, super::super::jrand::JRand::new(1));
    p.define_data();
    p.use_ticks = 0;
    sync_data(&mut p);
    assert_eq!(p.get(8), Some(&Meta::Byte(1)));
}

fn run(p: &mut Probe, line: &str) {
    let src = p.s.server_source();
    assert!(p.s.perform(src, line).0, "command refused: {line}");
}

/// A mob of species `k` without AI, standing at `pos`; its identifier.
fn stand(p: &mut Probe, k: Kind, pos: [f64; 3]) -> i32 {
    let mut m = p.s.new_mob(k, pos, 0.0);
    m.no_ai = true;
    m.persistent = true;
    let id = m.id;
    p.s.add_mob(m);
    id
}

fn join_team(p: &mut Probe, id: i32, team: &str) {
    let uuid = crate::nbtio::uuid_text(p.s.mob_ref(id).expect("mob").uuid);
    run(p, &format!("team join {team} {uuid}"));
}

/// Fangs of `owner` at `pos` ticked once, on the tick they bite.
fn bite(p: &mut Probe, owner: Option<i32>, pos: [f64; 3]) {
    p.s.next_entity += 1;
    p.s.mobs.ill.fangs.push(spells::Fangs {
        id: p.s.next_entity,
        pos,
        yaw: 0.0,
        warmup: -7,
        life: 15,
        sent_spike: true,
        owner,
        removed: false,
        rank: crate::walk::next_rank(),
        seen: true,
        kept: Default::default(),
    });
    let last = p.s.mobs.ill.fangs.len() - 1;
    p.s.fang_visit(last);
    assert_eq!(p.s.mobs.ill.fangs.pop().expect("fangs").warmup, -8, "the fangs did not tick");
}

/// The fangs spare whoever is an ally of their caster, teams included: a cow and a player of the
/// evoker's team; a cow without a team, and a vindicator of another team, are bitten. Fails on the
/// code before (the teams were not looked at: the team's cow and player bitten, the vindicator
/// spared).
#[test]
fn the_fangs_spare_the_team_of_their_caster() {
    let (mut p, dir) = open("fangs-team");
    let evoker = stand(&mut p, Kind::Evoker, [20.5, -60.0, 0.5]);
    let ally = stand(&mut p, Kind::Cow, [4.5, -60.0, 4.5]);
    let other = stand(&mut p, Kind::Cow, [8.5, -60.0, 4.5]);
    let rival = stand(&mut p, Kind::Vindicator, [12.5, -60.0, 4.5]);
    run(&mut p, "team add coven");
    run(&mut p, "team add rivals");
    for id in [evoker, ally] {
        join_team(&mut p, id, "coven");
    }
    join_team(&mut p, rival, "rivals");
    let player = p.s.name.clone();
    p.s.cmd.scores.join_team(&player, "coven");
    for x in [0.5, 4.5, 8.5, 12.5] {
        let z = if x == 0.5 { 0.5 } else { 4.5 };
        bite(&mut p, Some(evoker), [x, -60.0, z]);
    }
    let health = |p: &Probe, id: i32| p.s.mob_ref(id).expect("mob").health;
    assert_eq!(health(&p, ally), 10.0, "the cow of the team is spared");
    assert_eq!(health(&p, other), 4.0, "the cow without a team is bitten");
    assert_eq!(health(&p, rival), 18.0, "the vindicator of another team is bitten");
    assert_eq!(p.s.life.vit.health, 20.0, "the player of the team is spared");
    p.s.cmd.scores.join_team(&player, "rivals");
    bite(&mut p, Some(evoker), [0.5, -60.0, 0.5]);
    assert_eq!(p.s.life.vit.health, 14.0, "the player of another team is bitten");
    finish(p, dir);
}

/// Fangs under a guest alone bite the guest, with or without a living caster, and not the host
/// standing elsewhere; a guest in spectator mode is left alone; both players in their box are
/// both bitten. Fails on the code before (only the host's box was looked at).
#[test]
fn the_fangs_bite_the_guests() {
    let (mut p, dir) = open("fangs-guest");
    let at = [6.5, -60.0, 6.5];
    let (_packets, _keep) = crate::mobs::tests_spawn_paths::add_guest_with_packets(&mut p.s, "Guest", at);
    let evoker = stand(&mut p, Kind::Evoker, [20.5, -60.0, 0.5]);
    fn guest(p: &mut Probe) -> &mut crate::lan::ctx::PlayerCtx {
        p.s.lan.as_mut().and_then(|l| l.guests[0].ctx.as_deref_mut()).expect("guest in game")
    }
    // Health of the guest and of the host after one bite, both ready for a new hit.
    let after = |p: &mut Probe, owner: Option<i32>, mode: i32| {
        let g = guest(p);
        (g.vit.health, g.vit.cooldown, g.game_mode) = (20.0, 0, mode);
        (p.s.life.vit.health, p.s.life.vit.cooldown) = (20.0, 0);
        bite(p, owner, at);
        (guest(p).vit.health, p.s.life.vit.health)
    };
    assert_eq!(after(&mut p, None, 0), (14.0, 20.0), "no caster");
    assert_eq!(after(&mut p, Some(evoker), 0), (14.0, 20.0), "living caster");
    assert_eq!(after(&mut p, Some(evoker), 3), (20.0, 20.0), "spectator");
    p.s.pos = at;
    assert_eq!(after(&mut p, Some(evoker), 0), (14.0, 14.0), "both in the box");
    finish(p, dir);
}

/// `/data` giving a vex another summoner: it is resolved at once, the former one still loaded;
/// none once the field is removed. Fails on the code before (the first summoner resolved stayed).
#[test]
fn a_vex_follows_the_summoner_its_data_names() {
    let (mut p, dir) = open("vex-owner");
    let first = stand(&mut p, Kind::Evoker, [4.5, -60.0, 4.5]);
    let second = stand(&mut p, Kind::Evoker, [8.5, -60.0, 4.5]);
    let vex = stand(&mut p, Kind::Vex, [6.5, -58.0, 4.5]);
    let owner = |p: &mut Probe| {
        let i = p.s.mob_index(vex).expect("vex");
        let mut m = p.s.mobs.list.take(i).expect("vex");
        let found = p.s.vex_owner(&mut m);
        p.s.mobs.list.put(i, m);
        found
    };
    let vex_uuid = crate::nbtio::uuid_text(p.s.mob_ref(vex).expect("vex").uuid);
    for summoner in [first, second] {
        let Nbt::IntArray(u) = crate::nbtio::uuid_nbt(p.s.mob_ref(summoner).expect("evoker").uuid) else {
            panic!("uuid")
        };
        run(&mut p, &format!("data merge entity {vex_uuid} {{owner:[I;{},{},{},{}]}}", u[0], u[1], u[2], u[3]));
        assert_eq!(owner(&mut p), Some(summoner));
    }
    run(&mut p, &format!("data remove entity {vex_uuid} owner"));
    assert_eq!(owner(&mut p), None, "no summoner any more");
    finish(p, dir);
}

/// The limited life of a vex: at 1 the tick hurts it and sets 20 ticks again; the lowest value a
/// save can hold wraps around to the highest one, without a hit (a panic before in a build that
/// checks overflows).
#[test]
fn the_life_of_a_vex_wraps_around() {
    let (mut p, dir) = open("vex-life");
    let mut m = p.s.new_mob(Kind::Vex, [4.5, -58.0, 4.5], 0.0);
    let full = m.health;
    m.ill.life = Some(i32::MIN);
    p.s.vex_post_tick(&mut m);
    assert_eq!((m.ill.life, m.health), (Some(i32::MAX), full));
    m.ill.life = Some(1);
    p.s.vex_post_tick(&mut m);
    assert_eq!((m.ill.life, m.health), (Some(20), full - 1.0));
    finish(p, dir);
}
