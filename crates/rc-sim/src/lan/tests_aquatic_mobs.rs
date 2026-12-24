//! Drowned and guardians against the players of their world, alone or on the local network: each
//! candidate goes through the species' own target filter, the guardians also shoot squid and
//! axolotls, and the elder guardian curses every player in reach, its allies aside.

use rc_client::{EntityEvent, Event};

use super::ctx::PlayerCtx;
use super::tests_g3f05::{
    FLOOR, G, HOST_NAME, T, body, drain, feet, guest_packets, guest_ready, host_ready, id_of, ids, join, open, publish,
};
use crate::mobs::aquatic::{AquaGoal, Gate, guardian};
use crate::mobs::goals::Goal;
use crate::mobs::jrand::JRand;
use crate::mobs::mob::{Ent, Mob};
use crate::mobs::species::Kind;

/// A world open to one guest: the host at `host`, the guest at `guest_at`, both ready.
fn host_and_guest(tag: &str, host: [f64; 3], guest_at: [f64; 3]) -> (T, G) {
    let mut t = open(tag);
    publish(&mut t, false);
    let g = join(&mut t, "Guest", 2);
    host_ready(&mut t, host);
    guest_ready(&mut t, guest_at);
    (t, g)
}

fn guest(t: &T) -> &PlayerCtx {
    t.s.lan.as_ref().unwrap().guests[0].ctx.as_ref().unwrap()
}

fn set_day_time(t: &mut T, time: i64) {
    match t.s.clocks.iter_mut().find(|(n, _)| n == "minecraft:overworld") {
        Some(c) => c.1 = time,
        None => t.s.clocks.push(("minecraft:overworld".into(), time)),
    }
}

/// A mob ticked by hand, outside the world's list, its random source seeded.
fn mob(t: &mut T, kind: Kind, pos: [f64; 3]) -> Mob {
    let mut m = t.s.new_mob(kind, pos, 0.0);
    m.rng = JRand::new(5);
    m
}

fn spawn(t: &mut T, kind: Kind, pos: [f64; 3]) -> i32 {
    let m = t.s.new_mob(kind, pos, 0.0);
    let id = m.id;
    t.s.add_mob(m);
    id
}

/// Whom `m`'s search of players picks, its one chance in five drawn (seeded) until it comes.
fn pick(t: &mut T, m: &mut Mob) -> Option<Ent> {
    let filtered =
        |g: &&Goal| matches!(g, Goal::Aqua(AquaGoal::Gated { gate: Gate::OkTargetFind | Gate::BeyondThree, .. }));
    let mut search = m.targets.goals.iter().map(|w| &w.goal).find(filtered).expect("search of players").clone();
    for _ in 0..100 {
        t.s.with_mob_player(m, |s, m| {
            if s.goal_can_use(&mut search, m) {
                s.goal_start(&mut search, m);
            }
        });
        if m.target.is_some() {
            break;
        }
    }
    m.target
}

/// A guardian between a player 2 blocks away and another 7 blocks away: it refuses the first and
/// takes the second as its target. Fails on the code before (the nearest player was picked
/// first, then refused: no target).
#[test]
fn a_guardian_aims_past_a_player_too_close() {
    let (mut t, _g) = host_and_guest("guardian-close", feet([-3, FLOOR + 1, 0]), feet([2, FLOOR + 1, 0]));
    let mut m = mob(&mut t, Kind::Guardian, feet([-5, FLOOR + 1, 0]));
    let guest_id = guest(&t).player_id;
    assert_eq!(pick(&mut t, &mut m), Some(Ent::Player));
    assert_eq!(m.bound_player(), Some(guest_id), "the guest, beyond 3 blocks");
}

