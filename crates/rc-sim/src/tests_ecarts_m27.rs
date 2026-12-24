//! Boats and minecarts: getting on and off, the blocks they step on or cross, what bounces, what
//! stops them and who pushes them. The same rules with a guest: `lan/tests_ecarts_m27.rs`.
//! Fresh flat world (top of the ground at y = -60): 26.3 data and client jar required.

use std::path::PathBuf;

use rc_client::Event;
use rc_proto_v777::play::SoundRef;

use crate::blocks::entities::EntKind;
use crate::blocks::probe::Probe;
use crate::minecart::Cart;
use crate::mobs::sealife::goals::AGoal;
use crate::mobs::species::Kind;
use crate::other_dimension_send_tests::run;
use crate::server::Server;
use crate::tests_g3f13::{finish, open};

const MUSHROOM_SOUND: &str = "minecraft:block.shelf_mushroom.bounce";

fn world(tag: &str) -> (Probe, PathBuf) {
    open(&format!("m27-{tag}"))
}

/// Runs a command expected to work, its events dropped.
fn cmd(p: &mut Probe, text: &str) {
    run(p, text);
}

/// Whether a command that may fail worked.
fn works(p: &mut Probe, text: &str) -> bool {
    let src = p.s.server_source();
    p.s.perform(src, text).0
}

fn ticks(p: &mut Probe, n: i32) {
    for _ in 0..n {
        p.s.game_tick();
        p.s.tick += 1;
    }
}

/// The host far away: it touches nothing of the test.
fn away(p: &mut Probe) {
    p.s.pos = [60.5, -60.0, 20.5];
}

/// The vehicle summoned by the command `summon <what>`.
fn vehicle(p: &mut Probe, what: &str) -> i32 {
    cmd(p, &format!("summon {what}"));
    p.s.carts.list.iter().flatten().last().map(|c| c.id).expect("vehicle summoned")
}

fn cart(p: &Probe, id: i32) -> &Cart {
    p.s.cart_ref(id).expect("vehicle")
}

/// `f` with vehicle `id` out of its list, as in its tick.
fn with_cart<T>(p: &mut Probe, id: i32, f: impl FnOnce(&mut Server, &mut Cart) -> T) -> T {
    let (i, mut c) = p.s.cart_take(id).expect("vehicle");
    let r = f(&mut p.s, &mut c);
    p.s.cart_put(i, c);
    r
}

fn board(p: &mut Probe, id: i32) -> bool {
    with_cart(p, id, |s, c| s.player_start_riding_cart(c))
}

fn sounds(p: &Probe, evs: &[Event], name: &str) -> usize {
    let id = p.s.sound_id(name).expect("known sound");
    evs.iter().filter(|e| matches!(e, Event::Sound(s) if s.sound == SoundRef::Id(id))).count()
}

fn game_events(p: &Probe, name: &str) -> usize {
    p.s.mobs.rec.vib.log.iter().filter(|e| e.0 == name).count()
}

fn has(p: &Probe, at: [i32; 3], property: &str, value: &str) -> bool {
    p.s.view().get_named(p.s.get(at), property) == Some(value)
}

fn name_at(p: &Probe, at: [i32; 3]) -> &str {
    p.s.data.block_of(p.s.get(at)).map_or("", |b| b.name.as_str())
}

fn advanced(p: &Probe, id: &str) -> bool {
    p.s.prog.done(*p.s.prog.tree.index.get(id).expect("advancement"))
}

// ---------- Getting on and off ----------

