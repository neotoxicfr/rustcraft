//! What each player of an open world is told, by its own view: blocks and light around a guest far
//! from the host, vehicles, projectiles and crystals tracked player by player, the host's entity
//! distance setting, the view of a player removed after its death, what a chunk given to one
//! player shows to it alone. Fresh flat world: the 26.3 data cache and the client jar are required
//! (absent: FAILURE).

use crossbeam_channel::{Receiver, Sender};
use rc_client::{EntityEvent, Event};
use rc_proto::varint::read_varint;

use crate::blocks::probe::Probe;
use crate::mobs::recent::shrieker::Tracker;
use crate::other_dimension_send_tests::{new_world, run};

/// Where the guest far from the host stands (chunk (25, 25)), its chunks out of the host's view.
const FAR: [f64; 3] = [408.5, -60.0, 408.5];
const FAR_CHUNK: (i32, i32) = (25, 25);

pub(crate) struct Guest {
    packets: Receiver<Vec<u8>>,
    _keep: Sender<Vec<u8>>,
}

fn around(centre: (i32, i32), radius: i32) -> Vec<(i32, i32)> {
    let line = move || -radius..=radius;
    line().flat_map(|x| line().map(move |z| (centre.0 + x, centre.1 + z))).collect()
}

fn chunk_of(pos: [f64; 3]) -> (i32, i32) {
    ((pos[0].floor() as i32) >> 4, (pos[2].floor() as i32) >> 4)
}

/// Adds a guest in game at `pos`, holding the chunks within two of its own.
pub(crate) fn add_guest(p: &mut Probe, name: &str, pos: [f64; 3]) -> Guest {
    let centre = chunk_of(pos);
    p.s.load_now(&around(centre, 3));
    let (packets, keep) = crate::mobs::tests_spawn_paths::add_guest_with_packets(&mut p.s, name, pos);
    let ctx = p.s.lan.as_mut().and_then(|l| l.guests.last_mut()?.ctx.as_deref_mut()).expect("guest state");
    ctx.sent.extend(around(centre, 2));
    ctx.center = Some(centre);
    ctx.op = 4;
    let _ = packets.try_iter().count();
    Guest { packets, _keep: keep }
}

/// A flat world open to the network, the host at its middle holding the chunks within two of its
/// own.
pub(crate) fn open(tag: &str) -> (Probe, std::path::PathBuf) {
    let (mut p, dir) = new_world(tag);
    p.s.load_now(&around((0, 0), 3));
    p.s.sent.extend(around((0, 0), 2));
    p.s.view = 2;
    p.s.center = Some((0, 0));
    crate::nbtio::set(&mut p.s.rules, "minecraft:spawn_mobs", rc_proto::nbt::Nbt::Byte(0));
    let _ = p.take_events();
    (p, dir)
}

/// Whole server ticks: the host's world and the server-wide parts, then the guests, whose
/// keep-alive is never due (the number of ticks alone decides what happens).
pub(crate) fn step(p: &mut Probe, ticks: usize) {
    let never = std::time::Instant::now() + std::time::Duration::from_secs(10 * 365 * 24 * 3600);
    for _ in 0..ticks {
        for guest in p.s.lan.iter_mut().flat_map(|l| l.guests.iter_mut()) {
            guest.net.keep_time = Some(never);
        }
        p.s.game_tick();
        p.s.lan_guests_tick();
        p.s.tick += 1;
    }
}

/// Bodies of the packets `id` the guest received since the last call.
fn bodies(g: &Guest, id: i32) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    for packet in g.packets.try_iter() {
        let mut r = rc_proto::Reader::new(&packet);
        if read_varint(&mut r).ok() == Some(id) {
            out.push(packet[packet.len() - r.remaining()..].to_vec());
        }
    }
    out
}

/// What a client was told of entities: added at a place, removed.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Told {
    Added(i32, [f64; 3]),
    Removed(i32),
}

pub(crate) fn host_told(p: &Probe) -> Vec<Told> {
    let mut out = Vec::new();
    for e in p.take_events() {
        match e {
            Event::Entity(EntityEvent::Add(add)) => out.push(Told::Added(add.id, add.pos)),
            Event::Entity(EntityEvent::Remove(ids)) => out.extend(ids.into_iter().map(Told::Removed)),
            _ => {}
        }
    }
    out
}

pub(crate) fn guest_told(p: &Probe, g: &Guest) -> Vec<Told> {
    let ids = *p.s.peer.ids();
    let mut out = Vec::new();
    for packet in g.packets.try_iter() {
        let mut r = rc_proto::Reader::new(&packet);
        let id = read_varint(&mut r).expect("packet identifier");
        if id == ids.add_entity {
            let add = rc_packets::entity::read_add_entity(&mut r).expect("entity read back");
            out.push(Told::Added(add.id, add.pos));
        } else if id == ids.remove_entities {
            let gone = rc_packets::entity::read_remove_entities(&mut r).expect("removal read back");
            out.extend(gone.into_iter().map(Told::Removed));
        }
    }
    out
}

fn is_told_added(told: &[Told], id: i32) -> bool {
    told.iter().any(|t| matches!(t, Told::Added(of, _) if *of == id))
}

/// Cell and state of every single-block update the guest received.
fn guest_blocks(p: &Probe, g: &Guest) -> Vec<([i32; 3], u32)> {
    bodies(g, p.s.peer.ids().block_update)
        .iter()
        .map(|b| {
            let (at, state) =
                rc_packets::play::read_block_update(&mut rc_proto::Reader::new(b)).expect("block read back");
            ([at.x, at.y, at.z], state)
        })
        .collect()
}

fn is_block_event(e: &Event) -> bool {
    matches!(e, Event::BlockUpdate { .. } | Event::SectionUpdate { .. } | Event::LightUpdate { .. })
}

