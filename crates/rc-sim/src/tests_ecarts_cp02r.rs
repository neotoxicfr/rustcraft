//! What a frame-by-frame comparison with the game still showed: health and first direction of the
//! cubes, first moves of a rabbit, an ominous item spawner left to itself, the beam data of the
//! guardians, the draws of a blown-up TNT, movements too small to see. Fresh flat world each time.

use rc_client::{EntityEvent, Event};
use rc_proto::nbt::Nbt;
use rc_packets::entity::Meta;

use crate::blocks::JavaRandom;
use crate::blocks::entities::EntKind;
use crate::blocks::probe::Probe;
use crate::mobs::cubes::CubeGoal;
use crate::mobs::goals::Goal;
use crate::mobs::jrand::JRand;
use crate::mobs::mob::Mob;
use crate::mobs::mth;
use crate::mobs::species::Kind;
use crate::tests_g3f13::{finish, open, reopen};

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

fn the(p: &Probe, k: Kind) -> &Mob {
    p.s.mobs.of_kind(k).next().unwrap_or_else(|| panic!("no {k:?}"))
}

/// The world saved, closed and opened again.
fn saved_and_reopened(p: Probe, dir: &std::path::Path) -> Probe {
    let mut p = p;
    p.s.save(true);
    let data = p.s.data.clone();
    drop(p);
    reopen(dir, data)
}

fn entity_events(p: &Probe) -> Vec<EntityEvent> {
    let own = |e| if let Event::Entity(e) = e { Some(e) } else { None };
    p.take_events().into_iter().filter_map(own).collect()
}

/// Angle between two headings, whatever the number of turns.
fn turn_between(a: f32, b: f32) -> f32 {
    mth::wrap(a - b).abs()
}

/// A mob read from a compound has the health of the maximum that compound gives it: all of it
/// without `Health`, never more. Before: a slime summoned by its size had 20 health points instead
/// of 1, 4 or 16, a zombie given 100 at most had 20, and a pig could be given 50 of its 10.
#[test]
fn a_mob_read_from_a_compound_has_the_health_its_maximum_allows() {
    let (mut p, dir) = open("cp02r-health");
    for (kind, data, health) in [
        (Kind::Slime, "", 1.0),
        (Kind::Slime, "Size:1,", 4.0),
        (Kind::MagmaCube, "Size:3,", 16.0),
        (Kind::SulfurCube, "Size:1,", 8.0),
        (Kind::Slime, "Size:3,Health:7.5f,", 7.5),
        (Kind::Zombie, "attributes:[{id:\"max_health\",base:100.0d}],", 100.0),
        (Kind::Pig, "Health:50.0f,", 10.0),
        (Kind::Pig, "", 10.0),
    ] {
        let name = kind.info().name;
        cmd(&mut p, &format!("summon {name} 4.5 -60 0.5 {{{data}NoAI:1b,PersistenceRequired:1b}}"));
        let m = the(&p, kind);
        assert_eq!(m.health, health, "{name} {{{data}}}");
        assert_eq!(m.get(9), Some(&Meta::Float(health)), "{name} {{{data}}}: health sent");
        let id = m.id;
        p.s.mobs.get_mut(id).expect("mob").removed = true;
        game_ticks(&mut p, 1);
    }
    finish(p, dir);
}

/// The health above the usual maximum that an effect allows is kept across a save: the effect's
/// modifier is written with the attribute, like the game, and the health is read after it.
#[test]
fn a_boosted_mob_keeps_its_health_across_a_save() {
    let (mut p, dir) = open("cp02r-boost");
    cmd(&mut p, "summon minecraft:zombie 4.5 -60 0.5 {NoAI:1b,PersistenceRequired:1b}");
    cmd(&mut p, "effect give @e[type=minecraft:zombie] minecraft:health_boost infinite 4 true");
    let id = the(&p, Kind::Zombie).id;
    p.s.mobs.get_mut(id).expect("zombie").health = 40.0;
    let mut p = saved_and_reopened(p, &dir);
    let zombie = the(&p, Kind::Zombie);
    assert_eq!((zombie.health, zombie.max_health()), (40.0, 40.0));
    cmd(&mut p, "effect clear @e[type=minecraft:zombie]");
    assert_eq!((the(&p, Kind::Zombie).health, the(&p, Kind::Zombie).max_health()), (20.0, 20.0));
    finish(p, dir);
}

