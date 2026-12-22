//! The request list of the generation thread: what is given up when the players move or the world
//! closes, what passes ahead, in which order the rest is made.
//!
//! No test depends on how fast the machine generates. The server tests use a generation thread
//! held before its first batch: it only starts once it receives the biome registry, sent when the
//! test decides. Until then every request stays in the list.

use std::time::{Duration, Instant};

use super::*;
use crate::dims::NETHER;
use crate::generation::{Out, start_before_registries};
use crate::mobs::tests_spawn_paths::add_guest;

/// Anti-hang guard of the waits (never the normal path).
const GUARD: Duration = Duration::from_secs(300);
/// Chunk far from the spawn, at the corner of four region files: a view around it reads all four.
const FAR: Pos = (320, 320);

const ALL_ON: RequestPaths =
    RequestPaths { follow_players: true, awaited_first: true, abandoned_at_close: true, player_square_apart: false };

/// Sends the biome registry the held generation thread waits for.
type Release = crossbeam_channel::Sender<Vec<String>>;

fn square(center: Pos, r: i32) -> Vec<Pos> {
    (center.0 - r..=center.0 + r).flat_map(|x| (center.1 - r..=center.1 + r).map(move |z| (x, z))).collect()
}

fn middle_of((x, z): Pos) -> [f64; 3] {
    [f64::from(x) * 16.0 + 8.5, 100.0, f64::from(z) * 16.0 + 8.5]
}

fn others(g: &Gen) -> Vec<Pos> {
    g.requests.lock().others.iter().copied().collect()
}

fn ahead(g: &Gen) -> Vec<Pos> {
    g.requests.lock().awaited.iter().copied().collect()
}

fn generator(s: &Server) -> &Gen {
    s.generator.as_ref().expect("generator")
}

/// The generator of the world the server works in replaced by one held before its first batch.
fn hold_generator(s: &mut Server) -> Release {
    s.stop_gen();
    let (mut g, release) =
        start_before_registries(&s.data, &s.world, &s.dim.name, s.dim.height).expect("generation thread");
    g.paths = ALL_ON;
    s.generator = Some(g);
    release
}

fn biomes(s: &Server) -> Vec<String> {
    s.regs.entries("minecraft:worldgen/biome").to_vec()
}

/// New flat world without structures (quick to generate), its generator held; view distance 2.
fn held_world(tag: &str) -> (Server, std::path::PathBuf, Release) {
    let data = Arc::new(rc_testdata::version_data().expect("26.3 data missing (rc-data cache and client jar)"));
    crate::registries::client_jar(&data).expect("26.3 client jar missing");
    let dir = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-gen-requests-{tag}-{}", std::process::id())));
    let mut w = crate::newworld::NewWorld::new(tag);
    w.seed = 20_261_222;
    w.preset = crate::newworld::Preset::Flat;
    w.generate_structures = false;
    crate::newworld::create_world(&dir, &data, &w).expect("world creation");
    let mut s = crate::portal_tests::open_world(&dir, data);
    let release = hold_generator(&mut s);
    (s, dir, release)
}

/// The player goes to chunk `c`: its view follows and what it lacks is requested, as in a turn.
fn stand_in(s: &mut Server, c: Pos) {
    s.pos = middle_of(c);
    s.update_tracking();
    s.send_chunks();
}

