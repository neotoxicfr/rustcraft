//! Team of a tamed animal: its own, otherwise the one of its owner, in everything that asks for the
//! team of an entity (selectors, predicates, allies, displayed name, collisions). Fresh flat world;
//! the 26.3 data cache and the client jar are required (absent: FAILURE).

use crate::blocks::probe::Probe;
use crate::commands::cmds_ents::plain;
use crate::commands::ents::E;
use crate::mobs::allies::Party;
use crate::mobs::mob::Mob;
use crate::mobs::species::Kind;
use crate::other_dimension_send_tests::{new_world, run};

const AT: [f64; 3] = [5.5, -60.0, 5.5];

/// A mob without any will of its own, tamed by `owner` if given.
fn mob(p: &mut Probe, kind: Kind, owner: Option<u128>) -> (i32, u128) {
    let mut m = p.s.new_mob(kind, AT, 0.0);
    m.persistent = true;
    (m.tame, m.owner) = (owner.is_some(), owner);
    let made = (m.id, m.uuid);
    p.s.add_mob(m);
    made
}

fn matches(p: &mut Probe, selector: &str) -> bool {
    let src = p.s.server_source();
    p.s.perform(src, &format!("execute if entity {selector}")).0
}

fn team(p: &Probe, id: i32) -> Option<&str> {
    let team = p.s.ent_team(E::Mob(id)).map(|t| t.name.as_str());
    let m: &Mob = p.s.mob_ref(id).expect("mob");
    assert_eq!(p.s.team_of_mob(m).map(|t| t.name.as_str()), team);
    team
}

fn join(p: &mut Probe, team: &str, uuid: u128) {
    run(p, &format!("team join {team} {}", crate::nbtio::uuid_text(uuid)));
}

/// A pet follows the team of the player who tamed it, wherever the team is asked for; a wild one
/// has none and its own team comes first.
#[test]
fn a_tamed_animal_is_in_the_team_of_its_owner() {
    let (mut p, _dir) = new_world("pet-team");
    let me = p.s.uuid;
    let (wolf, _) = mob(&mut p, Kind::Wolf, Some(me));
    assert_eq!(team(&p, wolf), None, "no team at all");
    run(&mut p, "team add red");
    run(&mut p, "team add blue");
    run(&mut p, "team modify red prefix \"[R]\"");
    assert_eq!(team(&p, wolf), None, "owner without a team");
    let name = p.s.name.clone();
    run(&mut p, &format!("team join red {name}"));
    assert_eq!(team(&p, wolf), Some("red"));
    assert!(matches(&mut p, "@e[type=wolf,team=red]"));
    assert!(!matches(&mut p, "@e[type=wolf,team=!red]") && !matches(&mut p, "@e[type=wolf,team=]"));
    assert!(p.s.p_entity(&serde_json::json!({"team": "red"}), Some(crate::progress::pred::Who::E(E::Mob(wolf))), None));
    let shown = plain(&p.s.ent_display(E::Mob(wolf)));
    assert!(shown.starts_with("[R]"), "{shown}");
    let m = p.s.mob_ref(wolf).expect("wolf");
    assert_eq!(plain(&p.s.mob_display(m)), shown);

    // Same team as a zombie of the reds: allies.
    let (zombie, u) = mob(&mut p, Kind::Zombie, None);
    join(&mut p, "red", u);
    let both = |p: &Probe| {
        let of = |id| Party::Mob(p.s.mob_ref(id).expect("mob"));
        p.s.on_same_team(of(wolf), of(zombie))
    };
    assert!(both(&p));

    let (wild, _) = mob(&mut p, Kind::Wolf, None);
    p.s.mobs.get_mut(wild).expect("wild").owner = Some(me);
    assert_eq!(team(&p, wild), None, "owner left over on a wild wolf");
    assert!(matches(&mut p, "@e[type=wolf,team=]"));
    let own = p.s.mob_ref(wolf).expect("wolf").uuid;
    join(&mut p, "blue", own);
    assert_eq!(team(&p, wolf), Some("blue"), "its own team first");
    assert!(!both(&p));
}

/// The owner of an owner: the last of the chain counts, whatever the teams passed on the way; a
/// horse has no part in it for itself; a loop or an owner that is gone gives none.
#[test]
fn the_team_follows_the_chain_of_owners() {
    let (mut p, _dir) = new_world("pet-chain");
    run(&mut p, "team add red");
    run(&mut p, "team add blue");
    let (me, name) = (p.s.uuid, p.s.name.clone());
    run(&mut p, &format!("team join red {name}"));
    let (horse, horse_uuid) = mob(&mut p, Kind::Horse, None);
    p.s.mobs.get_mut(horse).expect("horse").mount.owner = Some(me);
    assert_eq!(team(&p, horse), None, "a horse keeps the ordinary rule");
    let (cat, cat_uuid) = mob(&mut p, Kind::Cat, Some(horse_uuid));
    assert_eq!(team(&p, cat), Some("red"), "through the horse");
    join(&mut p, "blue", horse_uuid);
    assert_eq!(team(&p, cat), Some("red"), "the team of the horse does not stop the search");
    let (parrot, _) = mob(&mut p, Kind::Parrot, Some(cat_uuid));
    assert_eq!(team(&p, parrot), Some("red"), "two links");
    // A kind that is never owned ends the chain with its own team.
    let (_, zombie_uuid) = mob(&mut p, Kind::Zombie, None);
    let (nautilus, _) = mob(&mut p, Kind::Nautilus, Some(zombie_uuid));
    assert_eq!(team(&p, nautilus), None);
    join(&mut p, "blue", zombie_uuid);
    assert_eq!(team(&p, nautilus), Some("blue"));
    // Loop between two pets, and an owner nobody knows.
    let (a, a_uuid) = mob(&mut p, Kind::Wolf, None);
    let (b, b_uuid) = mob(&mut p, Kind::Wolf, Some(a_uuid));
    let first = p.s.mobs.get_mut(a).expect("wolf");
    (first.tame, first.owner) = (true, Some(b_uuid));
    assert_eq!((team(&p, a), team(&p, b)), (None, None));
    let (lost, _) = mob(&mut p, Kind::ZombieNautilus, Some(0x77));
    assert_eq!(team(&p, lost), None);
}

/// Collision rule of the owner's team: a pet of a "never" team is neither pushed nor pushes.
#[test]
fn a_tamed_animal_takes_the_collision_rule_of_its_owner() {
    let (mut p, _dir) = new_world("pet-push");
    let (me, name) = (p.s.uuid, p.s.name.clone());
    let (pushed, _) = mob(&mut p, Kind::Wolf, Some(me));
    let moved = |p: &mut Probe| {
        p.s.mobs.get_mut(pushed).expect("wolf").vel = [0.0; 3];
        let mut zombie = p.s.new_mob(Kind::Zombie, [AT[0] + 0.3, AT[1], AT[2]], 0.0);
        p.s.mob_push_entities(&mut zombie);
        p.s.mob_ref(pushed).expect("wolf").vel[0] != 0.0
    };
    assert!(moved(&mut p), "no team");
    run(&mut p, "team add red");
    run(&mut p, "team modify red collisionRule never");
    assert!(moved(&mut p), "nobody in the team");
    run(&mut p, &format!("team join red {name}"));
    assert!(!moved(&mut p), "through its owner");
}