/// The game clears the 60-tick delay as soon as a player gets off, by itself or because the vehicle
/// is gone: the next click seats it again. Before: three seconds of clicks without effect.
#[test]
fn a_player_boards_again_right_after_getting_off() {
    let (mut p, dir) = world("board-again");
    let (first, second) = (vehicle(&mut p, "oak_boat 2.5 -60 0.5"), vehicle(&mut p, "minecart 0.5 -60 3.5"));
    assert!(p.s.cart_interact(first, 0));
    assert_eq!(p.s.pcart.vehicle, Some(first), "aboard");
    (p.s.sneaking, p.s.teleport) = (true, None);
    ticks(&mut p, 1);
    assert_eq!(p.s.pcart.vehicle, None, "off by sneaking");
    (p.s.sneaking, p.s.teleport) = (false, None);
    p.s.cart_interact(first, 0);
    assert_eq!(p.s.pcart.vehicle, Some(first), "aboard again at once");
    p.s.teleport = None;
    cmd(&mut p, "kill @e[type=oak_boat]");
    ticks(&mut p, 1);
    assert_eq!(p.s.pcart.vehicle, None, "off its destroyed boat");
    p.s.teleport = None;
    p.s.cart_interact(second, 0);
    assert_eq!(p.s.pcart.vehicle, Some(second), "aboard the minecart at once");
    finish(p, dir);
}

const GOAT_BOAT: &str = "minecraft:husbandry/ride_a_boat_with_a_goat";

/// The advancement of the boat shared with a goat, whoever gets in last.
#[test]
fn a_boat_shared_with_a_goat_counts_whoever_boards_last() {
    // The goat already aboard, then the player.
    let (mut p, dir) = world("goat-first");
    let boat = vehicle(&mut p, "oak_boat 2.5 -60 0.5 {Passengers:[{id:\"minecraft:goat\",NoAI:1b}]}");
    p.s.trig_tick();
    assert!(!advanced(&p, GOAT_BOAT));
    assert!(board(&mut p, boat));
    p.s.trig_tick();
    assert!(advanced(&p, GOAT_BOAT), "goat first");
    finish(p, dir);
    // The player first, then the goat put in by a command.
    let (mut p, dir) = world("goat-last");
    let boat = vehicle(&mut p, "oak_boat 2.5 -60 0.5");
    cmd(&mut p, "summon goat 4.5 -60 0.5 {NoAI:1b}");
    assert!(board(&mut p, boat));
    p.s.trig_tick();
    assert!(!advanced(&p, GOAT_BOAT));
    cmd(&mut p, "ride @e[type=goat,limit=1] mount @e[type=oak_boat,limit=1]");
    p.s.trig_tick();
    assert!(advanced(&p, GOAT_BOAT), "goat last");
    finish(p, dir);
}

/// A chest vehicle whose loot is still sealed stays closed to a spectator, who reads why above the
/// hotbar. Before: nothing said.
#[test]
fn a_spectator_is_told_a_sealed_chest_vehicle_stays_closed() {
    let (mut p, dir) = world("sealed");
    p.s.game_mode = 3;
    for what in ["chest_minecart", "oak_chest_boat"] {
        let id = vehicle(&mut p, &format!("{what} 2.5 -60 0.5 {{LootTable:\"minecraft:chests/simple_dungeon\"}}"));
        let _ = p.take_events();
        p.s.cart_interact(id, 0);
        let told = p.take_events().iter().any(|e| matches!(e, Event::ActionBar(_)));
        assert!(told, "{what}: nothing said");
        assert!(cart(&p, id).loot.is_some(), "{what}: loot drawn");
    }
    finish(p, dir);
}

// ---------- Blocks stepped on or crossed ----------

/// A vehicle on slime is held back like any body: the block effects of a boat run twice.
#[test]
fn slime_holds_a_vehicle_back() {
    let (mut p, dir) = world("slime");
    away(&mut p);
    cmd(&mut p, "fill 1 -61 -1 4 -61 2 minecraft:slime_block");
    let id = vehicle(&mut p, "minecart 2.5 -60 0.5");
    let after = with_cart(&mut p, id, |s, c| {
        (c.on_ground, c.vel) = (true, [0.2, 0.0, -0.1]);
        s.cart_block_effects(c);
        let slow = c.vel;
        // Falling or bouncing: untouched.
        c.vel = [0.2, -0.3, 0.0];
        s.cart_block_effects(c);
        (slow, c.vel)
    });
    assert!((after.0[0] - 0.08).abs() < 1.0e-12 && (after.0[2] + 0.04).abs() < 1.0e-12, "{after:?}");
    assert_eq!(after.1, [0.2, -0.3, 0.0]);
    finish(p, dir);
}