/// A guest out of the host's view breaks a block: it is told the cell is now air (its client had
/// put the block back at the acknowledgement, otherwise), and the host nothing. Fails on the code
/// before: the changes were filtered by the host's own chunks, so no player was told.
#[test]
fn a_guest_far_from_the_host_is_told_the_blocks_it_breaks() {
    let (mut p, _dir) = open("m09-far-blocks");
    let g = add_guest(&mut p, "Guest", FAR);
    step(&mut p, 2);
    let _ = (p.take_events(), g.packets.try_iter().count());
    let at = [410, -61, 409];
    let broke = p.s.as_player(Some(0), |s| {
        s.game_mode = 1;
        s.player_destroy_block(at)
    });
    assert!(broke, "setup: the guest breaks the block");
    step(&mut p, 1);
    assert_eq!(guest_blocks(&p, &g), [(at, 0)], "the cell is air on the guest's client");
    assert!(!p.take_events().iter().any(is_block_event), "nothing for the host");
}

/// A torch lit in a chunk on the border of the guest's view: the light of that chunk is sent to it,
/// its client missing the blocks around to work it out. The chunks inside its view, whichever is
/// lit, are sent no light: the client computes it, like the game. Fails on the code before (no light
/// at all out of the host's view).
#[test]
fn light_at_the_border_of_a_guests_view_reaches_it() {
    let (mut p, _dir) = open("m09-border-light");
    let g = add_guest(&mut p, "Guest", FAR);
    step(&mut p, 2);
    let torch = p.s.default_state("minecraft:torch");
    let light = p.s.peer.ids().light_update;
    let mut lit = |at: [i32; 3]| {
        let _ = g.packets.try_iter().count();
        p.s.set_block(at, torch, 3);
        step(&mut p, 2);
        let columns = |b: Vec<u8>| {
            let mut r = rc_proto::Reader::new(&b);
            (read_varint(&mut r).expect("x"), read_varint(&mut r).expect("z"))
        };
        bodies(&g, light).into_iter().map(columns).collect::<Vec<_>>()
    };
    let border = (FAR_CHUNK.0 + 2, FAR_CHUNK.1);
    let at_border = lit([border.0 * 16 + 8, -60, border.1 * 16 + 8]);
    assert!(at_border.contains(&border), "light of the border chunk: {at_border:?}");
    let on_border = |c: &(i32, i32)| (c.0 - FAR_CHUNK.0).abs().max((c.1 - FAR_CHUNK.1).abs()) == 2;
    assert!(at_border.iter().all(on_border), "the border alone: {at_border:?}");
    let in_the_middle = lit([FAR_CHUNK.0 * 16 + 8, -60, FAR_CHUNK.1 * 16 + 12]);
    assert!(in_the_middle.iter().all(on_border), "no light inside the view: {in_the_middle:?}");
}

/// `/fillbiome` around a guest far from the host: the guest alone is told the new biomes. Fails on
/// the code before: the chunks went to every player as soon as one held them.
#[test]
fn fill_biome_far_from_the_host_reaches_the_guest_alone() {
    let (mut p, _dir) = open("m09-fill-biome");
    let g = add_guest(&mut p, "Guest", FAR);
    step(&mut p, 2);
    let _ = (p.take_events(), g.packets.try_iter().count());
    let host = run(&mut p, "fillbiome 400 -64 400 415 -57 415 minecraft:desert");
    assert_eq!(bodies(&g, p.s.peer.ids().chunks_biomes).len(), 1, "the guest");
    assert!(!host.iter().any(|e| matches!(e, Event::ChunkBiomes(_))), "the host");
}

/// Vehicle, projectile and crystal by a guest far from the host: shown to that guest alone, moved
/// and taken away for it. Fails on the code before: whoever was installed decided for everybody,
/// so nobody was shown them there.
#[test]
fn vehicles_projectiles_and_crystals_follow_each_players_view() {
    let (mut p, _dir) = open("m09-objects");
    let g = add_guest(&mut p, "Guest", FAR);
    step(&mut p, 2);
    let kinds = ["minecart", "oak_boat", "end_crystal", "arrow"];
    for (n, kind) in kinds.iter().enumerate() {
        let _ = (p.take_events(), g.packets.try_iter().count());
        // By the guest, then by the host: each is shown its own.
        let _ = run(&mut p, &format!("summon minecraft:{kind} {} -59 411.5 {{NoGravity:1b}}", 402 + n));
        let far = p.s.next_entity;
        step(&mut p, 1);
        let guest = guest_told(&p, &g);
        assert!(is_told_added(&guest, far), "{kind}: the guest beside it: {guest:?}");
        let _ = run(&mut p, &format!("summon minecraft:{kind} {} -59 5.5 {{NoGravity:1b}}", 2 + n));
        let near = p.s.next_entity;
        assert_eq!(near, far + 1, "{kind}: one entity each");
        step(&mut p, 1);
        assert_eq!(guest_told(&p, &g), [], "{kind}: nothing of the host's surroundings for the guest");
        // The commands' selectors do not reach an arrow.
        match p.s.proj.list.iter_mut().find(|a| a.id == far) {
            Some(arrow) => arrow.removed = true,
            None => {
                let _ = run(&mut p, &format!("kill @e[type=minecraft:{kind},x=400,y=-64,z=400,dx=30,dy=30,dz=30]"));
            }
        }
        step(&mut p, 1);
        assert_eq!(guest_told(&p, &g), [Told::Removed(far)], "{kind}: taken away");
        assert!(!host_told(&p).contains(&Told::Removed(far)), "{kind}: the host never held it");
    }
}

/// A minecart held by the host and pushed on since its last send: a guest coming in sight is given
/// it at the place the host's client knows, from which the next moves are coded, and the host is
/// not told it again. Fails on the code before (one pairing for everybody: the guest who arrived
/// second was never shown it).
#[test]
fn a_second_observer_is_given_the_place_the_first_one_knows() {
    let (mut p, _dir) = open("m09-second-observer");
    let _ = run(&mut p, "summon minecraft:minecart 3.5 -60 3.5 {NoGravity:1b}");
    let cart = p.s.next_entity;
    step(&mut p, 1);
    // Ticks 1 and 2 of the network interval of 3: moved since the last send.
    let c = p.s.carts.list.iter_mut().flatten().find(|c| c.id == cart).expect("the cart");
    c.pos[0] += 0.75;
    let g = add_guest(&mut p, "Guest", [1.5, -60.0, 1.5]);
    let _ = p.take_events();
    p.s.carts_show();
    p.s.carts_track();
    assert_eq!(guest_told(&p, &g), [Told::Added(cart, [3.5, -60.0, 3.5])], "at the base the host holds");
    assert_eq!(host_told(&p), [], "nothing again for the host");
}