fn end(s: Server, dir: &std::path::Path, release: Release) {
    drop(release);
    drop(s);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn awaited_chunks_make_batches_of_their_own() {
    let list = Requests::default();
    list.add((0..30).map(|x| (x, 0)).collect(), false);
    // Two of them wanted at once, then a third nobody had asked for: the order of the list.
    list.pass_ahead(&[(29, 0), (7, 0), (99, 99)]);
    list.add(vec![(50, 50)], true);
    assert_eq!(list.next_batch(24, ALL_ON), [(7, 0), (29, 0), (50, 50)], "the awaited ones alone");
    let next = list.next_batch(24, ALL_ON);
    assert_eq!(next.len(), 24);
    assert!(!next.contains(&(7, 0)) && !next.contains(&(29, 0)), "an awaited chunk made twice");
    assert_eq!(list.next_batch(24, ALL_ON).len(), 4);
    assert!(list.is_empty());
}

#[test]
fn a_moved_player_gets_the_nearest_chunks_first() {
    let list = Requests::default();
    let asked: Vec<Pos> = (0..40).map(|x| (x, 0)).collect();
    list.add(asked.clone(), false);
    // Nobody moved: the order asked.
    assert_eq!(list.next_batch(4, ALL_ON), asked[..4]);
    let gone = list.follow(PerPlayer::from_slice(&[(30, 0)]), |p| p.0 >= 20);
    assert_eq!(gone, asked[4..20], "exactly the requests nothing holds are given up");
    // At equal distance, the order asked.
    assert_eq!(list.next_batch(5, ALL_ON), [(30, 0), (29, 0), (31, 0), (28, 0), (32, 0)]);
    // A later request nearer than what waits passes before it.
    list.add(vec![(30, 1), (30, 40)], false);
    assert_eq!(list.next_batch(3, ALL_ON), [(30, 1), (27, 0), (33, 0)]);
}

#[test]
fn two_players_are_served_together() {
    let list = Requests::default();
    list.add((0..10).chain(100..110).map(|x| (x, 0)).collect(), false);
    list.follow(PerPlayer::from_slice(&[(0, 0), (109, 0)]), |_| true);
    assert_eq!(list.next_batch(4, ALL_ON), [(0, 0), (109, 0), (1, 0), (108, 0)]);
}

#[test]
fn the_players_square_is_a_batch_of_its_own_when_asked() {
    let apart = RequestPaths { player_square_apart: true, ..ALL_ON };
    for (paths, first) in [(ALL_ON, 24), (apart, 9)] {
        let list = Requests::default();
        list.add(square((5, 5), 4), false);
        list.follow(PerPlayer::from_slice(&[(5, 5)]), |_| true);
        let batch = list.next_batch(24, paths);
        assert_eq!(batch.len(), first, "{paths:?}");
        assert!(square((5, 5), 1).iter().all(|p| batch[..9].contains(p)), "the player's square first");
        assert_eq!(list.next_batch(24, paths).len(), 24, "{paths:?}: full batches after it");
    }
}

/// The first request of a view goes from the nearest chunk to the farthest although its files are
/// read region by region.
#[test]
fn a_new_view_is_generated_from_the_nearest_chunk() {
    let (mut s, dir, release) = held_world("nearest");
    stand_in(&mut s, FAR);
    let distance = |p: &Pos| (p.0 - FAR.0).pow(2) + (p.1 - FAR.1).pow(2);
    let asked = others(generator(&s));
    assert!(asked.len() >= 25, "the view is requested ({} chunks)", asked.len());
    let regions: HashSet<Pos> = asked.iter().map(|p| (p.0 >> 5, p.1 >> 5)).collect();
    assert_eq!(regions.len(), 4, "the view crosses four regions");
    assert!(asked.is_sorted_by_key(distance), "not from the nearest to the farthest: {asked:?}");
    end(s, &dir, release);
}

/// The player leaves before its chunks were started: they are given up, and asked for again, without
/// a second read of their files, when it comes back.
#[test]
fn chunks_out_of_view_are_given_up_then_asked_again_without_a_second_read() {
    let (mut s, dir, release) = held_world("left");
    crate::loader::ADOPTED.with(|a| a.borrow_mut().clear());
    stand_in(&mut s, FAR);
    let view: HashSet<Pos> = others(generator(&s)).into_iter().collect();
    let swaps = s.chunk_map_swaps;
    // Two chunks east: part of the view stays.
    s.pos = middle_of((FAR.0 + 2, FAR.1));
    s.update_tracking();
    let seen = |p: &Pos| in_sent_view((FAR.0 + 2, FAR.1), s.view, *p);
    let kept: HashSet<Pos> = others(generator(&s)).into_iter().collect();
    assert_eq!(kept, view.iter().copied().filter(seen).collect(), "exactly the chunks out of view are given up");
    assert!(!kept.is_empty() && kept.len() < view.len());
    assert_eq!(generator(&s).pending, kept);
    for p in view.difference(&kept) {
        assert!(!s.chunks.contains_key(p), "{p:?} given up but still in the map: it would pass for missing");
    }
    assert_ne!(s.chunk_map_swaps, swaps, "the memos on the chunk map must be told");
    // Far away, then back.
    stand_in(&mut s, (FAR.0 + 100, FAR.1));
    assert!(others(generator(&s)).iter().all(|p| p.0 > FAR.0 + 50), "nothing of the first view left");
    stand_in(&mut s, FAR);
    let again: HashSet<Pos> = others(generator(&s)).into_iter().collect();
    assert_eq!(again, view, "the whole view asked for again");
    assert!(view.iter().all(|p| matches!(s.chunks.get(p), Some(None))));
    let mut read = crate::loader::ADOPTED.with(|a| a.borrow().clone());
    let reads = read.len();
    read.sort_unstable();
    read.dedup();
    assert_eq!(read.len(), reads, "a chunk's files were read twice: its entities would be doubled");
    end(s, &dir, release);
}

/// Old path (`RUSTCRAFT_OPT_GENERATION_FOLLOWS_PLAYERS=0`): every request stays.
#[test]
fn nothing_is_given_up_with_the_switch_off() {
    let (mut s, dir, release) = held_world("switch-off");
    s.generator.as_mut().expect("generator").paths.follow_players = false;
    stand_in(&mut s, FAR);
    let first: HashSet<Pos> = others(generator(&s)).into_iter().collect();
    stand_in(&mut s, (FAR.0 + 100, FAR.1));
    let both: HashSet<Pos> = others(generator(&s)).into_iter().collect();
    assert!(both.is_superset(&first) && both.len() > first.len());
    end(s, &dir, release);
}

/// Forced chunks, a portal's arrival (its ticket not applied yet), a flying pearl's ticket and the
/// view of a guest keep their requests when the host goes away.
#[test]
fn tickets_and_other_players_keep_their_chunks() {
    let (mut s, dir, release) = held_world("tickets");
    let (forced, portal, pearl, guest) = ((400, 0), (0, 400), (-400, 0), (0, -400));
    s.cmd.forced.insert(forced);
    s.load_forced_chunks(&[forced]);
    let world = s.dim.name.clone();
    s.place_portal_ticket(&world, middle_of(portal));
    s.proj.pearl_ticket(pearl, true);
    s.ensure_loaded(&square(pearl, 2));
    let _connection = add_guest(&mut s, "Guest", middle_of(guest));
    s.as_guest(0, |s| {
        s.update_tracking();
        let view = s.queue.clone();
        s.ensure_loaded(&view);
    });
    let mut held: HashSet<Pos> = others(generator(&s)).into_iter().collect();
    for (what, list) in [("forced", square(forced, 2)), ("portal", square(portal, 3)), ("pearl", square(pearl, 2))] {
        assert!(list.iter().all(|p| held.contains(p)), "{what}: requested");
    }
    assert!(held.contains(&guest), "the guest's view: requested");
    // Asked for once without any ticket: nothing holds it.
    s.ensure_loaded(&[(400, 400)]);
    stand_in(&mut s, FAR);
    let now: HashSet<Pos> = others(generator(&s)).into_iter().collect();
    assert!(held.is_subset(&now), "given up although held: {:?}", held.difference(&now).collect::<Vec<_>>());
    assert!(!now.contains(&(400, 400)), "kept although nothing holds it");
    // The guest gone, its view goes too; the tickets stay.
    s.lan_leave(0);
    held.retain(|&p| !in_sent_view(guest, 2, p));
    let now: HashSet<Pos> = others(generator(&s)).into_iter().collect();
    assert!(!now.contains(&guest), "the view of a guest who left is still made");
    assert!(held.is_subset(&now));
    end(s, &dir, release);
}

/// The player goes to another world: what waited in the one it left is given up, forced chunks
/// aside.
#[test]
fn the_world_left_gives_up_the_players_view() {
    let (mut s, dir, release) = held_world("world-left");
    let home = s.dim.name.clone();
    let forced = (400, 0);
    s.cmd.forced.insert(forced);
    s.load_forced_chunks(&[forced]);
    stand_in(&mut s, FAR);
    s.move_current_player_to_world(NETHER);
    let left = s.in_world(&home, |s| others(generator(s)));
    let mut want = square(forced, 2);
    want.sort_unstable();
    let mut got = left.clone();
    got.sort_unstable();
    assert_eq!(got, want, "only the forced chunks are still made in the world left");
    end(s, &dir, release);
}

/// The chunks the server waits for are made before the view requested earlier.
#[test]
fn the_chunk_the_server_waits_for_is_made_first() {
    let (mut s, dir, release) = held_world("awaited");
    s.ensure_loaded(&square(FAR, 3));
    // One of the view's, and one never asked for.
    let awaited = [(FAR.0 + 3, FAR.1 + 3), (0, 300)];
    s.request_ahead(&awaited);
    assert_eq!(ahead(generator(&s)), awaited);
    s.ensure_loaded(&[(300, 0)]);
    assert_eq!(others(generator(&s)).last(), Some(&(300, 0)), "a later request does not pass ahead");
    release.send(biomes(&s)).expect("thread waiting");
    let mut first = Vec::new();
    while first.len() < 2 {
        match generator(&s).rx.recv_timeout(GUARD).expect("anti-hang guard: no output") {
            Out::Full(c, _) => first.push((c.x, c.z)),
            Out::Disabled(e) => panic!("generation: {e}"),
            _ => {}
        }
    }
    first.sort_unstable();
    let mut want = awaited.to_vec();
    want.sort_unstable();
    assert_eq!(first, want, "the awaited chunks come back before the others");
    s.abandon_generation();
    end(s, &dir, release);
}

/// The client leaves while chunks wait in two worlds: the closing makes none of them (the held
/// threads only start once the lists are empty: a closing that finished them would never end).
#[test]
fn closing_gives_up_what_no_batch_took() {
    let (mut s, dir, release) = held_world("closing");
    s.ensure_loaded(&square(FAR, 3));
    let release_nether = s.in_world(NETHER, |s| {
        let release = hold_generator(s);
        s.ensure_loaded(&square(FAR, 3));
        release
    });
    let home = s.dim.name.clone();
    let lists = [generator(&s).requests.clone(), s.in_world(NETHER, |s| generator(s).requests.clone())];
    let biomes = biomes(&s);
    let freed = std::thread::spawn(move || {
        let start = Instant::now();
        while !lists.iter().all(Requests::is_empty) && start.elapsed() < GUARD {
            std::thread::sleep(Duration::from_millis(2));
        }
        let given_up = lists.iter().all(Requests::is_empty);
        for r in [release, release_nether] {
            let _ = r.send(biomes.clone());
        }
        given_up
    });
    // The client is gone: the next turn closes the world.
    s.peer.packets = crossbeam_channel::unbounded().1;
    let mut clock = crate::tickrate::Schedule::new(Instant::now());
    assert!(!s.run_turn(&mut clock, &mut Instant::now()), "the world did not close");
    assert!(freed.join().expect("helper thread"), "anti-hang guard: the requests were never given up");
    for world in [home.as_str(), NETHER] {
        s.in_world(world, |s| {
            assert!(s.generator.is_none(), "{world}: generator still there");
            let made = square(FAR, 3).iter().filter(|p| matches!(s.chunks.get(*p), Some(Some(_)))).count();
            assert_eq!(made, 0, "{world}: chunks made while closing");
        });
    }
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Every chunk asked for is either made and handed over, or given up: none is lost between the
/// batch under way and the list.
#[test]
fn a_closing_during_a_batch_keeps_that_batch() {
    let (mut s, dir, release) = held_world("in-batch");
    let list = square(FAR, 4);
    s.ensure_loaded(&list);
    release.send(biomes(&s)).expect("thread waiting");
    // First output: a batch is under way or done.
    let t0 = Instant::now();
    while generator(&s).rx.is_empty() {
        assert!(t0.elapsed() < GUARD, "anti-hang guard: no output");
        std::thread::sleep(Duration::from_millis(2));
    }
    let left = s.abandon_generation();
    s.stop_gen();
    let made = list.iter().filter(|p| matches!(s.chunks.get(*p), Some(Some(_)))).count();
    assert!(made >= 24, "the batch under way was lost ({made} chunks made)");
    assert_eq!(made + left, list.len(), "{made} made, {left} given up");
    end(s, &dir, release);
}

/// `stop_gen` alone (the saves of the tests, a world stopped without closing) still finishes every
/// request, as does the closing with `RUSTCRAFT_OPT_GENERATION_ABANDONED_AT_CLOSE=0`.
#[test]
fn a_stop_without_giving_up_finishes_the_list() {
    let (mut s, dir, release) = held_world("finish");
    s.generator.as_mut().expect("generator").paths.abandoned_at_close = false;
    let list = square(FAR, 3);
    s.ensure_loaded(&list);
    assert_eq!(s.abandon_generation(), 0, "switch off: nothing given up");
    release.send(biomes(&s)).expect("thread waiting");
    s.stop_gen();
    assert!(list.iter().all(|p| matches!(s.chunks.get(p), Some(Some(_)))), "every request made");
    end(s, &dir, release);
}
