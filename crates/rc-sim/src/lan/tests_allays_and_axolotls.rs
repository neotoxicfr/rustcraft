//! Friendly mobs and the players of a game open to the local network: the allay serves the player
//! it likes, guest or host, and an axolotl's support goes to the player who killed its target.
//! Also the allay's pickup test, which copies nothing while it hovers over unwanted items.

use rc_proto::nbt::Nbt;

use super::tests_g3f05::{FLOOR, G, T, feet, guest_ready, host_ready, join, open, publish, server_tick};
use crate::effects::{Effects, Inst};
use crate::mobs::brainy::brain::{Track, Walk};
use crate::mobs::brainy::{allay, axolotl};
use crate::mobs::mob::{Ent, Mob};
use crate::mobs::species::Kind;
use crate::player::Stack;
use crate::server::Server;

/// A world open to one guest: the host at `host`, the guest at `guest_at`, both ready.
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

fn spawn(t: &mut T, kind: Kind, pos: [f64; 3]) -> i32 {
    let m = t.s.new_mob(kind, pos, 0.0);
    let id = m.id;
    t.s.add_mob(m);
    id
}

fn mob(t: &T, id: i32) -> &Mob {
    t.s.mob_ref(id).expect("mob")
}

/// Runs `f` with mob `id` taken out of the list, like its tick.
fn with_mob<R>(t: &mut T, id: i32, f: impl FnOnce(&mut Server, &mut Mob) -> R) -> R {
    let i = t.s.mob_index(id).expect("mob");
    let mut m = t.s.mobs.list.take(i).expect("mob");
    let r = f(&mut t.s, &mut m);
    t.s.mobs.list.put(i, m);
    r
}

fn stack(id: &str, count: i32) -> Stack {
    Stack { id: id.into(), count, components: None }
}

/// The installed player gives a stone to allay `m`, which already carries two.
fn feed_stone(s: &mut Server, m: &mut Mob) {
    let slot = 36 + s.held as usize;
    s.slots[slot] = Some(stack("minecraft:stone", 1));
    assert_eq!(allay::interact(s, m, slot, "minecraft:stone"), Some(true), "stone refused");
    m.bm.inventory = Some(stack("minecraft:stone", 2));
}

/// Ticks until allay `id` has thrown everything it carries; where each throw was first seen (a
/// player may pick it up later).
fn thrown_by(t: &mut T, id: i32) -> Vec<[f64; 3]> {
    let allay = mob(t, id).uuid;
    let mut throws: Vec<(i32, [f64; 3])> = Vec::new();
    for _ in 0..600 {
        server_tick(t);
        for d in t.s.life.drops.iter().filter(|d| d.kept.thrown_by == Some(allay)) {
            if throws.iter().all(|(known, _)| *known != d.id) {
                throws.push((d.id, d.pos));
            }
        }
        if mob(t, id).bm.inventory.is_none() {
            break;
        }
    }
    assert!(!throws.is_empty(), "the allay kept its items");
    throws.into_iter().map(|(_, p)| p).collect()
}

fn near(a: [f64; 3], b: [f64; 3], range: f64) -> bool {
    crate::mobs::mth::dist2(a, b) < range * range
}

/// The guest feeds an allay, the host across the floor: the allay flies to the guest and throws
/// them what it carries. Fails on the code before (the player it likes was compared with the host
/// alone: it kept its items).
#[test]
fn an_allay_brings_its_items_to_the_guest_who_fed_it() {
    let (host_at, guest_at) = (feet([-5, FLOOR + 1, -5]), feet([5, FLOOR + 1, 5]));
    let (mut t, _g) = host_and_guest("allay-guest", host_at, guest_at);
    let a = spawn(&mut t, Kind::Allay, feet([0, FLOOR + 2, 0]));
    with_mob(&mut t, a, |s, m| s.as_guest(0, |sv| feed_stone(sv, m)));
    let throws = thrown_by(&mut t, a);
    assert!(mob(&t, a).bm.inventory.is_none(), "the allay stopped halfway");
    assert!(throws.iter().all(|&p| near(p, guest_at, 6.0)), "thrown away from the guest: {throws:?}");
    assert_eq!(t.s.installed_seat(), None, "the host is back after the allay's brain");
}

/// The host feeds an allay, then the guest hits it: it still serves the host, and stays bound to
/// the guest (the credit of its death). Fails on the code before (it ticked with the guest
/// installed, whom it does not like: it kept its items).
#[test]
fn an_allay_hit_by_a_guest_still_serves_the_host() {
    let (host_at, guest_at) = (feet([-5, FLOOR + 1, -5]), feet([5, FLOOR + 1, 5]));
    let (mut t, _g) = host_and_guest("allay-hit", host_at, guest_at);
    let a = spawn(&mut t, Kind::Allay, feet([4, FLOOR + 2, 4])); // within the guest's reach
    with_mob(&mut t, a, feed_stone);
    t.s.as_guest(0, |sv| {
        sv.mobs.attack_ticker = 100;
        sv.player_attack(a);
    });
    let guest_id = guest(&t).player_id;
    assert_eq!(mob(&t, a).bound_player(), Some(guest_id), "the hit names the guest");
    let throws = thrown_by(&mut t, a);
    assert!(mob(&t, a).bm.inventory.is_none(), "the allay stopped halfway");
    assert!(throws.iter().all(|&p| near(p, host_at, 6.0)), "thrown away from the host: {throws:?}");
    assert_eq!(mob(&t, a).bound_player(), Some(guest_id), "still bound to the guest");
}

