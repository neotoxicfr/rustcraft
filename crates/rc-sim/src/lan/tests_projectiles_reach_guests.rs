//! Projectiles and the guests of the local network: a guest's projectile is the guest's (kill
//! credit, pearl teleport, the arrow's hit sound sent to it), and a projectile hits a guest like
//! the host (a mob's arrow, a splash potion).

use super::tests_g3f05::{
    FLOOR, G, T, body, drain, feet, guest_packets, guest_ready, host_ready, id_of, ids, join, open, publish,
    server_tick,
};
use crate::dims::NETHER;
use crate::mobs::species::Kind;
use crate::player::Stack;
use crate::projectiles::{PKind, Proj};

fn host_and_guest(tag: &str, host: [f64; 3], guest_at: [f64; 3]) -> (T, G) {
    let mut t = open(tag);
    publish(&mut t, false);
    let g = join(&mut t, "Guest", 2);
    host_ready(&mut t, host);
    guest_ready(&mut t, guest_at);
    (t, g)
}

fn guest(t: &T) -> &super::ctx::PlayerCtx {
    t.s.lan.as_ref().unwrap().guests[0].ctx.as_ref().unwrap()
}

fn stack(id: &str) -> Stack {
    Stack { id: id.into(), count: 1, components: None }
}

/// An arrow of `owner` at `pos` flying at `vel`, out of its owner's reach already.
pub(super) fn arrow(t: &mut T, owner: u128, pos: [f64; 3], vel: [f64; 3]) -> i32 {
    let id = t.s.proj_new_id();
    let mut a = Proj::new(PKind::Arrow, id, pos, stack("minecraft:arrow"));
    a.owner = Some(owner);
    a.damage = 2.0;
    a.vel = vel;
    a.left_owner = true;
    t.s.proj_add(a);
    id
}

/// Ticks the server until `done` holds (at most `limit` ticks).
fn ticks_until(t: &mut T, limit: u32, mut done: impl FnMut(&T) -> bool) -> bool {
    for _ in 0..limit {
        server_tick(t);
        if done(t) {
            return true;
        }
    }
    false
}

/// The arrow-hit game event (6) among a guest's packets.
fn got_arrow_hit_sound(t: &T, g: &G) -> bool {
    let game_event = ids(t).game_event;
    guest_packets(g).iter().any(|p| id_of(p) == game_event && body(p).first() == Some(&6))
}

/// The guest's arrow hits the host: the host is hurt, and the guest's client gets the arrow's
/// hit sound (the game sends it to the shooting player). Fails on the code before (the arrow had
/// no owner it could find: no sound); sabotage verified (failure): the guest's projectiles ticked
/// with the host installed.
#[test]
fn a_guest_arrow_on_the_host_rings_for_the_guest() {
    let (mut t, g) = host_and_guest("guest-arrow-host", feet([-3, FLOOR + 1, 0]), feet([3, FLOOR + 1, 0]));
    let shooter = guest(&t).uuid;
    arrow(&mut t, shooter, [2.0, f64::from(FLOOR) + 2.0, 0.5], [-2.0, 0.0, 0.0]);
    let _ = guest_packets(&g);
    assert!(ticks_until(&mut t, 10, |t| t.s.life.vit.health < 20.0), "the guest's arrow never hurt the host");
    assert!(got_arrow_hit_sound(&t, &g), "the shooting guest heard no arrow hit sound");
}

