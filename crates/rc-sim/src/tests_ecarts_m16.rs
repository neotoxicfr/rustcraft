//! Spawners reading all their data, animals spawning far below a player, riders and vehicles of
//! every kind of entity. Fresh flat world, grass top at −60 (26.3 version data mandatory).

use rc_proto::nbt::Nbt;
use rc_packets::play::SoundRef;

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

// ---------- Riders and vehicles of every kind ----------

/// Identifiers of the entities of type `ty` that are neither mobs nor players.
fn others(p: &Probe, ty: &str) -> Vec<i32> {
    use crate::blocks::entities::EntKind;
    let ty = format!("minecraft:{ty}");
    let named = |n: &Nbt| n.get("id").and_then(Nbt::as_str) == Some(ty.as_str());
    let kept = p.s.entities.values().flatten().filter(|(_, n)| named(n)).map(|(id, _)| *id);
    let carts = p.s.carts.list.iter().flatten().filter(|c| !c.removed && c.kind.name() == ty).map(|c| c.id);
    let sims =
        p.s.bs
            .entities
            .list
            .iter()
            .filter(|e| !e.removed && ty == "minecraft:tnt" && matches!(e.kind, EntKind::Tnt(_)));
    let items = p.s.life.drops.iter().filter(|d| !d.is_removed() && ty == "minecraft:item").map(|d| d.id);
    let fangs = p.s.mobs.ill.fangs.iter().filter(|f| !f.removed && ty == "minecraft:evoker_fangs").map(|f| f.id);
    let crystals = &p.s.mobs.end.crystals;
    let crystals = crystals.iter().filter(|c| !c.removed && ty == "minecraft:end_crystal").map(|c| c.id);
    let ominous = p.s.mobs.spawners.blocks.items.iter();
    let ominous = ominous.filter(|o| !o.removed && ty == "minecraft:ominous_item_spawner").map(|o| o.id);
    let mut ids: Vec<i32> =
        kept.chain(carts).chain(sims.map(|e| e.id)).chain(items).chain(fangs).chain(crystals).chain(ominous).collect();
    ids.sort_unstable();
    ids
}

fn only(p: &Probe, ty: &str) -> i32 {
    let ids = others(p, ty);
    assert_eq!(ids.len(), 1, "entities of type {ty}");
    ids[0]
}

fn riders(p: &Probe, vehicle: i32) -> Vec<i32> {
    p.s.riders_of(vehicle).iter().map(|r| r.id()).collect()
}

fn refused(p: &mut Probe, c: &str) {
    let src = p.s.server_source();
    assert!(!p.s.perform(src, c).0, "command accepted: {c}");
}

fn assert_at(got: Option<[f64; 3]>, want: [f64; 3], what: &str) {
    let got = got.unwrap_or_else(|| panic!("{what}: gone"));
    let off = (0..3).map(|k| (got[k] - want[k]).abs()).fold(0.0, f64::max);
    assert!(off < 1.0e-6, "{what}: {got:?} instead of {want:?}");
}

/// The loaded chunks count as sent to the client: it is told of their entities.
fn chunks_shown(p: &mut Probe) {
    let loaded: Vec<(i32, i32)> = p.s.chunks.keys().copied().collect();
    p.s.sent.extend(loaded);
}

/// Height of the seat of a pig, and how far above its feet an adult zombie is held by its own.
const PIG_SEAT: f64 = 0.86875;
const ZOMBIE_HELD: f64 = 0.7;

/// The last passenger list told for `vehicle` among `events`.
fn told_riders(events: &[rc_client::Event], vehicle: i32) -> Option<Vec<i32>> {
    events.iter().rev().find_map(|e| match e {
        rc_client::Event::Entity(rc_client::EntityEvent::Passengers { vehicle: v, passengers }) if *v == vehicle => {
            Some(passengers.to_vec())
        }
        _ => None,
    })
}

/// A text display summoned as the passenger of a pig (a name tag of many maps) is in the world, sits
/// on the pig and follows it; the clients are told so. Before: it stayed in the pig's compound, seen
/// by nobody.
#[test]
fn a_text_display_rides_the_mob_it_is_summoned_on() {
    let (mut p, dir) = open("m16-display-on-pig");
    chunks_shown(&mut p);
    let _ = p.take_events();
    cmd(
        &mut p,
        "summon minecraft:pig 10.5 -60 0.5 {NoAI:1b,Passengers:[{id:\"minecraft:text_display\",text:\"tag\"}]}",
    );
    game_ticks(&mut p, 2);
    let (pig, display) = (mobs(&p, Kind::Pig)[0].id, only(&p, "text_display"));
    assert_eq!(riders(&p, pig), [display]);
    assert_eq!(told_riders(&p.take_events(), pig), Some(vec![display]), "told to the client");
    let top = PIG_SEAT;
    assert_at(p.s.other_pos(display), [10.5, -60.0 + top, 0.5], "on the pig");
    cmd(&mut p, "tp @e[type=pig] 13.5 -60 2.5");
    game_ticks(&mut p, 1);
    assert_at(p.s.other_pos(display), [13.5, -60.0 + top, 2.5], "followed the pig");
    // The pig gone, the display stays where it sat.
    p.s.mobs.get_mut(pig).expect("pig").removed = true;
    game_ticks(&mut p, 2);
    assert_at(p.s.other_pos(display), [13.5, -60.0 + top, 2.5], "after the pig");
    assert_eq!(p.s.rides.vehicle_of(display), None);
    finish(p, dir);
}

/// `/ride` puts any entity on any other, `execute on` follows the pair, `/ride … dismount` undoes
/// it. Before: everything but a mob or a player on a mob or a minecart failed.
#[test]
fn ride_mounts_a_display_on_a_mob() {
    let (mut p, dir) = open("m16-ride-command");
    chunks_shown(&mut p);
    cmd(&mut p, "summon minecraft:pig 10.5 -60 0.5 {NoAI:1b}");
    cmd(&mut p, "summon minecraft:block_display 12.5 -60 0.5");
    cmd(&mut p, "summon minecraft:marker 12.5 -60 0.5");
    let (pig, display) = (mobs(&p, Kind::Pig)[0].id, only(&p, "block_display"));
    let one = |ty: &str| format!("@e[type=minecraft:{ty},limit=1]");
    let mount = format!("ride {} mount {}", one("block_display"), one("pig"));
    cmd(&mut p, &mount);
    assert_eq!(riders(&p, pig), [display]);
    refused(&mut p, &mount);
    refused(&mut p, &format!("ride {} mount {}", one("pig"), one("block_display"))); // a loop
    refused(&mut p, &format!("ride {} mount {}", one("pig"), one("marker")));
    cmd(&mut p, &format!("execute as {} on vehicle run tag @s add below", one("block_display")));
    cmd(&mut p, &format!("execute as {} on passengers run tag @s add above", one("pig")));
    cmd(&mut p, "execute if entity @e[type=pig,tag=below]");
    cmd(&mut p, "execute if entity @e[type=block_display,tag=above]");
    game_ticks(&mut p, 2);
    assert_eq!(told_riders(&p.take_events(), pig), Some(vec![display]), "told to the client");
    cmd(&mut p, &format!("ride {} dismount", one("block_display")));
    game_ticks(&mut p, 2);
    assert!(riders(&p, pig).is_empty());
    assert_eq!(told_riders(&p.take_events(), pig), Some(vec![]), "told to the client");
    refused(&mut p, &format!("ride {} dismount", one("block_display")));
    finish(p, dir);
}

/// A zombie summoned on an armor stand sits on it, ticked by it, and is set down on it when it gets
/// off. Before: the zombie was dropped from the stand's compound.
#[test]
fn a_zombie_rides_an_armor_stand() {
    let (mut p, dir) = open("m16-zombie-on-stand");
    cmd(
        &mut p,
        "summon minecraft:armor_stand 10.5 -60 0.5 \
         {Passengers:[{id:\"minecraft:zombie\",IsBaby:0b,PersistenceRequired:1b}]}",
    );
    game_ticks(&mut p, 20);
    let (stand, zombie) = (only(&p, "armor_stand"), mobs(&p, Kind::Zombie)[0].id);
    assert_eq!(riders(&p, stand), [zombie]);
    let m = p.s.mob_ref(zombie).expect("zombie");
    let top = f64::from(1.975f32);
    let sat = [10.5, -60.0 + top - ZOMBIE_HELD, 0.5];
    assert_at(Some(m.pos()), sat, "zombie seated");
    assert!(m.tick_count >= 18, "ticked by its vehicle: {}", m.tick_count);
    cmd(&mut p, "ride @e[type=zombie,limit=1] dismount");
    assert_at(p.s.mob_ref(zombie).map(|m| m.pos()), [10.5, -60.0 + top, 0.5], "zombie set down");
    finish(p, dir);
}

/// Primed TNT, an item and a minecart ride too: each keeps its own tick on its seat.
#[test]
fn tnt_items_and_minecarts_ride() {
    let (mut p, dir) = open("m16-tnt-item-cart");
    cmd(&mut p, "summon minecraft:pig 10.5 -60 0.5 {NoAI:1b,Passengers:[{id:\"minecraft:tnt\",fuse:100s}]}");
    cmd(
        &mut p,
        "summon minecraft:armor_stand 12.5 -60 0.5 {Passengers:[{id:\"minecraft:item\",Item:{id:\"minecraft:stone\"}}]}",
    );
    cmd(&mut p, "summon minecraft:minecart 14.5 -60 0.5 {Passengers:[{id:\"minecraft:chest_minecart\"}]}");
    game_ticks(&mut p, 10);
    let pig = mobs(&p, Kind::Pig)[0].id;
    let top = PIG_SEAT;
    let (tnt, item, chest) = (only(&p, "tnt"), only(&p, "item"), only(&p, "chest_minecart"));
    assert_eq!(riders(&p, pig), [tnt]);
    assert_eq!(riders(&p, only(&p, "armor_stand")), [item]);
    assert_eq!(riders(&p, only(&p, "minecart")), [chest]);
    let fuse = p.s.bs.entities.list.iter().find(|e| e.id == tnt).map(|e| e.kind);
    assert!(matches!(fuse, Some(crate::blocks::entities::EntKind::Tnt(90))), "fuse: {fuse:?}");
    assert_at(p.s.other_pos(tnt), [10.5, -60.0 + top, 0.5], "primed TNT");
    assert_at(p.s.other_pos(item), [12.5, -60.0 + f64::from(1.975f32), 0.5], "item");
    let below = p.s.other_pos(only(&p, "minecart")).expect("minecart");
    assert_at(p.s.other_pos(chest), [below[0], below[1] + 0.1875, below[2]], "minecart on a minecart");
    finish(p, dir);
}

/// Riders of every kind are saved in their vehicle alone and sit on it again once the world is
/// reopened. Before: those a vehicle was read with stayed out of the world for good.
#[test]
fn riders_of_every_kind_come_back_with_their_vehicle() {
    let (mut p, dir) = open("m16-riders-saved");
    let displays = "{id:\"minecraft:block_display\",Passengers:[{id:\"minecraft:item_display\"}]}";
    cmd(
        &mut p,
        &format!("summon minecraft:pig 10.5 -60 0.5 {{NoAI:1b,PersistenceRequired:1b,Passengers:[{displays}]}}"),
    );
    cmd(
        &mut p,
        "summon minecraft:armor_stand 12.5 -60 0.5 {Passengers:[{id:\"minecraft:zombie\",PersistenceRequired:1b}]}",
    );
    cmd(&mut p, "summon minecraft:text_display 14.5 -60 0.5 {text:\"a\",Passengers:[{id:\"minecraft:interaction\"}]}");
    cmd(&mut p, "summon minecraft:evoker_fangs 16.5 -60 0.5 {Warmup:400,Passengers:[{id:\"minecraft:end_crystal\"}]}");
    game_ticks(&mut p, 2);
    for _ in 0..2 {
        p.s.save(true);
        let data = p.s.data.clone();
        drop(p);
        p = crate::tests_g3f13::reopen(&dir, data);
        game_ticks(&mut p, 2);
        let pig = mobs(&p, Kind::Pig)[0].id;
        let (block, item) = (only(&p, "block_display"), only(&p, "item_display"));
        assert_eq!((riders(&p, pig), riders(&p, block)), (vec![block], vec![item]));
        assert_eq!(mobs(&p, Kind::Zombie).len(), 1, "zombies");
        assert_eq!(riders(&p, only(&p, "armor_stand")), [mobs(&p, Kind::Zombie)[0].id]);
        assert_eq!(riders(&p, only(&p, "text_display")), [only(&p, "interaction")]);
        assert_eq!(riders(&p, only(&p, "evoker_fangs")), [only(&p, "end_crystal")]);
    }
    finish(p, dir);
}

