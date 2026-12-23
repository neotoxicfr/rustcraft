//! Combat between players: the thorns of a player's armor answer another player's hit, stab and
//! arrow; its fire follows the enchantment's own effect; a mob hurt by a guest is the guest's; an
//! interaction entity remembers which player touched it; the velocity a blow or a fishing rod gives
//! another player; what the wolf of a player does to another one.

use rc_proto::nbt::Nbt;

use super::tests_g3f05::{
    FLOOR, G, T, feet, guest_packets, guest_ready, host_ready, host_stab, id_of, ids, join, motion_body, motion_bodies, open,
    publish, server_tick,
};
use crate::commands::ents::E;
use crate::mobs::mob::Ent;
use crate::mobs::species::Kind;
use crate::player::Stack;
use crate::projectiles::{PKind, Proj};

fn host_and_guest(tag: &str) -> (T, G, i32) {
    let mut t = open(tag);
    publish(&mut t, false);
    let g = join(&mut t, "Guest", 2);
    host_ready(&mut t, feet([0, FLOOR + 1, 0]));
    guest_ready(&mut t, feet([0, FLOOR + 1, 2]));
    let id = guest(&mut t).player_id;
    (t, g, id)
}

fn guest(t: &mut T) -> &mut super::ctx::PlayerCtx {
    t.s.lan.as_mut().unwrap().guests[0].ctx.as_mut().unwrap()
}

fn enchanted(id: &str, enchantment: &str, level: i32) -> Stack {
    let mut s = Stack { id: id.into(), count: 1, components: None };
    let fields = vec![(enchantment.to_owned(), Nbt::Int(level))];
    crate::items::set_component(&mut s, "minecraft:enchantments", Nbt::Compound(fields.into_iter().collect()));
    s
}

/// Slot of the chest piece in a player's inventory.
const CHEST: usize = 6;

/// The guest wears a chestplate whose thorns always answer, whole; the host is in full health.
fn spiky_guest(t: &mut T) {
    let c = guest(t);
    c.slots[CHEST] = Some(enchanted("minecraft:iron_chestplate", "minecraft:thorns", 7));
    (c.vit.health, c.vit.cooldown) = (20.0, 0);
    (t.s.life.vit.health, t.s.life.vit.cooldown) = (20.0, 0);
    t.s.life.vit.last_damage = None;
    t.s.mobs.player_hurt_by_player = None;
}

/// Points lost by the host and wear of the guest's chestplate.
fn answer(t: &mut T) -> (f32, i32) {
    let piece = guest(t).slots[CHEST].clone().expect("chestplate");
    (20.0 - t.s.life.vit.health, t.s.life.items.damage(&piece))
}

fn arm_host(t: &mut T, item: Option<Stack>) {
    let slot = 36 + t.s.held as usize;
    t.s.slots[slot] = item;
    t.s.equipment_tick();
    t.s.mobs.attack_ticker = 100;
    (t.s.yaw, t.s.pitch) = (0.0, 0.0);
}

