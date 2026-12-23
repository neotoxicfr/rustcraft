//! Spawners reading all their data, animals spawning far below a player. Fresh flat world, grass
//! top at −60 (26.3 version data mandatory).

use rc_proto::nbt::Nbt;

use crate::blocks::probe::Probe;
use crate::mobs::mob::Mob;
use crate::mobs::species::{Category, Kind};
use crate::nbtio;
use crate::tests_g3f13::{finish, open};

type P = [i32; 3];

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

/// Mobs of `kind` in the world.
fn mobs(p: &Probe, kind: Kind) -> Vec<&Mob> {
    p.s.mobs.list.iter().filter(|m| m.kind == kind && !m.removed).collect()
}

/// A monster spawner at `at`, ready to spawn, `data` being the rest of its compound.
fn spawner(p: &mut Probe, at: P, data: &str) {
    cmd(p, &format!("setblock {} {} {} minecraft:spawner{{Delay:0s,SpawnRange:1s,{data}}}", at[0], at[1], at[2]));
}

/// One tick of the spawner at `at`, its delay over.
fn spawn_now(p: &mut Probe, at: P) {
    nbtio::set(p.s.be_get_mut(at).expect("spawner"), "Delay", Nbt::Short(0));
    let players = [[f64::from(at[0]) + 4.5, f64::from(at[1]), 0.5]];
    p.s.spawner_tick(at, &players);
}

fn delay(p: &Probe, at: P) -> i64 {
    nbtio::int(p.s.be_get(at).expect("spawner"), "Delay").expect("delay")
}

/// A stone room around (`x`, −60, 0), 9 blocks wide and `height` high inside.
fn room(p: &mut Probe, x: i32, height: i32) {
    let (x0, x1, top) = (x - 5, x + 5, -60 + height);
    cmd(p, &format!("fill {x0} -61 -5 {x1} {top} 5 minecraft:stone hollow"));
}

/// A slime spawner asks for the room of a large slime (four times the smallest one) where the slime
/// would appear, whatever size it then takes. Before: the room of the smallest one, so slimes in
/// holes where the game spawns none.
#[test]
fn a_slime_spawner_needs_the_room_of_a_large_slime() {
    let (mut p, dir) = open("m16-slime");
    let slimes = |p: &mut Probe, x: i32, height: i32| {
        room(p, x, height);
        let at = [x, -60, 0];
        spawner(p, at, "SpawnData:{entity:{id:\"minecraft:slime\"},custom_spawn_rules:{}}");
        (0..20).for_each(|_| spawn_now(p, at));
        mobs(p, Kind::Slime).len()
    };
    assert_eq!(slimes(&mut p, 20, 2), 0, "a room two blocks high");
    assert!(slimes(&mut p, 40, 5) > 0, "a room five blocks high");
    finish(p, dir);
}

/// The mob of a spawner wears the equipment table of its spawn data, with its drop chances. Before:
/// only the trial spawner read it.
#[test]
fn a_spawner_gives_the_equipment_of_its_spawn_data() {
    let (mut p, dir) = open("m16-equipment");
    let at = [20, -60, 0];
    let equipment = "equipment:{loot_table:\"minecraft:equipment/trial_chamber_melee\",slot_drop_chances:0.0f}";
    spawner(
        &mut p,
        at,
        &format!("SpawnData:{{entity:{{id:\"minecraft:zombie\"}},custom_spawn_rules:{{}},{equipment}}}"),
    );
    spawn_now(&mut p, at);
    let zombies = mobs(&p, Kind::Zombie);
    assert!(!zombies.is_empty(), "nothing spawned");
    for zombie in zombies {
        assert!(zombie.equipment[0].is_some(), "no weapon in hand");
        assert_eq!(zombie.drop_chance[0], 0.0, "drop chance of the weapon");
    }
    finish(p, dir);
}

/// A dying mob still counts among the neighbours of a spawner, until it is removed. Before: the
/// spawner of a farm refilled its room up to a second too early.
#[test]
fn a_spawner_counts_dying_mobs_as_neighbours() {
    let (mut p, dir) = open("m16-dying");
    let at = [20, -60, 0];
    cmd(&mut p, "summon minecraft:zombie 21.5 -60 0.5 {NoAI:1b}");
    let id = mobs(&p, Kind::Zombie)[0].id;
    p.s.mobs.get_mut(id).expect("zombie").health = 0.0;
    spawner(&mut p, at, "MaxNearbyEntities:1s,SpawnData:{entity:{id:\"minecraft:zombie\"},custom_spawn_rules:{}}");
    spawn_now(&mut p, at);
    assert_eq!(mobs(&p, Kind::Zombie).len(), 1, "a zombie spawned next to the dying one");
    assert!(delay(&p, at) >= 200, "a new delay is drawn");
    finish(p, dir);
}

