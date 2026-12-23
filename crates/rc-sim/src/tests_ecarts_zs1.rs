//! What lives around the players: the rules of the ticking zones on every setting of the view and
//! simulation distances, in a world already explored farther than the view (nothing is unloaded
//! here, so the rules alone keep the far chunks still). `docs/specs/server-mobs.md`, "Ranges
//! (chunk tickets)". Fresh flat worlds (`tests_g3f13::open`).

use crate::blocks::probe::{Probe, state_string};
use crate::blocks::ticks::TickingChunks;
use crate::mobs::species::Kind;
use crate::mobs::tests_spawn_paths::add_guest;
use crate::server::Server;
use crate::tests_g3f13::{finish, open};

fn cmd(p: &mut Probe, c: &str) {
    let src = p.s.server_source();
    let (ok, _) = p.s.perform(src, c);
    assert!(ok, "command refused: {c}");
}

/// The square of chunks within `r` of `center` present in the world: light copies of a flat
/// chunk (only their presence matters).
fn fill(p: &mut Probe, center: (i32, i32), r: i32) {
    let mut model = p.s.chunks.get(&(0, 0)).and_then(Clone::clone).expect("chunk (0, 0)");
    model.sky.clear();
    model.block.clear();
    model.block_entities.clear();
    for x in center.0 - r..=center.0 + r {
        for z in center.1 - r..=center.1 + r {
            let mut c = model.clone();
            (c.x, c.z) = (x, z);
            p.s.chunks.insert((x, z), Some(c));
        }
    }
}

/// Chunks living right now: [scheduled ticks and block entities, random ticks, mobs].
pub(crate) fn living(s: &Server) -> [usize; 3] {
    let centers = s.sim_centers();
    let ticking = s.ticking_chunks(&centers, true);
    let random = s.random_tick_chunks(&ticking, &centers).len();
    let TickingChunks::Sorted(blocks) = ticking else { panic!("chunks not listed") };
    let corner = |c: &(i32, i32)| [c.0 * 16, 0, c.1 * 16];
    let block_entities = s.chunks.keys().filter(|c| s.ticking_at(corner(c))).count();
    assert_eq!(block_entities, blocks.len(), "block entities and scheduled ticks disagree");
    let middle = |c: &(i32, i32)| [f64::from(c.0 * 16 + 8), -60.0, f64::from(c.1 * 16 + 8)];
    let mobs = s.chunks.keys().filter(|c| s.entity_ticks_at(middle(c))).count();
    [blocks.len(), random, mobs]
}

/// Living chunks of the game for each pair of settings, everything around being loaded: the
/// blocks up to min(view, simulation) + 1, the random ticks up to min(view + 1, simulation), the
/// mobs up to min(view, simulation), and a simulation distance of 32 reaching no farther than 31.
/// Before: 729 and 625 chunks whatever the view, one ring too many at 32.
#[test]
fn living_chunks_of_each_setting() {
    let (mut p, dir) = open("zs1-counts");
    fill(&mut p, (0, 0), 36);
    let table = [
        ((12, 12), [729, 625, 625]),
        ((8, 12), [361, 361, 289]),
        ((5, 12), [169, 169, 121]),
        ((2, 12), [49, 49, 25]),
        ((8, 5), [169, 121, 121]),
        ((8, 6), [225, 169, 169]),
        ((16, 12), [729, 625, 625]),
        ((32, 12), [729, 625, 625]),
        ((32, 32), [4225, 3969, 3969]),
    ];
    for ((view, simulation), expected) in table {
        (p.s.view, p.s.sim_dist) = (view, simulation);
        assert_eq!(living(&p.s), expected, "view {view}, simulation {simulation}");
    }
    finish(p, dir);
}

/// The view lowered from 12 to 8 in game: the chunks left behind stop at once, though they stay
/// in memory. Before: 729 chunks of blocks went on living.
#[test]
fn a_lowered_view_stops_the_chunks_left_behind() {
    let (mut p, dir) = open("zs1-lowered");
    fill(&mut p, (0, 0), 16);
    p.s.sim_dist = 12;
    p.s.on_view_request(12);
    assert_eq!(living(&p.s), [729, 625, 625]);
    p.s.on_view_request(8);
    assert_eq!(living(&p.s), [361, 361, 289]);
    finish(p, dir);
}