/// The host hits, stabs then shoots a guest wearing thorns: each time the host loses 1 to 5 points
/// to the guest's armor, which wears by 2, and that hurt names the guest. The guest's arrow on a
/// host wearing thorns answers the guest the same way. Fails on the code before: the armor of
/// another player was never read.
#[test]
fn thorns_answer_another_players_hits() {
    let (mut t, _g, id) = host_and_guest("m12-thorns");
    let hurt_by_thorns = |t: &mut T, how: &str| {
        let (lost, worn) = answer(t);
        assert!((1.0..=5.0).contains(&lost), "{how}: {lost} points");
        // The hit itself wears the piece too (a quarter of the damage, 1 at least).
        assert!(worn >= 2, "{how}: wear {worn}");
        let ty = t.s.life.vit.last_damage.as_ref().map(|d| d.0.clone());
        assert_eq!(ty.as_deref(), Some("minecraft:thorns"), "{how}");
        assert_eq!(t.s.recent_player_attacker(), Some(id), "{how}: author");
    };
    spiky_guest(&mut t);
    arm_host(&mut t, None);
    t.s.player_attack(id);
    hurt_by_thorns(&mut t, "hit");

    spiky_guest(&mut t);
    let spear = Stack { id: "minecraft:iron_spear".into(), count: 1, components: None };
    arm_host(&mut t, Some(spear));
    host_stab(&mut t);
    hurt_by_thorns(&mut t, "stab");

    spiky_guest(&mut t);
    let shooter = t.s.uuid;
    shoot(&mut t, shooter, [0.5, f64::from(FLOOR) + 2.2, 1.6], [0.0, 0.0, 1.5]);
    until_hurt(&mut t, |t| guest(t).vit.health);
    hurt_by_thorns(&mut t, "arrow");

    // The other way round: the guest's arrow on the host.
    guest(&mut t).slots[CHEST] = None;
    (guest(&mut t).vit.health, guest(&mut t).vit.cooldown) = (20.0, 0);
    (t.s.life.vit.health, t.s.life.vit.cooldown) = (20.0, 0);
    t.s.slots[CHEST] = Some(enchanted("minecraft:iron_chestplate", "minecraft:thorns", 7));
    let shooter = guest(&mut t).uuid;
    shoot(&mut t, shooter, [0.5, f64::from(FLOOR) + 2.2, 1.4], [0.0, 0.0, -1.5]);
    until_hurt(&mut t, |t| t.s.life.vit.health);
    let lost = 20.0 - guest(&mut t).vit.health;
    assert!((1.0..=5.0).contains(&lost), "guest's arrow: {lost} points");

    // Swept beside the creature the host strikes.
    t.s.slots[CHEST] = None;
    spiky_guest(&mut t);
    let y = f64::from(FLOOR) + 1.0;
    guest(&mut t).pos = [1.3, y, 1.5];
    arm_host(&mut t, Some(Stack { id: "minecraft:iron_sword".into(), count: 1, components: None }));
    t.s.on_ground = true;
    t.s.proj_player.known_move = [0.0; 3];
    let mut zombie = t.s.new_mob(Kind::Zombie, [0.5, y, 1.5], 180.0);
    (zombie.attrs.max_health.base, zombie.health) = (500.0, 500.0);
    t.s.player_attack_mob(&mut zombie);
    hurt_by_thorns(&mut t, "sweep");
}

/// Ticks the server until the target of the arrow in flight, of health `health`, is hurt.
fn until_hurt(t: &mut T, health: impl Fn(&mut T) -> f32) {
    for _ in 0..5 {
        server_tick(t);
        if health(t) < 20.0 {
            return;
        }
    }
    panic!("setup: the arrow missed");
}

/// An arrow of `owner`, out of its owner's reach already.
fn shoot(t: &mut T, owner: u128, pos: [f64; 3], vel: [f64; 3]) {
    let id = t.s.proj_new_id();
    let arrow = Stack { id: "minecraft:arrow".into(), count: 1, components: None };
    let mut a = Proj::new(PKind::Arrow, id, pos, arrow);
    a.owner = Some(owner);
    a.damage = 2.0;
    a.vel = vel;
    a.left_owner = true;
    t.s.proj_add(a);
}

/// Fire Aspect on another player is the enchantment's own effect: 4 seconds of fire, times the
/// victim's burning time attribute. Fails on the code before: 80 ticks whatever the attribute.
#[test]
fn fire_aspect_follows_the_victims_burning_time() {
    let (mut t, _g, id) = host_and_guest("m12-fire");
    for (burning_time, fire) in [(1, 80), (0, 0), (2, 160)] {
        t.s.as_guest(0, |s| {
            let mut src = s.player_source();
            src.level = 4;
            assert!(s.perform(src, &format!("attribute @s minecraft:burning_time base set {burning_time}")).0);
        });
        let c = guest(&mut t);
        (c.vit.health, c.vit.cooldown, c.vit.fire) = (20.0, 0, 0);
        arm_host(&mut t, Some(enchanted("minecraft:iron_sword", "minecraft:fire_aspect", 1)));
        t.s.player_attack(id);
        assert!(guest(&mut t).vit.health < 20.0, "setup: the hit did not land");
        assert_eq!(guest(&mut t).vit.fire, fire, "burning time {burning_time}");
    }
}

/// A creature the guest hurt, then killed by something else, counts for the guest, not for the
/// host. Fails on the code before: the installed player took it.
#[test]
fn a_death_counts_for_the_guest_who_hurt_the_creature() {
    let (mut t, _g, _id) = host_and_guest("m12-credit");
    let mut pig = t.s.new_mob(Kind::Pig, [0.5, f64::from(FLOOR) + 1.0, 4.5], 0.0);
    t.s.as_guest(0, |s| assert!(s.mob_hurt(&mut pig, "minecraft:player_attack", 1.0, Some(Ent::Player), None)));
    pig.damage_cooldown = 0;
    assert!(t.s.mob_hurt(&mut pig, "minecraft:magic", 100.0, None, None));
    assert!(pig.dead);
    let kills = |s: &crate::server::Server| s.stat_value("minecraft:custom", "minecraft:mob_kills");
    assert_eq!(kills(&t.s), 0, "counted for the host");
    assert_eq!(t.s.as_guest(0, |s| kills(s)), 1, "not counted for the guest");
}