/// A minecart or a boat set down on a sculk sensor sets it off, and tilts the big dripleaf that
/// holds it. Before: neither.
#[test]
fn a_vehicle_sets_off_the_sculk_sensor_and_the_dripleaf_under_it() {
    for (tag, what) in [("steps-cart", "minecart"), ("steps-boat", "oak_boat")] {
        let (mut p, dir) = world(tag);
        away(&mut p);
        cmd(&mut p, "setblock 2 -60 0 minecraft:sculk_sensor");
        cmd(&mut p, "setblock 8 -60 0 minecraft:big_dripleaf");
        let id = vehicle(&mut p, &format!("{what} 2.5 -59.5 0.5"));
        with_cart(&mut p, id, |s, c| {
            c.on_ground = true;
            s.cart_block_effects(c);
        });
        let waiting = p.s.mobs.rec.vib.blocks.get(&[2, -60, 0]).and_then(|v| v.selector.as_ref());
        assert_eq!(waiting.map(|(v, _)| v.event.as_str()), Some("minecraft:step"), "{what}: sensor silent");
        vehicle(&mut p, &format!("{what} 8.5 -59 0.5"));
        ticks(&mut p, 6);
        assert!(!has(&p, [8, -60, 0], "tilt", "none"), "{what}: dripleaf still");
        finish(p, dir);
    }
}

#[test]
fn an_armor_stand_or_a_mannequin_tilts_the_dripleaf_under_it() {
    let (mut p, dir) = world("stand-dripleaf");
    away(&mut p);
    for (x, what) in [(8, "armor_stand"), (12, "mannequin")] {
        cmd(&mut p, &format!("setblock {x} -60 0 minecraft:big_dripleaf"));
        cmd(&mut p, &format!("summon {what} {x}.5 -59 0.5"));
        ticks(&mut p, 6);
        assert!(!has(&p, [x, -60, 0], "tilt", "none"), "{what}");
    }
    finish(p, dir);
}

/// A boat on a shrieker leaves it silent until a player steers it; the shrieker then answers that
/// player. Before: silent under any vehicle.
#[test]
fn a_shrieker_answers_the_player_steering_the_boat_on_it() {
    let (mut p, dir) = world("shrieker-boat");
    away(&mut p);
    cmd(&mut p, "setblock 2 -60 0 minecraft:sculk_shrieker");
    let boat = vehicle(&mut p, "oak_boat 2.5 -59.5 0.5");
    ticks(&mut p, 5);
    assert!(cart(&p, boat).on_ground, "the boat rests on the shrieker");
    assert!(has(&p, [2, -60, 0], "shrieking", "false"), "nobody steers it");
    assert!(board(&mut p, boat));
    ticks(&mut p, 1);
    assert!(has(&p, [2, -60, 0], "shrieking", "true"), "the player steers it");
    finish(p, dir);
}

/// A creature alone in the boat, or a player in a minecart, which nobody steers: no shriek.
#[test]
fn a_shrieker_ignores_a_vehicle_no_player_steers() {
    let (mut p, dir) = world("shrieker-unsteered");
    away(&mut p);
    cmd(&mut p, "fill 2 -60 0 8 -60 0 minecraft:sculk_shrieker");
    vehicle(&mut p, "oak_boat 2.5 -59.5 0.5 {Passengers:[{id:\"minecraft:pig\",NoAI:1b}]}");
    let ridden = vehicle(&mut p, "minecart 8.5 -59.5 0.5");
    assert!(board(&mut p, ridden));
    ticks(&mut p, 5);
    assert_eq!(cart(&p, ridden).passengers.len(), 1, "the player stays aboard");
    for x in [2, 8] {
        assert!(has(&p, [x, -60, 0], "shrieking", "false"), "shrieker at x = {x}");
    }
    finish(p, dir);
}