/// The host's entity distance setting scales how far every player is shown the entities, cut to a
/// whole block then capped by its view distance, like the game's integrated server. Fails on the
/// code before (fixed ranges).
#[test]
fn the_hosts_entity_distance_scales_the_tracking() {
    let (mut p, _dir) = open("m09-entity-distance");
    p.s.view = 16;
    p.s.sent.insert((6, 0));
    p.s.load_now(&[(6, 0)]);
    // 100 blocks away; a snow golem is tracked at 8 chunks (128 blocks).
    let _ = run(&mut p, "summon minecraft:snow_golem 100.5 -60 0.5 {NoAI:1b,NoGravity:1b,Invulnerable:1b}");
    let golem = p.s.next_entity;
    step(&mut p, 1);
    p.s.track_mobs();
    let _ = p.take_events();
    assert!(p.s.mobs.list.iter().any(|m| m.id == golem && m.track.seen()), "seen at 100 %");
    // 128 × 0.78 = 99.84: cut to 99 blocks, the golem at 100 is out of it.
    p.s.entity_distance = 0.78;
    p.s.track_mobs();
    assert_eq!(host_told(&p), [Told::Removed(golem)], "out of a shorter distance");
    p.s.entity_distance = 0.79;
    p.s.track_mobs();
    assert!(is_told_added(&host_told(&p), golem), "101 blocks: back in it");
    assert_eq!([p.s.shown_blocks(5), p.s.shown_blocks(8)], [63, 101], "cut, not rounded");
}

/// A host removed after its death holds no chunk nor entity any more: a cow summoned and a stone
/// laid in what was its view are told to the guest there, not to the host. Fails on the code
/// before: the dead host's view was kept so that the guests would still be told the world.
#[test]
fn a_removed_host_is_told_nothing_of_the_world() {
    let (mut p, _dir) = open("m09-removed-host");
    let g = add_guest(&mut p, "Guest", [1.5, -60.0, 1.5]);
    let _ = run(&mut p, "summon minecraft:minecart 3.5 -60 3.5 {NoGravity:1b}");
    let cart = p.s.next_entity;
    step(&mut p, 1);
    assert!(is_told_added(&guest_told(&p, &g), cart), "setup: the cart");
    assert!(p.s.hurt("minecraft:generic_kill", 1000.0) && p.s.life.vit.dead, "the host died");
    step(&mut p, 25);
    assert!(p.s.life.vit.removed_after_death(), "the host removed");
    assert!(host_told(&p).contains(&Told::Removed(cart)), "the cart leaves its client");
    assert!(!guest_told(&p, &g).contains(&Told::Removed(cart)), "and stays on the guest's");

    let stone = p.s.default_state("minecraft:stone");
    p.s.set_block([5, -60, 5], stone, 3);
    let mut events = run(&mut p, "summon minecraft:cow 5.5 -60 3.5 {NoAI:1b}");
    let cow = p.s.next_entity;
    step(&mut p, 1);
    events.extend(p.take_events());
    let of_the_cow = |e: &Event| matches!(e, Event::Entity(EntityEvent::Add(a)) if a.id == cow);
    assert!(!events.iter().any(|e| is_block_event(e) || of_the_cow(e)), "nothing for the host");
    let packets: Vec<Vec<u8>> = g.packets.try_iter().collect();
    let has = |id: i32| packets.iter().any(|b| read_varint(&mut rc_proto::Reader::new(b)).ok() == Some(id));
    assert!(has(p.s.peer.ids().add_entity) && has(p.s.peer.ids().block_update), "both for the guest");
}

/// A chunk given to a guest shows its armor stand to that guest alone, at the place the host's
/// client knows. Fails on the code before: every player was announced it again (its old entity
/// replaced on the host's client).
#[test]
fn a_chunk_given_to_a_guest_announces_its_decorations_to_it_alone() {
    let (mut p, _dir) = open("m09-decorations");
    let _ = run(&mut p, "summon minecraft:armor_stand 3.5 -60 3.5 {NoGravity:1b}");
    let stand = p.s.next_entity;
    step(&mut p, 1);
    let g = add_guest(&mut p, "Guest", [1.5, -60.0, 1.5]);
    let _ = p.take_events();
    p.s.as_player(Some(0), |s| s.show_entities((0, 0)));
    assert_eq!(guest_told(&p, &g), [Told::Added(stand, [3.5, -60.0, 3.5])]);
    assert_eq!(host_told(&p), [], "the host holds it already");
}

/// A guest who joins is told the items and orbs on the ground, where the other clients know them.
/// Fails on the code before: no orb, and the items at their place of the moment.
#[test]
fn a_guest_who_joins_is_told_the_orbs_and_items_on_the_ground() {
    let (mut p, _dir) = open("m09-ground");
    let g = add_guest(&mut p, "Guest", [1.5, -60.0, 1.5]);
    let _ = run(&mut p, "summon minecraft:experience_orb -14.5 -60 -14.5 {Value:3}");
    let orb = p.s.next_entity;
    let _ = run(&mut p, "summon minecraft:item -14.5 -60 14.5 {Item:{id:\"minecraft:stone\"}}");
    let item = p.s.next_entity;
    step(&mut p, 1);
    let known = [p.s.life.orbs[0].pos, p.s.life.drops[0].pos];
    // Moved since the last send.
    p.s.life.drops[0].pos[0] += 0.5;
    let _ = g.packets.try_iter().count();
    p.s.as_player(Some(0), |s| {
        s.reannounce_items_to_current_client();
        s.reannounce_orbs();
    });
    let told = guest_told(&p, &g);
    assert!(is_told_added(&told, orb), "the orb: {told:?}");
    let at = |id: i32| told.iter().find_map(|t| matches!(t, Told::Added(of, _) if *of == id).then(|| t.clone()));
    assert!(matches!(at(item), Some(Told::Added(_, pos)) if (pos[0] - known[1][0]).abs() < 0.3), "{told:?}, {known:?}");
}