/// A cube turns from its first tick to a direction drawn when it is made (a quarter turn per tick at
/// most), long before its goals choose one on the ground. Before: always to the south.
#[test]
fn a_new_cube_turns_to_the_direction_it_was_made_with() {
    // The angle every creature draws, in radians, then in degrees.
    let drawn = 180.0 * (JRand::new(42).next_float() * std::f32::consts::TAU) / std::f32::consts::PI;
    for kind in [Kind::Slime, Kind::MagmaCube, Kind::SulfurCube] {
        let cube = Mob::new(kind, 7, 1, [0.5, 64.0, 0.5], 0.0, JRand::new(42));
        assert_eq!(cube.cube.dir, drawn, "{kind:?}");
    }
    let (mut p, dir) = open("cp02r-cubes");
    for x in 4..12 {
        cmd(&mut p, &format!("summon minecraft:slime {x}.5 -20 0.5 {{PersistenceRequired:1b}}"));
    }
    let wanted: Vec<f32> = p.s.mobs.of_kind(Kind::Slime).map(|m| m.cube.dir).collect();
    game_ticks(&mut p, 4); // still falling
    let turned: Vec<f32> = p.s.mobs.of_kind(Kind::Slime).map(|m| m.yaw).collect();
    assert_eq!(turned.len(), 8);
    for (yaw, dir) in turned.iter().zip(&wanted) {
        assert!(turn_between(*yaw, *dir) < 1e-3, "turned to {yaw}, wanted {dir}");
    }
    assert!(turned.iter().any(|yaw| turn_between(*yaw, turned[0]) > 1.0), "all the same way: {turned:?}");
    finish(p, dir);
}

/// A rabbit that has just been made, or read, is still asked to go, at no speed, to a point nobody
/// chose, the origin of the world: it turns that way until a goal gives it another. Before: it was
/// asked for the place it was made at, and kept the turn it was given.
#[test]
fn a_new_rabbit_turns_to_the_origin_of_the_world() {
    let (mut p, dir) = open("cp02r-rabbit");
    cmd(&mut p, "summon minecraft:rabbit 100.5 -60 20.5 {PersistenceRequired:1b}");
    let to_origin = |m: &Mob| (mth::atan2(-m.pos()[2], -m.pos()[0]).to_degrees()) as f32 - 90.0;
    game_ticks(&mut p, 4);
    let rabbit = the(&p, Kind::Rabbit);
    let wanted = to_origin(rabbit);
    assert!(turn_between(rabbit.yaw, wanted) < 0.5, "facing {}, the origin is at {wanted}", rabbit.yaw);
    finish(p, dir);
}

/// The host's client holds the chunks loaded: an entity is only told to those who hold its chunk.
fn chunks_shown(p: &mut Probe) {
    let loaded: Vec<(i32, i32)> = p.s.chunks.keys().copied().collect();
    p.s.sent.extend(loaded);
}

/// An ominous item spawner summoned alone holds nothing and waits for nothing: gone at its first
/// tick, heard as a death. Before: it stayed for ever.
#[test]
fn an_empty_ominous_item_spawner_leaves_at_its_first_tick() {
    let (mut p, dir) = open("cp02r-ominous");
    chunks_shown(&mut p);
    let _ = p.take_events();
    cmd(&mut p, "summon minecraft:ominous_item_spawner 4.5 -58 0.5");
    let added = entity_events(&p).into_iter().find_map(|e| if let EntityEvent::Add(a) = e { Some(a.id) } else { None });
    let id = added.expect("announced");
    p.s.mobs.rec.vib.log.clear();
    game_ticks(&mut p, 1);
    let died = p.s.mobs.rec.vib.log.iter().filter(|e| e.0 == "minecraft:entity_die").count();
    assert_eq!(died, 1, "death events");
    assert!(p.s.loose_ent(id).is_none(), "still in the world");
    let gone = entity_events(&p).iter().any(|e| matches!(e, EntityEvent::Remove(ids) if ids.contains(&id)));
    assert!(gone, "removal not sent");
    assert!(p.s.life.drops.is_empty(), "it held nothing");
    finish(p, dir);
}

