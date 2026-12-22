//! The chunks loaded around the players: the whole square where something lives, not only the disc
//! their clients are sent (`zone_loading.rs`, `docs/specs/integrated-server.md`, § 3.4). Real loop
//! turns of the server on fresh flat worlds (`tests_g3f13::open`).

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use hashbrown::HashSet;

use crate::blocks::probe::{Probe, state_string};
use crate::mobs::tests_spawn_paths::add_guest;
use crate::server::{Server, in_sent_view};
use crate::tests_ecarts_zs1::living;
use crate::tests_g3f13::{finish, open, reopen};
use crate::tickrate::Schedule;

type Pos = (i32, i32);

fn cmd(p: &mut Probe, c: &str) -> bool {
    let src = p.s.server_source();
    p.s.perform(src, c).0
}

fn generating(s: &Server) -> bool {
    s.generator.as_ref().is_some_and(|g| !g.pending.is_empty())
}

/// Runs `turn` until a turn asks for no chunk and none is awaited. The clock only stops a hung test.
fn until_loaded(p: &mut Probe, mut turn: impl FnMut(&mut Probe)) {
    let started = Instant::now();
    loop {
        let before = p.s.chunks.len();
        turn(p);
        if generating(&p.s) {
            std::thread::sleep(Duration::from_millis(1));
        } else if p.s.chunks.len() == before {
            return;
        }
        assert!(started.elapsed().as_secs() < 300, "anti-hang guard: {} chunks after 300 s", p.s.chunks.len());
    }
}

/// Loop turns of the server until everything is loaded. The game is paused (the chunks load all the
/// same): the state of the world does not depend on the number of turns.
fn load_paused(p: &mut Probe) {
    p.s.paused.store(true, Ordering::Release);
    p.s.turn_without_sleep = true;
    p.s.autosave = u64::MAX;
    let (mut clock, mut last) = (Schedule::new(Instant::now()), Instant::now());
    until_loaded(p, |p| assert!(p.s.run_turn(&mut clock, &mut last), "world closed"));
}

/// The square of chunks within `r` of `center`.
fn square(center: Pos, r: i32) -> impl Iterator<Item = Pos> {
    (center.0 - r..=center.0 + r).flat_map(move |x| (center.1 - r..=center.1 + r).map(move |z| (x, z)))
}

fn loaded(s: &Server, c: Pos) -> bool {
    s.chunks.get(&c).is_some_and(Option::is_some)
}

/// Every chunk the game keeps alive lives, without the player having moved, whatever the settings
/// and when they change in game: blocks up to min(view, simulation) + 1, random ticks up to
/// min(view + 1, simulation), entities up to min(view, simulation). Before, at 12 and 12: 533, 533
/// and 585, the corners of the square being left out.
#[test]
fn the_whole_square_lives_without_moving() {
    let (mut p, dir) = open("zs2-counts");
    let table = [
        ((5, 12), [169, 169, 121]),
        ((8, 12), [361, 361, 289]),
        ((12, 12), [729, 625, 625]),
        ((16, 12), [729, 625, 625]),
        ((16, 14), [961, 841, 841]),
    ];
    for ((view, simulation), expected) in table {
        p.s.on_view_request(view);
        p.s.sim_req.store(simulation, Ordering::Release);
        load_paused(&mut p);
        assert_eq!(living(&p.s), expected, "view {view}, simulation {simulation}");
        assert_eq!(p.s.living_chunks(), expected, "performance log, view {view}, simulation {simulation}");
    }
    finish(p, dir);
}

