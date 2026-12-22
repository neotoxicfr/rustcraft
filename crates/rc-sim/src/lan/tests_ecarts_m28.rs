//! Tamed animals of a guest: they follow, defend and avenge their owner whoever is installed in the
//! server, against creatures and other players alike.

use super::tests_g3f05::{FLOOR, G, T, feet, guest_ready, host_ready, host_stab, join, open, publish, server_tick};
use crate::mobs::mob::{Ent, Mob};
use crate::mobs::species::Kind;
use crate::player::Stack;
use crate::projectiles::{PKind, Proj};

const Y: i32 = FLOOR + 1;

/// A world open to one guest, by day, over a floor 34 blocks long: the host at x = 0, the guest at
/// `guest_x`, both ready.
fn host_and_guest(tag: &str, guest_x: i32) -> (T, G) {
    let mut t = open(&format!("m28-{tag}"));
    let far: Vec<(i32, i32)> = (-2..=3).flat_map(|x| (-2..=1).map(move |z| (x, z))).collect();
    t.s.load_now(&far);
    let stone = t.s.default_state("minecraft:stone");
    let air = t.s.default_state("minecraft:air");
    for x in -6..=28 {
        for z in -6..=6 {
            t.s.set_block([x, FLOOR, z], stone, 2);
            for y in Y..=FLOOR + 6 {
                t.s.set_block([x, y, z], air, 2);
            }
        }
    }
    publish(&mut t, false);
    let g = join(&mut t, "Guest", 2);
    host_ready(&mut t, feet([0, Y, 0]));
    guest_ready(&mut t, feet([guest_x, Y, 0]));
    match t.s.clocks.iter_mut().find(|(n, _)| n == "minecraft:overworld") {
        Some(c) => c.1 = 6_000,
        None => t.s.clocks.push(("minecraft:overworld".into(), 6_000)),
    }
    (t, g)
}

fn guest(t: &T) -> &super::ctx::PlayerCtx {
    t.s.lan.as_ref().unwrap().guests[0].ctx.as_ref().unwrap()
}

fn guest_mut(t: &mut T) -> &mut super::ctx::PlayerCtx {
    t.s.lan.as_mut().unwrap().guests[0].ctx.as_mut().unwrap()
}

fn mob(t: &T, id: i32) -> &Mob {
    t.s.mob_ref(id).expect("mob")
}

/// An animal tamed by `owner`, standing at `x`.
fn tamed(t: &mut T, kind: Kind, x: i32, owner: u128) -> i32 {
    let mut m = t.s.new_mob(kind, feet([x, Y, 2]), 0.0);
    m.rng = crate::mobs::jrand::JRand::new(0x28);
    (m.tame, m.owner, m.persistent) = (true, Some(owner), true);
    let id = m.id;
    t.s.add_mob(m);
    id
}

fn ticks(t: &mut T, n: u32) {
    for _ in 0..n {
        server_tick(t);
    }
}

fn ticks_until(t: &mut T, limit: u32, mut done: impl FnMut(&T) -> bool) -> bool {
    (0..limit).any(|_| {
        server_tick(t);
        done(t)
    })
}

/// Entity id of the player mob `id` is after.
fn player_after(t: &T, id: i32) -> Option<i32> {
    let m = mob(t, id);
    (m.target == Some(Ent::Player)).then(|| m.bound_player().unwrap_or(t.s.player_id))
}

/// A guest's animals next to the host, their owner 20 blocks away: they join their owner. The
/// host's own stay. Fails on the code before (the host being the nearest player, a guest's animal
/// never looked for its owner).
#[test]
fn a_guest_s_animals_follow_the_guest() {
    let (mut t, _g) = host_and_guest("follow", 20);
    let (host_uuid, guest_uuid) = (t.s.uuid, guest(&t).uuid);
    let wolf = tamed(&mut t, Kind::Wolf, 3, guest_uuid);
    let cat = tamed(&mut t, Kind::Cat, 2, guest_uuid);
    let hosts = tamed(&mut t, Kind::Wolf, 4, host_uuid);
    let near_guest = |t: &T, id: i32| crate::mobs::mth::dist2(mob(t, id).pos(), guest(t).pos) < 144.0;
    let joined = ticks_until(&mut t, 200, |t| near_guest(t, wolf) && near_guest(t, cat));
    assert!(joined, "wolf at {:?}, cat at {:?}", mob(&t, wolf).pos(), mob(&t, cat).pos());
    assert!(!near_guest(&t, hosts), "the host's wolf left the host");
}