/// Given an item and a delay, it keeps them, its turn and its speed across a save; read back, it
/// waits its whole delay again, then drops its item. Before: one from a command never dropped it, and
/// one placed by a trial spawner was lost with the save.
#[test]
fn an_ominous_item_spawner_goes_through_a_save() {
    let (mut p, dir) = open("cp02r-ominous-save");
    let data = "{item:{id:\"minecraft:diamond\",count:2},spawn_item_after_ticks:30L,Rotation:[30.0f,10.0f],\
                Motion:[0.5d,0.0d,0.0d],Tags:[\"kept\"]}";
    cmd(&mut p, &format!("summon minecraft:ominous_item_spawner 4.5 -58 0.5 {data}"));
    let bread = crate::player::Stack { id: "minecraft:bread".into(), count: 1, components: None };
    p.s.ominous_item_add([6.5, -58.0, 0.5], bread);
    game_ticks(&mut p, 20);
    let mut p = saved_and_reopened(p, &dir);
    chunks_shown(&mut p);
    let _ = p.take_events();
    game_ticks(&mut p, 1);
    let shown = entity_events(&p);
    let items = shown.iter().filter_map(|e| match e {
        EntityEvent::Data { values, .. } => values.iter().find(|v| v.0 == 8 && matches!(v.1, Meta::Item(Some(_)))),
        _ => None,
    });
    assert_eq!(items.count(), 2, "both announced again with their item: {shown:?}");
    for (path, value) in [
        ("Rotation", Nbt::List(vec![Nbt::Float(30.0), Nbt::Float(10.0)])),
        ("Motion", Nbt::List(vec![Nbt::Double(0.5), Nbt::Double(0.0), Nbt::Double(0.0)])),
        ("spawn_item_after_ticks", Nbt::Long(30)),
    ] {
        let kept = p.s.entity_lists().loose().find(|l| l.pos()[0] == 4.5).expect("read back");
        assert_eq!(p.s.loose_nbt(kept).get(path), Some(&value), "{path}");
    }
    let diamonds = |p: &Probe| {
        p.s.life.drops.iter().filter(|d| d.stack.id == "minecraft:diamond").map(|d| d.stack.count).sum::<i32>()
    };
    game_ticks(&mut p, 28);
    assert_eq!(diamonds(&p), 0, "released before the whole delay");
    game_ticks(&mut p, 1);
    assert_eq!(diamonds(&p), 2, "released at the end of the delay");
    finish(p, dir);
}

/// An ominous item spawner holding `data` (`item`), released within the tick.
fn release(p: &mut Probe, item: &str) {
    cmd(p, &format!("summon minecraft:ominous_item_spawner 4.5 -58 0.5 {{item:{item}}}"));
    game_ticks(p, 1);
}

/// An arrow or a trident shot by an ominous item spawner is never picked up, in creative no more
/// than in survival. Before: the player got it.
#[test]
fn nobody_picks_up_what_an_ominous_item_spawner_shot() {
    let (mut p, dir) = open("cp02r-ominous-pickup");
    for id in ["minecraft:arrow", "minecraft:spectral_arrow", "minecraft:trident"] {
        p.s.pos = [0.5, -60.0, 0.5];
        release(&mut p, &format!("{{id:\"{id}\",count:1}}"));
        game_ticks(&mut p, 40);
        let shot = &p.s.proj.list[0];
        assert!(shot.in_ground && shot.shake == 0, "{id}: stuck in the ground");
        p.s.pos = [shot.pos[0], -60.0, shot.pos[2]];
        let held = |p: &Probe| p.s.slots.iter().flatten().filter(|s| s.id == id).count();
        for mode in [0, 1] {
            p.s.game_mode = mode;
            game_ticks(&mut p, 2);
            assert_eq!((p.s.proj.list.len(), held(&p)), (1, 0), "{id} in game mode {mode}");
        }
        p.s.game_mode = 0;
        // The player does stand on it: one shot by a dispenser would be theirs.
        (p.s.proj.list[0].owner, p.s.proj.list[0].pickup) = (None, crate::projectiles::Pickup::Allowed);
        game_ticks(&mut p, 1);
        assert_eq!((p.s.proj.list.len(), held(&p)), (0, 1), "{id}, ordinary");
    }
    finish(p, dir);
}