/// The `pvp` rule off, the guest's arrow flies through the host without hurting them. Fails
/// with the host kept among the arrow's targets (the arrow stops at the host and drops);
/// sabotage verified (failure): the player the shooter may not hurt kept among the targets.
#[test]
fn a_guest_arrow_passes_through_the_host_when_pvp_is_off() {
    let (mut t, _g) = host_and_guest("guest-arrow-no-pvp", feet([-3, FLOOR + 1, 0]), feet([3, FLOOR + 1, 0]));
    crate::nbtio::set(&mut t.s.rules, "minecraft:pvp", rc_proto::nbt::Nbt::Byte(0));
    let shooter = guest(&t).uuid;
    let id = arrow(&mut t, shooter, [2.0, f64::from(FLOOR) + 2.0, 0.5], [-2.0, 0.0, 0.0]);
    let host_x = t.s.pos[0];
    let past_the_host = |t: &T| t.s.proj.list.iter().any(|p| p.id == id && p.pos[0] < host_x - 1.0);
    assert!(ticks_until(&mut t, 10, past_the_host), "the arrow did not fly through the host");
    assert_eq!(t.s.life.vit.health, 20.0, "the host was not hurt");
}

/// The `pvp` rule off, the guest's splash potion of harming breaks at the host's feet: the host
/// is spared. Fails with the victim's refusal removed (the host takes the harm); sabotage
/// verified (failure): the refusal of another player's damage removed.
#[test]
fn a_guest_splash_potion_spares_the_host_when_pvp_is_off() {
    let (mut t, _g) = host_and_guest("guest-splash-no-pvp", feet([3, FLOOR + 1, 3]), feet([-5, FLOOR + 1, -5]));
    crate::nbtio::set(&mut t.s.rules, "minecraft:pvp", rc_proto::nbt::Nbt::Byte(0));
    let owner = guest(&t).uuid;
    splash_harming(&mut t, owner, [3.5, f64::from(FLOOR) + 2.5, 3.5]);
    // The harm is dealt as the potion breaks: wait for its breaking event (2007) before judging
    // the host's health, or a potion that never broke would pass.
    let mut broke = false;
    let _ = ticks_until(&mut t, 20, |t| {
        broke |= drain(t).iter().any(|e| matches!(e, rc_client::Event::LevelEvent { kind: 2007, .. }));
        broke
    });
    assert!(broke, "the guest's splash potion never broke");
    assert_eq!(t.s.life.vit.health, 20.0, "the guest's splash hurt the host despite the pvp rule");
}

/// The guest's arrow kills the host: the death message names the guest as the killer. Fails
/// with the author left out (a death by an arrow from nobody); sabotage verified (failure): the
/// shooting player not given to the death message.
#[test]
fn a_host_killed_by_a_guest_arrow_dies_by_the_guest() {
    let (mut t, _g) = host_and_guest("guest-arrow-death", feet([-3, FLOOR + 1, 0]), feet([3, FLOOR + 1, 0]));
    t.s.life.vit.health = 1.0;
    let shooter = guest(&t).uuid;
    arrow(&mut t, shooter, [2.0, f64::from(FLOOR) + 2.0, 0.5], [-2.0, 0.0, 0.0]);
    let _ = drain(&t);
    assert!(ticks_until(&mut t, 10, |t| t.s.life.vit.dead), "the guest's arrow did not kill the host");
    let message = drain(&t).into_iter().find_map(|e| match e {
        rc_client::Event::Died { message, .. } => message,
        _ => None,
    });
    let message = format!("{:?}", message.expect("the host's death message"));
    assert!(message.contains("death.attack.arrow"), "a death by an arrow: {message}");
    assert!(message.contains("Guest"), "the guest is named as the killer: {message}");
}