/// `/tp` of a passenger takes it off its vehicle, whatever they are. Before: it was put back on its
/// seat at the next tick.
#[test]
fn a_teleported_passenger_gets_off() {
    let (mut p, dir) = open("m16-tp-passenger");
    cmd(&mut p, "summon minecraft:pig 10.5 -60 0.5 {NoAI:1b,Passengers:[{id:\"minecraft:chicken\",NoAI:1b}]}");
    cmd(&mut p, "summon minecraft:armor_stand 14.5 -60 0.5 {Passengers:[{id:\"minecraft:item_display\"}]}");
    game_ticks(&mut p, 1);
    cmd(&mut p, "tp @e[type=chicken] 20.5 -60 0.5");
    cmd(&mut p, "tp @e[type=item_display] 22.5 -60 0.5");
    game_ticks(&mut p, 2);
    assert_at(Some(mobs(&p, Kind::Chicken)[0].pos()), [20.5, -60.0, 0.5], "chicken");
    assert_at(p.s.other_pos(only(&p, "item_display")), [22.5, -60.0, 0.5], "display");
    finish(p, dir);
}

/// A player rides any entity by command, sneaking takes it off, and it leaves and enters the world
/// with what it sits on, like on a mount.
#[test]
fn a_player_rides_a_display() {
    let (mut p, dir) = open("m16-player-on-display");
    cmd(&mut p, "summon minecraft:interaction 10.5 -60 0.5 {height:2f,Passengers:[{id:\"minecraft:item_display\"}]}");
    cmd(&mut p, "ride @p mount @e[type=interaction,limit=1]");
    p.s.teleport = None; // confirmed by the client
    game_ticks(&mut p, 1);
    let (seat, me) = (only(&p, "interaction"), p.s.player_id);
    assert_eq!(riders(&p, seat), [me, only(&p, "item_display")], "a player goes in front");
    assert_at(Some(p.s.pos), [10.5, -58.6, 0.5], "player seated");
    p.s.mount_unload_with_player(); // the world closes
    p.s.save(true);
    let data = p.s.data.clone();
    drop(p);
    let mut p = crate::tests_g3f13::reopen(&dir, data);
    assert!(others(&p, "interaction").is_empty(), "it left the world with the player");
    p.s.load_root_vehicle(); // the player joins
    game_ticks(&mut p, 2);
    let (seat, me) = (only(&p, "interaction"), p.s.player_id);
    assert_eq!(riders(&p, seat), [me, only(&p, "item_display")], "seated again");
    p.s.teleport = None;
    p.s.sneaking = true;
    game_ticks(&mut p, 1);
    assert_eq!(riders(&p, seat), [only(&p, "item_display")], "got off");
    assert_at(Some(p.s.pos), [10.5, -58.0, 0.5], "on top of it");
    finish(p, dir);
}

/// The fall of a vehicle is taken by what rides it: a mannequin on a minecart is hurt by six blocks
/// like the villager next to it, an armor stand is not.
#[test]
fn riders_take_the_fall_of_their_vehicle() {
    let (mut p, dir) = open("m16-rider-fall");
    cmd(&mut p, "summon minecraft:minecart 10.5 -54 0.5 {Passengers:[{id:\"minecraft:mannequin\"}]}");
    cmd(&mut p, "summon minecraft:minecart 14.5 -54 0.5 {Passengers:[{id:\"minecraft:villager\",NoAI:1b}]}");
    game_ticks(&mut p, 40);
    let villager = mobs(&p, Kind::Villager)[0];
    let taken = villager.max_health() - villager.health;
    assert!(taken > 0.0, "setup: the villager is hurt");
    let id = only(&p, "mannequin");
    assert_eq!(p.s.rides.vehicle_of(id), others(&p, "minecart").first().copied(), "still seated");
    let health = p.s.deco_nbt(id).and_then(|n| nbtio::float(n, "Health")).expect("health");
    assert_eq!(20.0 - f64::from(health), f64::from(taken));
    finish(p, dir);
}

// ---------- Portals ----------

/// The server works in world `name`, muted.
fn swap_world(p: &mut Probe, name: &str) {
    p.s.muted = true;
    p.s.enter_world(name);
}

/// Riders and vehicles of every kind go through a portal together, whatever carries them: a pig
/// with a display that itself carries a chicken, an item with a display on it, primed TNT with a
/// chicken. Before: whatever was neither a mob nor a minecart and carried something stayed there.
#[test]
fn riders_of_every_kind_go_through_a_portal_with_their_vehicle() {
    let (mut p, dir) = open("m16-portal");
    let chicken = "{id:\"minecraft:chicken\",NoAI:1b}";
    let display = format!("{{id:\"minecraft:text_display\",text:\"a\",Passengers:[{chicken}]}}");
    let summons = [
        format!("pig {{}} {{NoGravity:1b,NoAI:1b,Passengers:[{display}]}}"),
        "item {} {NoGravity:1b,Item:{id:\"minecraft:stone\"},Passengers:[{id:\"minecraft:item_display\"}]}".to_owned(),
        format!("tnt {{}} {{NoGravity:1b,fuse:200,Passengers:[{chicken}]}}"),
    ];
    for (i, text) in summons.iter().enumerate() {
        let z = 3 * i;
        cmd(&mut p, &format!("setblock 20 -60 {z} minecraft:end_portal"));
        let at = format!("20.5 -59.8 {z}.5");
        cmd(&mut p, &format!("summon minecraft:{}", text.replacen("{}", &at, 1)));
    }
    let left = |p: &Probe| {
        let others: usize = ["text_display", "item_display", "item", "tnt"].iter().map(|ty| others(p, ty).len()).sum();
        others + mobs(p, Kind::Pig).len() + mobs(p, Kind::Chicken).len()
    };
    assert_eq!(left(&p), 7, "setup: all there");
    game_ticks(&mut p, 2);
    assert_eq!(left(&p), 0, "nothing left behind");
    let here = p.s.dim.name.clone();
    swap_world(&mut p, crate::dims::END);
    let (pig, text) = (mobs(&p, Kind::Pig)[0].id, only(&p, "text_display"));
    assert_eq!(riders(&p, pig), [text], "display on the pig");
    let ridden = |ty: &str| riders(&p, only(&p, ty));
    assert_eq!(ridden("item"), [only(&p, "item_display")], "display on the item");
    let mut carried = [ridden("text_display"), ridden("tnt")].concat();
    let mut chickens: Vec<i32> = mobs(&p, Kind::Chicken).iter().map(|m| m.id).collect();
    carried.sort_unstable();
    chickens.sort_unstable();
    assert_eq!((carried.len(), &carried), (2, &chickens), "a chicken on the display, one on the TNT");
    assert!(chickens.iter().all(|&c| p.s.mob_ref(c).is_some_and(|m| m.mount.vehicle.is_some())), "seated");
    swap_world(&mut p, &here);
    finish(p, dir);
}

// ---------- Trial spawners and entities that are not mobs ----------

/// A trial spawner goes on following the primed TNT and the falling blocks it placed: one at a time
/// when its settings say so, the next one once the first is gone. Before: they had no UUID, so they
/// were forgotten at once and it placed one after another.
#[test]
fn a_trial_spawner_follows_the_tnt_and_the_falling_blocks_it_places() {
    for (tag, entity, life) in [
        ("tnt", "{id:\"minecraft:tnt\",fuse:100s}", 100),
        ("sand", "{id:\"minecraft:falling_block\",BlockState:{Name:\"minecraft:sand\"},NoGravity:1b,Time:480}", 120),
    ] {
        let (mut p, dir) = open(&format!("m16-trial-{tag}"));
        cmd(&mut p, "gamerule spawn_mobs true");
        cmd(&mut p, "gamerule tnt_explodes false");
        let config = format!(
            "normal_config:{{spawn_range:1,total_mobs:6f,simultaneous_mobs:1f,ticks_between_spawn:2,\
             spawn_potentials:[{{weight:1,data:{{entity:{entity}}}}}]}}"
        );
        cmd(&mut p, &format!("setblock 6 -60 0 minecraft:trial_spawner[trial_spawner_state=active]{{{config}}}"));
        let there = |p: &Probe| p.s.bs.entities.list.iter().filter(|e| !e.removed).map(|e| e.id).collect::<Vec<_>>();
        let mut waited = 0;
        while there(&p).is_empty() {
            game_ticks(&mut p, 1);
            waited += 1;
            assert!(waited < 400, "{tag}: nothing placed");
        }
        let first = there(&p);
        game_ticks(&mut p, life / 2);
        assert_eq!(there(&p), first, "{tag}: the only one while it lasts");
        game_ticks(&mut p, life);
        let second = there(&p);
        assert_eq!(second.len(), 1, "{tag}: the next one");
        assert_ne!(second, first, "{tag}: another one");
        finish(p, dir);
    }
}

// ---------- Which way a mob faces when it appears ----------

/// Yaw, head and body of the only mob of `kind`.
fn facing(p: &Probe, kind: Kind) -> [f32; 3] {
    let list = mobs(p, kind);
    assert_eq!(list.len(), 1, "one {kind:?}");
    [list[0].yaw, list[0].head_yaw, list[0].body_yaw]
}

/// A summoned mob faces exactly south when nothing turns it, head and body as well, and as its
/// `Rotation` says otherwise; the neck of a goat only lets its head follow by 15 degrees. Before: a
/// few degrees off, drawn at random.
#[test]
fn a_summoned_mob_faces_south_exactly() {
    let (mut p, dir) = open("m16-summon-facing");
    cmd(&mut p, "summon minecraft:pig 10.5 -60 0.5");
    assert_eq!(facing(&p, Kind::Pig), [0.0; 3], "without data");
    cmd(&mut p, "summon minecraft:cow 12.5 -60 0.5 {NoAI:1b}");
    assert_eq!(facing(&p, Kind::Cow), [0.0; 3], "without a rotation");
    cmd(&mut p, "summon minecraft:sheep 14.5 -60 0.5 {Rotation:[90f,10f]}");
    assert_eq!(facing(&p, Kind::Sheep), [90.0; 3], "as its rotation");
    cmd(&mut p, "summon minecraft:goat 16.5 -60 0.5 {Rotation:[90f,0f]}");
    assert_eq!(facing(&p, Kind::Goat), [90.0, 15.0, 90.0], "goat");
    finish(p, dir);
}

/// The mobs of a natural group look a random way, their head another one, anywhere on the circle
/// (up to 26.3: to the south but for a few degrees), and their body stays to the south until they walk or
/// look at something. Before: all turned at once.
#[test]
fn a_naturally_spawned_mob_keeps_its_body_to_the_south() {
    let (mut p, dir) = open("m16-natural-facing");
    cmd(&mut p, "gamerule spawn_mobs true");
    p.s.mobs.list.iter_mut().for_each(|m| m.removed = true);
    p.s.pos = [60.5, 140.0, 0.5];
    p.s.time = 400;
    for _ in 0..400 {
        p.s.natural_spawn_tick();
    }
    let born: Vec<&Mob> = p.s.mobs.list.iter().filter(|m| !m.removed).collect();
    assert!(born.len() >= 3, "setup: {} animals", born.len());
    for m in &born {
        assert!((0.0..360.0).contains(&m.head_yaw), "head of {:?}: {}", m.kind, m.head_yaw);
        // A slime that took another size than the smallest turned as a whole to its head.
        let body = if m.kind == Kind::Slime && m.cube.size != 1 { m.head_yaw } else { 0.0 };
        assert_eq!(m.body_yaw, body, "body of {:?}", m.kind);
    }
    assert!(born.iter().any(|m| m.head_yaw > 10.0), "every head to the south");
    assert!(born.iter().any(|m| m.head_yaw != 0.0), "heads a few degrees off");
    assert!(born.iter().any(|m| m.yaw > std::f32::consts::TAU), "yaws of any value");
    finish(p, dir);
}

/// The animals placed with a new chunk are read back from it once it goes live: head and body
/// follow their yaw, unlike those born later.
#[test]
fn the_animals_of_a_new_chunk_face_their_yaw() {
    let (mut p, dir) = open("m16-chunk-facing");
    // A flat world places none; the rule itself is the same for every generator.
    p.s.generator.as_mut().expect("the flat world's generator").mob_gen = true;
    cmd(&mut p, "gamerule spawn_mobs true");
    let mut chunks = (-2..=9).flat_map(|x| (-2..=2).map(move |z| (x, z)));
    let born = |p: &Probe| -> Vec<[f32; 3]> {
        p.s.mobs.list.iter().filter(|m| !m.removed).map(|m| [m.yaw, m.head_yaw, m.body_yaw]).collect()
    };
    p.s.mobs.list.iter_mut().for_each(|m| m.removed = true);
    while born(&p).len() < 3 {
        p.s.spawn_original_mobs(chunks.next().expect("animals in sixty chunks"));
    }
    for [yaw, head, body] in born(&p) {
        assert_eq!([head, body], [yaw; 2]);
    }
    finish(p, dir);
}

