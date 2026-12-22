//! Projectile advancements on a new flat world: `target_hit` with a condition on the
//! projectile (Bullseye), `killed_by_arrow` accumulated by a piercing arrow (Arbalistic)
//! and victim conditions consumed one by one (Two Birds, One Arrow).

use std::path::PathBuf;
use std::sync::Arc;

use super::physics::{EntityHit, Hit, Target};
use super::{PKind, Proj};
use crate::blocks::probe::Probe;
use crate::mobs::mob::Ent;
use crate::mobs::species::Kind;
use crate::newworld::{NewWorld, Preset, create_world};
use crate::player::Stack;

fn open(tag: &str) -> (Probe, PathBuf) {
    let data = Arc::new(rc_testdata::version_data().expect("26.3 version data absent"));
    assert!(crate::registries::client_jar(&data).is_some(), "jar client 26.3 absent");
    let dir = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-projprog-{tag}-{}", std::process::id())));
    let mut w = NewWorld::new(tag);
    w.seed = 1;
    w.preset = Preset::Flat;
    create_world(&dir, &data, &w).expect("world creation");
    let mut p = Probe::open(&dir, data);
    p.s.pos = [0.5, -60.0, 0.5];
    (p, dir)
}

fn adv(p: &Probe, id: &str) -> usize {
    *p.s.prog.tree.index.get(id).unwrap_or_else(|| panic!("advancement {id} absent from the tree"))
}

fn stack(id: &str) -> Stack {
    Stack { id: id.into(), count: 1, components: None }
}

fn mob(p: &mut Probe, k: Kind, pos: [f64; 3], health: f32) -> i32 {
    let mut m = p.s.new_mob(k, pos, 0.0);
    m.persistent = true;
    m.health = health;
    let id = m.id;
    p.s.add_mob(m);
    id
}