/// The guest's arrow kills a zombie: the kill is the guest's (its statistic), not the host's.
/// Fails on the code before (no owner found: nobody credited); sabotage verified (failure): the
/// guest's projectiles ticked with the host installed.
#[test]
fn a_guest_arrow_kill_is_credited_to_the_guest() {
    let (mut t, _g) = host_and_guest("guest-arrow-kill", feet([-5, FLOOR + 1, -5]), feet([-3, FLOOR + 1, 0]));
    let mut z = t.s.new_mob(Kind::Zombie, feet([3, FLOOR + 1, 0]), 0.0);
    z.health = 1.0;
    let zid = z.id;
    t.s.add_mob(z);
    let shooter = guest(&t).uuid;
    arrow(&mut t, shooter, [-2.0, f64::from(FLOOR) + 2.0, 0.5], [2.0, 0.0, 0.0]);
    assert!(ticks_until(&mut t, 10, |t| t.s.mob_ref(zid).is_none_or(|m| !m.alive())), "the zombie survived");
    let by_guest = t.s.as_guest(0, |sv| sv.stat_value("minecraft:killed", "minecraft:zombie"));
    assert_eq!(by_guest, 1, "the guest is credited with the zombie");
    assert_eq!(t.s.stat_value("minecraft:killed", "minecraft:zombie"), 0, "the host killed nothing");
}

/// A mob's arrow flying at the guest hurts it. Fails on the code before (the guests were no
/// targets of a projectile: the arrow flew through); sabotage verified (failure): the other
/// players left out of the targets.
#[test]
fn a_mob_arrow_hurts_the_guest() {
    let (mut t, _g) = host_and_guest("mob-arrow-guest", feet([-5, FLOOR + 1, -5]), feet([3, FLOOR + 1, 0]));
    let skeleton = t.s.new_mob(Kind::Skeleton, feet([-4, FLOOR + 1, 4]), 0.0);
    let owner = skeleton.uuid;
    t.s.add_mob(skeleton);
    arrow(&mut t, owner, [-1.0, f64::from(FLOOR) + 2.0, 0.5], [2.0, 0.0, 0.0]);
    assert!(ticks_until(&mut t, 10, |t| guest(t).vit.health < 20.0), "the mob's arrow never hurt the guest");
}

/// The guest throws an ender pearl onto the floor: it is teleported where it lands. Fails on the
/// code before (a pearl teleported its owner only when it was the host: the guest's pearl broke
/// with no effect); sabotage verified (failure): the guest's projectiles ticked with the host
/// installed.
#[test]
fn a_guest_pearl_teleports_the_guest() {
    let (mut t, _g) = host_and_guest("guest-pearl-teleport", feet([-5, FLOOR + 1, -5]), feet([-3, FLOOR + 1, 0]));
    let id = t.s.proj_new_id();
    let mut pearl =
        Proj::new(PKind::EnderPearl, id, [3.5, f64::from(FLOOR) + 3.0, 3.5], stack("minecraft:ender_pearl"));
    pearl.owner = Some(guest(&t).uuid);
    pearl.vel = [0.0, -0.5, 0.0];
    t.s.proj_add(pearl);
    let landed =
        ticks_until(&mut t, 20, |t| (guest(t).pos[0] - 3.5).abs() < 0.01 && (guest(t).pos[2] - 3.5).abs() < 0.01);
    assert!(landed, "the guest was not teleported to its pearl (at {:?})", guest(&t).pos);
    assert!(guest(&t).vit.health < 20.0, "the pearl's landing hurts the guest");
    assert!(t.s.life.vit.health == 20.0 && t.s.pos[0] < 0.0, "the host stayed where it was, unhurt");
}

/// A splash potion of harming the host breaks at the guest's feet: the guest is hurt. Fails on
/// the code before (a splash only reached the mobs and the host); sabotage verified (failure):
/// the other players left out of the splash.
#[test]
fn a_splash_potion_reaches_the_guest() {
    let (mut t, _g) = host_and_guest("splash-guest", feet([-5, FLOOR + 1, -5]), feet([3, FLOOR + 1, 3]));
    let owner = t.s.uuid;
    splash_harming(&mut t, owner, [3.5, f64::from(FLOOR) + 2.5, 3.5]);
    assert!(ticks_until(&mut t, 20, |t| guest(t).vit.health < 20.0), "the splash never reached the guest");
}