fn guest_ctx(p: &mut Probe, seat: usize) -> &mut super::ctx::PlayerCtx {
    p.s.lan.as_mut().and_then(|l| l.guests[seat].ctx.as_deref_mut()).expect("guest state")
}

/// Phantoms are drawn for a guest who has not slept for ages, a conduit looks for wet players:
/// each player of the world is installed in turn, and the one the world was ticking with (a guest,
/// the host being in the Nether) is installed again after. Fails on the code before: nobody was,
/// and the rest of that world's tick went to the host's client.
#[test]
fn effects_on_every_player_leave_the_ticking_guest_installed() {
    let (mut p, _dir) = open("m09-installed-guest");
    let _g = add_guest(&mut p, "Guest", [0.5, 80.0, 0.5]);
    let _ = run(&mut p, "time set midnight");
    guest_ctx(&mut p, 0).prog.stats.set("minecraft:custom", "minecraft:time_since_rest", i32::MAX);
    let mut host = p.s.player_source();
    host.level = 4;
    let (moved, _) = p.s.perform(host, "execute in minecraft:the_nether run tp @s 0.5 80 0.5");
    assert!(moved && p.s.dim.name == crate::dims::NETHER, "setup: the host in the Nether");
    let installed = p.s.as_guest(0, |s| {
        s.mobs.phantom_next = 1;
        s.phantom_spawner_tick();
        let after_phantoms = s.installed_seat();
        s.conduit_effects([0, 80, 0], 42);
        (after_phantoms, s.installed_seat())
    });
    assert_eq!(installed, (Some(0), Some(0)));
}

/// A guest in the End who has not slept for ages draws no phantom, neither there nor in the
/// overworld whose night it is. Fails on the code before: the guest's draws ran in its own world.
#[test]
fn phantoms_ignore_a_guest_of_another_world() {
    let (mut p, _dir) = open("m09-phantoms");
    let _ = run(&mut p, "time set midnight");
    let _ = run(&mut p, "difficulty hard");
    let _g = add_guest(&mut p, "Guest", [0.5, 100.0, 0.5]);
    p.s.in_world(crate::dims::END, |s| s.load_now(&[(-1, -1), (-1, 0), (0, -1), (0, 0)]));
    let phantoms = |s: &crate::server::Server| s.mobs.of_kind(crate::mobs::species::Kind::Phantom).count();
    let mut draw = |world: &str| {
        let ctx = guest_ctx(&mut p, 0);
        ctx.client_world = world.to_owned();
        ctx.prog.stats.set("minecraft:custom", "minecraft:time_since_rest", i32::MAX);
        p.s.game_mode = 3;
        for _ in 0..60 {
            p.s.mobs.phantom_next = 1;
            p.s.phantom_spawner_tick();
        }
        (phantoms(&p.s), p.s.in_world(crate::dims::END, |s| phantoms(s)))
    };
    assert_eq!(draw(crate::dims::END), (0, 0), "the guest in the End");
    assert!(draw(crate::dims::OVERWORLD).0 > 0, "the guest in the overworld: phantoms");
}

/// A block growing under two players (snow piling up) lifts both, spectators aside. Fails on the
/// code before: the player whose turn it is not stayed in the block.
#[test]
fn a_growing_block_lifts_every_player_on_it() {
    let (mut p, _dir) = open("m09-lifted");
    let names = ["Guest", "Watcher"];
    let _guests: Vec<Guest> = names.iter().map(|n| add_guest(&mut p, n, [0.6, -60.0, 0.6])).collect();
    guest_ctx(&mut p, 1).game_mode = 3;
    p.s.pos = [0.4, -60.0, 0.4];
    p.s.push_entities_up([0, -60, 0], 0.0, 0.5);
    let heights = [p.s.pos[1], guest_ctx(&mut p, 0).pos[1], guest_ctx(&mut p, 1).pos[1]];
    let expected = [p.s.teleport.is_some(), guest_ctx(&mut p, 0).teleport.is_some(), guest_ctx(&mut p, 1).teleport.is_some()];
    assert_eq!(expected, [true, true, false], "teleports under way; heights {heights:?}");
}

/// The guest of `seat` holds map `map` in its first hotbar slot; the pumpkin on its head or not.
fn hold_map(p: &mut Probe, seat: usize, map: i32, pumpkin: bool) {
    let mut stack = crate::player::Stack { id: "minecraft:filled_map".into(), count: 1, components: None };
    crate::items::set_component(&mut stack, "minecraft:map_id", rc_proto::nbt::Nbt::Int(map));
    let head = crate::player::Stack { id: "minecraft:carved_pumpkin".into(), count: 1, components: None };
    let ctx = guest_ctx(p, seat);
    ctx.slots[36] = Some(stack);
    ctx.slots[5] = pumpkin.then_some(head);
}

/// Colour squares the guest received since the last call: their width and height.
fn map_squares(p: &Probe, g: &Guest) -> Vec<(u8, u8)> {
    let read = |b: &Vec<u8>| {
        let data = rc_packets::map::read_map_item_data(&mut rc_proto::Reader::new(b)).expect("map read back");
        data.patch.map(|square| (square.width, square.height))
    };
    bodies(g, p.s.peer.ids().map_item_data).iter().filter_map(read).collect()
}

/// A guest who leaves and comes back while the world stays open has a new client: the map it holds
/// is sent whole again. Fails on the code before: it was known as already sent, the map stayed
/// blank.
#[test]
fn a_guest_who_comes_back_is_sent_its_map_whole() {
    let (mut p, _dir) = open("m09-map-back");
    let map = p.s.map_create(0.0, 0.0, 0, true, false);
    let whole = (128, 128);
    let first = add_guest(&mut p, "Guest", [0.5, -60.0, 0.5]);
    hold_map(&mut p, 0, map, false);
    step(&mut p, 1);
    assert!(map_squares(&p, &first).contains(&whole), "setup: sent whole the first time");
    step(&mut p, 1);
    assert!(!map_squares(&p, &first).contains(&whole), "setup: only the changes after that");
    p.s.lan_leave(0);
    let again = add_guest(&mut p, "Guest", [0.5, -60.0, 0.5]);
    hold_map(&mut p, 0, map, false);
    step(&mut p, 1);
    assert!(map_squares(&p, &again).contains(&whole), "sent whole to the new client");
}