/// Sand falling through frogspawn destroys it on the way (not by landing in the water under it); an
/// item and a primed TNT leave it alone.
#[test]
fn only_falling_blocks_crush_frogspawn() {
    let (mut p, dir) = world("frogspawn");
    away(&mut p);
    cmd(&mut p, "fill 1 -61 0 7 -61 0 minecraft:water");
    for x in [2, 4, 6] {
        cmd(&mut p, &format!("setblock {x} -60 0 minecraft:frogspawn"));
    }
    cmd(&mut p, "summon item 4.5 -58 0.5 {Item:{id:\"minecraft:dirt\"}}");
    cmd(&mut p, "summon tnt 6.5 -58 0.5 {fuse:70s}");
    cmd(&mut p, "summon falling_block 2.5 -58 0.5 {BlockState:\"minecraft:sand\",Time:1}");
    let mut left = 30;
    while name_at(&p, [2, -60, 0]) == "minecraft:frogspawn" {
        ticks(&mut p, 1);
        left -= 1;
        assert!(left > 0, "frogspawn under the sand");
    }
    let falling = |e: &crate::blocks::entities::SimEntity| !e.removed && matches!(e.kind, EntKind::Falling(_));
    assert!(p.s.bs.entities.list.iter().any(falling), "destroyed only once the sand landed");
    ticks(&mut p, 30);
    assert_eq!(name_at(&p, [4, -60, 0]), "minecraft:frogspawn", "under the item");
    assert_eq!(name_at(&p, [6, -60, 0]), "minecraft:frogspawn", "under the TNT");
    finish(p, dir);
}

/// A bee in an open eyeblossom is poisoned (25 ticks), not in a closed one nor in peaceful.
#[test]
fn an_open_eyeblossom_poisons_a_bee() {
    let (mut p, dir) = world("eyeblossom");
    away(&mut p);
    let poisoned = |p: &mut Probe, flower: &str, difficulty: &str| {
        let _ = works(p, &format!("difficulty {difficulty}"));
        let _ = works(p, "setblock 3 -60 0 minecraft:air");
        cmd(p, &format!("setblock 3 -60 0 minecraft:{flower}"));
        let mut bee = p.s.new_mob(Kind::Bee, [3.5, -59.9, 0.5], 0.0);
        bee.no_ai = true;
        let id = bee.id;
        p.s.add_mob(bee);
        ticks(p, 1);
        let on = works(p, "execute if entity @e[type=bee,nbt={active_effects:[{id:\"minecraft:poison\"}]}]");
        assert!(p.s.mob_ref(id).is_some(), "bee gone");
        cmd(p, "kill @e[type=bee]");
        ticks(p, 21);
        on
    };
    assert!(!poisoned(&mut p, "closed_eyeblossom", "normal"), "closed flower");
    assert!(poisoned(&mut p, "open_eyeblossom", "normal"), "open flower");
    assert!(!poisoned(&mut p, "open_eyeblossom", "peaceful"), "peaceful");
    finish(p, dir);
}

// ---------- Bounces ----------

/// Three grown shelf mushrooms held by a low wall to their south: their top at y = -59.3.
fn mushrooms(p: &mut Probe) {
    cmd(p, "fill 1 -60 1 3 -60 1 minecraft:stone");
    cmd(p, "fill 1 -60 0 3 -60 0 minecraft:shelf_mushroom[facing=north,age=1]");
}

/// Sounds and `bounce` events over `n` ticks after `summon <what>` above the mushrooms.
fn bounces_of(tag: &str, what: &str, n: i32) -> (usize, usize) {
    let (mut p, dir) = world(tag);
    // Within hearing of the mushrooms.
    p.s.pos = [8.5, -60.0, 6.5];
    mushrooms(&mut p);
    cmd(&mut p, &format!("summon {what}"));
    p.s.mobs.rec.vib.log.clear();
    let mut heard = 0;
    for _ in 0..n {
        ticks(&mut p, 1);
        let evs = p.take_events();
        heard += sounds(&p, &evs, MUSHROOM_SOUND);
    }
    let found = (heard, game_events(&p, "minecraft:bounce"));
    finish(p, dir);
    found
}