/// A splash potion of harming of `owner` falling from `pos`.
fn splash_harming(t: &mut T, owner: u128, pos: [f64; 3]) {
    let id = t.s.proj_new_id();
    let mut item = stack("minecraft:splash_potion");
    crate::items::set_component(
        &mut item,
        "minecraft:potion_contents",
        rc_proto::nbt::Nbt::Compound(vec![("potion".into(), rc_proto::nbt::Nbt::String("minecraft:harming".into()))]),
    );
    let mut potion = Proj::new(PKind::SplashPotion, id, pos, item);
    potion.owner = Some(owner);
    potion.vel = [0.0, -0.5, 0.0];
    t.s.proj_add(potion);
}

/// The host's arrow hurts the guest: `player_hurt_entity` describes the guest as the entity hurt
/// (a condition on a player passes), as the game gives the victim to the criterion. Fails on the
/// code before (no victim given: any `entity` condition failed).
#[test]
fn a_host_arrow_on_the_guest_names_the_guest_to_player_hurt_entity() {
    let (mut t, _g) = host_and_guest("host-arrow-hurt-entity", feet([-3, FLOOR + 1, 0]), feet([3, FLOOR + 1, 0]));
    let mut raw = std::collections::BTreeMap::new();
    raw.insert(
        "t:hurt_player".to_owned(),
        serde_json::json!({"criteria": {"hit": {"trigger": "minecraft:player_hurt_entity",
            "conditions": {"entity": {"minecraft:entity_type": "minecraft:player"}}}}}),
    );
    t.s.prog.reload(std::sync::Arc::new(crate::progress::Tree::build(raw)));
    let host = t.s.uuid;
    arrow(&mut t, host, [-2.0, f64::from(FLOOR) + 2.0, 0.5], [2.0, 0.0, 0.0]);
    assert!(ticks_until(&mut t, 10, |t| guest(t).vit.health < 20.0), "the host's arrow never hurt the guest");
    let done = t.s.prog.tree.index.get("t:hurt_player").is_some_and(|&i| t.s.prog.done(i));
    assert!(done, "player_hurt_entity did not see the guest as the entity hurt");
}

/// The host's arrow hurts the guest: the guest remembers the host as its last attacker (the game
/// records the player behind any damage, a projectile's included), so a death by something else
/// soon after is still the host's kill. Fails on the code before (nothing recorded: that death
/// credited nobody, and a melee attacker of the last 100 ticks kept the credit of an arrow kill).
#[test]
fn a_host_arrow_makes_the_host_the_guests_last_attacker() {
    let (mut t, _g) = host_and_guest("host-arrow-attacker", feet([-3, FLOOR + 1, 0]), feet([3, FLOOR + 1, 0]));
    let (host, host_id) = (t.s.uuid, t.s.player_id);
    arrow(&mut t, host, [-2.0, f64::from(FLOOR) + 2.0, 0.5], [2.0, 0.0, 0.0]);
    assert!(ticks_until(&mut t, 10, |t| guest(t).vit.health < 20.0), "the host's arrow never hurt the guest");
    assert_eq!(guest(&t).player_hurt_by_player.map(|a| a.0), Some(host_id), "the guest does not remember the host");
    t.s.as_guest(0, |sv| {
        sv.hurt("minecraft:generic_kill", 100.0);
    });
    assert!(guest(&t).vit.dead, "the guest survived");
    let by_player = t.s.as_guest(0, |sv| sv.stat_value("minecraft:killed_by", "minecraft:player"));
    assert_eq!(by_player, 1, "the guest not counted killed by a player");
    assert_eq!(t.s.stat_value("minecraft:custom", "minecraft:player_kills"), 1, "the host not credited");
}