/// Everything a dispenser shoots, and the trident, leaves an ominous item spawner as one projectile
/// whatever the size of the stack; anything else is dropped with its whole stack. Before: the blue
/// and brown eggs and the rockets were dropped, the projectile carried the whole stack, a wind
/// charge was given an item data it does not have, a trident neither shone nor knew its Loyalty.
#[test]
fn an_ominous_item_spawner_shoots_one_of_each_projectile() {
    use crate::projectiles::PKind;
    let (mut p, dir) = open("cp02r-ominous-shot");
    for (id, kind, sound) in [
        ("arrow", PKind::Arrow, None),
        ("tipped_arrow", PKind::Arrow, None),
        ("spectral_arrow", PKind::SpectralArrow, None),
        ("snowball", PKind::Snowball, None),
        ("egg", PKind::Egg, None),
        ("blue_egg", PKind::Egg, None),
        ("brown_egg", PKind::Egg, None),
        ("splash_potion", PKind::SplashPotion, None),
        ("lingering_potion", PKind::LingeringPotion, None),
        ("experience_bottle", PKind::XpBottle, None),
        ("trident", PKind::Trident, None),
        ("firework_rocket", PKind::Firework, Some(("minecraft:entity.firework_rocket.shoot", 1.0, 1.2..=1.2))),
        ("fire_charge", PKind::SmallFireball, Some(("minecraft:entity.blaze.shoot", 2.0, 0.8..=1.2))),
        ("wind_charge", PKind::WindCharge, Some(("minecraft:entity.wind_charge.throw", 0.5, 0.333..=0.5))),
    ] {
        let _ = p.take_events();
        let count = if ["trident", "splash_potion", "lingering_potion"].contains(&id) { 1 } else { 5 };
        release(&mut p, &format!("{{id:\"minecraft:{id}\",count:{count}}}"));
        let all = p.take_events();
        assert!(!all.iter().any(|e| matches!(e, Event::LevelEvent { kind: 1000..1100, .. })), "{id}: events");
        let heard: Vec<_> = all
            .into_iter()
            .filter_map(|e| if let Event::Sound(s) = e { Some(s) } else { None })
            .filter(|s| {
                let is = |name: &str| s.sound == rc_packets::play::SoundRef::Id(p.s.sound_id(name).unwrap());
                sound.as_ref().is_some_and(|w| is(w.0))
            })
            .collect();
        match &sound {
            None => {}
            Some((name, volume, pitch)) => {
                let [s] = &heard[..] else { panic!("{id}: {} times {name}", heard.len()) };
                assert_eq!((s.category, s.volume), (6, *volume), "{id}");
                assert!(pitch.contains(&s.pitch), "{id}: pitch {}", s.pitch);
            }
        }
        assert!(p.s.life.drops.is_empty(), "{id}: dropped");
        let [shot] = &p.s.proj.list[..] else { panic!("{id}: {} projectiles", p.s.proj.list.len()) };
        assert_eq!((shot.kind, shot.item.count), (kind, 1), "{id}");
        assert_eq!(shot.item.id, format!("minecraft:{id}"));
        assert!(shot.vel[1] < -0.4, "{id}: shot down, not {:?}", shot.vel);
        match shot.shown(8) {
            None => assert_eq!(kind, PKind::WindCharge, "{id}: no item data"),
            Some((Meta::Item(shown), _)) => assert_eq!(shown.map(|s| s.count), Some(1), "{id}: item shown"),
            Some(_) => assert!(kind.arrow_like(), "{id}"),
        }
        p.s.proj.list.clear();
    }
    release(&mut p, "{id:\"minecraft:trident\",count:1,components:{\"minecraft:enchantments\":{\"minecraft:loyalty\":2}}}");
    let trident = p.s.proj.list.last().expect("trident");
    assert_eq!(trident.shown(11).expect("loyalty").0, Meta::Byte(2));
    assert_eq!(trident.shown(12).expect("glint").0, Meta::Bool(true));
    p.s.proj.list.clear();
    release(&mut p, "{id:\"minecraft:bread\",count:5}");
    assert!(p.s.proj.list.is_empty());
    assert_eq!(p.s.life.drops.iter().map(|d| d.stack.count).collect::<Vec<_>>(), [5], "the bread, whole");
    finish(p, dir);
}