/// A guest far from the host has around it the zone of the host's view, whatever view it asked
/// for, and whoever is installed: its own world ticks with it installed. Before: the guest's own
/// view (2 here) ruled its mobs and the mob caps while it was installed.
#[test]
fn a_guest_has_the_zone_of_the_host_view() {
    let (mut p, dir) = open("zs1-guest");
    fill(&mut p, (0, 0), 15);
    fill(&mut p, (100, 0), 15);
    (p.s.view, p.s.sim_dist) = (12, 12);
    let _keep = add_guest(&mut p.s, "Guest", [1608.5, -60.0, 8.5]);
    let everyone = [2 * 729, 2 * 625, 2 * 625];
    assert_eq!(living(&p.s), everyone, "host installed");
    let counted = |s: &Server| {
        let centers = s.sim_centers();
        s.chunks.keys().filter(|&&c| s.entities_loaded_at(c, &centers)).count()
    };
    assert_eq!(counted(&p.s), 2 * 841, "chunks whose mobs count for the caps, host installed");
    p.s.as_guest(0, |s| {
        assert_eq!(s.view, 2, "setup: the guest asked for a view of 2");
        assert_eq!(living(s), everyone, "guest installed");
        assert_eq!(counted(s), 2 * 841, "chunks whose mobs count for the caps, guest installed");
    });
    p.s.lan_close();
    finish(p, dir);
}

/// View 2, simulation 12, chunks 3 and 4 both visited before: in chunk 3 (view + 1) the water
/// spreads and the cactus ages; one chunk farther, nothing moves. Before: both lived.
#[test]
fn a_farm_beyond_the_view_waits() {
    let (mut p, dir) = open("zs1-farm");
    (p.s.view, p.s.sim_dist) = (2, 12);
    cmd(&mut p, "gamerule minecraft:random_tick_speed 300");
    for x in [56, 72] {
        cmd(&mut p, &format!("setblock {x} -60 8 minecraft:water"));
        cmd(&mut p, &format!("setblock {x} -61 -4 minecraft:sand"));
        cmd(&mut p, &format!("setblock {x} -60 -4 minecraft:cactus"));
    }
    for _ in 0..60 {
        p.s.tick_level_blocks(false);
        p.s.time += 1;
    }
    let at = |p: &Probe, pos| state_string(&p.s, p.s.get(pos));
    assert!(at(&p, [57, -60, 8]).starts_with("minecraft:water"), "the water of chunk 3 did not spread");
    assert_ne!(at(&p, [56, -60, -4]), "minecraft:cactus[age=0]", "the cactus of chunk 3 did not age");
    assert_eq!(at(&p, [73, -60, 8]), "minecraft:air", "the water of chunk 4 spread");
    assert_eq!(at(&p, [72, -60, -4]), "minecraft:cactus[age=0]", "the cactus of chunk 4 aged");
    finish(p, dir);
}

/// Chunks around a force-loaded one beyond the view: its neighbours get their random ticks only
/// where the simulation distance of a player reaches them. Before: only the forced chunk itself,
/// or everything within the simulation distance.
#[test]
fn random_ticks_around_a_forced_chunk() {
    let (mut p, dir) = open("zs1-forced");
    (p.s.view, p.s.sim_dist) = (2, 12);
    p.s.cmd.forced.insert((8, 0));
    p.s.cmd.forced.insert((20, 0));
    let centers = p.s.sim_centers();
    let random = |c| p.s.chunk_entity_ticking(c, &centers);
    assert!(random((8, 0)) && random((9, 1)) && random((7, -1)), "forced chunk within the simulation distance");
    assert!(!random((10, 0)) && !random((6, 0)), "two chunks from the forced one");
    assert!(random((20, 0)) && !random((19, 0)) && !random((21, 0)), "forced chunk out of the simulation distance");
    finish(p, dir);
}

/// View 5, simulation 12, everything loaded around: 165 chunks see their inhabited time grow
/// (view + 1, within 128 blocks), as the game's list of spawning chunks. Before: 193.
#[test]
fn inhabited_time_follows_the_view() {
    let (mut p, dir) = open("zs1-inhabited");
    fill(&mut p, (0, 0), 10);
    p.s.pos = [8.0, -60.0, 8.0];
    p.s.sim_dist = 12;
    for (view, expected) in [(5, 165), (12, 193)] {
        p.s.view = view;
        for c in p.s.chunks.values_mut().flatten() {
            c.inhabited_time = 0;
        }
        p.s.natural_spawn_tick();
        let grown = p.s.chunks.values().flatten().filter(|c| c.inhabited_time == 1).count();
        assert_eq!(grown, expected, "view {view}");
    }
    finish(p, dir);
}