fn finish(p: Probe, dir: PathBuf) {
    drop(p);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Bullseye: signal 15 AND projectile at least 30 blocks (horizontally) from the player.
#[test]
fn bullseye_reads_projectile_condition() {
    let (mut p, dir) = open("bull");
    let a = adv(&p, "minecraft:adventure/bullseye");
    let near = Proj::new(PKind::Arrow, 900_001, [29.4, -40.0, 0.5], stack("minecraft:arrow"));
    p.s.s8_target_hit(15, &near);
    assert!(!p.s.prog.done(a), "projectile at 28.9 blocks: no advancement");
    let far = Proj::new(PKind::Arrow, 900_002, [30.6, -60.0, 0.5], stack("minecraft:arrow"));
    p.s.s8_target_hit(14, &far);
    assert!(!p.s.prog.done(a), "signal 14: no advancement");
    p.s.s8_target_hit(15, &far);
    assert!(p.s.prog.done(a), "signal 15 at 30.1 blocks: advancement obtained");
    finish(p, dir);
}

/// Two Birds, One Arrow: each "phantom" condition consumes a distinct victim.
#[test]
fn two_birds_consumes_victims() {
    let (mut p, dir) = open("birds");
    let a = adv(&p, "minecraft:adventure/two_birds_one_arrow");
    let ph1 = mob(&mut p, Kind::Phantom, [3.5, -50.0, 3.5], 20.0);
    let ph2 = mob(&mut p, Kind::Phantom, [4.5, -50.0, 3.5], 20.0);
    let z = mob(&mut p, Kind::Zombie, [5.5, -60.0, 3.5], 20.0);
    let cb = stack("minecraft:crossbow");
    p.s.s8_killed_by_arrow(&[Ent::Mob(ph1)], Some(&cb));
    assert!(!p.s.prog.done(a), "a single phantom");
    p.s.s8_killed_by_arrow(&[Ent::Mob(ph1), Ent::Mob(z)], Some(&cb));
    assert!(!p.s.prog.done(a), "phantom + zombie");
    p.s.s8_killed_by_arrow(&[Ent::Mob(ph1), Ent::Mob(ph2)], Some(&stack("minecraft:bow")));
    assert!(!p.s.prog.done(a), "bow instead of crossbow");
    p.s.s8_killed_by_arrow(&[Ent::Mob(ph1), Ent::Mob(ph2)], Some(&cb));
    assert!(p.s.prog.done(a), "two phantoms with the crossbow");
    finish(p, dir);
}

/// Arbalistic: a piercing arrow (level 4) kills five different types; the list
/// of those killed is accumulated on the arrow and passed on at each hit.
#[test]
fn arbalistic_accumulates_pierced_kills() {
    let (mut p, dir) = open("arba");
    let a = adv(&p, "minecraft:adventure/arbalistic");
    let kinds = [Kind::Zombie, Kind::Skeleton, Kind::Creeper, Kind::Spider, Kind::Pig];
    let ids: Vec<i32> =
        kinds.iter().enumerate().map(|(i, &k)| mob(&mut p, k, [3.5 + i as f64 * 2.0, -60.0, 3.5], 0.5)).collect();
    let mut arrow = Proj::new(PKind::Arrow, 900_003, [1.5, -59.0, 3.5], stack("minecraft:arrow"));
    arrow.owner = Some(p.s.uuid);
    arrow.weapon = Some(stack("minecraft:crossbow"));
    arrow.pierce = 4;
    arrow.damage = 2.0;
    arrow.vel = [3.0, 0.0, 0.0];
    for (n, &id) in ids.iter().enumerate() {
        assert!(!p.s.prog.done(a), "advancement obtained before the fifth victim ({n})");
        let pos = p.s.mob_ref(id).expect("mob").pos();
        p.s.proj_hit_entity(&mut arrow, EntityHit { ent: Target::Living(Ent::Mob(id)), loc: pos });
        assert!(!p.s.ent_alive(Ent::Mob(id)), "victim {n} killed");
    }
    assert_eq!(arrow.pierce_killed.as_ref().map(Vec::len), Some(5), "five victims accumulated");
    assert!(p.s.prog.done(a), "five types killed by the same arrow");
    finish(p, dir);
}

/// Hit of `amount` from the player's hand on mob `victim`.
fn strike(p: &mut Probe, victim: i32, amount: f32) {
    let i = p.s.mob_index(victim).expect("mob");
    let mut m = p.s.mobs.list.take(i).expect("mob");
    p.s.mob_hurt(&mut m, "minecraft:player_attack", amount, Some(Ent::Player), None);
    p.s.mobs.list.put(i, m);
}

/// Hit of projectile `kind` of `owner` on mob `victim`.
fn shoot(p: &mut Probe, kind: PKind, owner: Option<u128>, victim: i32) {
    let pos = p.s.mob_ref(victim).expect("victim").pos();
    let mut shot = Proj::new(kind, 900_010, [pos[0] - 1.0, pos[1] + 0.5, pos[2]], stack("minecraft:arrow"));
    shot.owner = owner;
    shot.vel = [1.5, 0.0, 0.0];
    let hit = EntityHit { ent: Target::Living(Ent::Mob(victim)), loc: pos };
    if kind.arrow_like() {
        p.s.proj_hit_entity(&mut shot, hit);
    } else {
        p.s.proj_hit(&mut shot, Hit::Entity(hit));
    }
    assert!(!p.s.ent_alive(Ent::Mob(victim)), "{kind:?}: victim not killed");
    assert!(p.s.proj.direct_hit.is_none(), "{kind:?}: direct projectile left behind");
}

/// Return to Sender and Blowback read the projectile sent back as the direct entity of the killing
/// blow (before, a kill always had its author there: neither was ever granted).
#[test]
fn returned_projectiles_grant_their_kill() {
    let (mut p, dir) = open("returned");
    let me = Some(p.s.uuid);
    for (id, victim, shot) in [
        ("minecraft:nether/return_to_sender", Kind::Ghast, PKind::LargeFireball),
        ("minecraft:adventure/blowback", Kind::Breeze, PKind::BreezeWindCharge),
    ] {
        let a = adv(&p, id);
        let struck = mob(&mut p, victim, [9.5, -50.0, 9.5], 1.0);
        strike(&mut p, struck, 50.0);
        assert!(!p.s.ent_alive(Ent::Mob(struck)) && !p.s.prog.done(a), "{id}: granted by a melee kill");
        let target = mob(&mut p, victim, [6.5, -50.0, 3.5], 1.0);
        shoot(&mut p, shot, me, target);
        assert!(p.s.prog.done(a), "{id}: not granted by the projectile sent back");
    }
    finish(p, dir);
}

/// Direct entity of the kills credited to the player, with no `player_hurt_entity` criterion open:
/// itself for a melee hit, its arrow, the arrow of a skeleton that finishes off what the player hurt,
/// an arrow without an owner (its own author), the crystal its arrow sets off (not that arrow).
#[test]
fn kills_read_the_direct_entity_of_the_killing_blow() {
    let (mut p, dir) = open("kill-direct");
    let entity = |ty: &str| serde_json::json!({"minecraft:entity_type": ty});
    let blow = |b: serde_json::Value| serde_json::json!({"criteria": {"c": {"trigger": "minecraft:player_killed_entity", "conditions": {"killing_blow": b}}}});
    let raw = std::collections::BTreeMap::from([
        (
            "t:melee".to_owned(),
            blow(serde_json::json!({"direct_entity": entity("minecraft:player"), "is_direct": true})),
        ),
        (
            "t:arrow".to_owned(),
            blow(
                serde_json::json!({"direct_entity": entity("minecraft:arrow"), "source_entity": entity("minecraft:player")}),
            ),
        ),
        (
            "t:skeleton".to_owned(),
            blow(
                serde_json::json!({"direct_entity": entity("minecraft:arrow"), "source_entity": entity("minecraft:skeleton")}),
            ),
        ),
        (
            "t:ownerless".to_owned(),
            blow(serde_json::json!({"direct_entity": entity("minecraft:arrow"), "is_direct": true})),
        ),
        (
            "t:crystal".to_owned(),
            blow(
                serde_json::json!({"direct_entity": entity("minecraft:end_crystal"), "source_entity": entity("minecraft:player")}),
            ),
        ),
    ]);
    p.s.prog.reload(Arc::new(crate::progress::Tree::build(raw)));
    assert!(!p.s.trig_active("minecraft:player_hurt_entity"), "a hurt criterion would keep the projectile by itself");
    let done = |p: &Probe| -> Vec<&str> {
        ["t:arrow", "t:crystal", "t:melee", "t:ownerless", "t:skeleton"]
            .into_iter()
            .filter(|id| p.s.prog.done(adv(p, id)))
            .collect()
    };
    let me = Some(p.s.uuid);
    let skeleton = mob(&mut p, Kind::Skeleton, [12.5, -60.0, 12.5], 20.0);
    let archer = p.s.mob_ref(skeleton).map(|m| m.uuid);

    let hit = mob(&mut p, Kind::Pig, [3.5, -60.0, 3.5], 1.0);
    shoot(&mut p, PKind::Arrow, me, hit);
    assert_eq!(done(&p), ["t:arrow"], "arrow of the player");

    for (owner, all) in [(archer, vec!["t:arrow", "t:skeleton"]), (None, vec!["t:arrow", "t:ownerless", "t:skeleton"])]
    {
        let hurt = mob(&mut p, Kind::Pig, [3.5, -60.0, 6.5], 10.0);
        strike(&mut p, hurt, 1.0);
        let m = p.s.mobs.get_mut(hurt).expect("pig");
        m.health = 0.5;
        m.damage_cooldown = 0;
        shoot(&mut p, PKind::Arrow, owner, hurt);
        assert_eq!(done(&p), all, "arrow of {owner:?} on a pig the player hurt");
    }

    let struck = mob(&mut p, Kind::Pig, [6.5, -60.0, 3.5], 1.0);
    strike(&mut p, struck, 50.0);
    assert_eq!(done(&p), ["t:arrow", "t:melee", "t:ownerless", "t:skeleton"], "melee kill");

    let crystal = p.s.spawn_crystal([6.5, -60.0, 9.5], 0.0, false);
    let near = mob(&mut p, Kind::Pig, [8.5, -60.0, 9.5], 1.0);
    let mut arrow = Proj::new(PKind::Arrow, 900_011, [4.5, -59.5, 9.5], stack("minecraft:arrow"));
    arrow.owner = me;
    arrow.vel = [1.5, 0.0, 0.0];
    p.s.proj_hit_entity(&mut arrow, EntityHit { ent: Target::Crystal(crystal), loc: [6.5, -59.5, 9.5] });
    assert!(!p.s.ent_alive(Ent::Mob(near)), "the crystal missed the pig");
    assert!(p.s.prog.done(adv(&p, "t:crystal")), "crystal set off by the arrow of the player");
    finish(p, dir);
}
