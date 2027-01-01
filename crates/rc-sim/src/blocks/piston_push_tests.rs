//! Pistons push every entity whose piston reaction is "push", projectiles included: a snowball
//! in the head's way leaves with it, an arrow left stuck in mid-air starts falling once pushed,
//! and a mob carried into a sweet berry bush is hurt by the push itself, like the game applies
//! the effects of the blocks a push crosses. Before: projectiles stayed in place and the pushed
//! mob only met the bush at its own next move (standing still there, it was never hurt).
//! Fresh flat world (26.3 version data mandatory).

use crate::blocks::probe::Probe;
use crate::player::Stack;
use crate::projectiles::{PKind, Proj};
use crate::tests_g3f13::{finish, open};

fn cmd(p: &mut Probe, c: &str) {
    let src = p.s.server_source();
    let (ok, _) = p.s.perform(src, c);
    assert!(ok, "command refused: {c}");
}

fn game_ticks(p: &mut Probe, n: i32) {
    for _ in 0..n {
        p.s.game_tick();
        p.s.tick += 1;
    }
}

/// A piston facing east at (60, -60, z), powered: its head sweeps the cell (61, -60, z).
fn powered_piston(p: &mut Probe, z: i32) {
    cmd(p, &format!("setblock 60 -60 {z} minecraft:piston[facing=east]"));
    cmd(p, &format!("setblock 59 -60 {z} minecraft:redstone_block"));
}

/// A weightless, motionless projectile of `kind` added at `pos`; its identifier.
fn add_projectile(p: &mut Probe, kind: PKind, item: &str, pos: [f64; 3], stuck: bool) -> i32 {
    let id = p.s.proj_new_id();
    let mut pr = Proj::new(kind, id, pos, Stack { id: item.into(), count: 1, components: None });
    pr.kept.update(|k| k.no_gravity = true);
    // Stuck in the air: its own tick sees no change of the block at its tip, it would never fall.
    pr.in_ground = stuck;
    pr.last_state = stuck.then(|| p.s.air());
    p.s.proj_add(pr);
    id
}

fn projectile(p: &Probe, id: i32) -> &Proj {
    p.s.proj.list.iter().find(|q| q.id == id).expect("projectile")
}

fn close(got: f64, want: f64, what: &str) {
    assert!((got - want).abs() < 1.0e-6, "{what}: {got} instead of {want}");
}

#[test]
fn pistons_push_projectiles_and_free_a_stuck_arrow() {
    let (mut p, dir) = open("piston-projectiles");
    let snowball = add_projectile(&mut p, PKind::Snowball, "minecraft:snowball", [61.5, -59.9, 0.5], false);
    // Tip in the cell past the head's reach (x 62): the block there never changes, so only the
    // push can set the arrow free; its box still reaches into the head's way.
    let arrow = add_projectile(&mut p, PKind::Arrow, "minecraft:arrow", [62.1, -59.9, 2.5], true);
    for z in [0, 2] {
        powered_piston(&mut p, z);
    }
    game_ticks(&mut p, 4);
    // Out of the extended head (box from x 62.01): half widths 0.125 and 0.25.
    close(projectile(&p, snowball).pos[0], 62.135, "snowball");
    close(projectile(&p, arrow).pos[0], 62.26, "arrow");
    assert!(!projectile(&p, arrow).in_ground, "the pushed arrow, free around its tip, should fall");
    finish(p, dir);
}

/// Each projectile has its own cap, 0.51 block per axis and per game tick.
#[test]
fn piston_cap_holds_for_projectiles() {
    let (mut p, dir) = open("piston-projectile-cap");
    let id = add_projectile(&mut p, PKind::Snowball, "minecraft:snowball", [20.5, -59.5, 0.5], false);
    let i = p.s.proj.list.iter().position(|q| q.id == id).expect("snowball");
    let mut pr = p.s.proj.list[i].clone();
    for _ in 0..2 {
        p.s.proj_piston_move(&mut pr, [0.4, 0.0, 0.0]);
    }
    close(pr.pos[0], 21.01, "capped within the tick");
    p.s.time += 1;
    p.s.proj_piston_move(&mut pr, [0.4, 0.0, 0.0]);
    close(pr.pos[0], 21.41, "at the next tick");
    finish(p, dir);
}

/// The game tick at which the entity summoned by `summon` (half width `half`, found by `x_of`)
/// first reaches the oak plate at (62, -60, 0), pushed by the piston, and the tick at which the
/// plate is first powered.
fn plate_reached_and_pressed(name: &str, summon: &str, half: f64, x_of: fn(&Probe) -> Option<f64>) -> (i32, i32) {
    let (mut p, dir) = open(name);
    cmd(&mut p, "setblock 62 -60 0 minecraft:oak_pressure_plate");
    cmd(&mut p, summon);
    powered_piston(&mut p, 0);
    let (mut reached, mut pressed) = (None, None);
    for tick in 1..=6 {
        game_ticks(&mut p, 1);
        let x = x_of(&p).expect("pushed entity");
        if reached.is_none() && x + half > 62.0 {
            reached = Some(tick);
        }
        if pressed.is_none() && p.s.view().get_bool(p.s.get([62, -60, 0]), rc_data::PropKey::Powered) {
            pressed = Some(tick);
        }
    }
    finish(p, dir);
    (reached.expect("plate reached"), pressed.expect("plate pressed"))
}

