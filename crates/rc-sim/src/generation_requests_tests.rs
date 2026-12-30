//! The request list of the generation thread: what is given up when the players move or the world
//! closes, what passes ahead, in which order the rest is made.
//!
//! No test depends on how fast the machine generates. The server tests use a generation thread
//! held before its first batch: it only starts once it receives the biome registry, sent when the
//! test decides. Until then every request stays in the list.

use std::time::{Duration, Instant};

use super::*;
use crate::dims::{END, NETHER, PORTAL_TICKET_LOADED_RADIUS};
use crate::generation::{Out, start_before_registries};
use crate::mobs::tests_spawn_paths::add_guest;
use crate::server::in_sent_view;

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

/// What waits without the server's thread waiting for it: held by a ticket, then the views.
fn others(g: &Gen) -> Vec<Pos> {
    let w = g.requests.lock();
    w.ticketed.iter().chain(&w.others).copied().collect()
}

fn ticketed(g: &Gen) -> HashSet<Pos> {
    g.requests.lock().ticketed.iter().copied().collect()
}

fn command(s: &mut Server, text: &str) {
    let src = s.server_source();
    let _ = s.perform(src, text);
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
        start_before_registries(&s.data, &s.world, &s.wgs, &s.dim.name, s.dim.height).expect("generation thread");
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

/// Chunk `p` is sent to a player in chunk `center`, or kept loaded around it.
fn wanted_from(s: &Server, center: Pos, view: i32, p: Pos) -> bool {
    in_sent_view(center, view, p) || s.in_loaded_square(center, p)
}

fn end(s: Server, dir: &std::path::Path, release: Release) {
    drop(release);
    drop(s);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn awaited_chunks_make_batches_of_their_own() {
    let list = Requests::default();
    list.add((0..30).map(|x| (x, 0)).collect(), Rank::View);
    // Two of them wanted at once, then a third nobody had asked for: the order of the list.
    list.pass_ahead(&[(29, 0), (7, 0), (99, 99)]);
    list.add(vec![(50, 50)], Rank::Awaited);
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
    list.add(asked.clone(), Rank::View);
    // Nobody moved: the order asked.
    assert_eq!(list.next_batch(4, ALL_ON), asked[..4]);
    let gone = list.follow(PerPlayer::from_slice(&[(30, 0)]), |p| (p.0 >= 20).then_some(Rank::View));
    assert_eq!(gone, asked[4..20], "exactly the requests nothing holds are given up");
    // At equal distance, the order asked.
    assert_eq!(list.next_batch(5, ALL_ON), [(30, 0), (29, 0), (31, 0), (28, 0), (32, 0)]);
    // A later request nearer than what waits passes before it.
    list.add(vec![(30, 1), (30, 40)], Rank::View);
    assert_eq!(list.next_batch(3, ALL_ON), [(30, 1), (27, 0), (33, 0)]);
}

/// The game queues the views by square rings around the player, not by true distance: the corner of
/// a ring comes before the middle of the next one's side. Within a ring, the order asked.
#[test]
fn a_view_is_made_ring_by_ring() {
    let list = Requests::default();
    list.follow(PerPlayer::from_slice(&[(5, 5)]), |_| Some(Rank::View));
    let mut asked = square((5, 5), 6);
    asked.sort_by_key(|p| (p.0 - 5).pow(2) + (p.1 - 5).pow(2));
    list.add(asked.clone(), Rank::View);
    let mut taken = Vec::new();
    while !list.is_empty() {
        taken.extend(list.next_batch(24, ALL_ON));
    }
    let mut rings = asked;
    rings.sort_by_key(|p| (p.0 - 5).abs().max((p.1 - 5).abs()));
    assert_eq!(taken, rings);
}

#[test]
fn two_players_are_served_together() {
    let list = Requests::default();
    list.add((0..10).chain(100..110).map(|x| (x, 0)).collect(), Rank::View);
    list.follow(PerPlayer::from_slice(&[(0, 0), (109, 0)]), |_| Some(Rank::View));
    assert_eq!(list.next_batch(4, ALL_ON), [(0, 0), (109, 0), (1, 0), (108, 0)]);
}

#[test]
fn the_players_square_is_a_batch_of_its_own_when_asked() {
    let apart = RequestPaths { player_square_apart: true, ..ALL_ON };
    for (paths, first) in [(ALL_ON, 24), (apart, 9)] {
        let list = Requests::default();
        list.add(square((5, 5), 4), Rank::View);
        list.follow(PerPlayer::from_slice(&[(5, 5)]), |_| Some(Rank::View));
        let batch = list.next_batch(24, paths);
        assert_eq!(batch.len(), first, "{paths:?}");
        assert!(square((5, 5), 1).iter().all(|p| batch[..9].contains(p)), "the player's square first");
        assert_eq!(list.next_batch(24, paths).len(), 24, "{paths:?}: full batches after it");
    }
}

/// A ticket's requests come before the views' however far they are, in the order asked; a batch they
/// do not fill goes on with the nearest of the views.
#[test]
fn a_tickets_chunks_come_before_the_views() {
    let list = Requests::default();
    list.add((0..10).map(|x| (x, 0)).collect(), Rank::View);
    list.add(vec![(900, 0), (500, 0)], Rank::Ticket);
    // One the view asked for becomes held by a ticket, one held no longer is but stays in view.
    let gone = list.follow(PerPlayer::from_slice(&[(9, 0)]), |p| match p.0 {
        900 | 2 => Some(Rank::Ticket),
        0 => None,
        _ => Some(Rank::View),
    });
    assert_eq!(gone, [(0, 0)]);
    assert_eq!(list.next_batch(5, ALL_ON), [(900, 0), (2, 0), (9, 0), (8, 0), (7, 0)]);
    list.pass_to_tickets(|p| p == (500, 0));
    assert_eq!(list.next_batch(2, ALL_ON), [(500, 0), (6, 0)]);
    list.pass_ahead(&[(1, 0)]);
    list.add(vec![(700, 0)], Rank::Ticket);
    assert_eq!(list.next_batch(9, ALL_ON), [(1, 0)], "the server's thread waits: before the tickets");
    assert_eq!(list.clear(), 4, "the tickets' requests are given up at closing too");
    assert!(list.is_empty());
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
    let wanted = |p: &Pos| wanted_from(&s, (FAR.0 + 2, FAR.1), s.view, *p);
    let kept: HashSet<Pos> = others(generator(&s)).into_iter().collect();
    assert_eq!(kept, view.iter().copied().filter(wanted).collect(), "exactly the chunks out of view are given up");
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

/// The square kept loaded around a player goes beyond what its client is sent: its corners stay
/// asked for when the players move, those of a guest included, and what lies beyond is given up.
#[test]
fn the_square_kept_loaded_around_a_player_stays_asked_for() {
    let (mut s, dir, release) = held_world("square");
    s.view = 6;
    s.pos = middle_of(FAR);
    let away = (0, -400);
    let _connection = add_guest(&mut s, "Guest", middle_of(away));
    let r = s.loaded_radius();
    let squares: HashSet<Pos> = [square(FAR, r), square(away, r)].concat().into_iter().collect();
    assert!(squares.iter().any(|&p| !in_sent_view(FAR, s.view, p) && p.0 > 100), "no corner beyond the view");
    s.ensure_loaded(&[square(FAR, r + 1), square(away, r + 1)].concat());
    s.generation_follows_players();
    assert_eq!(others(generator(&s)).into_iter().collect::<HashSet<Pos>>(), squares);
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

/// A far forced chunk, a portal's arrival and a flying pearl's surroundings are made before the
/// player's view, although each of its moves asks for nearer chunks: like the game, which sorts by
/// distance the views alone.
#[test]
fn tickets_do_not_wait_behind_the_view_of_a_moving_player() {
    let (mut s, dir, release) = held_world("tickets-first");
    let (forced, portal, pearl) = ((400, 0), (0, 400), (-400, 0));
    stand_in(&mut s, FAR);
    s.cmd.forced.insert(forced);
    s.load_forced_chunks(&[forced]);
    let world = s.dim.name.clone();
    s.place_portal_ticket(&world, middle_of(portal));
    s.proj.pearl_ticket(pearl, true);
    s.ensure_loaded(&square(pearl, 2));
    let held: Vec<Pos> = [square(forced, 2), square(portal, PORTAL_TICKET_LOADED_RADIUS), square(pearl, 2)].concat();
    for step in 1..4 {
        stand_in(&mut s, (FAR.0 + 3 * step, FAR.1));
    }
    let list = &generator(&s).requests;
    let mut taken = Vec::new();
    while taken.len() < held.len() {
        taken.extend(list.next_batch(held.len() - taken.len(), ALL_ON));
    }
    assert!(taken[..25].iter().all(|p| square(forced, 2).contains(p)), "not in the first batch: {taken:?}");
    assert_eq!(taken.iter().copied().collect::<HashSet<Pos>>(), held.iter().copied().collect(), "behind the view");
    assert_eq!(list.next_batch(1, ALL_ON), [(FAR.0 + 9, FAR.1)], "then the nearest of the view");
    end(s, &dir, release);
}

/// A ticket placed on chunks the view asked for earlier takes them out of its queue, whatever places
/// it.
#[test]
fn a_ticket_placed_in_a_waiting_view_does_not_wait_for_it() {
    let (mut s, dir, release) = held_world("ticket-in-view");
    s.view = 16;
    stand_in(&mut s, FAR);
    assert!(ticketed(generator(&s)).is_empty(), "a view alone holds no ticket");
    let (forced, portal, pearl) = ((FAR.0 + 11, FAR.1), (FAR.0 - 11, FAR.1), (FAR.0, FAR.1 + 11));
    let mut held: HashSet<Pos> = square(forced, 2).into_iter().collect();
    s.cmd.forced.insert(forced);
    s.load_forced_chunks(&[forced]);
    assert_eq!(ticketed(generator(&s)), held, "forced chunk");
    let world = s.dim.name.clone();
    s.place_portal_ticket(&world, middle_of(portal));
    held.extend(square(portal, PORTAL_TICKET_LOADED_RADIUS));
    assert_eq!(ticketed(generator(&s)), held, "portal");
    // The pearl enters the chunk at the end of its tick (its ticket applies at the next one).
    s.proj.pearl_ticket(pearl, false);
    s.generation_follows_tickets();
    held.extend(square(pearl, 2));
    assert_eq!(ticketed(generator(&s)), held, "pearl");
    end(s, &dir, release);
}

/// The chunks of `list` come back from the generation thread.
fn made(s: &mut Server, list: &[Pos]) {
    let g = s.generator.as_mut().expect("generator");
    g.requests.pass_ahead(list);
    while !g.requests.lock().awaited.is_empty() {
        g.requests.next_batch(24, ALL_ON);
    }
    for c in list {
        assert!(g.pending.remove(c), "{c:?} was not asked for");
    }
}

/// Like the game's, a pearl's or a portal's ticket does not count down while generation works
/// around its chunk: until every chunk it had asked for is made, not its own or its nearest ones
/// alone, and while another chunk whose making relies on it is under way.
#[test]
fn a_ticket_does_not_count_down_while_generation_works_around_it() {
    let (mut s, dir, release) = held_world("ticket-end");
    let (portal, pearl) = ((0, 400), (-400, 0));
    let world = s.dim.name.clone();
    s.place_portal_ticket(&world, middle_of(portal));
    s.proj.pearl_ticket(pearl, true);
    s.ensure_loaded(&square(pearl, 2));
    let mut now = 0;
    let mut purge = |s: &mut Server, times: usize| {
        for _ in 0..times {
            s.purge_tickets(now);
            now += 1;
        }
        (!s.portal_tickets.is_empty(), !s.proj.tickets.is_empty())
    };
    // Longer than both tickets last, each time.
    assert_eq!(purge(&mut s, 400), (true, true), "ended before anything was made");
    made(&mut s, &square(portal, 2));
    made(&mut s, &square(pearl, 1));
    assert_eq!(purge(&mut s, 400), (true, true), "ended before their last ring was made");
    let ring = |c: Pos, r: i32| -> Vec<Pos> {
        square(c, r).into_iter().filter(|p| (p.0 - c.0).abs().max((p.1 - c.1).abs()) == r).collect()
    };
    made(&mut s, &ring(portal, 3));
    made(&mut s, &ring(pearl, 2));
    // Forced chunks being made: eleven chunks away their making relies on the pearl's, twelve not.
    let (near_pearl, off_portal) = ((pearl.0 + 11, 0), (portal.0 + 12, portal.1));
    s.cmd.forced.extend([near_pearl, off_portal]);
    s.ensure_loaded(&[near_pearl, off_portal]);
    // Asked for by a view alone and not started: no ticket in the game yet.
    let of_a_view = (portal.0 + 5, portal.1);
    s.ensure_loaded(&[of_a_view]);
    assert_eq!(others(generator(&s)).last(), Some(&of_a_view));
    assert_eq!(purge(&mut s, 200), (true, true), "the pearl's ticket ended beside a chunk under way");
    // Started: it counts.
    s.generator.as_mut().expect("generator").requests.pass_ahead(&[of_a_view]);
    assert_eq!(purge(&mut s, 400), (true, true), "the portal's ticket ended beside a chunk under way");
    made(&mut s, &[of_a_view]);
    // What was left of each: 300 - 200 and 40, then the purge that removes it.
    assert_eq!(purge(&mut s, 100), (true, true), "counted down meanwhile");
    assert_eq!(purge(&mut s, 1), (false, true), "the portal's ticket does not end");
    made(&mut s, &[near_pearl]);
    assert_eq!(purge(&mut s, 40), (false, true), "counted down meanwhile");
    assert_eq!(purge(&mut s, 1), (false, false), "the pearl's ticket does not end");
    end(s, &dir, release);
}

/// The dragon fight starts under a player who does not move, once its view was asked for at the
/// arrival: the arena no longer waits for that view. It stays asked for while another player fights
/// on, and is given up with the end of the fight, nobody changing chunk.
#[test]
fn the_dragon_fight_takes_its_arena_out_of_the_waiting_view() {
    let (mut s, dir, home_release) = held_world("dragon");
    s.move_current_player_to_world(END);
    let release = hold_generator(&mut s);
    s.view = 16;
    let fight_ticks = |s: &mut Server| {
        for _ in 0..20 {
            s.fight_tick();
        }
    };
    stand_in(&mut s, (6, 0));
    let arena: HashSet<Pos> = square((0, 0), 9).into_iter().collect();
    let asked: HashSet<Pos> = others(generator(&s)).into_iter().collect();
    assert!(arena.is_subset(&asked) && asked.len() > arena.len(), "the view asks for the arena");
    assert!(ticketed(generator(&s)).is_empty(), "a view alone holds no ticket");
    fight_ticks(&mut s);
    assert!(s.mobs.end.fight.as_ref().is_some_and(|f| f.has_players()), "no fight");
    assert_eq!(ticketed(generator(&s)), arena, "the arena waits behind the view");
    let _connection = add_guest(&mut s, "Guest", middle_of((0, 0)));
    s.lan.as_mut().expect("LAN open").guests[0].ctx.as_mut().expect("guest").client_world = END.into();
    fight_ticks(&mut s);
    stand_in(&mut s, FAR);
    fight_ticks(&mut s);
    assert_eq!(ticketed(generator(&s)), arena, "given up although the guest fights on");
    s.lan.as_mut().expect("LAN open").guests[0].ctx.as_mut().expect("guest").pos = middle_of((0, -400));
    fight_ticks(&mut s);
    let left = others(generator(&s));
    assert!(ticketed(generator(&s)).is_empty() && !left.is_empty(), "the fight ended, the host's view stays");
    assert!(left.iter().all(|p| !arena.contains(p)), "the arena is still made after the fight");
    drop(home_release);
    end(s, &dir, release);
}

/// The rule that lets spectators generate, changed by the host while a guest spectates another
/// world: what waited there for that guest alone is given up at once and its next sendings ask for
/// nothing, but still give it what is there, behind more missing chunks than a batch holds. The rule
/// back, its view is asked for again.
#[test]
fn a_changed_spectator_rule_reaches_every_world() {
    let (mut s, dir, release) = held_world("rule-worlds");
    s.game_mode = 0;
    stand_in(&mut s, FAR);
    let hosts = others(generator(&s)).len();
    let loaded = (3, -400);
    let release_nether = s.in_world(NETHER, |s| {
        // With those around it, without which a chunk is sent to nobody.
        s.load_now(&square(loaded, 1));
        hold_generator(s)
    });
    let _connection = add_guest(&mut s, "Guest", middle_of((0, -400)));
    let guest_sends = |s: &mut Server| {
        s.lan.as_mut().expect("LAN open").guests[0].chunks.acked(9.0);
        s.as_guest(0, |s| {
            s.update_tracking();
            s.send_chunks();
            s.load_zone();
            (s.sent.iter().copied().collect::<Vec<Pos>>(), s.queue.len())
        })
    };
    let guest = s.lan.as_mut().expect("LAN open").guests[0].ctx.as_mut().expect("guest");
    guest.client_world = NETHER.into();
    guest.game_mode = 3;
    s.in_world(NETHER, |s| s.ensure_loaded(&square((0, -400), 1)));
    let nether = |s: &mut Server| s.in_world(NETHER, |s| others(generator(s)).len());
    s.generation_follows_players_everywhere();
    assert_eq!(nether(&mut s), 9, "the guest's view is held");
    command(&mut s, "gamerule minecraft:spectators_generate_chunks false");
    assert_eq!(nether(&mut s), 0, "still made for a spectator who generates nothing");
    for _ in 0..3 {
        let (sent, waiting) = guest_sends(&mut s);
        assert_eq!(nether(&mut s), 0, "asked for again by the sending to the spectator");
        assert_eq!(sent, [loaded], "the chunk already there does not reach the spectator");
        assert!(waiting > 9, "{waiting} chunks left to wait: fewer than a batch");
    }
    command(&mut s, "gamerule minecraft:spectators_generate_chunks true");
    guest_sends(&mut s);
    let asked = s.in_world(NETHER, |s| others(generator(s)));
    assert!(square((0, -400), 1).iter().all(|p| asked.contains(p)), "not asked for again: {asked:?}");
    assert_eq!(others(generator(&s)).len(), hosts, "the host is no spectator");
    drop(release_nether);
    end(s, &dir, release);
}

/// A command brought the player into a world during that world's tick: hidden until its end, the
/// player keeps what it sees from its real place.
#[test]
fn a_hidden_player_keeps_its_view() {
    let (mut s, dir, release) = held_world("hidden");
    stand_in(&mut s, FAR);
    let asked = others(generator(&s)).len();
    assert!(asked > 0);
    s.with_player_absent(Server::generation_follows_players);
    assert_eq!(others(generator(&s)).len(), asked, "given up from the place the player is hidden at");
    end(s, &dir, release);
}

/// The other ends of what holds a chunk, no player moving: `/forceload remove`, a spectator who
/// generates nothing, a shorter view, a dead player removed from the world.
#[test]
fn what_nothing_holds_any_more_is_given_up_at_once() {
    let (mut s, dir, release) = held_world("let-go");
    s.game_mode = 0;
    let forced = (400, 0);
    for removal in ["forceload remove 6400 0", "forceload remove all"] {
        s.cmd.forced.insert(forced);
        s.load_forced_chunks(&[forced]);
        assert_eq!(others(generator(&s)).len(), 25);
        command(&mut s, removal);
        assert!(others(generator(&s)).is_empty(), "{removal}");
    }
    s.view = 6;
    stand_in(&mut s, FAR);
    let wide = others(generator(&s)).len();
    s.on_view_request(3);
    let kept = others(generator(&s));
    assert!(!kept.is_empty() && kept.len() < wide, "shorter view: {} of {wide}", kept.len());
    assert!(kept.iter().all(|&p| wanted_from(&s, FAR, 3, p)), "shorter view: {kept:?}");
    let in_view = kept.iter().filter(|&&p| in_sent_view(FAR, 3, p)).count();
    command(&mut s, "gamerule minecraft:spectators_generate_chunks false");
    assert_eq!(others(generator(&s)).len(), kept.len(), "not a spectator");
    s.set_game_mode(3);
    assert!(others(generator(&s)).is_empty(), "spectator");
    command(&mut s, "gamerule minecraft:spectators_generate_chunks true");
    s.send_chunks();
    assert_eq!(others(generator(&s)).len(), in_view, "spectator who generates: the view asked again");
    command(&mut s, "gamerule minecraft:spectators_generate_chunks false");
    assert!(others(generator(&s)).is_empty(), "rule changed under a spectator");
    s.set_game_mode(0);
    s.send_chunks();
    assert_eq!(others(generator(&s)).len(), in_view, "back from spectator: the view asked again");
    s.life.vit.dead = true;
    s.life.vit.death_time = 20;
    s.player_leaves_the_world();
    assert!(others(generator(&s)).is_empty(), "dead player removed");
    end(s, &dir, release);
}

/// A chunk on its way through the read thread, meanwhile read on the spot by another caller then
/// given up by the generator: the late batch does not adopt it a second time.
#[test]
fn a_late_read_of_a_chunk_given_up_is_thrown_away() {
    let (mut s, dir, release) = held_world("late-read");
    let p = (400, 400);
    crate::loader::ADOPTED.with(|a| a.borrow_mut().clear());
    let mut l = crate::loader::Loader::start(s.data.clone(), s.states.clone()).expect("read thread");
    l.want(&s.dim, &[p]);
    s.loader = Some(l);
    s.ensure_loaded(&[p]);
    s.generation_follows_players();
    assert!(generator(&s).gave_up(p) && !s.chunks.contains_key(&p), "nothing holds it: given up");
    let t0 = Instant::now();
    while s.loader.as_ref().is_some_and(|l| l.pending.contains(&p)) {
        assert!(t0.elapsed() < GUARD, "anti-hang guard: the read never came");
        std::thread::sleep(Duration::from_millis(2));
        s.poll_loader();
    }
    assert_eq!(crate::loader::ADOPTED.with(|a| a.borrow().clone()), [p], "adopted twice: its entities doubled");
    assert!(!s.chunks.contains_key(&p), "in the map without any request: it would pass for missing");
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

/// `load_now` (portal search, respawn, `/place`) itself passes before the view asked for earlier: the
/// first batch the generator takes is what the server's thread waits for, alone.
#[test]
fn a_chunk_loaded_now_does_not_wait_behind_the_view() {
    let (mut s, dir, release) = held_world("load-now");
    s.ensure_loaded(&square(FAR, 3));
    let awaited = (0, 300);
    let (requests, biomes) = (generator(&s).requests.clone(), biomes(&s));
    // Freed once the server has asked for the chunk, wherever it put it in the list.
    let listed = move || {
        let w = requests.lock();
        [&w.awaited, &w.ticketed, &w.others].iter().any(|q| q.contains(&awaited))
    };
    let freed = std::thread::spawn(move || {
        let t0 = Instant::now();
        while !listed() && t0.elapsed() < GUARD {
            std::thread::sleep(Duration::from_millis(2));
        }
        let _ = release.send(biomes);
        release
    });
    s.load_now(&[awaited]);
    let release = freed.join().expect("helper thread");
    assert!(matches!(s.chunks.get(&awaited), Some(Some(_))), "the chunk is there when the wait ends");
    let first = generator(&s).requests.lock().taken.first().cloned();
    assert_eq!(first, Some(vec![awaited]), "made behind the view, or along with it");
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