/// What falls on a shelf mushroom is heard bouncing and shakes the sculk sensors; the item and the
/// primed TNT bounce without a sound, as in the game.
#[test]
fn what_bounces_off_a_shelf_mushroom_is_heard() {
    for (tag, what) in [
        ("bounce-cart", "minecart 2.5 -56 0.5"),
        ("bounce-boat", "oak_boat 2.5 -56 0.3"),
        ("bounce-sand", "falling_block 2.5 -56 0.5 {BlockState:\"minecraft:sand\",Time:1}"),
        ("bounce-orb", "experience_orb 2.5 -56 0.5"),
    ] {
        let (heard, events) = bounces_of(tag, what, 25);
        assert!(heard > 0 && heard == events, "{what}: {heard} sounds, {events} events");
    }
    for (tag, what) in [
        ("bounce-item", "item 2.5 -56 0.5 {Item:{id:\"minecraft:dirt\"}}"),
        ("bounce-tnt", "tnt 2.5 -56 0.5 {fuse:70s}"),
    ] {
        let (heard, events) = bounces_of(tag, what, 25);
        assert!(heard == 0 && events > 0, "{what}: {heard} sounds, {events} events");
    }
}

/// The player landing on a bouncy block: heard on the mushroom, silent on slime, nothing at all
/// while sneaking.
#[test]
fn a_player_bouncing_is_heard_unless_it_sneaks() {
    let (mut p, dir) = world("bounce-player");
    mushrooms(&mut p);
    cmd(&mut p, "setblock 2 -60 8 minecraft:slime_block");
    let mut land = |at: [i32; 3], sneaking: bool| {
        let top = p.s.phys.collision_top(p.s.get(at)).expect("solid");
        p.s.pos = [f64::from(at[0]) + 0.5, f64::from(at[1]) + top, f64::from(at[2]) + 0.6];
        (p.s.on_ground, p.s.sneaking, p.s.life.vit.fall) = (true, sneaking, 2.9);
        p.s.mobs.rec.vib.log.clear();
        let _ = p.take_events();
        p.s.fall_after_move(-0.1);
        let evs = p.take_events();
        (sounds(&p, &evs, MUSHROOM_SOUND), game_events(&p, "minecraft:bounce"))
    };
    assert_eq!(land([2, -60, 0], false), (1, 1), "mushroom");
    assert_eq!(land([2, -60, 0], true), (0, 0), "mushroom, sneaking");
    assert_eq!(land([2, -60, 8], false), (0, 1), "slime");
    finish(p, dir);
}

// ---------- Temporary invulnerability ----------

/// `invulnerable_time` protects a minecart and an armor stand for that many ticks, then goes away.
#[test]
fn a_temporary_invulnerability_runs_out() {
    let (mut p, dir) = world("invulnerable");
    away(&mut p);
    for what in ["minecart", "armor_stand"] {
        cmd(&mut p, &format!("summon {what} 2.5 -60 0.5 {{invulnerable_time:5}}"));
        let survives = |p: &mut Probe| {
            let _ = works(p, &format!("damage @e[type={what},limit=1] 60 minecraft:explosion"));
            works(p, &format!("execute if entity @e[type={what}]"))
        };
        let left = format!("data get entity @e[type={what},limit=1] invulnerable_time");
        assert!(survives(&mut p), "{what}: destroyed while protected");
        ticks(&mut p, 3);
        assert!(works(&mut p, &left) && survives(&mut p), "{what}: protection over too early");
        ticks(&mut p, 3);
        assert!(!works(&mut p, &left), "{what}: still saved once over");
        assert!(!survives(&mut p), "{what}: still protected");
    }
    finish(p, dir);
}

// ---------- What stops a vehicle, who pushes it ----------

/// A minecart rolling off rails stops against a creature (it went through it) and never against
/// its own passenger.
#[test]
fn a_minecart_stops_against_a_creature_but_not_its_passenger() {
    let (mut p, dir) = world("cart-golem");
    away(&mut p);
    cmd(&mut p, "summon iron_golem 5.5 -60 0.5 {NoAI:1b}");
    let id = vehicle(&mut p, "minecart 2.5 -60 0.5 {Motion:[0.4,0.0,0.0],Passengers:[{id:\"minecraft:pig\",NoAI:1b}]}");
    let mut reached = 0.0f64;
    let start = cart(&p, id).pos[0];
    for t in 0..12 {
        with_cart(&mut p, id, |_, c| c.vel[0] = 0.4);
        ticks(&mut p, 1);
        let face = p.s.mobs.list.iter().find(|m| m.kind == Kind::IronGolem).map(|m| m.bbox().min[0]).expect("golem");
        let front = cart(&p, id).bbox().max[0];
        assert!(front <= face + 1.0e-6, "tick {t}: front {front} inside the golem {face}");
        reached = reached.max(cart(&p, id).pos[0]);
    }
    assert!(reached > start + 1.0, "held by its own passenger at {reached}");
    finish(p, dir);
}