/// Markers of the players on map `map`, by name.
fn players_on_map(p: &Probe, map: i32) -> Vec<String> {
    let m = p.s.maps.maps.get(&map).expect("map");
    let mut names: Vec<String> = m.decorations.iter().map(|(key, _)| key.clone()).collect();
    names.sort_unstable();
    names
}

/// Two guests with the same map: the second is hidden from the first by its carved pumpkin, then
/// leaves the map in its crafting grid, which is not on it. Fails on the code before: its marker
/// stayed in both cases.
#[test]
fn a_map_follows_who_has_it_on_them() {
    let (mut p, _dir) = open("m09-map-carriers");
    let map = p.s.map_create(0.0, 0.0, 0, true, false);
    let _guests = ["Ann", "Bob"].map(|name| add_guest(&mut p, name, [0.5, -60.0, 0.5]));
    hold_map(&mut p, 0, map, false);
    hold_map(&mut p, 1, map, true);
    p.s.as_guest(1, |s| s.maps_tick());
    p.s.as_guest(0, |s| s.maps_tick());
    assert_eq!(players_on_map(&p, map), ["Ann"], "Bob wears a carved pumpkin");
    hold_map(&mut p, 1, map, false);
    p.s.as_guest(1, |s| s.maps_tick());
    assert_eq!(players_on_map(&p, map), ["Ann", "Bob"]);
    let bob = guest_ctx(&mut p, 1);
    bob.slots[1] = bob.slots[36].take();
    p.s.as_guest(0, |s| s.maps_tick());
    assert_eq!(players_on_map(&p, map), ["Ann"], "Bob's map is in its crafting grid");
}

/// The warnings of the sculk shriekers are in the player's file, read back from it, and kept by
/// the new entity of a respawn. Fails on the code before: the file never told them.
#[test]
fn the_warning_level_is_in_the_players_file() {
    let (mut p, _dir) = open("m09-warning-file");
    let warned = Tracker { ticks_since_warning: 7, warning_level: 3, cooldown: 50 };
    p.s.life.vit.warden_tracker = warned;
    let file = p.s.player_nbt();
    let entry = file.get("warden_spawn_tracker").expect("entry of the player's file");
    assert_eq!(crate::nbtio::int(entry, "warning_level"), Some(3));
    assert_eq!(crate::vitals::Vitals::read(&file).warden_tracker, warned);
    let _ = run(&mut p, "kill @a");
    assert!(p.s.life.vit.dead, "setup: dead");
    p.s.perform_respawn();
    assert!(!p.s.life.vit.dead, "setup: back in the game");
    assert_eq!(p.s.life.vit.warden_tracker, warned, "kept at the respawn");
}

/// Warning levels of the first guest and of the host.
fn warning_levels(p: &mut Probe) -> (i32, i32) {
    (guest_ctx(p, 0).vit.warden_tracker.warning_level, p.s.life.vit.warden_tracker.warning_level)
}

/// A world with a guest at `guest`, standing on the ground, the host 60 blocks away.
fn open_with_sculk(tag: &str, guest: [f64; 3]) -> (Probe, std::path::PathBuf, Guest) {
    let (mut p, dir) = open(tag);
    let _ = run(&mut p, "difficulty hard");
    p.s.load_now(&around((3, 0), 2));
    p.s.pos = [60.5, -60.0, 0.5];
    let g = add_guest(&mut p, "Guest", guest);
    guest_ctx(&mut p, 0).on_ground = true;
    (p, dir, g)
}

/// A guest standing on a shrieker makes it shriek and is warned, not the host far from there; with
/// the host near, both are warned together, from the highest level of the two, and one of them
/// waiting is enough for the shrieker to stay silent. Fails on the code before: a guest's steps
/// did nothing.
#[test]
fn a_guest_on_a_shrieker_is_warned_for_itself() {
    let at = [2, -60, 0];
    let (mut p, _dir, _g) = open_with_sculk("m09-shrieker-step", [2.5, -59.5, 0.5]);
    step(&mut p, 1); // its weight
    let _ = run(&mut p, "setblock 2 -60 0 minecraft:sculk_shrieker[can_summon=true]");
    step(&mut p, 1);
    assert_eq!(p.s.prop(at, rc_data::PropKey::Shrieking), Some("true"), "the guest's step");
    assert_eq!(warning_levels(&mut p), (1, 0), "the host is 60 blocks away");
    let quiet = |p: &mut Probe| {
        let _ = run(p, "setblock 2 -60 0 minecraft:air");
        let _ = run(p, "setblock 2 -60 0 minecraft:sculk_shrieker[can_summon=true]");
    };
    quiet(&mut p);
    p.s.pos = [7.5, -60.0, 0.5];
    guest_ctx(&mut p, 0).vit.warden_tracker.cooldown = 0;
    p.s.life.vit.warden_tracker.cooldown = 100;
    step(&mut p, 1);
    assert_eq!(warning_levels(&mut p), (1, 0), "the host is waiting");
    p.s.life.vit.warden_tracker.cooldown = 0;
    step(&mut p, 1);
    assert_eq!(warning_levels(&mut p), (2, 2), "warned together");
}

/// A guest on a sculk sensor: the shrieker that hears the sensor warns the guest, whoever is
/// installed when the vibration arrives. Fails on the code before: a guest's steps set no sensor
/// off.
#[test]
fn a_shrieker_that_hears_a_guest_warns_the_guest() {
    let (mut p, _dir, _g) = open_with_sculk("m09-shrieker-heard", [2.5, -59.5, 0.5]);
    let _ = run(&mut p, "setblock 5 -60 0 minecraft:sculk_shrieker[can_summon=true]");
    let _ = run(&mut p, "setblock 2 -60 0 minecraft:sculk_sensor");
    step(&mut p, 12);
    assert_eq!(warning_levels(&mut p), (1, 0));
}