/// An interaction entity names the player who hit it, whichever it is: `on attacker` finds the
/// guest. Fails on the code before: only the installed player was looked for.
#[test]
fn an_interaction_entity_names_the_guest() {
    let (mut t, _g, id) = host_and_guest("m12-interaction");
    let src = t.s.server_source();
    assert!(t.s.perform(src, &format!("summon minecraft:interaction 0.5 {} 3.5", FLOOR + 1)).0, "summon");
    let interaction = |e: &(i32, Nbt)| e.1.get("id").and_then(Nbt::as_str) == Some("minecraft:interaction");
    let who = E::Other(t.s.entities.values().flatten().find(|e| interaction(e)).expect("interaction").0);
    let E::Other(entity) = who else { unreachable!() };
    assert_eq!(t.s.relation_attacker(who), None, "nobody yet");
    assert!(t.s.as_guest(0, |s| s.interaction_attacked(entity)));
    assert_eq!(t.s.relation_attacker(who), Some(E::OtherPlayer(id)));
    assert_eq!(t.s.as_guest(0, |s| s.relation_attacker(who)), Some(E::Player));
    assert_eq!(t.s.relation_target(who), None, "never used");
    guest(&mut t).client_world = crate::dims::NETHER.to_owned();
    assert_eq!(t.s.relation_attacker(who), None, "gone to another world");
}

/// A player's blow sends the victim its velocity at once, raw (0.4 and 0.3608 for a victim standing
/// still), and the server goes back to the one from before the blow: the next tick sends nothing
/// more. Before: 0.4 upwards, and the server kept the pushed velocity.
#[test]
fn a_players_blow_sends_the_velocity_at_once() {
    let (mut t, g, id) = host_and_guest("m12-blow");
    for _ in 0..3 {
        server_tick(&mut t);
    }
    arm_host(&mut t, None);
    guest(&mut t).vit.cooldown = 0;
    guest(&mut t).on_ground = true;
    let before = guest(&mut t).player_vel;
    assert!((before[1] + 0.0784).abs() < 1.0e-6, "at rest: {before:?}");
    let _ = guest_packets(&g);
    t.s.player_attack(id);
    let raw = [0.0, before[1] / 2.0 + 0.4, 0.4];
    assert_eq!(motion_bodies(&t, &g), vec![motion_body(id, raw)]);
    assert_eq!(guest(&mut t).player_vel, before, "velocity from before the blow");
    server_tick(&mut t);
    assert!(motion_bodies(&t, &g).is_empty(), "sent again");
}

/// Reeling in a hooked player: its client pulls itself on the bobber's event (31); the server
/// changes only the velocity it keeps. Before, it also sent it, and the player was pulled twice.
#[test]
fn a_hooked_player_is_pulled_once() {
    let (mut t, g, id) = host_and_guest("m12-hooked");
    for _ in 0..3 {
        server_tick(&mut t);
    }
    arm_host(&mut t, Some(Stack { id: "minecraft:fishing_rod".into(), count: 1, components: None }));
    assert!(t.s.fishing_rod_use(0), "cast");
    let at = guest(&mut t).pos;
    let h = t.s.own_hook_mut().expect("bobber");
    h.p.pos = at;
    h.hooked = Some(crate::projectiles::physics::Target::OtherPlayer(id));
    let before = guest(&mut t).player_vel;
    let _ = guest_packets(&g);
    let rod = t.s.slots[36 + t.s.held as usize].clone().expect("rod");
    assert_eq!(t.s.hook_retrieve(&rod), 5, "setup: the player is hooked");
    let packets = guest_packets(&g);
    let known = ids(&t);
    let count = |wanted: i32| packets.iter().filter(|p| id_of(p) == wanted).count();
    assert_eq!((count(known.entity_event), count(known.set_entity_motion)), (1, 0), "event 31 alone");
    assert!(guest(&mut t).player_vel[2] < before[2] - 0.1, "pulled on the server too");
}