/// Position and motion of the only decoration `what`.
fn body_of(p: &Probe, what: &str) -> ([f64; 3], [f64; 3]) {
    let id = p.s.deco_living().iter().map(|d| d.id).find(|id| {
        p.s.deco_nbt(*id).and_then(|e| e.get("id")).and_then(rc_proto::nbt::Nbt::as_str) == Some(what)
    });
    let e = id.and_then(|id| p.s.deco_nbt(id)).expect("decoration");
    let pos = crate::nbtio::f64s::<3>(e.get("Pos")).expect("position");
    (pos, crate::nbtio::motion(e.get("Motion")).unwrap_or_default())
}

/// A minecart rolling off rails, of a kind that takes nobody aboard, stops against a mannequin and
/// goes through an armor stand, which nothing can push. Before: through both.
#[test]
fn a_minecart_stops_against_a_mannequin_and_goes_through_an_armor_stand() {
    for (tag, what, stops) in [
        ("cart-mannequin", "mannequin 5.5 -60 0.5 {immovable:1b}", true),
        ("cart-stand", "armor_stand 5.5 -60 0.5", false),
    ] {
        let (mut p, dir) = world(tag);
        away(&mut p);
        cmd(&mut p, &format!("summon {what}"));
        let id = vehicle(&mut p, "chest_minecart 2.5 -60 0.5");
        for _ in 0..12 {
            with_cart(&mut p, id, |_, c| c.vel[0] = 0.4);
            ticks(&mut p, 1);
        }
        let front = cart(&p, id).bbox().max[0];
        let face = 5.5 - f64::from(0.6f32) / 2.0;
        if stops {
            assert!(front > 4.0 && front <= face + 1.0e-6, "front {front} inside the mannequin {face}");
        } else {
            assert!(front > 5.5, "held by the armor stand at {front}");
        }
        finish(p, dir);
    }
}

/// Mannequins and vehicles push each other: a boat the mannequin too wide for it, a rolling minecart
/// already ridden the mannequin 0.1 beside it (within its reach, out of the mannequin's own), a
/// mannequin the minecart at rest it touches. An armor stand in the same places neither pushes nor
/// moves.
#[test]
fn mannequins_and_vehicles_push_each_other() {
    for (what, id) in [("mannequin", "minecraft:mannequin"), ("armor_stand", "minecraft:armor_stand")] {
        let pushed = what == "mannequin";
        let (mut p, dir) = world(&format!("push-{what}"));
        away(&mut p);
        // The boat at rest, the body beside it.
        cmd(&mut p, &format!("summon {what} 4.03 -60 0.5 {{attributes:[{{id:\"minecraft:scale\",base:2.5}}]}}"));
        let boat = vehicle(&mut p, "oak_boat 2.5 -60 0.5");
        ticks(&mut p, 3);
        assert_eq!(body_of(&p, id).0[0] > 4.03, pushed, "{what} beside a boat: {:?}", body_of(&p, id));
        assert_eq!(cart(&p, boat).pos[0] < 2.5, pushed, "boat beside {what}: {:?}", cart(&p, boat).pos);
        cmd(&mut p, &format!("kill @e[type={what}]"));
        ticks(&mut p, 25);
        // The minecart rolling past it, then the one at rest.
        cmd(&mut p, &format!("summon {what} 10.9 -60 1.4"));
        let rolling = vehicle(&mut p, "minecart 10.5 -60 0.5 {Passengers:[{id:\"minecraft:pig\",NoAI:1b}]}");
        with_cart(&mut p, rolling, |_, c| c.vel[0] = 0.4);
        ticks(&mut p, 1);
        let (at, motion) = body_of(&p, id);
        assert_eq!(motion[2] > 0.0 || at[2] > 1.4, pushed, "{what} beside a rolling minecart");
        cmd(&mut p, &format!("kill @e[type={what}]"));
        ticks(&mut p, 25);
        cmd(&mut p, &format!("summon {what} 20.5 -60 1.2"));
        let still = vehicle(&mut p, "minecart 20.5 -60 0.5");
        ticks(&mut p, 2);
        assert_eq!(cart(&p, still).pos[2] < 0.5, pushed, "minecart at rest against {what}: {:?}", cart(&p, still).pos);
        finish(p, dir);
    }
}