/// What a spawner places looks a random way with its head and body as its data says, exactly south
/// without a rotation; a mob from an egg faces its yaw all over. Before: spawners turned both.
#[test]
fn a_spawner_leaves_the_head_of_its_mobs_as_read() {
    let (mut p, dir) = open("m16-spawner-facing");
    let at = [20, -60, 0];
    for (entity, turned) in [("", 0.0), (",Health:5f", 0.0), (",Rotation:[90f,20f]", 90.0)] {
        let data = format!("SpawnData:{{entity:{{id:\"minecraft:zombie\"{entity}}},custom_spawn_rules:{{}}}}");
        spawner(&mut p, at, &data);
        spawn_now(&mut p, at);
        let zombies = mobs(&p, Kind::Zombie);
        assert!(!zombies.is_empty(), "nothing spawned");
        for m in &zombies {
            assert_eq!((m.head_yaw, m.body_yaw, m.pitch), (turned, turned, 0.0), "with {entity:?}");
        }
        assert!(zombies.iter().any(|m| m.yaw != turned), "a yaw of its own");
        p.s.mobs.list.iter_mut().for_each(|m| m.removed = true);
        cmd(&mut p, "setblock 20 -60 0 minecraft:air");
    }
    let egg = crate::player::Stack { id: "minecraft:pig_spawn_egg".into(), count: 1, components: None };
    p.s.spawn_mob_from_stack(Kind::Pig, [10.5, -60.0, 0.5], &egg);
    let [yaw, head, body] = facing(&p, Kind::Pig);
    assert_eq!([head, body], [yaw; 2], "from an egg");
    finish(p, dir);
}

// ---------- Who is shown the clouds, primed TNT, falling blocks… ----------

use crate::lan::tests_ecarts_m09::{Told, add_guest, guest_told, host_told, open as open_lan, step};
use rc_client::{EntityEvent, Event};
use rc_packets::entity::Meta;

/// Summons `text` at a server command: its id.
fn summoned(p: &mut Probe, text: &str) -> i32 {
    cmd(p, &format!("summon minecraft:{text}"));
    let block = ["tnt", "falling_block"].iter().any(|kind| text.starts_with(kind));
    if block { p.s.bs.entities.list.last().expect("block entity").id } else { p.s.next_entity }
}

fn added(told: &[Told]) -> Vec<i32> {
    told.iter().filter_map(|t| if let Told::Added(id, _) = t { Some(*id) } else { None }).collect()
}

/// Lingering cloud, primed TNT and falling block of the tests, five blocks from the player.
const LOOSE: [&str; 3] = [
    "area_effect_cloud 5.5 -60 0.5 {Duration:2000,Radius:1f}",
    "tnt 5.5 -60 2.5 {fuse:2000}",
    "falling_block 5.5 -50 4.5 {NoGravity:1b,Time:1,BlockState:{Name:\"minecraft:sand\"}}",
];

/// A guest that joins is shown the cloud, the primed TNT and the falling block already there, and
/// the host nothing more. Before: told once to the players of the moment, so never to that guest.
#[test]
fn a_guest_who_joins_is_shown_the_clouds_and_the_tnt_already_there() {
    let (mut p, _dir) = open_lan("m16-join");
    let loose = LOOSE.map(|text| summoned(&mut p, text));
    step(&mut p, 2);
    assert_eq!(added(&host_told(&p)), loose, "the host sees them");
    let g = add_guest(&mut p, "Guest", [1.5, -60.0, 1.5]);
    step(&mut p, 2);
    let mut told = added(&guest_told(&p, &g));
    told.retain(|id| loose.contains(id));
    told.sort_unstable();
    assert_eq!(told, loose, "once each");
    assert_eq!(host_told(&p).iter().filter(|t| matches!(t, Told::Added(id, _) if loose.contains(id))).count(), 0);
}

/// The player dies next to a cloud, a primed TNT and a falling block: its client forgets them with
/// the body, and is given them back at the respawn. Before: gone from its screen until they ended,
/// the TNT then exploding out of nowhere.
#[test]
fn a_respawned_player_is_shown_the_clouds_and_the_tnt_again() {
    let (mut p, _dir) = open_lan("m16-respawn");
    let g = add_guest(&mut p, "Guest", [1.5, -60.0, 1.5]);
    let loose = LOOSE.map(|text| summoned(&mut p, text));
    step(&mut p, 2);
    let _ = (host_told(&p), guest_told(&p, &g));
    assert!(p.s.hurt("minecraft:generic_kill", 1000.0) && p.s.life.vit.dead, "the host died");
    step(&mut p, 25);
    let told = host_told(&p);
    assert!(loose.iter().all(|id| told.contains(&Told::Removed(*id))), "{told:?}");
    p.s.perform_respawn();
    p.s.loaded = true;
    let _ = host_told(&p);
    let sight = (-2..=2).flat_map(|x| (-2..=2).map(move |z| (x, z)));
    p.s.sent.extend(sight);
    step(&mut p, 2);
    let mut told = added(&host_told(&p));
    told.retain(|id| loose.contains(id));
    told.sort_unstable();
    assert_eq!(told, loose, "once each");
    let of_loose = |t: &Told| matches!(t, Told::Added(id, _) | Told::Removed(id) if loose.contains(id));
    assert!(!guest_told(&p, &g).iter().any(of_loose), "nothing changed for the guest");
}

/// Primed TNT is shown up to 160 blocks away, a cloud as well, lightning up to 256. Before: at any
/// distance.
#[test]
fn far_tnt_and_clouds_are_not_shown() {
    let (mut p, _dir) = open_lan("m16-far");
    p.s.view = 20;
    let row: Vec<(i32, i32)> = (3..=17).map(|x| (x, 0)).collect();
    p.s.load_now(&row);
    p.s.sent.extend(row);
    let shown = |p: &mut Probe, text: &str| {
        let id = summoned(p, text);
        step(p, 1);
        added(&host_told(p)).contains(&id)
    };
    assert!(shown(&mut p, "tnt 158.5 -60 0.5 {fuse:2000}"), "TNT at 158 blocks");
    assert!(!shown(&mut p, "tnt 163.5 -60 0.5 {fuse:2000}"), "TNT at 163 blocks");
    assert!(shown(&mut p, "area_effect_cloud 158.5 -60 0.5 {Duration:2000}"), "cloud at 158 blocks");
    assert!(!shown(&mut p, "area_effect_cloud 163.5 -60 0.5 {Duration:2000}"), "cloud at 163 blocks");
    assert!(shown(&mut p, "lightning_bolt 250.5 -60 0.5"), "lightning at 250 blocks");
    assert!(!shown(&mut p, "lightning_bolt 260.5 -60 0.5"), "lightning at 260 blocks");
}

/// The fuse of a primed TNT is sent on every tick it burns, with its place: whole once it has hit
/// the ground. Before: its place every 10 ticks as a step, its fuse never again.
#[test]
fn primed_tnt_sends_its_fuse_and_its_place_every_tick() {
    let (mut p, _dir) = open_lan("m16-fuse");
    let tnt = summoned(&mut p, "tnt 5.3 -60 0.3 {fuse:60}");
    step(&mut p, 3);
    let _ = p.take_events();
    step(&mut p, 5);
    let (mut fuses, mut places) = (Vec::new(), Vec::new());
    for e in p.take_events() {
        match e {
            Event::Entity(EntityEvent::Data { id, values }) if id == tnt => fuses.extend(values),
            Event::Entity(EntityEvent::Sync(at)) if at.id == tnt => places.extend(at.path.steps),
            _ => {}
        }
    }
    let burnt: Vec<(u8, Meta)> = (52..57).rev().map(|fuse| (8, Meta::Int(fuse))).collect();
    assert_eq!(fuses, burnt);
    assert_eq!(places, [([5.3, -60.0, 0.3], 0); 5]);
}

// ---------- Riders where nothing ticks, players on any entity ----------

/// Identifier of the only entity of type `ty` in the world, whatever its family.
pub(crate) fn the(p: &Probe, ty: &str) -> i32 {
    let ty = format!("minecraft:{ty}");
    let found: Vec<i32> =
        p.s.all_ents().into_iter().filter(|&e| p.s.ent_type(e) == ty).map(|e| p.s.ent_id(e)).collect();
    assert_eq!(found.len(), 1, "entities of type {ty}");
    found[0]
}

fn ride(p: &mut Probe, ty: &str) {
    cmd(p, &format!("ride @p mount @e[type=minecraft:{ty},limit=1]"));
    p.s.teleport = None; // confirmed by the client
}

/// A zombie on an armor stand, on an item or on primed TNT lives only where its vehicle does: beyond
/// the simulation distance it waits, and goes on once the chunk ticks again. Before: it was ticked
/// after a vehicle that had not lived.
#[test]
fn riders_wait_with_a_vehicle_outside_the_ticking_chunks() {
    let (mut p, dir) = open("m16-frozen-riders");
    p.s.sim_dist = 2;
    let zombie = "Passengers:[{id:\"minecraft:zombie\",PersistenceRequired:1b}]";
    for (z, vehicle) in ["armor_stand|", "item|Item:{id:\"minecraft:stone\"},", "tnt|fuse:1000s,"].iter().enumerate() {
        let (ty, own) = vehicle.split_once('|').expect("type and data");
        cmd(&mut p, &format!("summon minecraft:{ty} 72.5 -60 {}.5 {{{own}{zombie}}}", 4 * z));
    }
    let ages = |p: &Probe| mobs(p, Kind::Zombie).iter().map(|m| (m.tick_count, m.pos())).collect::<Vec<_>>();
    let before = ages(&p);
    assert_eq!(before.len(), 3, "setup");
    game_ticks(&mut p, 5);
    assert_eq!(ages(&p), before, "outside the ticking chunks");
    p.s.sim_dist = 8;
    game_ticks(&mut p, 5);
    let after = ages(&p);
    assert!(after.iter().zip(&before).all(|(a, b)| a.0 >= b.0 + 4), "back in one: {after:?}");
    finish(p, dir);
}

/// A player takes a portal with what it sits on, whatever that is and however many entities lie
/// below: everything arrives, still mounted. Before: on a passenger of a pig or of a minecart it was
/// left behind alone, and an item, primed TNT, a crystal or an arrow under a player never passed.
#[test]
fn a_player_goes_through_a_portal_on_any_vehicle() {
    let stand = "Passengers:[{id:\"minecraft:armor_stand\"}]";
    let pig = "Passengers:[{id:\"minecraft:pig\",NoAI:1b}]";
    let cases = [
        ("pig", format!("NoAI:1b,{stand}"), "armor_stand"),
        ("minecart", stand.to_owned(), "armor_stand"),
        ("minecart", format!("Passengers:[{{id:\"minecraft:text_display\",{pig}}}]"), "pig"),
        ("item", "PickupDelay:32767s,Item:{id:\"minecraft:stone\"}".into(), "item"),
        ("tnt", format!("fuse:200s,{stand}"), "armor_stand"),
        ("falling_block", "BlockState:{Name:\"minecraft:sand\"},Time:1".into(), "falling_block"),
        ("end_crystal", String::new(), "end_crystal"),
        ("arrow", String::new(), "arrow"),
    ];
    for (n, (root, data, ridden)) in cases.iter().enumerate() {
        let tag = format!("{root} {n}, player on the {ridden}");
        let (mut p, dir) = open(&format!("m16-player-portal-{n}"));
        cmd(&mut p, &format!("summon minecraft:{root} 20.5 -59.8 0.5 {{NoGravity:1b,{data}}}"));
        ride(&mut p, ridden);
        cmd(&mut p, "setblock 20 -60 0 minecraft:end_portal");
        // An arrow feels the blocks it moves through.
        p.s.proj.list.iter_mut().for_each(|a| a.vel = [0.01, 0.0, 0.0]);
        game_ticks(&mut p, 3);
        assert_eq!(p.s.dim.name, crate::dims::END, "{tag}: the player followed");
        let (me, seat) = (p.s.player_id, the(&p, ridden));
        assert_eq!(p.s.player_seat_or_vehicle(), Some(seat), "{tag}: seated");
        assert!(riders(&p, seat).contains(&me), "{tag}: listed");
        assert_eq!(p.s.player_root_vehicle(), Some(the(&p, root)), "{tag}: the whole stack arrived");
        p.s.teleport = None;
        game_ticks(&mut p, 2);
        assert_eq!(p.s.player_seat_or_vehicle(), Some(seat), "{tag}: still seated");
        finish(p, dir);
    }
}

/// An End gateway moves an item within its world with the player on it, who stays seated. Before:
/// it waited for the player to get off.
#[test]
fn a_player_on_an_item_goes_through_a_gateway() {
    let (mut p, dir) = open("m16-gateway");
    cmd(&mut p, "summon minecraft:item 20.5 -59.8 0.5 {NoGravity:1b,PickupDelay:32767s,Item:{id:\"minecraft:stone\"}}");
    ride(&mut p, "item");
    let item = only(&p, "item");
    cmd(&mut p, "setblock 20 -60 0 minecraft:end_gateway{Age:300L,exit_portal:[I;40,-60,8],ExactTeleport:1b}");
    let here = p.s.dim.name.clone();
    game_ticks(&mut p, 1);
    p.s.teleport = None;
    game_ticks(&mut p, 1);
    assert_eq!((p.s.dim.name.clone(), p.s.deco.seat), (here, Some(item)), "seated in the same world");
    let at = p.s.other_pos(item).expect("item");
    assert!((at[0] - 40.5).abs() < 0.2 && (at[2] - 8.5).abs() < 0.2, "through the gateway: {at:?}");
    assert!((p.s.pos[0] - at[0]).abs() < 1.0e-6, "the player with it: {:?}", p.s.pos);
    finish(p, dir);
}