/// The enchantments tied to the place act on the player who wears them: the host's Soul Speed boots on
/// soul sand give nothing to the guest, and the guest standing on grass takes nothing from the host.
/// Fails on the code before: both shared one state.
#[test]
fn worn_enchantments_belong_to_their_wearer() {
    let (mut t, _g, _) = host_and_guest("m12-worn");
    const BOOTS: usize = 8;
    let soul = t.s.state_with("minecraft:soul_sand", &[]).expect("soul sand");
    t.s.set_block([0, FLOOR, 0], soul, 3);
    t.s.slots[BOOTS] = Some(enchanted("minecraft:diamond_boots", "minecraft:soul_speed", 1));
    guest(&mut t).slots[BOOTS] = Some(enchanted("minecraft:diamond_boots", "minecraft:soul_speed", 1));
    let efficiency = |s: &mut crate::server::Server| s.player_attribute("minecraft:movement_efficiency");
    for tick in 0..3 {
        for seat in [None, Some(0)] {
            t.s.as_player(seat, |s| {
                s.on_ground = true;
                s.player_worn_tick();
            });
        }
        assert_eq!(t.s.as_player(None, efficiency), 1.0, "host on soul sand, tick {tick}");
        assert_eq!(t.s.as_player(Some(0), efficiency), 0.0, "guest off it, tick {tick}");
    }
}

/// A guest reached by the sweep of a blow on somebody else hears nothing during the blow: the
/// server keeps the push, sends it once at the tracking of the next tick, before the guest's own
/// tick, and then simulates it (0.6 x 0.91 along the ground, gravity upwards). Before: sent at once,
/// then forgotten by the server, as for the target of the blow.
#[test]
fn a_swept_guest_gets_its_velocity_at_the_next_tick() {
    let (mut t, g, id) = host_and_guest("m12-swept");
    let y = f64::from(FLOOR) + 1.0;
    guest(&mut t).pos = [1.3, y, 1.5];
    for _ in 0..3 {
        server_tick(&mut t);
    }
    arm_host(&mut t, Some(Stack { id: "minecraft:iron_sword".into(), count: 1, components: None }));
    t.s.on_ground = true;
    t.s.proj_player.known_move = [0.0; 3];
    guest(&mut t).vit.cooldown = 0;
    guest(&mut t).on_ground = true;
    let mut zombie = t.s.new_mob(Kind::Zombie, [0.5, y, 1.5], 180.0);
    (zombie.attrs.max_health.base, zombie.health) = (500.0, 500.0);
    let before = guest(&mut t).player_vel;
    let _ = guest_packets(&g);
    t.s.player_attack_mob(&mut zombie);
    assert!(guest(&mut t).vit.health < 20.0, "setup: the guest was not swept");
    assert!(motion_bodies(&t, &g).is_empty(), "sent during the blow");
    let raw = guest(&mut t).player_vel;
    assert!(raw[2] > before[2] + 0.3, "the push stays on the server: {raw:?}");
    server_tick(&mut t);
    let ticked = guest(&mut t).player_vel;
    assert_eq!(motion_bodies(&t, &g), vec![motion_body(id, raw)], "one velocity");
    let expected = [raw[0] * 0.546, (raw[1] - 0.08) * 0.98, raw[2] * 0.546];
    assert!((0..3).all(|i| (ticked[i] - expected[i]).abs() < 1.0e-6), "{ticked:?} instead of {expected:?}");
    server_tick(&mut t);
    assert!(motion_bodies(&t, &g).is_empty(), "sent again");
}