/// By day, a dry player 4 blocks from a drowned and one in the water 8 blocks away: the drowned
/// takes the one in the water; at night, the nearest. Fails on the code before (by day, no
/// target).
#[test]
fn a_drowned_by_day_aims_past_a_dry_player() {
    let (mut t, _g) = host_and_guest("drowned-day", feet([-1, FLOOR + 1, 0]), feet([3, FLOOR + 1, 0]));
    let water = t.s.default_state("minecraft:water");
    t.s.set_block([3, FLOOR + 1, 0], water, 2);
    let (host_id, guest_id) = (t.s.player_id, guest(&t).player_id);
    for (time, bright, expected) in [(6000, true, guest_id), (18000, false, host_id)] {
        set_day_time(&mut t, time);
        assert_eq!(t.s.bright_outside(), bright);
        let mut m = mob(&mut t, Kind::Drowned, feet([-5, FLOOR + 1, 0]));
        assert_eq!(pick(&mut t, &mut m), Some(Ent::Player), "time {time}");
        assert_eq!(m.bound_player(), Some(expected), "time {time}");
    }
}

/// A guardian aims at the nearest of the player, the squid and the axolotls, each more than 3
/// blocks away. Fails on the code before (the player alone was looked for).
#[test]
fn a_guardian_aims_at_squid_and_axolotls_too() {
    let mut t = open("guardian-prey");
    host_ready(&mut t, feet([2, FLOOR + 1, 0]));
    let at = feet([-5, FLOOR + 1, 0]);
    let target = |t: &mut T| {
        let mut m = mob(t, Kind::Guardian, at);
        pick(t, &mut m)
    };
    assert_eq!(target(&mut t), Some(Ent::Player), "the player alone");
    spawn(&mut t, Kind::Squid, feet([-3, FLOOR + 1, 0]));
    spawn(&mut t, Kind::Pig, feet([-1, FLOOR + 1, 0]));
    assert_eq!(target(&mut t), Some(Ent::Player), "a squid too close, a pig");
    let axolotl = spawn(&mut t, Kind::Axolotl, feet([1, FLOOR + 1, 1]));
    assert_eq!(target(&mut t), Some(Ent::Mob(axolotl)), "an axolotl nearer than the player");
    let squid = spawn(&mut t, Kind::GlowSquid, feet([0, FLOOR + 1, -1]));
    assert_eq!(target(&mut t), Some(Ent::Mob(squid)), "a glow squid nearer still");
}

/// The elder guardian's passage: the tick at which it curses the players around.
fn elder_passes(t: &mut T, m: &mut Mob) {
    m.tick_count = -m.id;
    t.s.with_mob_player(m, guardian::elder_custom_ai);
}

/// Values of the elder guardian's appearance the host received.
fn host_apparitions(t: &T) -> Vec<f32> {
    drain(t)
        .into_iter()
        .filter_map(|e| match e {
            Event::GameEvent { kind: 10, param } => Some(param),
            _ => None,
        })
        .collect()
}

/// The same for the guest: one byte of kind, then the value.
fn guest_apparitions(t: &T, g: &G) -> Vec<f32> {
    let game_event = ids(t).game_event;
    guest_packets(g)
        .iter()
        .filter(|p| id_of(p) == game_event && body(p)[0] == 10)
        .map(|p| f32::from_be_bytes(body(p)[1..5].try_into().unwrap()))
        .collect()
}

fn fatigue(fx: &crate::effects::Effects) -> Option<(i32, i32)> {
    fx.get("minecraft:mining_fatigue").map(|e| (e.amp, e.dur))
}

/// Host and guest near an elder guardian: both are cursed and each sees it appear once; a second
/// passage leaves them alone. Fails on the code before (only the host, the installed player).
#[test]
fn an_elder_guardian_curses_every_player_in_reach() {
    let (mut t, g) = host_and_guest("elder-both", feet([-3, FLOOR + 1, 0]), feet([3, FLOOR + 1, 0]));
    let mut m = mob(&mut t, Kind::ElderGuardian, feet([0, FLOOR + 2, 3]));
    let _ = (drain(&t), guest_packets(&g));
    for apparitions in [vec![1.0], vec![]] {
        elder_passes(&mut t, &mut m);
        assert_eq!(fatigue(t.s.fx()), Some((2, 6000)), "host");
        assert_eq!(fatigue(&guest(&t).fx), Some((2, 6000)), "guest");
        assert_eq!(host_apparitions(&t), apparitions, "host");
        assert_eq!(guest_apparitions(&t, &g), apparitions, "guest");
    }
    assert_eq!(t.s.installed_seat(), None, "the host is the current player again");
}