/// A player on an armor stand that rides a pig or a minecart shares their root vehicle: neither
/// pushes the other. Before: the seat was not followed down, so the minecart drifted away.
#[test]
fn a_player_never_pushes_what_carries_its_seat() {
    let (mut p, dir) = open("m16-no-push");
    let stand = "Passengers:[{id:\"minecraft:armor_stand\"}]";
    cmd(&mut p, &format!("summon minecraft:pig 10.5 -60 0.5 {{NoAI:1b,{stand}}}"));
    ride(&mut p, "armor_stand");
    let pig = mobs(&p, Kind::Pig)[0].id;
    assert!(p.s.player_same_root(p.s.mob_ref(pig).expect("pig")), "on the pig");
    assert_eq!(p.s.pushable_players().next().map(|q| q.root), Some(pig));
    cmd(&mut p, "kill @e[type=!player]");
    game_ticks(&mut p, 1);
    p.s.player_leave_any_vehicle();
    // Askew, so that a push has a direction.
    cmd(&mut p, &format!("summon minecraft:minecart 14.5 -60 0.5 {{{stand}}}"));
    cmd(&mut p, "ride @p mount @e[type=minecraft:armor_stand,limit=1,x=14.5,y=-60,z=0.5,distance=..3]");
    p.s.teleport = None;
    let cart = only(&p, "minecart");
    game_ticks(&mut p, 1);
    p.s.pos[0] += 0.1;
    p.s.player_pushes_carts();
    assert_eq!(p.s.cart_ref(cart).map(|c| [c.vel[0], c.vel[2]]), Some([0.0; 2]), "the minecart stays");
    finish(p, dir);
}

/// `/tick freeze` never freezes what carries a player: primed TNT and an item go on under one, those
/// next to them wait. Before: only mobs and minecarts did.
#[test]
fn a_vehicle_of_any_kind_that_carries_a_player_is_never_frozen() {
    let (mut p, dir) = open("m16-freeze");
    let fuse = |p: &Probe, id: i32| {
        let kind = p.s.bs.entities.list.iter().find(|e| e.id == id).map(|e| e.kind);
        let Some(crate::blocks::entities::EntKind::Tnt(fuse)) = kind else { panic!("no TNT") };
        fuse
    };
    cmd(&mut p, "summon minecraft:tnt 10.5 -60 0.5 {fuse:300s}");
    ride(&mut p, "tnt");
    let ridden = only(&p, "tnt");
    cmd(&mut p, "summon minecraft:tnt 14.5 -60 0.5 {fuse:300s}");
    let alone = others(&p, "tnt").into_iter().find(|&id| id != ridden).expect("second TNT");
    p.s.cmd.ticking.set_frozen(true);
    p.s.cmd.ticking.tick();
    let start = (fuse(&p, ridden), fuse(&p, alone));
    game_ticks(&mut p, 10);
    assert_eq!((fuse(&p, ridden), fuse(&p, alone)), (start.0 - 10, start.1));
    p.s.player_leave_any_vehicle();
    game_ticks(&mut p, 5);
    assert_eq!(fuse(&p, ridden), start.0 - 10, "frozen once left");
    finish(p, dir);
}

/// What sits on a still entity follows a change of it by `/data`. Before: a stack that did not move
/// was never seated again.
#[test]
fn a_still_rider_follows_a_change_of_its_vehicle() {
    let (mut p, dir) = open("m16-data-height");
    cmd(&mut p, "summon minecraft:interaction 10.5 -60 0.5 {height:1f,Passengers:[{id:\"minecraft:item_display\"}]}");
    game_ticks(&mut p, 2);
    let display = only(&p, "item_display");
    assert_at(p.s.other_pos(display), [10.5, -59.0, 0.5], "on top");
    cmd(&mut p, "data merge entity @e[type=interaction,limit=1] {height:3f}");
    game_ticks(&mut p, 1);
    assert_at(p.s.other_pos(display), [10.5, -57.0, 0.5], "a taller vehicle");
    cmd(&mut p, "data modify entity @e[type=item_display,limit=1] Pos set value [12.0d,-60.0d,0.5d]");
    game_ticks(&mut p, 1);
    assert_at(p.s.other_pos(display), [10.5, -57.0, 0.5], "moved away: back on its seat");
    finish(p, dir);
}

/// A mob gets off a vehicle that stands in a portal block, or that is gone, where it is, not on top
/// of the vehicle; walled in there, in the nearest free room. Before: on top of it, into the ceiling.
#[test]
fn a_mob_gets_off_a_vehicle_in_a_portal_where_it_is() {
    let (mut p, dir) = open("m16-off-in-portal");
    cmd(&mut p, "summon minecraft:armor_stand 10.5 -60 0.5 {Passengers:[{id:\"minecraft:zombie\",NoAI:1b}]}");
    game_ticks(&mut p, 1);
    let seat = mobs(&p, Kind::Zombie)[0].pos();
    cmd(&mut p, "setblock 10 -60 0 minecraft:end_portal");
    cmd(&mut p, "ride @e[type=zombie,limit=1] dismount");
    assert_at(Some(mobs(&p, Kind::Zombie)[0].pos()), seat, "where it sat");
    finish(p, dir);
}

/// In a peaceful world, a monster on a mob that itself rides something is not created, like one on
/// that thing. Before: only the first level was looked at.
#[test]
fn no_monster_is_read_in_a_stack_in_peaceful() {
    let (mut p, dir) = open("m16-peaceful-stack");
    cmd(&mut p, "difficulty peaceful");
    let pig = "{id:\"minecraft:pig\",Passengers:[{id:\"minecraft:zombie\"}]}";
    cmd(&mut p, &format!("summon minecraft:armor_stand 10.5 -60 0.5 {{Passengers:[{pig}]}}"));
    assert_eq!((mobs(&p, Kind::Pig).len(), mobs(&p, Kind::Zombie).len()), (1, 0));
    finish(p, dir);
}

/// Every rider a trial spawner places faces its own random way, those that are not mobs too. Before:
/// they all faced south.
#[test]
fn a_trial_spawner_turns_every_rider() {
    let (mut p, dir) = open("m16-trial-yaw");
    cmd(&mut p, "gamerule spawn_mobs true");
    let stand = "{id:\"minecraft:armor_stand\",Passengers:[{id:\"minecraft:item_display\"}]}";
    let entity = format!("{{id:\"minecraft:spider\",NoAI:1b,Passengers:[{stand}]}}");
    let config = format!(
        "normal_config:{{spawn_range:1,total_mobs:1f,simultaneous_mobs:1f,ticks_between_spawn:2,\
         spawn_potentials:[{{weight:1,data:{{entity:{entity},custom_spawn_rules:{{}}}}}}]}}"
    );
    cmd(&mut p, &format!("setblock 6 -60 0 minecraft:trial_spawner[trial_spawner_state=active]{{{config}}}"));
    for _ in 0..400 {
        if !mobs(&p, Kind::Spider).is_empty() {
            break;
        }
        game_ticks(&mut p, 1);
    }
    let yaw = |id: i32| p.s.ent_rot(p.s.command_entity(id))[0];
    let turned = [the(&p, "spider"), the(&p, "armor_stand"), the(&p, "item_display")].map(yaw);
    assert!(turned.iter().all(|y| *y != 0.0), "{turned:?}");
    assert!(turned[0] != turned[1] && turned[1] != turned[2], "each its own: {turned:?}");
    finish(p, dir);
}

/// What gets on the top of a stack that has stood still lives like any rider: a zombie, primed TNT.
/// Before: the bottom of the stack was not told, so nothing above it ticked until it moved.
#[test]
fn a_rider_put_on_a_still_stack_lives() {
    let (mut p, dir) = open("m16-still-stack");
    let middle = "{id:\"minecraft:item_display\",Passengers:[{id:\"minecraft:interaction\",Tags:[\"top\"]}]}";
    cmd(&mut p, &format!("summon minecraft:text_display 10.5 -60 0.5 {{text:\"a\",Passengers:[{middle}]}}"));
    game_ticks(&mut p, 4);
    cmd(&mut p, "summon minecraft:zombie 14.5 -60 0.5 {NoAI:1b,PersistenceRequired:1b}");
    cmd(&mut p, "ride @e[type=zombie,limit=1] mount @e[tag=top,limit=1]");
    let age = |p: &Probe| mobs(p, Kind::Zombie)[0].tick_count;
    let before = age(&p);
    game_ticks(&mut p, 5);
    assert_eq!(age(&p) - before, 5, "age of the zombie");
    cmd(&mut p, "kill @e[type=zombie]");
    game_ticks(&mut p, 25);
    assert!(riders(&p, the(&p, "interaction")).is_empty(), "setup: nobody left on top");
    cmd(&mut p, "summon minecraft:tnt 14.5 -60 0.5 {fuse:300s}");
    cmd(&mut p, "ride @e[type=tnt,limit=1] mount @e[tag=top,limit=1]");
    let fuse = |p: &Probe| p.s.bs.entities.list.iter().find(|e| !e.removed).map(|e| e.kind);
    let Some(crate::blocks::entities::EntKind::Tnt(lit)) = fuse(&p) else { panic!("no TNT") };
    game_ticks(&mut p, 5);
    let burnt = fuse(&p);
    assert!(matches!(burnt, Some(crate::blocks::entities::EntKind::Tnt(f)) if f == lit - 5), "{lit}: {burnt:?}");
    finish(p, dir);
}

/// `/attribute` that changes the size of a vehicle moves what sits still on it. Before: it stayed at
/// the former height until the vehicle moved.
#[test]
fn a_still_rider_follows_the_scale_of_its_vehicle() {
    let (mut p, dir) = open("m16-scale-height");
    cmd(&mut p, "summon minecraft:armor_stand 10.5 -60 0.5 {Passengers:[{id:\"minecraft:item_display\"}]}");
    game_ticks(&mut p, 2);
    let display = only(&p, "item_display");
    let height = f64::from(1.975f32);
    assert_at(p.s.other_pos(display), [10.5, -60.0 + height, 0.5], "on top");
    cmd(&mut p, "attribute @e[type=armor_stand,limit=1] minecraft:scale base set 2");
    game_ticks(&mut p, 1);
    assert_at(p.s.other_pos(display), [10.5, -60.0 + 2.0 * height, 0.5], "a taller vehicle");
    finish(p, dir);
}

/// Riders that leave for another world as data turn with their vehicle, each keeping the way it faced
/// next to what it rode: an armor stand on a pig and the display on it, a zombie on an item. Before:
/// they arrived facing as they did where they came from.
#[test]
fn riders_turn_with_their_vehicle_in_a_portal() {
    let (mut p, dir) = open("m16-portal-yaw");
    let display = "{id:\"minecraft:item_display\",Rotation:[100f,20f]}";
    let stand = format!("{{id:\"minecraft:armor_stand\",Rotation:[75f,5f],Passengers:[{display}]}}");
    cmd(&mut p, "setblock 20 -60 0 minecraft:end_portal");
    cmd(&mut p, "setblock 20 -60 3 minecraft:end_portal");
    cmd(
        &mut p,
        &format!("summon minecraft:pig 20.5 -59.8 0.5 {{NoGravity:1b,NoAI:1b,Rotation:[30f,0f],Passengers:[{stand}]}}"),
    );
    cmd(
        &mut p,
        "summon minecraft:item 20.5 -59.8 3.5 {NoGravity:1b,Item:{id:\"minecraft:stone\"},Rotation:[-40f,0f],\
         Passengers:[{id:\"minecraft:zombie\",NoAI:1b,Rotation:[50f,0f]}]}",
    );
    let kinds = ["pig", "armor_stand", "item_display", "item", "zombie"];
    let facing = |p: &Probe| kinds.map(|ty| p.s.ent_rot(p.s.command_entity(the(p, ty))));
    let [pig, stand, display, item, zombie] = facing(&p);
    let turned = |of: [f32; 2], on: [f32; 2]| of[0] - on[0];
    let offsets = [turned(stand, pig), turned(display, pig), turned(zombie, item)];
    assert_eq!(offsets, [45.0, 70.0, 90.0], "setup");
    game_ticks(&mut p, 2);
    assert!(mobs(&p, Kind::Pig).is_empty(), "setup: gone through");
    let here = p.s.dim.name.clone();
    swap_world(&mut p, crate::dims::END);
    // The way the End faces those who arrive.
    let west = 90.0;
    let same = |a: f32, b: f32| crate::mobs::mth::wrap(a - b).abs() < 1.0e-3;
    let [pig, stand, display, item, zombie] = facing(&p);
    for (what, got, want) in [
        ("pig", pig, [west, 0.0]),
        ("armor stand", stand, [west + offsets[0], 5.0]),
        ("display", display, [west + offsets[1], 20.0]),
        ("item", item, [west, 0.0]),
        ("zombie", zombie, [west + offsets[2], 0.0]),
    ] {
        assert!(same(got[0], want[0]) && same(got[1], want[1]), "{what}: {got:?} instead of {want:?}");
    }
    let head = mobs(&p, Kind::Zombie)[0].head_yaw;
    assert!(same(head, west + offsets[2]), "head of the zombie: {head}");
    swap_world(&mut p, &here);
    finish(p, dir);
}