/// The first guest throws a stick, which falls from half a block above `at`.
fn guest_throws_a_stick(p: &mut Probe, at: [f64; 3]) {
    p.s.with_player_here(Some(0), |s| {
        let stick = crate::player::Stack { id: "minecraft:stick".into(), count: 1, components: None };
        s.drop_from_player_with(stick, false);
    });
    let d = p.s.life.drops.last_mut().expect("setup: thrown");
    (d.pos, d.vel) = ([at[0], at[1] + 0.5, at[2]], [0.0; 3]);
}

/// An item thrown by a guest onto a shrieker: the guest is warned, not the host, and the item is
/// saved with its thrower. Fails on the code before: every thrown item was the host's.
#[test]
fn an_item_thrown_on_a_shrieker_warns_its_thrower() {
    let (mut p, _dir, _g) = open_with_sculk("m09-shrieker-item", [6.5, -60.0, 0.5]);
    let _ = run(&mut p, "setblock 2 -60 0 minecraft:sculk_shrieker[can_summon=true]");
    guest_throws_a_stick(&mut p, [2.5, -59.5, 0.5]);
    let guest = guest_ctx(&mut p, 0).uuid;
    let saved = p.s.item_ent_nbt(p.s.life.drops.last().expect("thrown"));
    assert_eq!(crate::nbtio::uuid(saved.get("Thrower")), Some(guest));
    step(&mut p, 12);
    assert_eq!(warning_levels(&mut p), (1, 0));
}

/// An item that lands near a sculk sensor is heard as its thrower's: the shrieker that hears the
/// sensor click warns that player. Fails on the code before: the landing named nobody, the
/// shrieker stayed silent, in a world of one player too.
#[test]
fn a_shrieker_that_hears_an_item_land_warns_its_thrower() {
    let (mut p, _dir, _g) = open_with_sculk("m09-shrieker-landing", [2.5, -60.0, 6.5]);
    let _ = run(&mut p, "setblock 6 -60 0 minecraft:sculk_shrieker[can_summon=true]");
    let _ = run(&mut p, "setblock 2 -60 0 minecraft:sculk_sensor");
    guest_throws_a_stick(&mut p, [4.5, -60.0, 0.5]);
    step(&mut p, 24);
    assert_eq!(warning_levels(&mut p), (1, 0));
}

/// A warden is angry at whoever it heard: a guest, then the host, each with its own anger, and it
/// deals with the one it is the angriest at. Fails on the code before: the host was blamed for
/// the guest's noise.
#[test]
fn a_warden_blames_the_player_it_heard() {
    use crate::mobs::mob::Ent;
    use crate::mobs::recent::vibration::Src;
    let (mut p, _dir, _g) = open_with_sculk("m09-warden", [4.5, -60.0, 0.5]);
    let _ = run(&mut p, "summon minecraft:warden 0.5 -60 0.5");
    step(&mut p, 1); // it listens from its first tick
    let (guest, host) = (guest_ctx(&mut p, 0).uuid, p.s.uuid);
    let guest_id = guest_ctx(&mut p, 0).player_id;
    let anger = |p: &Probe| {
        let m = p.s.mobs.of_kind(crate::mobs::species::Kind::Warden).next().expect("warden");
        let a = &m.rec.anger;
        let known = a.suspects.iter().map(|x| (x.1, x.2)).chain(a.by_uuid.iter().copied());
        let at = |who: u128| known.clone().find(|x| x.0 == who).map_or(0, |x| x.1 / 10);
        ((at(guest), at(host)), m.bound_player())
    };
    let noise = |s: &mut crate::server::Server| {
        s.game_event_src("minecraft:block_destroy", [3.5, -60.0, 0.5], Some(Src::Living(Ent::Player)), None);
    };
    p.s.as_guest(0, noise);
    step(&mut p, 8);
    assert_eq!(anger(&p), ((3, 0), Some(guest_id)), "angry at the guest");
    // The guest out of its reach (neither touched nor sniffed); the host next, heard twice once
    // the warden listens again.
    guest_ctx(&mut p, 0).pos = [24.5, -60.0, 0.5];
    for _ in 0..2 {
        step(&mut p, 50);
        noise(&mut p.s);
    }
    step(&mut p, 8);
    let ((at_guest, at_host), bound) = anger(&p);
    assert!(at_guest >= 2 && at_host >= 6, "an anger each: {at_guest} {at_host}");
    assert_eq!(bound, Some(p.s.player_id), "the host is the one it is the angriest at");
}

/// Particles reach the players whose feet block is within 32 blocks of them, a player removed
/// after its death aside, who still hears the world. Fails on the code before: they went to every
/// client that shows the world.
#[test]
fn particles_reach_the_players_near_them() {
    let (mut p, _dir) = open("m09-particles");
    let g = add_guest(&mut p, "Guest", [40.5, -60.0, 0.5]);
    let got = |p: &mut Probe, at: [f64; 3]| {
        p.s.particles("minecraft:poof", at, [0.0; 3], 0.0, 1);
        p.s.block_sound([3, -60, 0], "minecraft:block.stone.break", 1.0, 1.0);
        let events = p.take_events();
        let host = events.iter().any(|e| matches!(e, Event::Particles(_)));
        assert!(events.iter().any(|e| matches!(e, Event::Sound(_))), "the host hears the world");
        (host, !bodies(&g, p.s.peer.ids().level_particles).is_empty())
    };
    p.s.pos = [0.5, -60.0, 0.5];
    assert_eq!(got(&mut p, [3.5, -60.0, 0.5]), (true, false), "near the host");
    assert_eq!(got(&mut p, [20.5, -60.0, 0.5]), (true, true), "near both");
    assert_eq!(got(&mut p, [60.5, -60.0, 0.5]), (false, true), "near the guest");
    p.s.life.vit.dead = true;
    p.s.life.vit.death_time = 25;
    assert_eq!(got(&mut p, [20.5, -60.0, 0.5]), (false, true), "the host has left the world");
    p.s.lan_close();
    p.s.life.vit.dead = false;
    let alone = |p: &Probe, x: f64| {
        p.s.particles("minecraft:poof", [x, -60.0, 0.5], [0.0; 3], 0.0, 1);
        p.take_events().iter().any(|e| matches!(e, Event::Particles(_)))
    };
    let _ = p.take_events();
    assert_eq!((alone(&p, 32.4), alone(&p, 32.6)), (true, false), "a closed world");
}