/// An item and a primed TNT pushed onto a wooden plate press it at the push, as the game applies
/// the effects of the blocks a push crosses to every pushed entity. Before: only mobs and
/// projectiles did; the item and the TNT pressed it at their own next tick, one tick late.
#[test]
fn pushed_item_and_tnt_press_the_plate_at_the_push() {
    let item = "summon minecraft:item 61.5 -60 0.5 {Item:{id:\"minecraft:stone\",count:1},PickupDelay:32767}";
    let item_x = |p: &Probe| p.s.life.drops.iter().find(|d| !d.is_removed()).map(|d| d.pos[0]);
    let (reached, pressed) = plate_reached_and_pressed("piston-plate-item", item, 0.125, item_x);
    assert_eq!(pressed, reached, "item: plate pressed at tick {pressed}, reached at tick {reached}");
    let tnt = "summon minecraft:tnt 61.5 -60 0.5 {fuse:80}";
    let tnt_x = |p: &Probe| p.s.bs.entities.list.iter().find(|e| !e.removed).map(|e| e.pos[0]);
    let (reached, pressed) = plate_reached_and_pressed("piston-plate-tnt", tnt, 0.49, tnt_x);
    assert_eq!(pressed, reached, "TNT: plate pressed at tick {pressed}, reached at tick {reached}");
}

/// A stuck arrow touched by a second push the cap brings to zero still checks its fall, as in
/// the game (its push skips only the movement). Before: a zero push returned at once.
#[test]
fn zero_push_still_frees_a_stuck_arrow() {
    let (mut p, dir) = open("piston-zero-push-arrow");
    let id = add_projectile(&mut p, PKind::Arrow, "minecraft:arrow", [20.5, -59.5, 0.5], true);
    let i = p.s.proj.list.iter().position(|q| q.id == id).expect("arrow");
    let mut pr = p.s.proj.list[i].clone();
    // The tick's cap spent by an earlier push (as by a first moving block); the arrow still
    // counts as stuck although the air holds it.
    let _ = pr.piston_deltas.limit(p.s.time, [0.51, 0.0, 0.0]);
    assert!(pr.in_ground);
    p.s.proj_piston_move(&mut pr, [0.4, 0.0, 0.0]);
    close(pr.pos[0], 20.5, "the cap leaves nothing to move");
    assert!(!pr.in_ground, "the arrow in the air should fall after the zero push");
    finish(p, dir);
}

/// An anvil a piston pushes down to the ground hurts what it lands on with all it fell, like at the
/// end of its own fall.
#[test]
fn anvil_pushed_to_the_ground_hurts_what_is_under_it() {
    let (mut p, dir) = open("piston-anvil");
    // The push stops a hundredth above the ground: the carpet is reached.
    cmd(&mut p, "setblock 61 -60 0 minecraft:white_carpet");
    cmd(&mut p, "summon minecraft:pig 61.5 -59.9375 0.5 {NoAI:1b,PersistenceRequired:1b}");
    cmd(
        &mut p,
        "summon minecraft:falling_block 61.5 -59 0.5 {BlockState:{Name:\"minecraft:anvil\"},Time:1,NoGravity:1b,\
         fall_distance:3.0d,HurtEntities:1b,FallHurtAmount:2.0f,FallHurtMax:40}",
    );
    let pig = p.s.mobs.list.iter().find(|m| m.kind == crate::mobs::species::Kind::Pig).expect("pig").id;
    let health = |p: &Probe| p.s.mobs.get(pig).expect("pig").health;
    let before = health(&p);
    cmd(&mut p, "setblock 61 -58 0 minecraft:piston[facing=down]");
    cmd(&mut p, "setblock 61 -57 0 minecraft:redstone_block");
    game_ticks(&mut p, 6);
    // Three blocks fallen, almost one more pushed: 2 for each block after the first.
    assert_eq!(health(&p), before - 6.0);
    finish(p, dir);
}

#[test]
fn pushed_mob_is_hurt_by_the_berry_bush_it_is_pushed_into() {
    let (mut p, dir) = open("piston-berries");
    cmd(&mut p, "setblock 62 -60 0 minecraft:sweet_berry_bush[age=1]");
    cmd(&mut p, "summon minecraft:pig 61.5 -60 0.5 {NoAI:1b,PersistenceRequired:1b}");
    let pig = p.s.mobs.list.iter().find(|m| m.kind == crate::mobs::species::Kind::Pig).expect("pig").id;
    let health = p.s.mobs.get(pig).expect("pig").health;
    powered_piston(&mut p, 0);
    game_ticks(&mut p, 4);
    let m = p.s.mobs.get(pig).expect("pig");
    assert!(m.pos()[0] > 62.0, "pig not pushed into the bush: {:?}", m.pos());
    assert_eq!(m.health, health - 1.0, "the push through the bush should hurt the pig once");
    finish(p, dir);
}