/// The host's arrow kills the guest: one player kill for the host (its death credits it, the
/// arrow's report no longer does it a second time).
#[test]
fn a_host_arrow_kill_is_credited_once() {
    let (mut t, _g) = host_and_guest("host-arrow-kill-once", feet([-3, FLOOR + 1, 0]), feet([3, FLOOR + 1, 0]));
    if let Some(c) = t.s.lan.as_mut().and_then(|l| l.guests[0].ctx.as_mut()) {
        c.vit.health = 1.0;
    }
    let host = t.s.uuid;
    arrow(&mut t, host, [-2.0, f64::from(FLOOR) + 2.0, 0.5], [2.0, 0.0, 0.0]);
    assert!(ticks_until(&mut t, 10, |t| guest(t).vit.dead), "the host's arrow did not kill the guest");
    assert_eq!(t.s.stat_value("minecraft:custom", "minecraft:player_kills"), 1, "player kills of the host");
}

/// A snowball of the host hits the guest: it takes nothing from its health, but it is a hit: the
/// thrower becomes the last attacker, the guest is pushed along the flight and gets its
/// invulnerability window (since 26.4; until then a player refused a hit of nothing).
#[test]
fn a_host_snowball_pushes_the_guest_without_hurting_it() {
    let (mut t, _g) = host_and_guest("host-snowball-guest", feet([-3, FLOOR + 1, 0]), feet([3, FLOOR + 1, 0]));
    let c = t.s.lan.as_mut().unwrap().guests[0].ctx.as_mut().unwrap();
    let by_mob = Some((crate::mobs::mob::Ent::Mob(-1), c.player_ticks));
    c.player_hurt_by = by_mob;
    let vel = c.player_vel;
    let (host, id) = (t.s.uuid, t.s.proj_new_id());
    let mut ball = Proj::new(PKind::Snowball, id, [-2.0, f64::from(FLOOR) + 2.0, 0.5], stack("minecraft:snowball"));
    ball.owner = Some(host);
    ball.vel = [2.0, 0.0, 0.0];
    ball.left_owner = true;
    t.s.proj_add(ball);
    let mut last = [0.0; 3];
    let gone = ticks_until(&mut t, 10, |t| match t.s.proj.list.iter().find(|p| p.id == id && !p.removed) {
        Some(p) => {
            last = p.pos;
            false
        }
        None => true,
    });
    // Two blocks a tick: last seen in the air just short of the guest, it broke on the guest.
    let reached = last[0] > 1.5 && last[0] < 3.2 && last[1] > f64::from(FLOOR) + 1.5;
    assert!(gone && reached, "the snowball did not break on the guest (last seen at {last:?})");
    let c = guest(&t);
    assert_eq!(c.player_hurt_by_player.map(|(id, _)| id), Some(t.s.player_id), "the thrower is not the last attacker");
    assert_eq!(c.player_hurt_by, None, "the guest still blames the mob");
    assert_eq!(c.vit.health, 20.0, "the snowball hurt");
    assert!(c.vit.cooldown > 10, "no invulnerability window");
    // A push of 0.4, slowed for one tick by the ground (0.6 x 0.91).
    assert!((c.player_vel[0] - vel[0] - 0.2184).abs() < 1.0e-3, "not pushed along the flight: {:?}", c.player_vel);
}

/// A pearl in flight of `owner` above the floor.
fn pearl_in_flight(t: &mut T, owner: u128, x: f64) {
    let id = t.s.proj_new_id();
    let mut pearl = Proj::new(PKind::EnderPearl, id, [x, f64::from(FLOOR) + 4.0, 3.5], stack("minecraft:ender_pearl"));
    pearl.owner = Some(owner);
    t.s.proj_add(pearl);
}