/// A creature hurts the guest: the guest's wolf goes for it, the host's does not. Fails on the code
/// before (a guest's wolf only fought beside its owner when no other player was nearer to it).
#[test]
fn a_guest_s_wolf_defends_the_guest() {
    let (mut t, _g) = host_and_guest("defend", 6);
    let (host_uuid, guest_uuid) = (t.s.uuid, guest(&t).uuid);
    let wolf = tamed(&mut t, Kind::Wolf, 1, guest_uuid);
    let hosts = tamed(&mut t, Kind::Wolf, 0, host_uuid);
    let mut z = t.s.new_mob(Kind::Husk, feet([9, Y, 2]), 0.0);
    z.no_ai = true;
    let z = {
        let id = z.id;
        t.s.add_mob(z);
        id
    };
    ticks(&mut t, 5);
    let husk = mob(&t, z).clone();
    t.s.as_guest(0, |sv| sv.player_hurt_by_mob(&husk, "minecraft:mob_attack", 1.0, None));
    assert!(guest(&t).player_hurt_by.is_some(), "setup: the guest remembers its attacker");
    assert!(ticks_until(&mut t, 40, |t| mob(t, wolf).target == Some(Ent::Mob(z))), "the guest's wolf stood by");
    assert_ne!(mob(&t, hosts).target, Some(Ent::Mob(z)), "the host's wolf took a stranger's fight");
}

/// The host and the guest fight: the wolf of the one hit goes for the other, the wolf of the one who
/// hits too. With the `pvp` rule off, no wolf moves. Fails on the code before (a player who fought
/// the owner was never taken as a target).
#[test]
fn wolves_take_their_owners_side_between_players() {
    for (n, guest_owns) in [true, false].into_iter().enumerate() {
        for (k, guest_hits) in [true, false].into_iter().enumerate() {
            for pvp in [true, false] {
                let (mut t, _g) = host_and_guest(&format!("sides-{n}{k}{pvp}"), 2);
                let (host, guest_id) = ((t.s.uuid, t.s.player_id), guest(&t).player_id);
                let (owner, enemy) = if guest_owns { (guest(&t).uuid, host.1) } else { (host.0, guest_id) };
                let wolf = tamed(&mut t, Kind::Wolf, 1, owner);
                ticks(&mut t, 5);
                let hit = |t: &mut T| {
                    if guest_hits {
                        t.s.as_guest(0, |sv| {
                            sv.mobs.attack_ticker = 100;
                            sv.player_attack(host.1);
                        });
                    } else {
                        t.s.mobs.attack_ticker = 100;
                        t.s.player_attack(guest_id);
                    }
                };
                let who = format!("guest's wolf {guest_owns}, guest hits {guest_hits}");
                hit(&mut t);
                if !pvp {
                    // The hit landed before the rule was turned off: remembered, but not avenged.
                    crate::nbtio::set(&mut t.s.rules, "minecraft:pvp", rc_proto::nbt::Nbt::Byte(0));
                }
                let went = ticks_until(&mut t, 40, |t| player_after(t, wolf) == Some(enemy));
                assert_eq!(went, pvp, "{who}, pvp {pvp}: after {:?}", player_after(&t, wolf));
                assert_ne!(
                    player_after(&t, wolf),
                    Some(if guest_owns { guest_id } else { host.1 }),
                    "{who}: its owner"
                );
            }
        }
    }
}

/// A guest's sitting wolf, its owner far away, stays seated, and a guest's wolf hit by the host
/// fights back against the host: neither depends on who owns it. Guard on what already worked.
#[test]
fn a_guest_s_wolf_still_sits_and_retaliates() {
    let (mut t, _g) = host_and_guest("sits", 20);
    let guest_uuid = guest(&t).uuid;
    let sat = tamed(&mut t, Kind::Wolf, 3, guest_uuid);
    let i = t.s.mob_index(sat).unwrap();
    t.s.mobs.list.get_mut(i).unwrap().ordered_to_sit = true;
    ticks(&mut t, 60);
    assert!(mob(&t, sat).sitting, "stood up");
    assert!(mob(&t, sat).pos()[0] < 5.0, "left its place: {:?}", mob(&t, sat).pos());

    guest_mut(&mut t).pos = feet([5, Y, 0]);
    let wolf = tamed(&mut t, Kind::Wolf, 1, guest_uuid);
    ticks(&mut t, 5);
    t.s.pos = mob(&t, wolf).pos();
    t.s.pos[0] -= 1.0;
    t.s.mobs.attack_ticker = 100;
    t.s.player_attack(wolf);
    let host = t.s.player_id;
    assert!(ticks_until(&mut t, 40, |t| player_after(t, wolf) == Some(host)), "no retaliation against the host");
}