/// Natural spawns at night with a view of 3, everything around loaded: mobs appear up to 3 chunks
/// away and never farther, groups that spread included. Before: up to 8 chunks, where they stayed
/// frozen and filled the mob cap.
#[test]
fn natural_spawns_stay_within_the_view() {
    let (mut p, dir) = open("zs1-spawns");
    let around: Vec<(i32, i32)> = (-9..=9).flat_map(|x| (-9..=9).map(move |z| (x, z))).collect();
    p.s.load_now(&around);
    (p.s.view, p.s.sim_dist) = (3, 12);
    cmd(&mut p, "gamerule minecraft:spawn_mobs true");
    cmd(&mut p, "time set midnight");
    // Away from the world spawn, which natural spawns avoid.
    p.s.level.spawn_dimension = "minecraft:the_nether".into();
    let mut by_distance = [0usize; 10];
    for _ in 0..600 {
        p.s.natural_spawn_tick();
        for slot in 0..p.s.mobs.list.len() {
            let Some(m) = p.s.mobs.list.take(slot) else { continue };
            let [x, _, z] = m.block_pos();
            by_distance[(x >> 4).abs().max((z >> 4).abs()) as usize] += 1;
        }
        p.s.mobs.drop_empty_slots();
    }
    assert!(by_distance[3] > 10, "no spawn at the edge of the view: {by_distance:?}");
    assert_eq!(by_distance[4..], [0; 6], "spawns beyond the view: {by_distance:?}");
    finish(p, dir);
}

/// A zombie 160 blocks away. Beyond the view, its chunk is unloaded in the game: it stays.
/// Within the view, it goes, frozen beyond the simulation distance or not. Before: it vanished
/// whatever the view.
#[test]
fn a_mob_beyond_the_view_does_not_despawn() {
    let (mut p, dir) = open("zs1-despawn");
    p.s.load_now(&[(9, 0), (10, 0), (11, 0)]);
    let z = p.s.new_mob(Kind::Zombie, [168.5, -60.0, 8.5], 0.0);
    let id = z.id;
    p.s.add_mob(z);
    (p.s.view, p.s.sim_dist) = (4, 12);
    p.s.mobs_tick();
    assert!(p.s.mob_ref(id).is_some(), "despawned beyond the view");
    (p.s.view, p.s.sim_dist) = (12, 2);
    p.s.mobs_tick();
    assert!(p.s.mob_ref(id).is_none(), "still there, 160 blocks away within the view");
    finish(p, dir);
}

/// Two creatures without AI against each other across the edge of the simulation distance: a
/// frozen cow is not pushed, so the living one meets nobody and neither moves; a horse, whose rule
/// ignores the chunk, takes the push even frozen; once both chunks live, the cows push each other.
/// Before: a frozen cow stored a push every tick and left with all of them at once.
#[test]
fn a_frozen_creature_is_not_pushed() {
    for (kind, simulation, pushed) in [(Kind::Cow, 2, false), (Kind::Horse, 2, true), (Kind::Cow, 3, true)] {
        let (mut p, dir) = open(&format!("zs1-push-{kind:?}-{simulation}"));
        p.s.sim_dist = simulation;
        let mut place = |kind, x| {
            let mut m = p.s.new_mob(kind, [x, -60.0, 8.5], 0.0);
            (m.no_ai, m.persistent) = (true, true);
            let id = m.id;
            p.s.add_mob(m);
            id
        };
        // Chunk 2 lives, chunk 3 only from a simulation distance of 3.
        let pair = [place(Kind::Cow, 47.7), place(kind, 48.1)];
        for _ in 0..10 {
            p.s.mobs_tick();
        }
        for id in pair {
            let m = p.s.mob_ref(id).expect("creature");
            let moved = m.vel[0] != 0.0 || ![47.7, 48.1].contains(&m.pos()[0]);
            assert_eq!(moved, pushed, "{kind:?}, simulation {simulation}: {:?} at {:?}", m.vel, m.pos());
        }
        finish(p, dir);
    }
}

/// A sculk sensor on the last ring of chunks whose blocks tick (simulation 2: chunk 3) is ticked,
/// but the chunks beyond it are not: a vibration reaches it and waits, then is heard as soon as
/// they are. Before: heard at once.
#[test]
fn a_vibration_waits_for_the_chunks_around_the_sensor() {
    let (mut p, dir) = open("zs1-sensor");
    p.s.sim_dist = 2;
    cmd(&mut p, "setblock 56 -60 8 minecraft:sculk_sensor");
    p.s.vib_force_schedule([56, -60, 8], "minecraft:step", [54.5, -59.5, 8.5], None);
    let tick = |p: &mut Probe, n: i32| {
        for _ in 0..n {
            p.s.time += 1;
            p.s.tick_block_entities();
        }
        state_string(&p.s, p.s.get([56, -60, 8]))
    };
    let waiting = tick(&mut p, 20);
    assert!(waiting.contains("sculk_sensor_phase=inactive"), "heard at the edge of the simulation: {waiting}");
    p.s.sim_dist = 3;
    let heard = tick(&mut p, 1);
    assert!(heard.contains("sculk_sensor_phase=active"), "not heard once the chunks live: {heard}");
    finish(p, dir);
}