/// A player who goes to another world within 100 ticks of its hit is still credited with the death:
/// `mob_kills`, the score, the advancement, the rods that only drop for a player, the name in the
/// death message; the same between players, and `on attacker` still finds it. Once out of the game,
/// it is credited with nothing. Before: a player of another world counted as gone.
#[test]
fn a_death_is_credited_to_a_player_gone_to_another_world() {
    let (mut t, _g, id) = host_and_guest("m12-credit-worlds");
    let run = |t: &mut T, command: &str| {
        let src = t.s.server_source();
        assert!(t.s.perform(src, command).0, "{command}");
    };
    run(&mut t, "scoreboard objectives add total totalKillCount");
    let at = [0.5, f64::from(FLOOR) + 1.0, 4.5];
    let world = guest(&mut t).client_world.clone();
    let twenty_deaths = |t: &mut T| {
        t.s.life.drops.clear();
        for _ in 0..20 {
            guest(t).client_world.clone_from(&world);
            let mut m = t.s.new_mob(Kind::Blaze, at, 0.0);
            t.s.as_guest(0, |s| assert!(s.mob_hurt(&mut m, "minecraft:player_attack", 1.0, Some(Ent::Player), None)));
            guest(t).client_world = crate::dims::NETHER.to_owned();
            assert!(t.s.mob_kill_credit(&m).is_some(), "nobody named by the death message");
            m.damage_cooldown = 0;
            assert!(t.s.mob_hurt(&mut m, "minecraft:magic", 1000.0, None, None));
            assert!(m.dead);
        }
        t.s.life.drops.iter().filter(|d| d.stack.id == "minecraft:blaze_rod").count()
    };
    assert!(twenty_deaths(&mut t) > 0, "no rod");
    assert_eq!(guest(&mut t).client_world, crate::dims::NETHER, "the guest was moved");
    let kills = |s: &crate::server::Server| s.stat_value("minecraft:custom", "minecraft:mob_kills");
    assert_eq!(t.s.as_guest(0, |s| kills(s)), 20, "statistic");
    let name = guest(&mut t).name.clone();
    assert_eq!(t.s.cmd.scores.get(&name, "total"), Some(20), "score");
    let kill_a_mob = t.s.prog.tree.get("minecraft:adventure/kill_a_mob").expect("advancement");
    assert!(guest(&mut t).prog.done(kill_a_mob), "advancement");
    // Between players: the host, hit by the guest who then left.
    guest(&mut t).client_world = world;
    (t.s.life.vit.health, t.s.life.vit.cooldown) = (20.0, 0);
    assert!(t.s.hurt_by_player("minecraft:player_attack", 1.0, id));
    guest(&mut t).client_world = crate::dims::NETHER.to_owned();
    assert_eq!(t.s.relation_attacker(E::Player), Some(E::OtherPlayer(id)), "on attacker");
    t.s.life.vit.cooldown = 0;
    assert!(t.s.hurt("minecraft:magic", 1000.0) && t.s.life.vit.dead);
    let player_kills = t.s.as_guest(0, |s| s.stat_value("minecraft:custom", "minecraft:player_kills"));
    assert_eq!(player_kills, 1, "the host's death");
}

/// A wolf tamed by `owner` (`None`: tamed without an owner), next to both players.
fn tamed_wolf(t: &mut T, owner: Option<u128>) -> crate::mobs::mob::Mob {
    let mut wolf = t.s.new_mob(Kind::Wolf, [1.5, f64::from(FLOOR) + 1.0, 1.0], 0.0);
    (wolf.tame, wolf.owner) = (true, owner);
    wolf
}

/// The wolf, in its own tick (out of the list), bites the player of `seat`, left with `health`.
fn bite(t: &mut T, wolf: &mut crate::mobs::mob::Mob, seat: Option<usize>, health: f32) -> bool {
    t.s.as_player(seat, |s| {
        (s.life.vit.health, s.life.vit.cooldown) = (health, 0);
        s.mob_attack(wolf, Ent::Player)
    })
}

/// How many times the player of `seat` was killed by `killer`.
fn killed_by(t: &mut T, seat: Option<usize>, killer: &str) -> i32 {
    t.s.as_player(seat, |s| s.stat_value("minecraft:killed_by", killer))
}

fn player_kills(t: &mut T, seat: Option<usize>) -> i32 {
    t.s.as_player(seat, |s| s.stat_value("minecraft:custom", "minecraft:player_kills"))
}