/// A guest's animal in panic, the host installed, teleports to the guest. Fails on the code before
/// for the wolf and the cat (never), and for the parrot (toward the installed player's place only
/// when that one was its owner).
#[test]
fn a_guest_s_animal_panics_toward_the_guest() {
    let (mut t, _g) = host_and_guest("panic", 24);
    let guest_uuid = guest(&t).uuid;
    for kind in [Kind::Wolf, Kind::Cat, Kind::Parrot] {
        let joined = (0..20).any(|seed| {
            let mut m = t.s.new_mob(kind, feet([1, Y, 0]), 0.0);
            m.rng = crate::mobs::jrand::JRand::new(seed);
            (m.tame, m.owner, m.on_ground) = (true, Some(guest_uuid), true);
            crate::mobs::surface::panic_tick(&mut t.s, &mut m, 1.5);
            crate::mobs::mth::dist2(m.pos(), guest(&t).pos) < 36.0
        });
        assert!(joined, "{kind:?} did not join the guest");
    }
    assert_eq!(t.s.installed_seat(), None, "the host is installed again");
}

/// The host hits the guest once, with a full attack charge.
fn host_hits_guest(t: &mut T) {
    let guest_id = guest(t).player_id;
    t.s.mobs.attack_ticker = 100;
    t.s.player_attack(guest_id);
}

/// The dead guest respawns and stands at `x`, ready.
fn guest_back(t: &mut T, x: i32) {
    t.s.as_guest(0, |sv| sv.perform_respawn());
    guest_ready(t, feet([x, Y, 0]));
}

/// Whether the wolf goes for the guest within 100 ticks.
fn goes_for_the_guest(t: &mut T, wolf: i32) -> bool {
    let guest_id = guest(t).player_id;
    ticks_until(t, 100, |t| player_after(t, wolf) == Some(guest_id))
}

/// The host kills the guest: back 5 blocks from the host's wolf, at once or after a while, the guest
/// is a new player nobody hit, the wolf leaves them alone. Fails on the code before (the last victim
/// was kept, under the id the respawned player keeps).
#[test]
fn a_killed_guest_is_not_attacked_once_back() {
    for dead_for in [0, 25] {
        let (mut t, _g) = host_and_guest(&format!("victim-back-{dead_for}"), 2);
        let host = t.s.uuid;
        let wolf = tamed(&mut t, Kind::Wolf, 1, host);
        ticks(&mut t, 5);
        guest_mut(&mut t).vit.health = 0.5;
        host_hits_guest(&mut t);
        assert!(guest(&t).vit.dead, "setup: the guest survived");
        ticks(&mut t, dead_for);
        guest_back(&mut t, 6);
        assert!(!goes_for_the_guest(&mut t, wolf), "attacked {dead_for} ticks after the kill");
    }
}

/// The guest hits the host, dies, and is back within the 100 ticks an attacker is remembered: the
/// host's wolf does not avenge the hit any more, `execute on attacker` finds nobody, but the guest
/// is still credited with the host's death. An arrow landing after its shooter died names nobody
/// either. Fails on the code before (the wolf attacked the respawned guest).
#[test]
fn a_dead_attacker_is_not_avenged_once_back() {
    use crate::commands::ents::E;
    let (mut t, _g) = host_and_guest("attacker-back", 2);
    let (host, guest_id) = ((t.s.uuid, t.s.player_id), guest(&t).player_id);
    let wolf = tamed(&mut t, Kind::Wolf, 1, host.0);
    ticks(&mut t, 5);
    t.s.as_guest(0, |sv| {
        sv.mobs.attack_ticker = 100;
        sv.player_attack(host.1);
    });
    assert!(matches!(t.s.relation_attacker(E::Player), Some(E::OtherPlayer(id)) if id == guest_id), "setup: no attacker");
    t.s.as_guest(0, |sv| {
        sv.hurt("minecraft:generic_kill", 100.0);
    });
    assert!(guest(&t).vit.dead, "setup: the guest survived");
    assert!(t.s.relation_attacker(E::Player).is_none(), "a dead attacker is still the last one");
    ticks(&mut t, 10);
    t.s.life.vit.cooldown = 0;
    assert!(t.s.hurt_by_player("minecraft:arrow", 1.0, guest_id), "setup: the late arrow did nothing");
    guest_back(&mut t, 6);
    assert_eq!(t.s.recent_player_attacker(), Some(guest_id), "the credit of a death is lost");
    assert!(!goes_for_the_guest(&mut t, wolf), "avenged on the player back in the game");
}