/// The corners are asked for once the client has its whole view, a few at a time, and the client
/// never hears of them; the square follows the player.
#[test]
fn the_corners_come_after_the_view_and_are_not_sent() {
    let (mut p, dir) = open("zs2-order");
    p.s.sim_dist = 7;
    p.s.sim_req.store(7, Ordering::Release);
    p.s.on_view_request(7);
    let _ = p.take_events();
    let mut center = (0, 0);
    for step in [0, 3] {
        center.0 += step;
        p.s.pos[0] += f64::from(16 * step);
        crate::loader::ADOPTED.with(|a| a.borrow_mut().clear());
        load_paused(&mut p);
        let shown = |c: &Pos| in_sent_view(center, 7, *c);
        let asked = crate::loader::ADOPTED.with(|a| a.borrow().clone());
        let corners = asked.iter().position(|c| !shown(c)).expect("corners asked for");
        assert!(asked[corners..].iter().all(|c| !shown(c)), "a corner asked for before a chunk to show");
        assert!(square(center, 9).all(|c| loaded(&p.s, c)), "square not loaded around {center:?}");
        let sent: HashSet<Pos> = p.s.sent.iter().copied().collect();
        assert_eq!(sent, square(center, 9).filter(shown).collect(), "chunks the client holds");
        for e in p.take_events() {
            if let rc_client::Event::Chunk(c) = e {
                assert!(shown(&(c.x, c.z)), "corner ({}, {}) sent", c.x, c.z);
            }
        }
    }
    // The square and no more: 19 × 19 chunks, then 3 columns further, and what `open` loaded.
    let around = |c: &Pos| square((0, 0), 9).any(|q| q == *c) || square((3, 0), 9).any(|q| q == *c);
    assert_eq!(p.s.chunks.keys().filter(|c| !around(c)).count(), 0, "chunks loaded out of the square");
    // One turn asks for few of them.
    p.s.pos[0] += 16.0 * 50.0;
    let (mut clock, mut last) = (Schedule::new(Instant::now()), Instant::now());
    crate::loader::ADOPTED.with(|a| a.borrow_mut().clear());
    until_loaded(&mut p, |p| {
        let asked = || crate::loader::ADOPTED.with(|a| a.borrow().iter().filter(|c| !in_sent_view((53, 0), 7, **c)).count());
        let before = asked();
        assert!(p.s.run_turn(&mut clock, &mut last), "world closed");
        assert!(asked() - before <= 16, "{} corners read in one turn", asked() - before);
    });
    finish(p, dir);
}

/// A world opened again away from a farm: without going near it, its hopper empties into the chest
/// and its cactus grows, both next to the corner of the square. Before, nothing moved there until
/// the player went by.
#[test]
fn a_farm_in_a_corner_works_in_a_world_opened_again() {
    let (mut p, dir) = open("zs2-farm");
    p.s.load_now(&square((6, 6), 2).collect::<Vec<_>>());
    for c in [
        "gamerule minecraft:random_tick_speed 1500",
        "setblock 100 -60 100 minecraft:chest",
        "setblock 100 -59 100 minecraft:hopper{Items:[{Slot:0b,id:\"minecraft:stone\",count:2}]}",
        "setblock 84 -61 84 minecraft:sand",
        "setblock 84 -60 84 minecraft:cactus",
    ] {
        assert!(cmd(&mut p, c), "command refused: {c}");
    }
    p.s.save(true);
    let data = p.s.data.clone();
    drop(p);

    let mut p = reopen(&dir, data);
    assert!(!loaded(&p.s, (6, 6)) && !loaded(&p.s, (5, 5)), "setup: the farm is not loaded at the opening");
    (p.s.view, p.s.sim_dist) = (5, 5);
    p.s.sim_req.store(5, Ordering::Release);
    assert!(!in_sent_view((0, 0), 5, (6, 6)), "setup: the hopper is out of what the client is sent");
    load_paused(&mut p);
    p.s.paused.store(false, Ordering::Release);
    let (mut clock, mut last) = (Schedule::new(Instant::now()), Instant::now());
    for _ in 0..60 {
        assert!(p.s.run_turn(&mut clock, &mut last), "world closed");
    }
    assert!(cmd(&mut p, "execute if items block 100 -60 100 container.0 minecraft:stone[count=2]"), "hopper stopped");
    let at = |p: &Probe, y| state_string(&p.s, p.s.get([84, y, 84]));
    let grown = at(&p, -59).starts_with("minecraft:cactus") || at(&p, -60) != "minecraft:cactus[age=0]";
    assert!(grown, "cactus stopped: {}", at(&p, -60));
    finish(p, dir);
}