/// The host out of reach in creative mode, the guest in reach in adventure mode: the guest alone
/// is cursed. Fails on the code before (the host's mode and place decided for all).
#[test]
fn an_elder_guardian_curses_a_guest_away_from_the_host() {
    let (mut t, g) = host_and_guest("elder-guest", feet([-3, FLOOR + 1, 0]), feet([3, FLOOR + 1, 0]));
    t.s.game_mode = 1;
    t.s.lan.as_mut().unwrap().guests[0].ctx.as_mut().unwrap().game_mode = 2;
    let mut m = mob(&mut t, Kind::ElderGuardian, feet([0, FLOOR + 2, 3]));
    let _ = (drain(&t), guest_packets(&g));
    elder_passes(&mut t, &mut m);
    assert_eq!(fatigue(t.s.fx()), None, "host");
    assert_eq!(fatigue(&guest(&t).fx), Some((2, 6000)), "guest");
    assert_eq!((host_apparitions(&t), guest_apparitions(&t, &g)), (vec![], vec![1.0]));
}

/// The host on the elder guardian's team is spared; the guest is not. Fails on the code before
/// (the team was not looked at).
#[test]
fn an_elder_guardian_spares_its_allies() {
    let (mut t, g) = host_and_guest("elder-ally", feet([-3, FLOOR + 1, 0]), feet([3, FLOOR + 1, 0]));
    let elder = spawn(&mut t, Kind::ElderGuardian, feet([0, FLOOR + 2, 3]));
    let src = t.s.server_source();
    let host_joins = format!("team join monument {HOST_NAME}");
    for command in ["team add monument", &host_joins, "team join monument @e[type=elder_guardian]"] {
        assert!(t.s.perform(src.clone(), command).0, "{command}");
    }
    let i = t.s.mob_index(elder).expect("elder guardian");
    let mut m = t.s.mobs.list.take(i).expect("elder guardian");
    let _ = (drain(&t), guest_packets(&g));
    elder_passes(&mut t, &mut m);
    assert_eq!(fatigue(t.s.fx()), None, "host, its ally");
    assert_eq!(fatigue(&guest(&t).fx), Some((2, 6000)), "guest");
    assert_eq!((host_apparitions(&t), guest_apparitions(&t, &g)), (vec![], vec![1.0]));
}

/// A silent elder guardian curses without its sound (value 0) and locks its beam without the
/// event that plays the beam's. Fails on the code before (value 1, event sent).
#[test]
fn a_silent_elder_guardian_makes_no_sound() {
    let mut t = open("elder-silent");
    host_ready(&mut t, feet([3, FLOOR + 1, 0]));
    for (silent, value) in [(true, 0.0), (false, 1.0)] {
        t.s.life.fx = Default::default();
        let mut m = mob(&mut t, Kind::ElderGuardian, feet([-3, FLOOR + 1, 0]));
        m.x.silent = silent;
        drain(&t);
        elder_passes(&mut t, &mut m);
        assert_eq!(fatigue(t.s.fx()), Some((2, 6000)));
        assert_eq!(host_apparitions(&t), vec![value], "silent {silent}");
        // The beam locks 10 ticks after it starts.
        m.target = Some(Ent::Player);
        let mut beam = Goal::Aqua(AquaGoal::Beam { attack_time: 0 });
        t.s.goal_start(&mut beam, &mut m);
        for _ in 0..10 {
            t.s.goal_tick(&mut beam, &mut m);
        }
        assert_eq!(m.aqua.beam, Some(Ent::Player), "beam locked");
        let locks = |e: &Event| matches!(e, Event::Entity(EntityEvent::Event { event: 21, .. }));
        assert_eq!(drain(&t).iter().filter(|e| locks(e)).count(), usize::from(!silent), "silent {silent}");
    }
}