/// The host hits the guest, dies and respawns: the new player has hit nobody. Fails without the
/// last victim forgotten at the respawn.
#[test]
fn a_respawned_owner_has_no_victim() {
    let (mut t, _g) = host_and_guest("owner-back", 6);
    let host = t.s.uuid;
    let wolf = tamed(&mut t, Kind::Wolf, 1, host);
    ticks(&mut t, 5);
    host_hits_guest(&mut t);
    assert!(t.s.foe_of_installed_player(true).is_some(), "setup: no victim");
    t.s.hurt("minecraft:generic_kill", 100.0);
    assert!(t.s.life.vit.dead, "setup: the host survived");
    t.s.perform_respawn();
    host_ready(&mut t, feet([0, Y, 0]));
    assert!(!goes_for_the_guest(&mut t, wolf), "the wolf took on the victim of the old player");
}

/// An arrow, a wind charge and a spear's stab of the host name the guest as its last victim, like a
/// plain hit: the host's wolf goes for them. Fails on the code before (no player was a victim).
#[test]
fn projectiles_and_stabs_name_the_victim() {
    for how in ["arrow", "wind_charge", "iron_spear"] {
        let (mut t, _g) = host_and_guest(&format!("named-by-{how}"), 3);
        let host = t.s.uuid;
        let wolf = tamed(&mut t, Kind::Wolf, 1, host);
        ticks(&mut t, 5);
        let stack = Stack { id: format!("minecraft:{how}"), count: 1, components: None };
        let kind = match how {
            "arrow" => Some(PKind::Arrow),
            "wind_charge" => Some(PKind::WindCharge),
            _ => None,
        };
        if let Some(kind) = kind {
            let id = t.s.proj_new_id();
            let mut p = Proj::new(kind, id, [1.5, f64::from(Y) + 1.0, 0.5], stack);
            (p.owner, p.damage, p.vel, p.left_owner) = (Some(host), 2.0, [1.0, 0.0, 0.0], true);
            t.s.proj_add(p);
        } else {
            (t.s.yaw, t.s.pitch) = (-90.0, 0.0);
            t.s.proj_player.known_move = [0.0; 3];
            let held = 36 + t.s.held as usize;
            t.s.slots[held] = Some(stack);
            t.s.equipment_tick();
            host_stab(&mut t);
        }
        assert!(goes_for_the_guest(&mut t, wolf), "{how}: victim {:?}", t.s.foe_of_installed_player(true));
    }
}

/// Two players of a team without friendly fire: a hit from before they joined it is not taken up by
/// the wolf. Guard, with the plain hit as its control.
#[test]
fn a_wolf_spares_its_owners_team() {
    for team in [true, false] {
        let (mut t, _g) = host_and_guest(&format!("team-{team}"), 3);
        let (host, names) = (t.s.uuid, [t.s.name.clone(), guest(&t).name.clone()]);
        let wolf = tamed(&mut t, Kind::Wolf, 1, host);
        ticks(&mut t, 5);
        host_hits_guest(&mut t);
        if team {
            for command in ["team add red", "team modify red friendlyFire false"] {
                let src = t.s.server_source();
                assert!(t.s.perform(src, command).0, "{command}");
            }
            for name in &names {
                t.s.cmd.scores.join_team(name, "red");
            }
            for name in &names {
                t.s.cmd.scores.join_team(name, "red");
            }
        }
        assert_eq!(goes_for_the_guest(&mut t, wolf), !team, "same team {team}");
    }
}

/// What a fox asks of the attacker of a trusted being, a last victim, counts players: alive only.
/// Fails on the code before (a player who had just hit a player had no victim).
#[test]
fn a_player_is_a_victim_for_a_fox() {
    let (mut t, _g) = host_and_guest("fox", 2);
    let has_victim = |t: &T| crate::mobs::wild::fox::has_last_hurt_mob(&t.s, Ent::Player);
    assert!(!has_victim(&t), "setup: nobody hit");
    host_hits_guest(&mut t);
    assert!(has_victim(&t), "the guest is no victim");
    guest_mut(&mut t).vit.dead = true;
    assert!(!has_victim(&t), "a dead victim");
}