/// A thrown snowball seated on a display in a portal goes through alone. Before: like any rider, it
/// waited for its vehicle.
#[test]
fn something_thrown_goes_through_a_portal_without_its_vehicle() {
    let (mut p, dir) = open("m16-thrown-portal");
    cmd(&mut p, "setblock 20 -60 0 minecraft:end_portal");
    let ball = "{id:\"minecraft:snowball\",NoGravity:1b}";
    cmd(&mut p, &format!("summon minecraft:item_display 20.5 -59.5 0.5 {{Passengers:[{ball}]}}"));
    let balls = |p: &Probe| p.s.proj.list.iter().filter(|b| !b.removed).count();
    let display = only(&p, "item_display");
    assert_eq!((balls(&p), riders(&p, display).len()), (1, 1), "setup");
    game_ticks(&mut p, 3);
    assert_eq!((balls(&p), riders(&p, display).len()), (0, 0), "gone alone");
    let here = p.s.dim.name.clone();
    swap_world(&mut p, crate::dims::END);
    assert_eq!((balls(&p), others(&p, "item_display").len()), (1, 0), "arrived alone");
    swap_world(&mut p, &here);
    finish(p, dir);
}

/// A happy ghast feels whoever gets on or off: goggles lowered for the first and raised after the
/// last, still for ten ticks once one gets off. Before: only players did, and mobs getting off.
#[test]
fn a_happy_ghast_feels_riders_of_every_kind() {
    let (mut p, dir) = open("m16-ghast-riders");
    p.s.pos = [10.5, -60.0, 6.5];
    cmd(&mut p, "summon minecraft:happy_ghast 10.5 -55 0.5 {NoAI:1b}");
    cmd(&mut p, "summon minecraft:chicken 14.5 -60 0.5 {NoAI:1b}");
    cmd(&mut p, "summon minecraft:item_display 14.5 -60 0.5");
    let heard = |p: &Probe| {
        let events = p.take_events();
        ["down", "up"].map(|way| {
            let id = p.s.sound_id(&format!("minecraft:entity.happy_ghast.harness_goggles_{way}"));
            let same = |e: &&Event| matches!(e, Event::Sound(s) if matches!(s.sound, SoundRef::Id(i) if Some(i) == id));
            events.iter().filter(same).count()
        })
    };
    let still = |p: &Probe| mobs(p, Kind::HappyGhast)[0].rec.still_timeout;
    let mount = "mount @e[type=happy_ghast,limit=1]";
    let _ = heard(&p);
    cmd(&mut p, &format!("ride @e[type=item_display,limit=1] {mount}"));
    assert_eq!(heard(&p), [1, 0], "first on");
    cmd(&mut p, &format!("ride @e[type=chicken,limit=1] {mount}"));
    assert_eq!(heard(&p), [0, 0], "second on");
    cmd(&mut p, "ride @e[type=item_display,limit=1] dismount");
    assert_eq!((heard(&p), still(&p)), ([0, 0], 10), "one off");
    cmd(&mut p, "ride @e[type=chicken,limit=1] dismount");
    assert_eq!(heard(&p), [0, 1], "last off");
    cmd(&mut p, &format!("ride @e[type=chicken,limit=1] {mount}"));
    assert_eq!((heard(&p), still(&p)), ([1, 0], 0), "a mob first on");
    finish(p, dir);
}

/// Whatever passes a gateway holds the chunks it arrives in for a while, an item that carries nothing
/// too. Before: only what carried something did.
#[test]
fn an_item_through_a_gateway_holds_its_arrival() {
    let (mut p, dir) = open("m16-gateway-ticket");
    cmd(&mut p, "setblock 20 -60 0 minecraft:end_gateway{Age:300L,exit_portal:[I;40,-60,8],ExactTeleport:1b}");
    cmd(&mut p, "summon minecraft:item 20.5 -59.8 0.5 {NoGravity:1b,Item:{id:\"minecraft:stone\"}}");
    assert!(p.s.portal_tickets.is_empty(), "setup");
    game_ticks(&mut p, 2);
    assert_at(p.s.other_pos(only(&p, "item")), [40.5, -60.0, 8.5], "arrived");
    assert!(!p.s.portal_tickets.is_empty(), "arrival held");
    finish(p, dir);
}

// ---------- Vehicles that take aboard who they touch ----------

/// The minecart `id` thrown east, fast enough to take aboard who it touches.
fn throw_east(p: &mut Probe, id: i32, speed: f64) {
    p.s.cart_mut(id).expect("minecart").vel = [speed, 0.0, 0.0];
}

fn motion_of(p: &Probe, id: i32) -> [f64; 3] {
    match p.s.cart_ref(id) {
        Some(c) => c.vel,
        None => nbtio::motion(p.s.deco_nbt(id).expect("compound").get("Motion")).unwrap_or_default(),
    }
}

/// An empty simple minecart that rolls takes the mannequin or the boat it touches aboard, in
/// both behaviours of the minecarts. Once full, it takes no other one; the boat it carries does.
/// Before: it pushed them along.
#[test]
fn a_rolling_minecart_takes_a_mannequin_or_a_boat_aboard() {
    for improved in [false, true] {
        // Beside its way: one in front stops it.
        for (ty, z) in [("mannequin", 1.4), ("oak_boat", 1.75)] {
            let (mut p, dir) = open("m16-cart-boards");
            p.s.minecart_improvements = improved;
            let what = format!("{ty}, improved: {improved}");
            let cart = summoned(&mut p, "minecart 20.5 -60 0.5");
            let rider = summoned(&mut p, &format!("{ty} 20.5 -60 {z}"));
            if !improved {
                game_ticks(&mut p, 1);
                assert!(riders(&p, cart).is_empty(), "at rest: {what}");
            }
            throw_east(&mut p, cart, 0.3);
            game_ticks(&mut p, 1);
            assert_eq!(riders(&p, cart), [rider], "{what}");
            assert_eq!(p.s.rides.vehicle_of(rider), Some(cart), "{what}");
            // Seated in that very tick, and not ticked again at its own rank after it.
            let above = |p: &Probe| {
                let (seat, sits) = (p.s.cart_ref(cart).expect("minecart").pos, p.s.other_pos(rider).expect("rider"));
                [sits[0] - seat[0], sits[1] - seat[1], sits[2] - seat[2]]
            };
            let first = above(&p);
            assert_eq!([first[0], first[2]], [0.0; 2], "seated in its tick: {what}");
            game_ticks(&mut p, 1);
            assert_eq!(above(&p), first, "seated in its tick: {what}");
            // Full, it pushes the next one.
            let at = p.s.cart_ref(cart).expect("minecart").pos;
            let next = summoned(&mut p, &format!("mannequin {} -60 -0.4", at[0]));
            throw_east(&mut p, cart, 0.3);
            game_ticks(&mut p, 1);
            assert_eq!(riders(&p, cart), [rider], "one seat: {what}");
            // The boat has two of its own.
            let taken_by = (ty == "oak_boat").then_some(rider);
            assert_eq!(p.s.rides.vehicle_of(next), taken_by, "one seat: {what}");
            finish(p, dir);
        }
    }
}

/// Another kind of minecart takes nobody.
#[test]
fn a_rolling_chest_minecart_takes_nobody_aboard() {
    let (mut p, dir) = open("m16-chest-cart");
    let cart = summoned(&mut p, "chest_minecart 20.5 -60 0.5");
    summoned(&mut p, "mannequin 20.5 -60 1.4");
    throw_east(&mut p, cart, 0.3);
    game_ticks(&mut p, 1);
    assert!(riders(&p, cart).is_empty());
    finish(p, dir);
}

/// What has just got off a vehicle waits 60 ticks before a vehicle takes it again. A boat put off a
/// rolling minecart, in particular, does not get back on it at once.
#[test]
fn a_mannequin_or_a_boat_just_off_waits_before_it_is_taken_again() {
    let (mut p, dir) = open("m16-boards-again");
    for (x, ty, z) in [(20.5, "mannequin", 1.4), (30.5, "oak_boat", 1.75)] {
        let cart = summoned(&mut p, &format!("minecart {x} -60 0.5"));
        let rider = summoned(&mut p, &format!("{ty} {x} -60 {z}"));
        throw_east(&mut p, cart, 0.3);
        game_ticks(&mut p, 1);
        assert_eq!(riders(&p, cart), [rider], "setup: {ty}");
        assert!(p.s.other_leaves_vehicle(rider), "setup: {ty}");
        let mut waited = 0;
        while riders(&p, cart).is_empty() && waited < 100 {
            // Kept against each other, the minecart rolling.
            let at = p.s.cart_ref(cart).expect("minecart").pos;
            p.s.put_other_at(rider, [at[0], at[1], at[2] + z - 0.5]);
            throw_east(&mut p, cart, 0.3);
            game_ticks(&mut p, 1);
            waited += 1;
        }
        // Its own tick, which counts the wait down, comes after the minecart's.
        assert_eq!(waited, 61, "{ty}");
    }
    finish(p, dir);
}

/// A boat no player steers takes the mannequin it touches aboard while it has a seat, then pushes the
/// next ones; the mannequin gets up from its pose. Before: it only pushed them.
#[test]
fn a_boat_takes_mannequins_aboard() {
    let (mut p, dir) = open("m16-boat-boards");
    let boat = summoned(&mut p, "oak_boat 20.5 -60 0.5");
    let first = summoned(&mut p, "mannequin 21.4 -60 0.5 {pose:\"crouching\"}");
    game_ticks(&mut p, 1);
    assert_eq!(riders(&p, boat), [first]);
    let pose = p.s.deco_nbt(first).and_then(|n| n.get("pose")?.as_str().map(str::to_owned));
    assert_eq!(pose.as_deref(), Some("standing"), "its pose");
    let wide = "{attributes:[{id:\"minecraft:scale\",base:2.5}]}";
    let large = summoned(&mut p, &format!("mannequin 21.6 -60 0.5 {wide}"));
    game_ticks(&mut p, 1);
    assert_eq!(riders(&p, boat), [first], "wider than the boat");
    assert!(motion_of(&p, large)[0] > 0.0, "pushed instead");
    p.s.take_away(large);
    let second = summoned(&mut p, "mannequin 19.6 -60 0.5");
    let third = summoned(&mut p, "mannequin 20.5 -60 1.4");
    game_ticks(&mut p, 1);
    assert_eq!(riders(&p, boat), [first, second], "two seats");
    assert_eq!(p.s.rides.vehicle_of(third), None);
    finish(p, dir);
}

/// A boat a player steers takes nobody: it pushes the mannequin.
#[test]
fn a_boat_steered_by_a_player_takes_no_mannequin() {
    let (mut p, dir) = open("m16-piloted-boat");
    let boat = summoned(&mut p, "oak_boat 20.5 -60 0.5");
    cmd(&mut p, "ride @p mount @e[type=oak_boat,limit=1]");
    p.s.teleport = None; // confirmed by the client
    let player = p.s.player_id;
    assert_eq!(riders(&p, boat), [player], "setup");
    let mannequin = summoned(&mut p, "mannequin 21.4 -60 0.5");
    game_ticks(&mut p, 1);
    assert_eq!(riders(&p, boat), [player]);
    assert!(motion_of(&p, mannequin)[0] > 0.0, "pushed instead");
    finish(p, dir);
}

/// Who sits in a vehicle does not hold it back: a minecart carrying a mannequin or an armor stand
/// rolls as far as with an item in it, and two mannequins of one boat do not push each other nor the
/// boat. Before: each pushed its own vehicle away from it.
#[test]
fn a_seated_mannequin_or_stand_does_not_push_its_vehicle() {
    let (mut p, dir) = open("m16-seated-push");
    let mut stops = Vec::new();
    for (z, rider) in [(0.5, "item\",Item:{id:\"minecraft:stone\"}"), (8.5, "mannequin\""), (16.5, "armor_stand\"")] {
        let rolls = format!("{{Motion:[0.4,0.0,0.0],Passengers:[{{id:\"minecraft:{rider}}}]}}");
        cmd(&mut p, &format!("summon minecraft:minecart 20.5 -60 {z} {rolls}"));
    }
    game_ticks(&mut p, 10);
    for id in others(&p, "minecart") {
        stops.push(p.s.cart_ref(id).expect("minecart").pos[0]);
    }
    assert!(stops[0] > 20.8, "setup: {stops:?}");
    assert_eq!(stops, [stops[0]; 3]);
    let two = "{Passengers:[{id:\"minecraft:mannequin\"},{id:\"minecraft:mannequin\"}]}";
    cmd(&mut p, &format!("summon minecraft:oak_boat 40.5 -60 0.5 {two}"));
    let boat = only(&p, "oak_boat");
    game_ticks(&mut p, 5);
    let at = p.s.cart_ref(boat).expect("boat").pos;
    assert_eq!([at[0], at[2]], [40.5, 0.5]);
    for id in riders(&p, boat) {
        assert_eq!(motion_of(&p, id)[0], 0.0, "pushed by its neighbour");
    }
    finish(p, dir);
}