/// The world saved with pearls in flight: the guest's goes into the guest's file only, like the
/// host's into the host's, and a pearl whose owner is not in game stays in the entity chunks (the
/// game takes its players out before saving the chunks). Fails on the code before (the guest's
/// pearl was also written into the chunks: a second pearl on reopening).
#[test]
fn a_guest_pearl_is_saved_with_the_guest_only() {
    let (mut t, _g) = host_and_guest("guest-pearl-save", feet([-5, FLOOR + 1, -5]), feet([-3, FLOOR + 1, 0]));
    let (host, visitor) = (t.s.uuid, guest(&t).uuid);
    pearl_in_flight(&mut t, host, 1.5);
    pearl_in_flight(&mut t, visitor, 2.5);
    pearl_in_flight(&mut t, 0x1234, 3.5);
    let mut by_chunk = std::collections::BTreeMap::new();
    t.s.projectiles_into_chunks(&mut by_chunk);
    let owners: Vec<u128> = by_chunk.values().flatten().filter_map(|n| crate::nbtio::uuid(n.get("Owner"))).collect();
    assert_eq!(owners, vec![0x1234], "owners of the pearls written into the chunks");
    let in_file = t.s.as_guest(0, |sv| crate::nbtio::list(sv.player_nbt().get("ender_pearls")).len());
    assert_eq!(in_file, 1, "the guest's pearl in its file");
}

/// A motionless pearl of `owner` at `pos`, in the world the server works in.
fn still_pearl(s: &mut crate::server::Server, owner: u128, pos: [f64; 3]) {
    let id = s.proj_new_id();
    let mut pearl = Proj::new(PKind::EnderPearl, id, pos, stack("minecraft:ender_pearl"));
    pearl.owner = Some(owner);
    pearl.kept.update(|k| k.no_gravity = true);
    s.proj_add(pearl);
}

/// The living pearls of the world the server works in: (owner, position).
fn pearls_here(s: &crate::server::Server) -> Vec<(Option<u128>, [f64; 3])> {
    let alive = s.proj.list.iter().filter(|p| !p.removed && p.kind == PKind::EnderPearl);
    alive.map(|p| (p.owner, p.pos)).collect()
}

/// A guest leaves with a pearl in the host's world and one in the Nether, then comes back into the
/// host's world: each pearl is put back once in its own world, with its ticket there, and the next
/// save writes both into the guest's file and neither into the chunks. Fails on the code before
/// (only the first player ticked with a world's entity walk had its pearls put back: those of a
/// guest of the host's world stayed in its file for good).
#[test]
fn a_guest_coming_back_finds_its_pearls_in_flight() {
    let (host_at, guest_at) = (feet([-5, FLOOR + 1, -5]), feet([-3, FLOOR + 1, 0]));
    let (mut t, _g) = host_and_guest("guest-pearl-back", host_at, guest_at);
    let visitor = guest(&t).uuid;
    let (near, far) = ([3.5, f64::from(FLOOR) + 4.0, 3.5], [8.5, 200.0, 8.5]);
    still_pearl(&mut t.s, visitor, near);
    t.s.in_world(NETHER, |s| still_pearl(s, visitor, far));
    t.s.lan_leave(0);
    // The guest's file is on disk before it is read again.
    t.s.writer.take().expect("writer of the guest's file").finish();
    assert_eq!(pearls_here(&t.s), vec![], "the pearls leave with the guest");
    assert_eq!(t.s.in_world(NETHER, |s| pearls_here(s)), vec![], "the pearls leave with the guest");

    let _back = join(&mut t, "Guest", 2);
    guest_ready(&mut t, guest_at);
    for _ in 0..3 {
        server_tick(&mut t);
    }
    assert!(guest(&t).proj_player.pending_pearls.is_empty(), "pearls left waiting");
    assert_eq!(pearls_here(&t.s), vec![(Some(visitor), near)], "in the host's world");
    assert!(t.s.proj.tickets.iter().any(|k| k.chunk == (0, 0) && k.live), "ticket in the host's world");
    let (nether, ticket) =
        t.s.in_world(NETHER, |s| (pearls_here(s), s.proj.tickets.iter().any(|k| k.chunk == (0, 0) && k.live)));
    assert_eq!(nether, vec![(Some(visitor), far)], "in the Nether");
    assert!(ticket, "ticket in the Nether");

    let in_file = t.s.as_guest(0, |sv| crate::nbtio::list(sv.player_nbt().get("ender_pearls")).len());
    assert_eq!(in_file, 2, "pearls in the guest's file");
    let mut by_chunk = std::collections::BTreeMap::new();
    t.s.projectiles_into_chunks(&mut by_chunk);
    t.s.in_world(NETHER, |s| s.projectiles_into_chunks(&mut by_chunk));
    assert!(by_chunk.is_empty(), "pearls of the guest in the chunks: {by_chunk:?}");
}