/// A team that forbids it keeps a vehicle and a mannequin from pushing each other.
#[test]
fn team_rules_hold_a_mannequin_and_a_vehicle_apart() {
    let (mut p, dir) = world("mannequin-team");
    away(&mut p);
    cmd(&mut p, "summon mannequin 3.4 -60 0.5");
    cmd(&mut p, "team add still");
    cmd(&mut p, "team modify still collisionRule never");
    cmd(&mut p, "team join still @e[type=mannequin]");
    let boat = vehicle(&mut p, "oak_boat 2.5 -60 0.5");
    ticks(&mut p, 3);
    assert_eq!((body_of(&p, "minecraft:mannequin").0[0], cart(&p, boat).pos[0]), (3.4, 2.5));
    finish(p, dir);
}

/// Uses a boat item (two in hand) at `at`, eastward and `pitch` down, every other boat gone:
/// whether a boat is placed.
fn places_a_boat(p: &mut Probe, at: [f64; 3], pitch: f32) -> bool {
    p.s.carts.list.clear();
    (p.s.pos, p.s.yaw, p.s.pitch, p.s.held, p.s.game_mode) = (at, -90.0, pitch, 0, 0);
    p.s.slots[36] = Some(p.s.item_input("minecraft:oak_boat", 2).expect("boat"));
    assert!(!p.s.item_ray(rc_physics::ray::Fluids::Any).miss, "nothing aimed at");
    assert!(p.s.ray_item_use(0));
    let placed = p.s.carts.list.iter().flatten().count();
    let left = p.s.slots[36].as_ref().map_or(0, |s| s.count);
    assert_eq!(placed as i32, 2 - left, "a boat placed is an item used");
    placed == 1
}

/// A boat finds no room over a mannequin; an armor stand does not hold it back. Before: over both.
#[test]
fn a_boat_is_not_placed_over_a_mannequin() {
    let (mut p, dir) = world("boat-room");
    let ahead = 1.62f32.atan2(2.0).to_degrees();
    assert!(places_a_boat(&mut p, [2.5, -60.0, 0.5], ahead), "free ground");
    for (what, placed) in [("armor_stand", true), ("mannequin", false)] {
        cmd(&mut p, &format!("summon {what} 5.0 -60 0.5"));
        assert_eq!(places_a_boat(&mut p, [2.5, -60.0, 0.5], ahead), placed, "over: {what}");
    }
    finish(p, dir);
}

/// The player holding on to something it climbs places a boat over itself; on the ground it is in
/// the way. Before: in the way in both cases.
#[test]
fn a_climbing_player_is_no_obstacle_to_its_boat() {
    let (mut p, dir) = world("boat-climber");
    assert!(!places_a_boat(&mut p, [12.5, -60.0, 0.5], 90.0), "on the ground");
    cmd(&mut p, "setblock 12 -60 0 minecraft:twisting_vines");
    assert!(places_a_boat(&mut p, [12.5, -60.0, 0.5], 90.0), "on the vines");
    finish(p, dir);
}

/// A boat thrown at a minecart stops at its side.
#[test]
fn a_boat_stops_against_a_minecart() {
    let (mut p, dir) = world("boat-cart");
    away(&mut p);
    let wall = vehicle(&mut p, "minecart 5.5 -60 0.5");
    let boat = vehicle(&mut p, "oak_boat 2.5 -60 0.5");
    let (moved, face) = with_cart(&mut p, boat, |s, c| {
        s.cart_move_without_effects(c, [3.0, 0.0, 0.0]);
        (c.bbox().max[0], s.cart_ref(wall).expect("minecart").bbox().min[0])
    });
    assert!((moved - face).abs() < 1.0e-6, "front {moved}, minecart {face}");
    finish(p, dir);
}