/// What an ominous item spawner drops hops aside like any other drop: up at 0.2, sideways at 0.1 at
/// most, its own way each time, and the client is told so. Before: it fell straight down.
#[test]
fn what_an_ominous_item_spawner_drops_hops_aside() {
    let (mut p, dir) = open("cp02r-ominous-hop");
    let mut ways = Vec::new();
    for _ in 0..4 {
        let _ = p.take_events();
        release(&mut p, "{id:\"minecraft:diamond\",count:1}");
        let item = p.s.life.drops.last().expect("dropped").id;
        let told = entity_events(&p).into_iter().find_map(|e| match e {
            EntityEvent::Add(a) if a.id == item => Some(a.velocity),
            _ => None,
        });
        let [x, y, z] = told.expect("announced");
        assert!((y - 0.2).abs() < 1e-3, "up at {y}");
        assert!(x.abs() <= 0.1 && z.abs() <= 0.1 && (x, z) != (0.0, 0.0), "aside at {x}, {z}");
        ways.push((x, z));
        p.s.life.drops.clear();
    }
    assert!(ways.iter().any(|w| *w != ways[0]), "always the same way: {ways:?}");
    finish(p, dir);
}

/// The direction the goals of a cube have chosen, and how long they keep it.
fn chosen(m: &mut Mob) -> (&mut f32, &mut i32) {
    m.goals.goals.iter_mut().find_map(|w| direction_goal(&mut w.goal)).expect("a cube without its direction goal")
}

fn direction_goal(g: &mut Goal) -> Option<(&mut f32, &mut i32)> {
    if let Goal::Cube(CubeGoal::RandomDir { chosen, next }) = g { Some((chosen, next)) } else { None }
}

/// Gone to another world, a cube on the ground drops the direction it had chosen, however long it
/// was to keep it, and what it was after, and draws another; it jumps at once, not angry. Before: its
/// goals put the old direction back at its first tick there.
#[test]
fn a_cube_chooses_its_way_again_in_another_world() {
    const OLD: f32 = 1000.5; // no goal draws it
    let (mut p, dir) = open("cp02r-cube-again");
    p.s.game_mode = 1; // nobody to attack
    for kind in [Kind::Slime, Kind::MagmaCube, Kind::SulfurCube] {
        cmd(&mut p, &format!("summon {} 4.5 -60 0.5 {{PersistenceRequired:1b}}", kind.info().name));
        game_ticks(&mut p, 4);
        let id = the(&p, kind).id;
        for again in [false, true] {
            let m = p.s.mobs.get_mut(id).expect("cube");
            m.set_pos([4.5, -60.0, 0.5]);
            (m.on_ground, m.vel) = (true, [0.0; 3]);
            let (way, left) = chosen(m);
            (*way, *left) = (OLD, 1000);
            (m.cube.dir, m.cube.aggressive, m.cube.jump_delay) = (OLD, true, 1000);
            if again {
                m.target = Some(crate::mobs::mob::Ent::Player);
                m.made_again();
                assert_eq!((m.target, m.cube.aggressive, m.cube.jump_delay), (None, false, 0), "{kind:?}");
                assert_ne!(m.cube.dir, OLD, "{kind:?}");
            }
            game_ticks(&mut p, 4);
            let m = p.s.mobs.get_mut(id).expect("cube");
            assert_eq!(m.cube.dir == OLD, !again, "{kind:?}: wants to go to {}", m.cube.dir);
            assert_eq!(*chosen(m).0 == OLD, !again, "{kind:?}: its goals chose {}", *chosen(m).0);
            assert_eq!(m.cube.jump_delay > 900, !again, "{kind:?}: jumps in {}", m.cube.jump_delay);
        }
        p.s.mobs.get_mut(id).expect("cube").removed = true;
        game_ticks(&mut p, 1);
    }
    // Holding a block, a sulfur cube has no goal, there no more than here.
    let mut full = p.s.new_mob(Kind::SulfurCube, [4.5, -60.0, 0.5], 0.0);
    full.goals = Default::default();
    full.equipment[crate::mobs::mounts::BODY] =
        Some(crate::player::Stack { id: "minecraft:stone".into(), count: 1, components: None });
    full.made_again();
    assert!(full.goals.goals.is_empty());
    finish(p, dir);
}