/// An allay flying to the guest it likes stops when they are gone, instead of flying on to the
/// host, the player installed from then on.
#[test]
fn an_allay_does_not_follow_the_host_once_its_guest_is_gone() {
    let (mut t, _g) = host_and_guest("allay-gone", feet([-5, FLOOR + 1, -5]), feet([5, FLOOR + 1, 5]));
    let a = spawn(&mut t, Kind::Allay, feet([5, FLOOR + 2, -5]));
    let liked = guest(&t).uuid;
    let to_the_player = Walk { target: Track::ent(Ent::Player, true), speed: 2.25, close: 4 };
    with_mob(&mut t, a, |_, m| {
        let b = m.bm.brain.as_mut().expect("brain");
        b.mem.liked_player.set(liked);
        b.mem.walk.set(to_the_player);
    });
    t.s.lan.as_mut().unwrap().guests[0].ctx.as_mut().unwrap().vit.dead = true;
    server_tick(&mut t);
    let walk = mob(&t, a).bm.brain.as_ref().expect("brain").mem.walk.get();
    assert_ne!(walk, Some(to_the_player), "the allay went on to the host");
}

fn potion(effect: &str) -> Stack {
    let mut st = stack("minecraft:potion", 1);
    let contents = Nbt::Compound(vec![("potion".into(), Nbt::String(effect.into()))]);
    crate::items::set_component(&mut st, "minecraft:potion_contents", contents);
    st
}

/// An allay holding a potion hovers over a stone and a potion of another effect: its pickup test,
/// run every tick, allocates nothing. Fails on the code before (a list of the items in reach, a
/// copy of each stack, a copy of both potions' contents). The potion of its own effect, last of
/// the three, is still picked up.
#[test]
fn an_allay_over_unwanted_items_allocates_nothing() {
    let mut t = open("allay-pickup");
    let at = feet([3, FLOOR + 1, 3]);
    let mut m = t.s.new_mob(Kind::Allay, at, 0.0);
    m.tick_count = 1;
    m.equipment[0] = Some(potion("minecraft:swiftness"));
    t.s.life.drops.clear();
    t.s.spawn_item(at, [0.0; 3], stack("minecraft:stone", 1), 0);
    t.s.spawn_item(at, [0.0; 3], potion("minecraft:healing"), 0);
    allay::post_ai_step(&mut t.s, &mut m); // what is read once and kept is read here
    let before = crate::test_alloc::allocations();
    allay::post_ai_step(&mut t.s, &mut m);
    let allocated = crate::test_alloc::allocations() - before;
    assert!(m.bm.inventory.is_none(), "an unwanted item was picked up");
    assert_eq!(allocated, 0, "allocations of a pickup test that takes nothing");
    t.s.spawn_item(at, [0.0; 3], potion("minecraft:swiftness"), 0);
    allay::post_ai_step(&mut t.s, &mut m);
    assert_eq!(m.bm.inventory, Some(potion("minecraft:swiftness")), "its own potion is wanted");
    let left: Vec<bool> = t.s.life.drops.iter().map(|d| d.is_removed()).collect();
    assert_eq!(left, [false, false, true], "only the wanted potion left the ground");
}

/// Regeneration held, mining fatigue held.
fn support(fx: &Effects) -> (bool, bool) {
    (fx.get("minecraft:regeneration").is_some(), fx.get("minecraft:mining_fatigue").is_some())
}

/// The installed player kills drowned `id` with one hit.
fn kill(s: &mut Server, id: i32) {
    s.mobs.attack_ticker = 100;
    s.player_attack(id);
}

/// Both players tired, both within 20 blocks of an axolotl whose target is killed by `killer`
/// (`None`: the host); the support of each once it stops attacking, the host then the guest.
fn supported(tag: &str, guest_at: [f64; 3], killer: Option<usize>) -> [(bool, bool); 2] {
    let (mut t, _g) = host_and_guest(tag, feet([-2, FLOOR + 1, 0]), guest_at);
    let d = spawn(&mut t, Kind::Drowned, feet([0, FLOOR + 1, 0]));
    with_mob(&mut t, d, |_, m| m.health = 0.5);
    let fatigue = || Inst::new("minecraft:mining_fatigue", 6000, 2);
    t.s.add_effect_from(fatigue(), None);
    t.s.as_guest(0, |sv| sv.add_effect_from(fatigue(), None));
    t.s.as_player(killer, |sv| kill(sv, d));
    assert!(mob(&t, d).health <= 0.0, "the drowned survived");
    // The axolotl ticks with the other player installed: bound to them, it would before the fix
    // have supported them.
    let axolotl = t.s.new_mob(Kind::Axolotl, feet([0, FLOOR + 1, 2]), 0.0);
    let other = if killer.is_none() { Some(0) } else { None };
    t.s.as_player(other, |sv| axolotl::on_stop_attacking(sv, &axolotl, Ent::Mob(d)));
    [support(t.s.fx()), support(&guest(&t).fx)]
}

/// The support of an axolotl (regeneration, mining fatigue removed) goes to the player who killed
/// its target, guest or host, not to the player installed while it ticks. Fails on the code
/// before (the player installed was rewarded).
#[test]
fn an_axolotl_supports_the_player_who_killed_its_target() {
    let near = feet([2, FLOOR + 1, 0]);
    let [host, guest] = supported("axolotl-guest-kill", near, Some(0));
    assert_eq!((host, guest), ((false, true), (true, false)), "the guest killed the drowned");
    let [host, guest] = supported("axolotl-host-kill", near, None);
    assert_eq!((host, guest), ((true, false), (false, true)), "the host killed the drowned");
}