/// The boat its player steers into a cow is sent back where it was, like into a wall; beside the
/// cow it goes where the client says. Before: the server let it through.
#[test]
fn a_piloted_boat_is_sent_back_from_a_creature() {
    let (mut p, dir) = world("pilot-cow");
    cmd(&mut p, "summon cow 5.5 -60 0.5 {NoAI:1b}");
    let boat = vehicle(&mut p, "oak_boat 2.5 -60 0.5");
    assert!(board(&mut p, boat));
    p.s.mobs.mounts.riding.last_good = cart(&p, boat).pos;
    let mut steer = |x: f64| {
        let _ = p.take_events();
        p.s.boat_moved_by_pilot([x, -60.0, 0.5], 0.0, 0.0, true);
        let sent_back = p.take_events().iter().any(|e| matches!(e, Event::MoveVehicle { .. }));
        (cart(&p, boat).pos[0], sent_back)
    };
    assert_eq!(steer(3.5), (3.5, false), "free way");
    assert_eq!(steer(4.6), (3.5, true), "into the cow");
    finish(p, dir);
}

/// The player walking into a vehicle pushes it, unless its team forbids it.
#[test]
fn team_rules_hold_the_player_from_pushing_vehicles() {
    let (mut p, dir) = world("team-push");
    for (x, what) in [(10.5, "minecart"), (20.5, "oak_boat")] {
        for (rule, pushed) in [("never", false), ("always", true)] {
            let id = vehicle(&mut p, &format!("{what} {x} -60 0.5"));
            let _ = works(&mut p, "team add walkers");
            let name = p.s.name.clone();
            cmd(&mut p, &format!("team join walkers {name}"));
            let _ = works(&mut p, &format!("team modify walkers collisionRule {rule}"));
            p.s.pos = [x - 0.7, -60.0, 0.5];
            p.s.player_pushes_carts();
            assert_eq!(cart(&p, id).vel != [0.0; 3], pushed, "{what}, rule {rule}");
            cmd(&mut p, &format!("kill @e[type={what}]"));
            ticks(&mut p, 1);
        }
    }
    finish(p, dir);
}

// ---------- Dolphins ----------

/// A dolphin follows a boat a player steers and moves, within 5 blocks of its box; not a still
/// one, nor one that only carries a creature. Before: only a ridden nautilus.
#[test]
fn a_dolphin_follows_the_boat_a_player_steers() {
    let (mut p, dir) = world("dolphin-boat");
    let boat = vehicle(&mut p, "oak_boat 5.5 -60 0.5");
    let mut m = p.s.new_mob(Kind::Dolphin, [0.5, -60.0, 0.5], 0.0);
    let mut goal = AGoal::FollowRidden { player: None, recalc: 0, toward: false };
    p.s.mobs.cubes.player_speed = [0.2, 0.0, 0.0];
    assert!(!p.s.dolphin_can_use(&mut goal, &mut m), "nobody aboard");
    assert!(board(&mut p, boat));
    p.s.mobs.cubes.player_speed = [0.0, 0.5, 0.0];
    assert!(!p.s.dolphin_can_use(&mut goal, &mut m), "still boat");
    p.s.mobs.cubes.player_speed = [0.2, 0.0, 0.0];
    assert!(p.s.dolphin_can_use(&mut goal, &mut m), "steered boat");
    p.s.dolphin_start(&mut goal, &mut m);
    assert!(matches!(goal, AGoal::FollowRidden { player: Some(id), .. } if id == p.s.player_id));
    assert!(p.s.dolphin_can_continue(&mut goal, &mut m), "keeps following");
    p.s.mobs.cubes.player_speed = [0.0; 3];
    assert!(!p.s.dolphin_can_continue(&mut goal, &mut m), "the boat stopped");
    p.s.dolphin_stop(&mut goal, &mut m);
    p.s.mobs.cubes.player_speed = [0.2, 0.0, 0.0];
    with_cart(&mut p, boat, |_, c| c.pos[0] = 8.5);
    assert!(!p.s.dolphin_can_use(&mut goal, &mut m), "too far");
    finish(p, dir);
}