/// In the air a cube chooses its way only when it levitates, and one that rides stops jumping.
/// Before: a levitating cube never turned, one that rides kept asking to jump.
#[test]
fn a_levitating_cube_turns_and_a_riding_one_keeps_still() {
    let (mut p, dir) = open("cp02r-cube-goals");
    let mut m = p.s.new_mob(Kind::Slime, [4.5, -20.0, 0.5], 0.0);
    let (mut way, mut jumps) = (CubeGoal::RandomDir { chosen: 0.0, next: 0 }, CubeGoal::KeepJumping);
    assert!(!p.s.cube_goal_can_use(&mut way, &mut m), "in the air");
    m.x.effects.push(crate::effects::Inst::new("minecraft:levitation", 200, 0));
    assert!(p.s.cube_goal_can_use(&mut way, &mut m), "levitating");
    assert!(p.s.cube_goal_can_use(&mut jumps, &mut m), "on its own");
    m.mount.vehicle = Some(12);
    assert!(!p.s.cube_goal_can_use(&mut jumps, &mut m), "riding");
    finish(p, dir);
}

/// Gone to another world, a rabbit turns to the origin of that world from its first tick, as if just
/// made, even in the air. Before: it kept the last way its goals had chosen, then waited for the
/// ground.
#[test]
fn a_rabbit_turns_like_a_new_one_in_another_world() {
    let (mut p, dir) = open("cp02r-made-again");
    cmd(&mut p, "summon minecraft:rabbit 100.5 -20 20.5 {Rotation:[90.0f,0.0f],PersistenceRequired:1b}");
    let id = the(&p, Kind::Rabbit).id;
    let m = p.s.mobs.get_mut(id).expect("rabbit");
    m.move_ctl.op = crate::mobs::mob::MoveOp::Wait;
    m.move_ctl.wanted = [120.5, -60.0, 20.5];
    m.made_again();
    game_ticks(&mut p, 4); // still falling
    let rabbit = the(&p, Kind::Rabbit);
    let wanted = (mth::atan2(-rabbit.pos()[2], -rabbit.pos()[0]).to_degrees()) as f32 - 90.0;
    assert!(turn_between(rabbit.yaw, wanted) < 0.5, "facing {}, the origin is at {wanted}", rabbit.yaw);
    finish(p, dir);
}

/// Gone to another world while it rests on the ground, or while it flees along a path, a rabbit
/// lands there first: it turns to the origin, by a quarter turn at most, without a jump, and does
/// not jump before ten ticks. Before: it jumped at once, the one on a path towards where that path
/// led in the world it left.
#[test]
fn a_rabbit_on_the_ground_does_not_jump_into_another_world() {
    let (mut p, dir) = open("cp02r-rabbit-ground");
    p.s.game_mode = 1; // nobody to run from
    let jump = p.s.sound_id("minecraft:entity.rabbit.jump").expect("known sound");
    for fleeing in [false, true] {
        cmd(&mut p, "summon minecraft:rabbit 4.5 -60 0.5 {PersistenceRequired:1b}");
        game_ticks(&mut p, 2);
        let id = the(&p, Kind::Rabbit).id;
        let slot = p.s.mob_index(id).expect("rabbit");
        let mut m = p.s.mobs.list.take(slot).expect("rabbit");
        m.set_pos([4.5, -60.0, 0.5]);
        (m.on_ground, m.vel, m.yaw) = (true, [0.0, -0.0784, 0.0], -80.0); // at rest
        (m.surf.was_on_ground, m.surf.jump_delay, m.jumping) = (true, 0, false);
        if fleeing {
            assert!(p.s.move_to_pos(&mut m, [9.5, -60.0, 6.5], 2.2), "setup: no path");
            m.nav.delayed_recompute = true;
            m.last_hit = Some(crate::mobs::mob::Hit {
                ty: "minecraft:player_attack".to_owned(),
                by: None,
                tick: p.s.time as u64,
            });
        }
        m.made_again();
        p.s.mobs.list.put(slot, m);
        let _ = p.take_events();
        for tick in 1..=9 {
            game_ticks(&mut p, 1);
            let m = the(&p, Kind::Rabbit);
            assert!(!m.jumping, "fleeing {fleeing}, tick {tick}: jumps");
            assert!(m.on_ground, "fleeing {fleeing}, tick {tick}: left the ground");
            if tick == 1 {
                assert_eq!(m.surf.jump_delay, 10, "fleeing {fleeing}");
                assert!((turn_between(m.yaw, -80.0) - 90.0).abs() < 0.01, "fleeing {fleeing}: facing {}", m.yaw);
            }
        }
        for e in p.take_events() {
            match e {
                Event::Sound(s) => assert_ne!(s.sound, rc_packets::play::SoundRef::Id(jump), "fleeing {fleeing}"),
                Event::Entity(EntityEvent::Event { id: i, event }) => {
                    assert_ne!((i, event), (id, 1), "fleeing {fleeing}")
                }
                _ => {}
            }
        }
        p.s.mobs.get_mut(id).expect("rabbit").removed = true;
        game_ticks(&mut p, 1);
    }
    finish(p, dir);
}