/// Host and guest are sent a tick in one piece: nothing leaves while it is computed, all of it
/// after the chunks, in its order. What answers a player's packet, before the tick, leaves at once.
/// Fails on the code before: each event was published as it came, a long tick seen half done.
#[test]
fn a_tick_reaches_the_players_whole() {
    let (mut p, _dir) = open("m09-whole-tick");
    let puff = |p: &Probe, x: f64| p.s.particles("minecraft:poof", [x, -60.0, 0.5], [0.0; 3], 0.0, 1);
    let seen = |p: &Probe| -> Vec<f64> {
        let at = |e: Event| if let Event::Particles(puff) = e { Some(puff.pos[0]) } else { None };
        p.take_events().into_iter().filter_map(at).collect()
    };
    puff(&p, 1.0);
    assert_eq!(seen(&p), [1.0], "outside a tick: at once");
    p.s.hold_tick();
    puff(&p, 2.0);
    puff(&p, 3.0);
    assert!(p.take_events().is_empty(), "during the tick: nothing");
    p.s.release_tick();
    assert_eq!(seen(&p), [2.0, 3.0], "at its end, in order");

    // A whole turn of the server.
    let g = add_guest(&mut p, "Guest", [1.5, -60.0, 1.5]);
    let _ = g.packets.try_iter().count();
    p.s.turn_without_sleep = true;
    p.s.autosave = u64::MAX;
    puff(&p, 4.0);
    let now = std::time::Instant::now();
    let (mut clock, mut last) = (crate::tickrate::Schedule::new(now), now);
    assert!(p.s.run_turn(&mut clock, &mut last), "world open");
    assert!(!p.s.peer.holding(), "let go at the end of the turn");
    let packets: Vec<Vec<u8>> = g.packets.try_iter().collect();
    let marks: Vec<usize> = (0..packets.len()).filter(|&i| packets[i].is_empty()).collect();
    assert_eq!(marks.len(), 2, "start and end of the tick");
    assert_eq!(marks[1], packets.len() - 1, "nothing of the tick after its end");
    assert!(marks[0] > 0 && marks[1] > marks[0] + 1, "before the tick, then during it: {marks:?} of {}", packets.len());
}

/// What one guest's connection wrote, piece by piece.
#[derive(Default)]
struct Pieces(Vec<usize>);