/// A vehicle runs into nothing it carries: neither the mannequin seated in it, nor the boat, nor what
/// that boat carries.
#[test]
fn a_vehicle_is_not_stopped_by_what_it_carries() {
    let (mut p, dir) = open("m16-own-riders");
    cmd(
        &mut p,
        "summon minecraft:minecart 20.5 -60 0.5 {Passengers:[{id:\"minecraft:oak_boat\",\
         Passengers:[{id:\"minecraft:mannequin\"}]}]}",
    );
    game_ticks(&mut p, 1);
    let cart = only(&p, "minecart");
    let mut met = Vec::new();
    let around = p.s.cart_ref(cart).expect("minecart").bbox().inflate([0.5; 3]);
    p.s.vehicle_obstacles(cart, &around, &mut met);
    assert_eq!(met.len(), 0, "{met:?}");
    finish(p, dir);
}

/// A rider hanging over a chunk that does not tick is left where it is, with its motion.
#[test]
fn a_rider_over_a_still_chunk_is_not_put_back_on_its_seat() {
    let (mut p, dir) = open("m16-still-chunk");
    let vehicle = summoned(&mut p, "item 20.5 -60 0.5 {Item:{id:\"minecraft:stone\"},Age:-32768s}");
    let rider = summoned(&mut p, "oak_boat 20.5 -59 0.5");
    p.s.mount_any(crate::commands::ents::E::Other(rider), crate::commands::ents::E::Item(vehicle));
    game_ticks(&mut p, 1);
    let far = [100_000.5, -60.0, 0.5];
    p.s.put_other_at(rider, far);
    p.s.cart_mut(rider).expect("boat").vel = [0.0, 0.0, 0.5];
    game_ticks(&mut p, 1);
    assert_eq!(riders(&p, vehicle), [rider], "still its passenger");
    assert_eq!(p.s.other_pos(rider), Some(far), "left where it is");
    assert_eq!(motion_of(&p, rider), [0.0, 0.0, 0.5], "with its motion");
    finish(p, dir);
}

/// An armor stand turned while it rides is shown turned, once.
#[test]
fn a_seated_stand_shows_its_turn() {
    let (mut p, dir) = open("m16-seated-turn");
    chunks_shown(&mut p);
    cmd(&mut p, "summon minecraft:pig 4.5 -60 0.5 {NoAI:1b,Passengers:[{id:\"minecraft:armor_stand\"}]}");
    let stand = only(&p, "armor_stand");
    game_ticks(&mut p, 6);
    while p.session.events.try_recv().is_ok() {}
    p.s.turn_other(stand, [90.0, 0.0]);
    game_ticks(&mut p, 12);
    let turns: Vec<(f32, f32)> = std::iter::from_fn(|| p.session.events.try_recv().ok())
        .filter_map(|e| match e {
            rc_client::Event::Entity(rc_client::EntityEvent::Move(m)) if m.id == stand => {
                assert!(m.delta.is_none(), "its place is its vehicle's");
                m.rot
            }
            _ => None,
        })
        .collect();
    assert_eq!(turns, [(90.0, 0.0)]);
    finish(p, dir);
}

/// A cube that takes another size at its birth turns as a whole towards where its head looks.
#[test]
fn a_cube_that_changes_size_turns_to_its_head() {
    let (mut p, dir) = open("m16-cube-facing");
    let mut m = p.s.new_mob(Kind::Slime, [20.5, -60.0, 0.5], 200.0);
    let head = m.head_yaw;
    m.set_size(1, true);
    assert_eq!((m.yaw, m.body_yaw), (200.0, 0.0), "the size it is born with");
    m.set_size(4, true);
    assert_eq!((m.yaw, m.body_yaw), (head, head));
    finish(p, dir);
}

/// What is destroyed on its vehicle is heard getting off it (sculk sensors), where the vehicle is.
/// Before: it left without an event.
#[test]
fn a_rider_destroyed_on_its_vehicle_gets_off_it() {
    let (mut p, dir) = open("m16-rider-gone");
    let two = "{Passengers:[{id:\"minecraft:end_crystal\"},{id:\"minecraft:armor_stand\"}]}";
    cmd(&mut p, &format!("summon minecraft:interaction 20.5 -60 0.5 {two}"));
    let seat = only(&p, "interaction");
    game_ticks(&mut p, 1);
    for ty in ["end_crystal", "armor_stand"] {
        p.s.mobs.rec.vib.log.clear();
        cmd(&mut p, &format!("kill @e[type={ty}]"));
        game_ticks(&mut p, 1);
        let off: Vec<[f64; 3]> =
            p.s.mobs.rec.vib.log.iter().filter(|e| e.0 == "minecraft:entity_dismount").map(|e| e.1).collect();
        assert_eq!(off, [[20.5, -60.0, 0.5]], "{ty}");
    }
    assert!(riders(&p, seat).is_empty());
    finish(p, dir);
}

// ---------- What a vehicle does to those who ride it ----------

fn turned_to(p: &Probe, id: i32) -> [f32; 2] {
    p.s.ent_rot(p.s.command_entity(id))
}

/// A boat keeps the yaw of whatever sits in it within 105 degrees of its own, and the clients are
/// told. Before: only that of a mob.
#[test]
fn a_boat_holds_the_yaw_of_its_riders() {
    let (mut p, dir) = open("m16-boat-yaw");
    chunks_shown(&mut p);
    let rider = |ty: &str, yaw: i32| format!("{{id:\"minecraft:{ty}\",Rotation:[{yaw}f,10f]}}");
    let two = format!("{},{}", rider("mannequin", 180), rider("item_display", -120));
    cmd(&mut p, &format!("summon minecraft:oak_boat 6.5 -60 0.5 {{Passengers:[{two}]}}"));
    cmd(&mut p, &format!("summon minecraft:oak_boat 6.5 -60 4.5 {{Passengers:[{}]}}", rider("armor_stand", 100)));
    let [seated, display, stand] = ["mannequin", "item_display", "armor_stand"].map(|ty| only(&p, ty));
    let _ = p.take_events();
    game_ticks(&mut p, 1);
    assert_eq!(turned_to(&p, seated), [255.0, 10.0], "105 degrees to the right of the boat");
    assert_eq!(turned_to(&p, display), [-105.0, 10.0], "105 degrees to its right");
    assert_eq!(turned_to(&p, stand), [100.0, 10.0], "within its reach");
    game_ticks(&mut p, 4);
    let events = p.take_events();
    let shown = |id: i32| {
        let turn = |e: &Event| match e {
            Event::Entity(EntityEvent::Move(m)) if m.id == id => m.rot,
            _ => None,
        };
        events.iter().filter_map(turn).map(|r| r.0.round()).collect::<Vec<_>>()
    };
    assert_eq!((shown(seated), shown(display)), (vec![-105.0], vec![-105.0]), "told once each");
    assert_eq!(shown(stand), [0.0; 0], "nothing to tell");
    finish(p, dir);
}

/// Whatever gets on an animal of the horse family turns as the head of that animal one tick earlier,
/// llamas and camels included. Before: only a player, and a mob not on a llama.
#[test]
fn whatever_mounts_a_horse_turns_like_it() {
    let (mut p, dir) = open("m16-horse-ride");
    chunks_shown(&mut p);
    for (z, mount) in [(0, "horse"), (4, "llama"), (8, "camel"), (12, "pig")] {
        let at = format!("6.5 -60 {z}.5");
        cmd(&mut p, &format!("summon minecraft:{mount} {at} {{NoAI:1b,Rotation:[90f,20f]}}"));
        game_ticks(&mut p, 2);
        for rider in ["armor_stand", "item_display", "zombie"] {
            cmd(&mut p, &format!("summon minecraft:{rider} {at} {{NoAI:1b,Rotation:[45f,5f],Tags:[\"r\"]}}"));
            let _ = p.take_events();
            cmd(&mut p, &format!("ride @e[tag=r,limit=1] mount @e[type={mount},limit=1]"));
            let id = the(&p, rider);
            let turns = mount != "pig";
            let want = if turns { [90.0, 20.0] } else { [45.0, 5.0] };
            assert_eq!(turned_to(&p, id), want, "{rider} on a {mount}");
            if rider != "zombie" {
                let turn =
                    |e: &Event| matches!(e, Event::Entity(EntityEvent::Move(m)) if m.id == id && m.rot.is_some());
                assert_eq!(p.take_events().iter().any(turn), turns, "{rider} on a {mount}: shown");
            }
            cmd(&mut p, "ride @e[tag=r,limit=1] dismount");
            cmd(&mut p, "tp @e[tag=r] 40.5 -60 40.5");
            cmd(&mut p, "kill @e[tag=r]");
            game_ticks(&mut p, 25);
        }
    }
    finish(p, dir);
}

/// The earlier head yaw of a horse just read is not known yet: its passengers face south, at its
/// pitch, whatever its yaw and theirs. So it is on the horse a horse carries, and after a portal,
/// where everything is read again. Before: they kept their own rotation.
#[test]
fn the_passengers_read_with_a_horse_face_south() {
    let (mut p, dir) = open("m16-horse-read");
    let own = "NoAI:1b,Rotation:[45f,5f]";
    let chicken = format!("{{id:\"minecraft:chicken\",{own}}}");
    let inner = format!("{{id:\"minecraft:horse\",NoAI:1b,Rotation:[60f,30f],Passengers:[{chicken}]}}");
    let list = format!("{{id:\"minecraft:item_display\",{own}}},{{id:\"minecraft:zombie\",{own}}},{inner}");
    let horse = format!("{{NoAI:1b,NoGravity:1b,Rotation:[90f,20f],Tags:[\"v\"],Passengers:[{list}]}}");
    cmd(&mut p, &format!("summon minecraft:skeleton_horse 20.5 -59.8 0.5 {horse}"));
    let faces = |p: &Probe| ["item_display", "zombie", "horse", "chicken"].map(|ty| turned_to(p, the(p, ty)));
    assert_eq!(faces(&p), [[0.0, 20.0], [0.0, 20.0], [0.0, 20.0], [0.0, 30.0]], "summoned");
    assert_eq!(turned_to(&p, the(&p, "skeleton_horse")), [90.0, 20.0], "the horse itself");
    // Read back with a chunk, like any entity it holds.
    let n = p.s.save_with_passengers(mobs(&p, Kind::SkeletonHorse)[0]);
    let mut again = n.clone();
    nbtio::set(&mut again, "UUID", nbtio::uuid_nbt(7));
    let passengers = nbtio::list(n.get("Passengers")).iter().map(|q| {
        let mut q = q.clone();
        nbtio::set(&mut q, "Rotation", Nbt::List(vec![Nbt::Float(45.0), Nbt::Float(5.0)]));
        q
    });
    let passengers = Nbt::List(passengers.collect());
    nbtio::set(&mut again, "Passengers", passengers);
    cmd(&mut p, "kill @e[type=!player]");
    game_ticks(&mut p, 25);
    p.s.next_entity += 1;
    let id = p.s.next_entity;
    p.s.adopt_with_passengers(id, &again, None).expect("read");
    p.s.rides_settle(None);
    assert_eq!(faces(&p), [[0.0, 20.0], [0.0, 20.0], [0.0, 20.0], [0.0, 5.0]], "read back");
    finish(p, dir);
}

/// A horse made again by a portal knows no earlier head yaw either.
#[test]
fn the_riders_of_a_horse_face_south_out_of_a_portal() {
    let (mut p, dir) = open("m16-horse-portal");
    cmd(&mut p, "setblock 20 -60 0 minecraft:end_portal");
    cmd(&mut p, "summon minecraft:horse 20.5 -50 0.5 {NoAI:1b,NoGravity:1b,Rotation:[30f,20f]}");
    game_ticks(&mut p, 2);
    for rider in ["armor_stand", "zombie"] {
        cmd(&mut p, &format!("summon minecraft:{rider} 20.5 -50 0.5 {{NoAI:1b}}"));
        cmd(&mut p, &format!("ride @e[type={rider},limit=1] mount @e[type=horse,limit=1]"));
    }
    let both = |p: &Probe| ["armor_stand", "zombie"].map(|ty| turned_to(p, the(p, ty)));
    assert_eq!(both(&p), [[30.0, 20.0]; 2], "setup");
    cmd(&mut p, "tp @e[type=horse] 20.5 -59.8 0.5");
    game_ticks(&mut p, 2);
    assert!(mobs(&p, Kind::Horse).is_empty(), "setup: gone through");
    let here = p.s.dim.name.clone();
    swap_world(&mut p, crate::dims::END);
    assert_eq!(turned_to(&p, the(&p, "horse"))[0], 90.0, "the way the End faces who arrives");
    assert_eq!(both(&p).map(|f| f[0]), [0.0; 2]);
    swap_world(&mut p, &here);
    finish(p, dir);
}