/// A player's wolf kills the other player, its owner never having hit them: the owner gets the kill
/// (statistic, scores, advancement), the victim was killed by a player, not by a wolf; the wolf stays
/// the last attacker. Both ways between the host and the guest. Before: a kill of the wolf, nothing
/// for the owner.
#[test]
fn a_wolfs_kill_of_a_player_is_its_owners() {
    for (tag, owner, victim) in [("m12-wolf-host", None, Some(0)), ("m12-wolf-guest", Some(0), None)] {
        let (mut t, _g, _) = host_and_guest(tag);
        for (name, criterion) in [("all", "totalKillCount"), ("players", "playerKillCount")] {
            let src = t.s.server_source();
            assert!(t.s.perform(src, &format!("scoreboard objectives add {name} {criterion}")).0);
        }
        let (uuid, name) = t.s.as_player(owner, |s| (s.uuid, s.name.clone()));
        let mut wolf = tamed_wolf(&mut t, Some(uuid));
        assert!(bite(&mut t, &mut wolf, victim, 0.5), "{tag}: the bite missed");
        assert!(t.s.as_player(victim, |s| s.life.vit.dead), "{tag}: the victim survived");
        assert_eq!((player_kills(&mut t, owner), player_kills(&mut t, victim)), (1, 0), "{tag}: player_kills");
        assert_eq!(killed_by(&mut t, victim, "minecraft:player"), 1, "{tag}: killed by a player");
        assert_eq!(killed_by(&mut t, victim, "minecraft:wolf"), 0, "{tag}: killed by a wolf");
        for objective in ["all", "players"] {
            assert_eq!(t.s.cmd.scores.get(&name, objective), Some(1), "{tag}: score {objective}");
        }
        let root = t.s.prog.tree.get("minecraft:adventure/root").expect("advancement");
        assert!(t.s.as_player(owner, |s| s.prog.done(root)), "{tag}: the owner killed something");
        assert!(t.s.as_player(victim, |s| s.prog.done(root)), "{tag}: the victim was killed by something");
        let last = t.s.as_player(victim, |s| s.mobs.player_hurt_by.map(|h| h.0));
        assert_eq!(last, Some(Ent::Mob(wolf.id)), "{tag}: last attacker");
    }
}

/// The host, bitten by the guest's wolf, dies right after of a fall: the message names the guest,
/// who gets the kill. The owner out of the game: nobody is named nor credited, not even the wolf. A
/// tamed wolf without an owner makes the victim forget the player who hurt it; a bite the
/// invulnerability swallows changes nothing. Before: the wolf was named each time.
#[test]
fn a_wolfs_bite_is_remembered_as_its_owners() {
    const STRANGER: u128 = 0x0dd;
    for (tag, there) in [("m12-bite-there", true), ("m12-bite-gone", false)] {
        let (mut t, _g, id) = host_and_guest(tag);
        let owner = if there { guest(&mut t).uuid } else { STRANGER };
        let mut wolf = tamed_wolf(&mut t, Some(owner));
        assert!(bite(&mut t, &mut wolf, None, 20.0), "{tag}: the bite missed");
        assert_eq!(t.s.relation_attacker(E::Player), Some(E::Mob(wolf.id)), "{tag}: last attacker");
        t.s.life.vit.cooldown = 0;
        while t.session.events.try_recv().is_ok() {}
        // In the list again: the wolf could be named.
        let wolf_id = wolf.id;
        t.s.add_mob(wolf);
        assert!(t.s.hurt("minecraft:fall", 1000.0) && t.s.life.vit.dead, "{tag}: survived");
        let message = std::iter::from_fn(|| t.session.events.try_recv().ok()).find_map(|e| match e {
            rc_client::Event::Died { message, .. } => message,
            _ => None,
        });
        let message = format!("{:?}", message.expect("death message"));
        assert_eq!(message.contains("Guest"), there, "{tag}: {message}");
        assert!(!message.contains("wolf"), "{tag}: {message}");
        assert!(t.s.mob_ref(wolf_id).is_some(), "setup: the wolf left");
        let killers = ["minecraft:player", "minecraft:wolf"].map(|k| killed_by(&mut t, None, k));
        assert_eq!(killers, [i32::from(there), 0], "{tag}: killers");
        assert_eq!(player_kills(&mut t, Some(0)), i32::from(there), "{tag}: the guest's kills");
        assert_eq!(t.s.recent_player_attacker() == Some(id), there, "{tag}: credit");
    }

    let (mut t, _g, id) = host_and_guest("m12-bite-ownerless");
    let owner = t.s.uuid;
    (t.s.life.vit.health, t.s.life.vit.cooldown) = (20.0, 0);
    assert!(t.s.hurt_by_player("minecraft:player_attack", 10.0, id), "setup: not hurt");
    let mut own = tamed_wolf(&mut t, Some(owner));
    assert!(!t.s.mob_attack(&mut own, Ent::Player), "setup: the bite went through");
    assert_eq!(t.s.recent_player_attacker(), Some(id), "a swallowed bite changed the credit");
    assert_eq!(t.s.relation_attacker(E::Player), Some(E::OtherPlayer(id)), "a swallowed bite changed the attacker");
    let mut wolf = tamed_wolf(&mut t, None);
    assert!(bite(&mut t, &mut wolf, None, 20.0), "the bite missed");
    assert_eq!(t.s.recent_player_attacker(), None, "an ownerless wolf left the credit");
}