/// A guest far from the host, with a shorter view and a connection that takes nothing: the square
/// around it is that of the host's view all the same, and it is only sent its own disc. Before: the
/// zone of its own view, growing as it was sent.
#[test]
fn a_guest_has_the_whole_square_of_the_host_view() {
    let (mut p, dir) = open("zs2-guest");
    p.s.on_view_request(8);
    p.s.sim_dist = 8;
    p.s.sim_req.store(8, Ordering::Release);
    load_paused(&mut p);
    let alone = [361, 289, 289];
    assert_eq!(living(&p.s), alone, "host alone");
    let _keep = add_guest(&mut p.s, "Guest", [1608.5, -60.0, 8.5]);
    fn guest(s: &mut Server) -> &mut crate::lan::Guest {
        &mut s.lan.as_mut().expect("LAN open").guests[0]
    }
    guest(&mut p.s).ctx.as_mut().expect("guest state").view = 4;
    until_loaded(&mut p, |p| {
        // Never dropped for its silence, whatever the machine's clock says.
        guest(&mut p.s).net.keep_time = Some(Instant::now() + Duration::from_secs(3600));
        p.s.poll_gen();
        p.s.lan_tick();
    });
    assert_eq!(living(&p.s), alone.map(|n| 2 * n), "host and guest");
    assert!(square((100, 0), 10).all(|c| loaded(&p.s, c)), "square around the guest");
    let sent = &guest(&mut p.s).ctx.as_ref().expect("guest state").sent;
    assert!(!sent.is_empty() && sent.len() <= 9, "{} chunks sent to a silent connection", sent.len());
    assert!(sent.iter().all(|&c| in_sent_view((100, 0), 4, c)), "chunks out of the guest's view sent");
    p.s.lan_close();
    finish(p, dir);
}

/// `spectators_generate_chunks` false: a spectator loads nothing, neither its view nor the square,
/// host or guest. The guest is still sent the chunks another player loaded, though nearer ones are
/// missing. Before: a guest loaded its view, and the missing chunks would have held back the others.
#[test]
fn a_spectator_who_loads_nothing_gets_no_square() {
    let (mut p, dir) = open("zs2-spectator");
    assert!(cmd(&mut p, "gamerule minecraft:spectators_generate_chunks false"));
    p.s.on_view_request(5);
    p.s.game_mode = 3;
    let at_first: HashSet<Pos> = p.s.chunks.keys().copied().collect();
    p.s.paused.store(true, Ordering::Release);
    p.s.turn_without_sleep = true;
    let (mut clock, mut last) = (Schedule::new(Instant::now()), Instant::now());
    for _ in 0..3 {
        assert!(p.s.run_turn(&mut clock, &mut last), "world closed");
    }
    assert_eq!(p.s.chunks.keys().copied().collect::<HashSet<_>>(), at_first, "loaded by the spectating host");

    // Chunks up to x = 9 are there: five of them (x = 9, z from -2 to 2) are in the guest's view, behind
    // more missing ones than a first batch holds.
    let _keep = add_guest(&mut p.s, "Guest", [12.0 * 16.0 + 8.5, -60.0, 8.5]);
    fn guest(s: &mut Server) -> &mut crate::lan::Guest {
        &mut s.lan.as_mut().expect("LAN open").guests[0]
    }
    guest(&mut p.s).ctx.as_mut().expect("guest state").game_mode = 3;
    for _ in 0..3 {
        guest(&mut p.s).net.keep_time = Some(Instant::now() + Duration::from_secs(3600));
        p.s.lan_tick();
    }
    assert_eq!(p.s.chunks.keys().copied().collect::<HashSet<_>>(), at_first, "loaded by the spectating guest");
    let sent = &guest(&mut p.s).ctx.as_ref().expect("guest state").sent;
    assert_eq!(*sent, (-2..=2).map(|z| (9, z)).collect(), "chunks the guest is sent");

    // Out of spectator mode, it loads its square.
    guest(&mut p.s).ctx.as_mut().expect("guest state").game_mode = 1;
    until_loaded(&mut p, |p| {
        guest(&mut p.s).net.keep_time = Some(Instant::now() + Duration::from_secs(3600));
        p.s.poll_gen();
        p.s.lan_tick();
    });
    assert!(square((12, 0), 7).all(|c| loaded(&p.s, c)), "square around the guest");
    p.s.lan_close();
    finish(p, dir);
}