/// A guardian that swims, or aims its beam, tells it once. Before: its two values were written
/// twice a tick, first as those of a young animal, and sent again on every tick.
#[test]
fn a_guardian_does_not_resend_what_did_not_change() {
    for kind in [Kind::Guardian, Kind::ElderGuardian] {
        let mut m = Mob::new(kind, 7, 1, [0.5, 64.0, 0.5], 0.0, JRand::new(42));
        m.define_data();
        m.aqua.moving = true;
        m.aqua.beam = Some(crate::mobs::mob::Ent::Player);
        m.aqua.beam_id = 31;
        m.sync_data();
        let first = m.take_dirty();
        assert!(first.contains(&(16, Meta::Bool(true))) && first.contains(&(17, Meta::Int(31))), "{first:?}");
        m.sync_data();
        assert_eq!(m.take_dirty(), Vec::new(), "{kind:?}");
    }
}

/// A TNT block blown up draws the angle it leaves at, then its fuse. Before: the other way round, so
/// neither was the game's from the second TNT of a chain on.
#[test]
fn a_blown_up_tnt_draws_its_angle_then_its_fuse() {
    let (mut p, dir) = open("cp02r-tnt");
    p.s.bs.rng = JavaRandom::new(12);
    let mut expected = JavaRandom::new(12);
    let angle = expected.next_double() * f64::from(std::f32::consts::TAU);
    let fuse = expected.next_int_bound(20) + 10;
    p.s.tnt_was_exploded([4, -58, 0], None);
    let tnt = p.s.bs.entities.list.last().expect("primed TNT");
    let EntKind::Tnt(left) = tnt.kind else { panic!("not a TNT") };
    assert_eq!(left, fuse);
    assert_eq!(tnt.vel, [-angle.sin() * 0.02, f64::from(0.2f32), -angle.cos() * 0.02]);
    finish(p, dir);
}

/// With nothing around, an entity moves by its speed, however small; near a shape, even out of its
/// way, a movement under a ten-millionth of a block is none. Before: none in both cases.
#[test]
fn a_tiny_speed_moves_only_in_the_open_air() {
    let (mut p, dir) = open("cp02r-tiny");
    cmd(&mut p, "summon minecraft:tnt 4.5 -20 0.5 {fuse:80,NoGravity:1b,Motion:[0.00000005d,0.0d,0.0d]}");
    cmd(&mut p, "summon minecraft:tnt 4.5 -60 0.5 {fuse:80,NoGravity:1b,Motion:[0.00000005d,-0.01d,0.0d]}");
    game_ticks(&mut p, 1);
    let at: Vec<f64> = p.s.bs.entities.list.iter().map(|e| e.pos[0]).collect();
    assert_eq!(at, [4.5 + 5e-8, 4.5], "in the open air, on the ground");
    finish(p, dir);
}