/// A cushion sounds whenever something gets off it, whatever that is and however it goes; not when
/// the cushion itself is destroyed. Before: only for a player.
#[test]
fn a_cushion_sounds_when_anything_gets_off() {
    let (mut p, dir) = open("m16-cushion");
    let heard = |p: &Probe| {
        let id = p.s.sound_id("minecraft:entity.cushion.get_up");
        let same = |e: &&Event| matches!(e, Event::Sound(s) if matches!(s.sound, SoundRef::Id(i) if Some(i) == id));
        p.take_events().iter().filter(same).count()
    };
    let seat = "@e[type=cushion,limit=1]";
    for rider in ["zombie", "armor_stand"] {
        cmd(&mut p, "summon minecraft:cushion 6.5 -60 0.5");
        cmd(&mut p, &format!("summon minecraft:{rider} 8.5 -60 0.5 {{NoAI:1b}}"));
        let r = format!("@e[type={rider},limit=1]");
        let cushion = only(&p, "cushion");
        cmd(&mut p, &format!("ride {r} mount {seat}"));
        game_ticks(&mut p, 1);
        assert_eq!((heard(&p), riders(&p, cushion).len()), (0, 1), "{rider}: setup");
        cmd(&mut p, &format!("ride {r} dismount"));
        assert_eq!(heard(&p), 1, "{rider}: dismount");
        cmd(&mut p, &format!("ride {r} mount {seat}"));
        cmd(&mut p, &format!("tp {r} 12.5 -60 0.5"));
        assert_eq!((heard(&p), riders(&p, cushion).len()), (1, 0), "{rider}: teleported");
        cmd(&mut p, &format!("ride {r} mount {seat}"));
        cmd(&mut p, &format!("kill {r}"));
        game_ticks(&mut p, 25);
        assert_eq!((heard(&p), riders(&p, cushion).len()), (1, 0), "{rider}: killed");
        cmd(&mut p, &format!("summon minecraft:{rider} 8.5 -60 0.5 {{NoAI:1b}}"));
        cmd(&mut p, &format!("ride {r} mount {seat}"));
        cmd(&mut p, &format!("kill {seat}"));
        game_ticks(&mut p, 2);
        assert_eq!(heard(&p), 0, "{rider}: the cushion destroyed");
        assert!(!p.s.rides.carried(the(&p, rider)), "{rider}: on the ground");
        cmd(&mut p, &format!("kill {r}"));
        game_ticks(&mut p, 25);
    }
    // A player, heard once as before.
    cmd(&mut p, "summon minecraft:cushion 6.5 -60 0.5");
    let cushion = only(&p, "cushion");
    assert!(p.s.player_boards_other(cushion, true));
    let _ = heard(&p);
    p.s.cushion_stand_up();
    assert_eq!(heard(&p), 1, "a player");
    assert!(p.s.player_boards_other(cushion, true));
    let _ = heard(&p);
    cmd(&mut p, &format!("kill {seat}"));
    game_ticks(&mut p, 1);
    assert_eq!((heard(&p), p.s.deco.seat), (0, None), "under a player");
    finish(p, dir);
}

/// A mannequin or an armor stand whose eyes are in water gets off a pig, as any living entity; not
/// off a zombie nautilus, nor in a bubble column. Before: it stayed and drowned there.
#[test]
fn living_decorations_get_off_a_pig_under_water() {
    let (mut p, dir) = open("m16-under-water");
    cmd(&mut p, "fill 18 -60 -2 40 -54 4 minecraft:water");
    cmd(&mut p, "fill 30 -61 0 30 -61 0 minecraft:soul_sand");
    cmd(&mut p, "fill 30 -60 0 30 -54 0 minecraft:bubble_column[drag=false]");
    for rider in ["mannequin", "armor_stand"] {
        for (mount, x, stays) in [("pig", 20, false), ("zombie_nautilus", 24, true), ("pig", 30, true)] {
            let list = format!("[{{id:\"minecraft:{rider}\"}}]");
            cmd(&mut p, &format!("summon minecraft:{mount} {x}.5 -60 0.5 {{NoAI:1b,NoGravity:1b,Passengers:{list}}}"));
            let id = only(&p, rider);
            game_ticks(&mut p, 1);
            assert_eq!(p.s.rides.carried(id), stays, "{rider} on a {mount} at {x}");
            if !stays {
                // 60 once off, then its own tick: the walk had not met it yet.
                assert_eq!(p.s.deco_boarding_cooldown(id), 59, "{rider}: before it may get on anything again");
            }
            cmd(&mut p, "kill @e[type=!player]");
            game_ticks(&mut p, 25);
        }
    }
    finish(p, dir);
}

/// Primed TNT carried through a portal spares the portal blocks when it explodes, like the one that
/// takes it alone, at any depth of the stack and within a world too. Before: only the latter.
#[test]
fn tnt_carried_through_a_portal_knows_it() {
    let (mut p, dir) = open("m16-tnt-portal");
    let tnt = "{id:\"minecraft:tnt\",fuse:200,NoGravity:1b}";
    let stand = format!("{{id:\"minecraft:armor_stand\",Passengers:[{tnt}]}}");
    let chicken = format!("{{id:\"minecraft:chicken\",NoAI:1b,Passengers:[{tnt}]}}");
    let summons = [
        format!("pig {{}} {{NoGravity:1b,NoAI:1b,Passengers:[{tnt}]}}"),
        format!("minecart {{}} {{NoGravity:1b,Passengers:[{stand}]}}"),
        format!("item {{}} {{NoGravity:1b,Item:{{id:\"minecraft:stone\"}},Passengers:[{chicken}]}}"),
        format!("pig {{}} {{NoGravity:1b,NoAI:1b,Passengers:[{chicken}]}}"),
    ];
    let marks = |p: &Probe| {
        p.s.bs.entities.list.iter().filter(|e| !e.removed).map(|e| e.used_portal).collect::<Vec<_>>()
    };
    let place = |p: &mut Probe, block: &str| {
        for (i, text) in summons.iter().enumerate() {
            let z = 3 * i;
            cmd(p, &format!("setblock 20 -60 {z} minecraft:{block}"));
            cmd(p, &format!("summon minecraft:{}", text.replacen("{}", &format!("20.5 -59.8 {z}.5"), 1)));
        }
        assert_eq!(marks(p), [false; 4], "setup");
        game_ticks(p, 5);
    };
    place(&mut p, "end_gateway{Age:300L,exit_portal:[I;40,-60,8],ExactTeleport:1b}");
    assert_eq!(marks(&p), [true; 4], "within the world");
    cmd(&mut p, "kill @e[type=!player]");
    game_ticks(&mut p, 25);
    place(&mut p, "end_portal");
    assert_eq!(marks(&p), [false; 0], "setup: gone through");
    let here = p.s.dim.name.clone();
    swap_world(&mut p, crate::dims::END);
    assert_eq!(marks(&p), [true; 4], "in another world");
    swap_world(&mut p, &here);
    finish(p, dir);
}

/// A player who mounts a horse looks where it looks, by a click or by a command; on a pig it keeps its
/// view. Before: it was turned like any mount it clicked, and like none by a command.
#[test]
fn a_player_is_turned_by_a_horse_alone() {
    let (mut p, dir) = open("m16-player-view");
    for (mount, want) in [("horse", [90.0, 20.0]), ("pig", [10.0, 3.0])] {
        cmd(&mut p, &format!("summon minecraft:{mount} 6.5 -60 0.5 {{NoAI:1b,Rotation:[90f,20f]}}"));
        let id = the(&p, mount);
        (p.s.yaw, p.s.pitch) = (10.0, 3.0);
        let i = p.s.mob_index(id).expect("mount");
        let mut m = p.s.mobs.list.take(i).expect("mount");
        assert!(p.s.player_start_riding(&mut m), "{mount}: setup");
        p.s.mobs.list.put(i, m);
        assert_eq!([p.s.yaw, p.s.pitch], want, "{mount}, clicked");
        p.s.player_stop_riding();
        (p.s.yaw, p.s.pitch) = (10.0, 3.0);
        ride(&mut p, mount);
        assert_eq!([p.s.yaw, p.s.pitch], want, "{mount}, by a command");
        p.s.player_stop_riding();
    }
    finish(p, dir);
}

// ---------- Who carries nobody, and where riders sit ----------

/// A marker and an ominous item spawner carry nobody, even as read: what a summon or a spawner puts on
/// them, at any depth, never enters the world, and its UUIDs are not asked for. Before: a pig rode a
/// marker the clients know nothing of, and the pair was saved.
#[test]
fn nothing_summoned_rides_what_carries_nobody() {
    let (mut p, dir) = open("m16-nobody-summoned");
    chunks_shown(&mut p);
    let _ = p.take_events();
    let cow = "{id:\"minecraft:cow\",UUID:[I;1,2,3,4],Passengers:[{id:\"minecraft:block_display\"}]}";
    for ty in ["marker", "ominous_item_spawner"] {
        cmd(&mut p, &format!("summon minecraft:{ty} 10.5 -60 0.5 {{Passengers:[{cow}]}}"));
        let id = only(&p, ty);
        let carrier = format!("{{id:\"minecraft:{ty}\",Passengers:[{{id:\"minecraft:chicken\"}}]}}");
        cmd(&mut p, &format!("summon minecraft:pig 12.5 -60 0.5 {{Passengers:[{carrier}]}}"));
        assert_eq!(riders(&p, mobs(&p, Kind::Pig)[0].id).len(), 1, "{ty}: rides the pig");
        spawner(&mut p, [20, -60, 0], &format!("SpawnData:{{entity:{{id:\"minecraft:{ty}\",Passengers:[{cow}]}}}}"));
        spawn_now(&mut p, [20, -60, 0]);
        assert!(others(&p, ty).len() > 2, "{ty}: spawned");
        game_ticks(&mut p, 1);
        assert_eq!(told_riders(&p.take_events(), id), None, "{ty}: nothing told");
        assert_eq!((mobs(&p, Kind::Cow).len(), mobs(&p, Kind::Chicken).len()), (0, 0), "{ty}");
        assert!(others(&p, "block_display").is_empty(), "{ty}: nor what its rider carries");
        // The UUID of a rider that stays out is not looked at.
        cmd(&mut p, "summon minecraft:sheep 30.5 -60 0.5 {UUID:[I;1,2,3,4]}");
        cmd(&mut p, &format!("summon minecraft:{ty} 10.5 -60 0.5 {{Passengers:[{cow}]}}"));
        cmd(&mut p, "setblock 20 -60 0 minecraft:air");
        cmd(&mut p, "kill @e[type=!player]");
        game_ticks(&mut p, 25);
    }
    finish(p, dir);
}

/// Read with a chunk, the riders of a marker are in the world, each by itself where it was saved, with
/// what it carries, and saved so.
#[test]
fn the_riders_read_with_a_marker_stand_alone() {
    let (mut p, dir) = open("m16-nobody-read");
    cmd(&mut p, "summon minecraft:marker 10.5 -60 0.5");
    let marker = only(&p, "marker");
    let chicken = "{id:\"minecraft:chicken\",NoAI:1b,Pos:[12.5d,-59d,1.5d]}";
    let pig = format!(
        "{{id:\"minecraft:pig\",NoAI:1b,NoGravity:1b,PersistenceRequired:1b,Pos:[12.5d,-60d,1.5d],Passengers:[{chicken}]}}"
    );
    let list = format!("[{pig},{{id:\"minecraft:item_display\",Pos:[13.5d,-58d,2.5d]}}]");
    let read = crate::commands::snbt::parse(&format!("{{Passengers:{list}}}")).expect("compound");
    let kept = p.s.entities.get_mut(&(0, 0)).expect("chunk").iter_mut().find(|(id, _)| *id == marker).expect("marker");
    nbtio::set(&mut kept.1, "Passengers", read.get("Passengers").expect("passengers").clone());
    p.s.rides_adopt((0, 0));
    for again in [false, true] {
        if again {
            p.s.save(true);
            let data = p.s.data.clone();
            drop(p);
            p = crate::tests_g3f13::reopen(&dir, data);
        }
        game_ticks(&mut p, 2);
        let pigs = mobs(&p, Kind::Pig);
        assert_eq!((pigs.len(), pigs[0].mount.vehicle), (1, None), "read again: {again}");
        assert_at(Some(pigs[0].pos()), [12.5, -60.0, 1.5], "the pig where it was saved");
        let chickens: Vec<i32> = mobs(&p, Kind::Chicken).iter().map(|c| c.id).collect();
        assert_eq!(riders(&p, pigs[0].id), chickens, "the chicken on the pig");
        assert_eq!(chickens.len(), 1);
        let display = only(&p, "item_display");
        assert_at(p.s.other_pos(display), [13.5, -58.0, 2.5], "the display where it was saved");
        assert!(!p.s.rides.carried(display));
        assert!(riders(&p, only(&p, "marker")).is_empty());
    }
    finish(p, dir);
}