/// A world saved up to v0.0.7 holds the guest's pearl in its chunk and in the guest's file: one
/// pearl flies, whichever copy is read first (the game refuses a second entity with a UUID in
/// use). Fails without the check: two pearls.
#[test]
fn a_guest_pearl_saved_twice_flies_once() {
    let (mut t, _g) = host_and_guest("guest-pearl-twice", feet([-5, FLOOR + 1, -5]), feet([-3, FLOOR + 1, 0]));
    let visitor = guest(&t).uuid;
    let at = [3.5, f64::from(FLOOR) + 4.0, 3.5];
    still_pearl(&mut t.s, visitor, at);
    let mut copy = t.s.proj_to_nbt(t.s.proj.list.last().expect("pearl"));
    // The chunk's copy flies, the guest's file is read after it.
    crate::nbtio::set(&mut copy, "ender_pearl_dimension", rc_proto::nbt::Nbt::String(t.s.dim.name.clone()));
    let c = t.s.lan.as_mut().unwrap().guests[0].ctx.as_mut().unwrap();
    crate::nbtio::set(&mut c.pdata.root, "ender_pearls", rc_proto::nbt::Nbt::List(vec![copy.clone()]));
    server_tick(&mut t);
    assert!(guest(&t).proj_player.pearls_read, "the guest's file was not read");
    assert_eq!(pearls_here(&t.s), vec![(Some(visitor), at)], "file read after the chunk");
    // The file's copy flies, the chunk is read after it.
    t.s.proj.adopted.remove(&(0, 0));
    t.s.entities.entry((0, 0)).or_default().push((0, copy));
    t.s.adopt_projectiles(&[(0, 0)]);
    assert_eq!(pearls_here(&t.s), vec![(Some(visitor), at)], "chunk read after the file");
}

/// Evoker fangs a command gave to a guest (`Owner`) are the guest's: they spare it, and the host
/// they bite remembers the guest as its attacker; a host of the guest's team is spared. Before:
/// plain magic, from nobody, on both.
#[test]
fn fangs_of_a_guest_bite_the_host_in_its_name() {
    for teammates in [false, true] {
        let tag = if teammates { "guest-fangs-team" } else { "guest-fangs" };
        let (mut t, _g) = host_and_guest(tag, feet([3, FLOOR + 1, 3]), feet([3, FLOOR + 1, 3]));
        let (visitor, visitor_id) = (guest(&t).uuid, guest(&t).player_id);
        if teammates {
            let join = |name: &str| format!("team join friends {name}");
            for c in ["team add friends".to_owned(), join(&t.s.name), join(&guest(&t).name)] {
                let src = t.s.server_source();
                assert!(t.s.perform(src, &c).0, "command refused: {c}");
            }
        }
        let at = t.s.pos;
        let id = t.s.proj_new_id();
        t.s.mobs.ill.fangs.push(crate::mobs::illagers::spells::Fangs::new(id, 1, at, 0.0, 0, Some(visitor)));
        let bitten = ticks_until(&mut t, 12, |t| t.s.life.vit.health < 20.0);
        assert_eq!(bitten, !teammates, "host bitten");
        assert_eq!(guest(&t).vit.health, 20.0, "the fangs bit their owner");
        let attacker = t.s.mobs.player_hurt_by_player.map(|a| a.0);
        assert_eq!(attacker, (!teammates).then_some(visitor_id), "attacker of the host");
    }
}