/// A piston's event asks for the simulation distance alone, not the view: queued two chunks
/// beyond the view, it runs; out of the simulation distance, it waits and runs on return.
#[test]
fn block_events_ignore_the_view() {
    for (view, simulation, extended) in [(2, 12, true), (8, 2, false)] {
        let (mut p, dir) = open(&format!("zs1-events-{view}"));
        (p.s.view, p.s.sim_dist) = (view, simulation);
        cmd(&mut p, "setblock 72 -60 8 minecraft:redstone_block");
        cmd(&mut p, "setblock 73 -60 8 minecraft:piston[facing=up]");
        p.s.tick_level_blocks(false);
        let state = |p: &Probe| state_string(&p.s, p.s.get([73, -60, 8]));
        let done = |p: &Probe| state(p).contains("extended=true");
        assert_eq!(done(&p), extended, "view {view}, simulation {simulation}: {}", state(&p));
        p.s.sim_dist = 12;
        p.s.tick_level_blocks(false);
        assert!(done(&p), "event lost: {}", state(&p));
        finish(p, dir);
    }
}

/// The zombified piglins of a Nether portal: a spectator (host or guest) within 5 chunks counts as
/// long as it holds tickets, one chunk farther it no longer does, while another player counts up to
/// 128 blocks. Before: a spectator never counted.
#[test]
fn a_spectator_near_a_portal_counts() {
    let (mut p, dir) = open("zs1-portal");
    // Portal in chunk (0, 0), of center (8, 8).
    let portal = [3, -60, 12];
    let near = [("8 blocks away", [16.5, -60.0, 8.5]), ("5 chunks away in a corner", [95.9, -60.0, -79.9])];
    let six_chunks = [96.1, -60.0, 8.5];
    let check = |p: &mut Probe, place: &dyn Fn(&mut Probe, i32, [f64; 3])| {
        for rule in [false, true] {
            cmd(p, &format!("gamerule minecraft:spectators_generate_chunks {rule}"));
            for (label, pos) in near {
                place(p, 3, pos);
                assert_eq!(p.s.player_close_for_spawning(portal), rule, "spectator {label}, rule {rule}");
            }
            place(p, 3, six_chunks);
            assert!(!p.s.player_close_for_spawning(portal), "spectator 6 chunks away, rule {rule}");
            place(p, 0, six_chunks);
            assert!(p.s.player_close_for_spawning(portal), "player 6 chunks away, rule {rule}");
        }
    };
    check(&mut p, &|p, mode, pos| (p.s.game_mode, p.s.pos) = (mode, pos));
    (p.s.game_mode, p.s.pos) = (0, [1000.5, -60.0, 8.5]);
    let _keep = add_guest(&mut p.s, "Guest", six_chunks);
    check(&mut p, &|p, mode, pos| {
        let guest = p.s.lan.as_mut().and_then(|l| l.guests.last_mut()?.ctx.as_mut()).expect("guest");
        (guest.game_mode, guest.pos) = (mode, pos);
    });
    p.s.lan_close();
    finish(p, dir);
}

/// Feet on a ladder: a cow holds on and is not pushable; horses, llamas and camels never climb and,
/// like the parrot, stay pushable. Before: none was pushable and the horses climbed.
#[test]
fn horses_and_parrots_on_a_ladder_stay_pushable() {
    let (mut p, dir) = open("zs1-ladder");
    cmd(&mut p, "setblock 8 -60 8 minecraft:ladder");
    for (kind, climbs, pushable) in [
        (Kind::Cow, true, false),
        (Kind::Parrot, true, true),
        (Kind::Horse, false, true),
        (Kind::Llama, false, true),
        (Kind::Camel, false, true),
        (Kind::Phantom, false, true),
        (Kind::Ghast, false, true),
        (Kind::HappyGhast, false, true),
    ] {
        let m = p.s.new_mob(kind, [8.5, -60.0, 8.5], 0.0);
        assert_eq!((p.s.on_climbable(&m), p.s.mob_pushable(&m)), (climbs, pushable), "{kind:?}");
    }
    finish(p, dir);
}
