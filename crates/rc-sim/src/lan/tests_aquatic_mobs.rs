//! Drowned and guardians against the players of their world, alone or on the local network: each
//! candidate goes through the species' own target filter, and the guardians also shoot squid and
//! axolotls.

use super::ctx::PlayerCtx;
use super::tests_g3f05::{FLOOR, G, T, feet, guest_ready, host_ready, join, open, publish};
use crate::mobs::aquatic::{AquaGoal, Gate};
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