/// A passenger's type written without its namespace is the game's, as for the summoned entity itself.
/// Before: such a passenger never entered the world.
#[test]
fn passengers_need_no_namespace() {
    let (mut p, dir) = open("m16-namespace");
    let list = "[{id:\"chicken\",Passengers:[{id:\"text_display\"}]},{id:\"armor_stand\"}]";
    cmd(&mut p, &format!("summon pig 10.5 -60 0.5 {{Passengers:{list}}}"));
    let chicken = mobs(&p, Kind::Chicken)[0].id;
    assert_eq!(riders(&p, mobs(&p, Kind::Pig)[0].id), [chicken, only(&p, "armor_stand")]);
    assert_eq!(riders(&p, chicken), [only(&p, "text_display")]);
    finish(p, dir);
}

/// Every rider sits where the game puts it, in blocks above and behind the feet of its vehicle. Before:
/// on top of the box of most vehicles, babies and the drowned held as others are.
#[test]
fn riders_sit_at_the_height_of_the_game() {
    let (mut p, dir) = open("m16-seats");
    let display = "text_display";
    let double = "attributes:[{id:\"minecraft:scale\",base:2.0d}]";
    // Vehicle, its data, rider, its data, height, offset along z.
    let seats = [
        ("zombie_nautilus", "", "drowned", "IsBaby:0b", 1.1375 - 0.7, 0.0),
        ("spider", "", "skeleton", "", 0.765 - 0.7, 0.0),
        ("cave_spider", "", display, "", 0.5, 0.0),
        ("chicken", "", "zombie", "IsBaby:1b", 0.7 - 0.1875, -0.1),
        ("chicken", "Age:-24000", display, "", 0.375, 0.0),
        ("cow", "", display, "", 1.36875, 0.0),
        ("cow", "Age:-24000", display, "", 0.75, 0.0),
        ("cow", double, display, "", 2.7375, 0.0),
        ("pig", "Age:-24000", display, "", 0.5, 0.0),
        ("pig", "", "husk", "IsBaby:1b", 0.86875 - 0.1875, 0.0),
        ("pig", "", "zombie_villager", "IsBaby:1b", 0.86875 - 0.125, 0.0),
        ("pig", "", "ghast", "", 0.86875 + 0.5, 0.0),
        ("pig", "", "happy_ghast", "Age:-24000", 0.86875 + 0.5 * 0.2375, 0.0),
        ("pig", "", "allay", "", 0.86875 + 0.04, 0.0),
        ("pig", "", "phantom", "size:2", 0.86875 - 0.125 * 1.3, 0.0),
        ("phantom", "size:2", display, "", 0.3375 * 1.3, 0.0),
        ("sniffer", "", display, "", 2.09375, 0.0),
        ("sniffer", "Age:-24000", display, "", 2.09375 / 2.0, 0.0),
        ("turtle", "", display, "", 0.55625, -0.25),
        ("turtle", "Age:-24000", display, "", 0.12, -0.075),
        ("wolf", "Age:-24000", display, "", 0.4375, 0.0),
        ("llama", "Age:-24000", display, "", 0.81, -0.15),
        ("fox", "", display, "", 0.6375, -0.25),
        ("witch", "", display, "", 2.2625, 0.0),
        ("warden", "", display, "", 3.15, 0.0),
        ("enderman", "", display, "", 2.80625, 0.0),
        ("iron_golem", "", display, "", 2.7, 0.0),
        ("zombie", "IsBaby:1b", display, "", 0.98, 0.0),
        ("shulker", "", display, "", 1.0, 0.0),
    ];
    for (vehicle, its, rider, own, up, back) in seats {
        let comma = |data: &str| if data.is_empty() { String::new() } else { format!(",{data}") };
        let still = "NoAI:1b,NoGravity:1b,Rotation:[0f,0f]";
        let on = format!("{{id:\"minecraft:{rider}\",{still}{}}}", comma(own));
        cmd(&mut p, &format!("summon minecraft:{vehicle} 10.5 -60 0.5 {{{still}{},Passengers:[{on}]}}", comma(its)));
        game_ticks(&mut p, 2);
        let what = format!("{rider} ({own}) on {vehicle} ({its})");
        let id = the(&p, rider);
        let at = p.s.mob_ref(id).map(|m| m.pos()).or_else(|| p.s.other_pos(id));
        assert_at(at, [10.5, -60.0 + up, 0.5 + back], &what);
        cmd(&mut p, "kill @e[type=!player]");
        game_ticks(&mut p, 25);
    }
    finish(p, dir);
}

/// What a mob that changes species carried or rode keeps its place: the zombified piglin sits on the
/// horse the piglin rode, and faces as that horse.
#[test]
fn a_rider_that_changes_species_stays_on_its_horse() {
    let (mut p, dir) = open("m16-converted-rider");
    let piglin = "{id:\"minecraft:piglin\",IsBaby:0b,PersistenceRequired:1b,TimeInOverworld:299}";
    cmd(
        &mut p,
        &format!("summon minecraft:horse 10.5 -60 0.5 {{NoAI:1b,Tame:1b,Rotation:[90f,20f],Passengers:[{piglin}]}}"),
    );
    game_ticks(&mut p, 1);
    p.s.mobs.get_mut(mobs(&p, Kind::Piglin)[0].id).expect("piglin").yaw = 0.0;
    let ticks = (0..5).take_while(|_| {
        game_ticks(&mut p, 1);
        mobs(&p, Kind::ZombifiedPiglin).is_empty()
    });
    assert!(ticks.count() < 5, "never converted");
    let (horse, new) = (mobs(&p, Kind::Horse)[0].id, mobs(&p, Kind::ZombifiedPiglin)[0]);
    assert_eq!(new.yaw, 90.0, "turned as the horse");
    assert_eq!((riders(&p, horse), new.mount.vehicle), (vec![new.id], Some(horse)));
    assert_at(Some(new.pos()), [10.5, -60.0 + 1.44375 - 0.7, 0.5], "seated");
    finish(p, dir);
}

/// The type a spawn data names without its namespace is the game's: every kind of spawner works, and
/// the clients and the save get the full name. Before: the type was unknown and nothing ever came.
#[test]
fn spawn_data_needs_no_namespace() {
    let (mut p, dir) = open("m16-spawn-namespace");
    cmd(&mut p, "gamerule spawn_mobs true");
    cmd(&mut p, "gamerule tnt_explodes false");
    let clear = |p: &mut Probe| {
        cmd(p, "kill @e[type=!player]");
        game_ticks(p, 25);
    };
    let tnt = |p: &Probe| p.s.bs.entities.list.iter().filter(|e| !e.removed).count();
    let at = [20, -60, 0];
    let id_at = |p: &Probe, key: &str| {
        let entity = p.s.be_get(at).and_then(|be| be.get(key)).and_then(|d| d.get("entity")).cloned();
        entity.and_then(|e| e.get("id").and_then(Nbt::as_str).map(str::to_owned))
    };
    let chicken = "{entity:{id:\"chicken\"},custom_spawn_rules:{}}";
    let drawn = format!("SpawnPotentials:[{{weight:1,data:{chicken}}}]");
    for data in
        [format!("SpawnData:{chicken}"), "SpawnData:{entity:{id:\":chicken\"},custom_spawn_rules:{}}".to_owned(), drawn]
    {
        spawner(&mut p, at, &data);
        spawn_now(&mut p, at);
        assert!(!mobs(&p, Kind::Chicken).is_empty(), "{data}");
        assert_eq!(id_at(&p, "SpawnData").as_deref(), Some("minecraft:chicken"), "{data}: kept in full");
        let sent = p.s.be_update_tag(at, p.s.get(at)).expect("update tag");
        let sent = sent.get("SpawnData").and_then(|d| d.get("entity")).and_then(|e| e.get("id")).cloned();
        assert_eq!(sent.as_ref().and_then(Nbt::as_str), Some("minecraft:chicken"), "{data}: sent in full");
        cmd(&mut p, "setblock 20 -60 0 minecraft:air");
        clear(&mut p);
    }
    spawner(&mut p, at, "SpawnData:{entity:{id:\"tnt\",fuse:100s}}");
    spawn_now(&mut p, at);
    assert!(tnt(&p) > 0, "primed TNT");
    // A name that cannot be one goes.
    cmd(&mut p, "data modify block 20 -60 0 SpawnData.entity.id set value \"No Such\"");
    assert_eq!(id_at(&p, "SpawnData"), None);
    cmd(&mut p, "setblock 20 -60 0 minecraft:air");
    clear(&mut p);

    let cart = format!("{{Delay:0s,SpawnRange:1s,NoGravity:1b,SpawnData:{chicken}}}");
    cmd(&mut p, &format!("summon minecraft:spawner_minecart 6.5 -60 0.5 {cart}"));
    game_ticks(&mut p, 2);
    assert!(!mobs(&p, Kind::Chicken).is_empty(), "from a minecart");
    clear(&mut p);

    // A spider needs no ground, which hides the spawner from what stands on it.
    let spider = "{entity:{id:\"spider\"},custom_spawn_rules:{}}";
    let config = "spawn_range:1,total_mobs:1f,simultaneous_mobs:1f,ticks_between_spawn:1";
    let potentials =
        |id: &str| format!("spawn_potentials:[{{weight:1,data:{{entity:{{id:\"{id}\"}},custom_spawn_rules:{{}}}}}}]");
    p.s.life.pack.insert_test_file(
        "trial_spawner/m16",
        r#"{"spawn_range":1,"total_mobs":1.0,"simultaneous_mobs":1.0,"ticks_between_spawn":1,"spawn_potentials":
           [{"weight":1,"data":{"entity":{"id":"spider"},"custom_spawn_rules":{}}}]}"#,
    );
    for (data, what) in [
        ("normal_config:\"minecraft:m16\"".to_owned(), "spider"),
        (format!("normal_config:{{{config},{}}}", potentials("spider")), "spider"),
        (format!("normal_config:{{{config},{}}}", potentials("tnt")), "tnt"),
        (format!("spawn_data:{spider},normal_config:{{{config}}}"), "spider"),
    ] {
        cmd(&mut p, &format!("setblock 6 -60 0 minecraft:trial_spawner[trial_spawner_state=active]{{{data}}}"));
        let came = |p: &Probe| if what == "tnt" { tnt(p) > 0 } else { !mobs(p, Kind::Spider).is_empty() };
        for _ in 0..400 {
            if came(&p) {
                break;
            }
            game_ticks(&mut p, 1);
        }
        assert!(came(&p), "trial spawner: {data}");
        cmd(&mut p, "setblock 6 -60 0 minecraft:air");
        clear(&mut p);
    }
    finish(p, dir);
}

/// What a marker carries never comes with it, so its UUID stops no spawner, whatever way the marker is
/// written. Before: written without namespace, it did.
#[test]
fn what_a_marker_carries_stops_no_spawner() {
    let (mut p, dir) = open("m16-marker-uuid");
    cmd(&mut p, "gamerule spawn_mobs true");
    cmd(&mut p, "summon minecraft:sheep 30.5 -60 0.5 {UUID:[I;1,2,3,4],NoAI:1b}");
    let marker = "{id:\"marker\",Passengers:[{id:\"cow\",UUID:[I;1,2,3,4]}]}";
    let data = format!("{{entity:{{id:\"minecraft:spider\",Passengers:[{marker}]}},custom_spawn_rules:{{}}}}");
    let at = [20, -60, 0];
    spawner(&mut p, at, &format!("SpawnCount:1s,SpawnData:{data}"));
    // A try in the ground places nothing.
    for _ in 0..20 {
        if mobs(&p, Kind::Spider).is_empty() {
            spawn_now(&mut p, at);
        }
    }
    assert_eq!(mobs(&p, Kind::Spider).len(), 1, "monster spawner");
    cmd(&mut p, "setblock 20 -60 0 minecraft:air");
    cmd(&mut p, "kill @e[type=spider]");
    game_ticks(&mut p, 25);
    let config = format!(
        "normal_config:{{spawn_range:1,total_mobs:1f,simultaneous_mobs:1f,ticks_between_spawn:1,\
         spawn_potentials:[{{weight:1,data:{data}}}]}}"
    );
    cmd(&mut p, &format!("setblock 6 -60 0 minecraft:trial_spawner[trial_spawner_state=active]{{{config}}}"));
    for _ in 0..400 {
        if !mobs(&p, Kind::Spider).is_empty() {
            break;
        }
        game_ticks(&mut p, 1);
    }
    assert_eq!(mobs(&p, Kind::Spider).len(), 1, "trial spawner");
    assert_eq!(mobs(&p, Kind::Cow).len(), 0, "what the marker carries stays out");
    finish(p, dir);
}