impl std::io::Write for Pieces {
    fn write(&mut self, piece: &[u8]) -> std::io::Result<usize> {
        self.0.push(piece.len());
        Ok(piece.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The writer of a guest's connection writes the packets of a tick in one piece, once it is
/// over, or when the guest is let go during it (the reason of a kick is not lost). Fails on the
/// code before: a write for each packet.
#[test]
fn a_guests_tick_is_written_in_one_piece() {
    let write = |packets: &[&[u8]]| {
        let (out, queue) = crossbeam_channel::unbounded();
        packets.iter().for_each(|b| out.send(b.to_vec()).expect("queue"));
        drop(out);
        let mut pieces = Pieces::default();
        let mut encoder = rc_net::FrameEncoder::new();
        super::conn::write_packets(&mut pieces, &mut encoder, &queue).expect("written");
        pieces.0
    };
    // Each frame: its length, then the packet.
    assert_eq!(write(&[&[1], &[], &[2, 2], &[3], &[]]), [2, 5], "the answer, then the tick");
    assert_eq!(write(&[&[], &[2, 2], &[3]]), [5], "let go during the tick");
    assert_eq!(write(&[&[], &[2], &[], &[], &[3], &[]]), [2, 2], "two ticks");
}

/// A map held still at a short view distance fills beyond what is shown: the chunks it lacks are
/// loaded, a few at a time. Fails on the code before: their pixels stayed empty for good.
#[test]
fn a_held_map_loads_the_chunks_it_draws() {
    let (mut p, _dir) = open("m09-map-chunks");
    p.s.pos = [974.0, -60.0, 0.5];
    let map = p.s.map_create(1024.0, 0.0, 0, true, false);
    let mut stack = crate::player::Stack { id: "minecraft:filled_map".into(), count: 1, components: None };
    crate::items::set_component(&mut stack, "minecraft:map_id", rc_proto::nbt::Nbt::Int(map));
    p.s.slots[36] = Some(stack);
    p.s.held = 0;
    // 100 blocks east of the player.
    let (chunk, pixel) = ((67, 0), 64 + 50 + 64 * 128);
    assert!(!p.s.chunks.contains_key(&chunk), "setup: far away");
    let mut most = 0;
    for _ in 0..400 {
        let before = p.s.chunks.len();
        p.s.maps_tick();
        most = most.max(p.s.chunks.len() - before);
        let waited: Vec<(i32, i32)> = p.s.generator.iter().flat_map(|g| g.pending.iter().copied()).collect();
        p.s.load_now(&waited);
    }
    assert_eq!(most, 4, "chunks asked for in one tick");
    assert!(p.s.chunks.get(&chunk).is_some_and(Option::is_some), "loaded for the map");
    assert_ne!(p.s.maps.maps.get(&map).expect("map").colors[pixel], 0, "drawn");
}

/// Floor of the place [`guest_in_the_nether`] makes.
const NETHER_FLOOR: f64 = 100.0;

/// The host on the surface, a guest still on a floor of the Nether, its velocity settled.
fn guest_in_the_nether(tag: &str) -> (Probe, Guest) {
    let (mut p, _dir) = open(tag);
    let _ = run(&mut p, "gamerule minecraft:advance_time false");
    let at = [0.5, NETHER_FLOOR, 0.5];
    let g = add_guest(&mut p, "Guest", at);
    p.s.in_world(crate::dims::NETHER, |s| s.load_now(&around((0, 0), 3)));
    guest_ctx(&mut p, 0).client_world = crate::dims::NETHER.to_owned();
    for c in ["fill -8 100 -8 12 104 12 air", "fill -8 99 -8 12 99 12 stone"] {
        let _ = run(&mut p, &format!("execute in minecraft:the_nether run {c}"));
    }
    p.s.as_guest(0, |s| s.on_move(Some(at), None, true, false));
    step(&mut p, 3);
    let _ = (p.take_events(), g.packets.try_iter().count());
    (p, g)
}

/// A guest hit in the Nether while the host stands on the surface is sent the knockback as given, in the
/// tick of the hit, before its own tick damps it, like in the host's world. Before: at the end of the
/// next tick of the host's world, 0.2184 along the ground and 0.2752 upwards.
#[test]
fn a_guest_hit_in_another_world_is_told_in_the_tick_of_the_hit() {
    let (mut p, g) = guest_in_the_nether("m09-nether-hit");
    let me = guest_ctx(&mut p, 0).player_id;
    let health = |p: &mut Probe| guest_ctx(p, 0).vit.health;
    let full = health(&mut p);
    p.s.in_world(crate::dims::NETHER, |s| {
        let zombie = s.new_mob(crate::mobs::species::Kind::Zombie, [0.5, NETHER_FLOOR, 3.0], 180.0);
        s.add_mob(zombie);
    });
    let velocities = |p: &mut Probe| -> Vec<[f64; 3]> {
        let host = p.take_events();
        assert!(!host.iter().any(|e| matches!(e, Event::Entity(EntityEvent::Motion { .. }))), "the host is told: {host:?}");
        let read = |b: &Vec<u8>| rc_packets::entity::read_motion(&mut rc_proto::Reader::new(b)).expect("velocity read back");
        let told = bodies(&g, p.s.peer.ids().set_entity_motion);
        told.iter().map(read).filter(|(id, _)| *id == me).map(|(_, velocity)| velocity).collect()
    };
    let mut hit = Vec::new();
    for _ in 0..200 {
        step(&mut p, 1);
        hit = velocities(&mut p);
        if health(&mut p) < full {
            break;
        }
        assert!(hit.is_empty(), "sent before the hit: {hit:?}");
    }
    assert!(health(&mut p) < full, "setup: the zombie hits");
    let [[x, y, z]] = hit[..] else { panic!("one velocity: {hit:?}") };
    let near = |a: f64, b: f64| (a - b).abs() < 1.0e-3;
    assert!(near(x.hypot(z), 0.4) && z < 0.0 && near(y, 0.3608), "{hit:?}");
    step(&mut p, 1);
    assert!(velocities(&mut p).is_empty(), "sent again");
    p.s.lan_close();
}

/// What a piston pushes is told where the push of that tick took it: the block entities tick before the
/// world sends its changes, the host's world and the others. Of three pigs whose turns to be sent follow
/// each other, one is sent in the tick of its last push; before, none was until the next tick.
#[test]
fn a_push_of_a_piston_is_sent_in_its_tick() {
    use crate::dims::{NETHER, OVERWORLD};
    let (mut p, g) = guest_in_the_nether("m09-piston-told");
    let _ = run(&mut p, &format!("fill -8 {0} -8 12 {0} 12 stone", NETHER_FLOOR - 1.0));
    p.s.pos = [0.5, NETHER_FLOOR, 0.5];
    let ids = *p.s.peer.ids();
    for world in [OVERWORLD, NETHER] {
        let mut late = Vec::new();
        let _ = run(&mut p, &format!("execute in {world} run setblock 4 100 4 piston[facing=east]"));
        for turn in 0..3 {
            let _ = run(&mut p, &format!("execute in {world} run summon pig 5.5 100 4.5 {{NoAI:1b}}"));
            step(&mut p, 6 + turn);
            let pig = |p: &mut Probe| {
                p.s.in_world(world, |s| {
                    let pig = s.mobs.of_kind(crate::mobs::species::Kind::Pig).next().expect("pig");
                    (pig.id, pig.pos()[0])
                })
            };
            let (id, mut x) = pig(&mut p);
            let _ = run(&mut p, &format!("execute in {world} run setblock 4 101 4 redstone_block"));
            let _ = (p.take_events(), g.packets.try_iter().count());
            let (mut pushed, mut told) = (None, None);
            for tick in 0..10 {
                step(&mut p, 1);
                let now = pig(&mut p).1;
                if std::mem::replace(&mut x, now) != now {
                    pushed = Some(tick);
                }
                let host = p.take_events().into_iter().any(|e| match e {
                    Event::Entity(EntityEvent::Move(m)) => m.id == id && m.delta.is_some(),
                    Event::Entity(EntityEvent::Sync(s)) => s.id == id,
                    _ => false,
                });
                let of_pig = |b: &Vec<u8>| read_varint(&mut rc_proto::Reader::new(b)).ok() == Some(id);
                let moves = [ids.move_entity_pos, ids.move_entity_pos_rot, ids.entity_position_sync];
                let packets: Vec<Vec<u8>> = g.packets.try_iter().collect();
                let guest = packets.iter().any(|packet| {
                    let mut r = rc_proto::Reader::new(packet);
                    let kind = read_varint(&mut r).unwrap_or(-1);
                    moves.contains(&kind) && of_pig(&packet[packet.len() - r.remaining()..].to_vec())
                });
                if if world == NETHER { guest } else { host } {
                    told = Some(tick);
                }
            }
            let (Some(pushed), Some(told)) = (pushed, told) else {
                panic!("{world}: last push {pushed:?}, last move sent {told:?}, pig at {x}");
            };
            late.push(told - pushed);
            let _ = run(&mut p, &format!("execute in {world} run kill @e[type=pig]"));
            let _ = run(&mut p, &format!("execute in {world} run setblock 4 101 4 air"));
            step(&mut p, 25); // the dead pig gone
        }
        late.sort_unstable();
        assert_eq!(late, [0, 1, 2], "{world}: ticks between the last push and the last move sent");
    }
    p.s.lan_close();
}