const RIDDEN_SPIDER: &str = "{entity:{id:\"minecraft:spider\",Passengers:[{id:\"minecraft:skeleton\",\
     Passengers:[{id:\"minecraft:chicken\"}]}]},custom_spawn_rules:{}}";

/// Every spider of the world carries a skeleton which carries a chicken.
fn assert_ridden(p: &Probe, by: &str) {
    let spiders = mobs(p, Kind::Spider);
    assert!(!spiders.is_empty(), "no spider from the {by}");
    for spider in spiders {
        let carried = |m: &Mob| m.mount.passengers.first().and_then(|r| p.s.mob_ref(r.id()));
        let skeleton = carried(spider).expect("a rider on the spider");
        assert_eq!((skeleton.kind, skeleton.mount.vehicle), (Kind::Skeleton, Some(spider.id)));
        let chicken = carried(skeleton).expect("a rider on the skeleton");
        assert_eq!((chicken.kind, chicken.mount.vehicle), (Kind::Chicken, Some(skeleton.id)));
    }
}

/// Both spawners place the riders of their spawn data on the mob they spawn. Before: it came alone.
#[test]
fn spawners_place_the_riders_of_their_spawn_data() {
    let (mut p, dir) = open("m16-riders");
    cmd(&mut p, "gamerule spawn_mobs true"); // a trial spawner obeys it
    let at = [20, -60, 0];
    spawner(&mut p, at, &format!("SpawnData:{RIDDEN_SPIDER}"));
    for _ in 0..20 {
        spawn_now(&mut p, at);
        if !mobs(&p, Kind::Spider).is_empty() {
            break;
        }
    }
    assert_ridden(&p, "monster spawner");
    cmd(&mut p, "kill @e[type=!player]");
    game_ticks(&mut p, 25);
    assert_eq!(mobs(&p, Kind::Spider).len(), 0, "setup: spiders gone");
    cmd(&mut p, "setblock 20 -60 0 minecraft:air");
    let config = format!(
        "normal_config:{{spawn_range:1,total_mobs:1f,simultaneous_mobs:1f,ticks_between_spawn:1,\
         spawn_potentials:[{{weight:1,data:{RIDDEN_SPIDER}}}]}}"
    );
    cmd(&mut p, &format!("setblock 6 -60 0 minecraft:trial_spawner[trial_spawner_state=active]{{{config}}}"));
    for _ in 0..200 {
        game_ticks(&mut p, 1);
        if !mobs(&p, Kind::Spider).is_empty() {
            break;
        }
    }
    assert_ridden(&p, "trial spawner");
    finish(p, dir);
}

/// An entity of the world already has the UUID the spawn data gives: the spawner draws a new delay
/// and stops there. Before: several mobs with the same UUID.
#[test]
fn a_spawner_stops_at_a_uuid_already_there() {
    let (mut p, dir) = open("m16-uuid");
    let at = [20, -60, 0];
    let entity = "{id:\"minecraft:zombie\",UUID:[I;1,2,3,4]}";
    spawner(&mut p, at, &format!("SpawnCount:4s,SpawnData:{{entity:{entity},custom_spawn_rules:{{}}}}"));
    for _ in 0..3 {
        spawn_now(&mut p, at);
        assert_eq!(mobs(&p, Kind::Zombie).len(), 1, "one zombie per UUID");
        assert!(delay(&p, at) >= 200, "a new delay is drawn");
    }
    finish(p, dir);
}

/// Land animals spawn at any distance from the player: one 200 blocks above the ground still sees
/// some born below, and no monster. Before: only the pillager could.
#[test]
fn animals_spawn_far_below_the_player() {
    let (mut p, dir) = open("m16-far-animals");
    cmd(&mut p, "gamerule spawn_mobs true");
    p.s.mobs.list.iter_mut().for_each(|m| m.removed = true);
    p.s.pos = [60.5, 140.0, 0.5];
    let born = |p: &Probe, of: fn(Category) -> bool| {
        p.s.mobs.list.iter().filter(|m| !m.removed && of(m.kind.info().category)).count()
    };
    p.s.time = 400;
    for _ in 0..200 {
        p.s.natural_spawn_tick();
        if born(&p, |c| c == Category::Creature) > 0 {
            break;
        }
    }
    assert!(born(&p, |c| c == Category::Creature) > 0, "no animal");
    assert_eq!(born(&p, |c| c == Category::Monster), 0, "a monster 200 blocks away");
    finish(p, dir);
}
