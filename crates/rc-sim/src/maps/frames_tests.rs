//! Maps in frames: the frame list read back into markers and written again; a framed map sent
//! to a player who does not carry it, its frame's marker and entry kept; both gone when the
//! frame is killed.

use std::sync::Arc;

use rc_client::Event;
use rc_proto::nbt::Nbt;

use super::MapFrame;
use crate::blocks::probe::Probe;
use crate::maps::MapData;

#[test]
fn frame_list_is_read_back_into_markers_and_saved_again() {
    let mut m = MapData::fresh(0.0, 0.0, 0, true, false, "minecraft:overworld");
    let frame = MapFrame { pos: [5, 64, -3], rotation: 270, entity_id: 7 };
    let mut root = m.to_nbt();
    if let Some(Nbt::Compound(f)) = crate::nbtio::get_mut(&mut root, "data") {
        f.retain(|(k, _)| k != "frames");
        f.push(("frames".into(), Nbt::List(vec![frame.to_nbt()])));
    }
    m = MapData::from_nbt(&root).expect("map read back");
    assert_eq!(m.frames, vec![frame]);
    let marker = m.decorations.iter().find(|(k, _)| k == "frame-7").map(|(_, d)| d.clone()).expect("frame marker");
    assert_eq!(marker.kind, "minecraft:frame");
    assert_eq!((marker.x, marker.y), (10, -5), "marker at the frame block");
    let saved = m.to_nbt();
    let list = saved.get("data").and_then(|d| d.get("frames")).cloned();
    assert_eq!(list, Some(Nbt::List(vec![frame.to_nbt()])), "frame list saved");
}

fn open(tag: &str) -> (Probe, std::path::PathBuf) {
    let data = Arc::new(rc_testdata::version_data().expect("version data 26.3 missing"));
    let dir = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-frame-maps-{tag}-{}", std::process::id())));
    let mut w = crate::newworld::NewWorld::new("frame-maps");
    w.preset = crate::newworld::Preset::Flat;
    w.seed = 0;
    w.allow_commands = true;
    w.generate_structures = false;
    crate::newworld::create_world(&dir, &data, &w).expect("world creation");
    let mut p = Probe::open(&dir, data);
    p.s.loaded = true;
    p.s.cmd.op = 4;
    p.s.pos = [8.5, -60.0, 12.5];
    for slot in p.s.slots.iter_mut() {
        *slot = None;
    }
    (p, dir)
}

/// One server tick of the frames: the host's world shows its maps due.
fn next_frame_tick(p: &mut Probe) {
    p.s.tick += 1;
    p.s.frame_maps_tick();
}

fn run(p: &mut Probe, command: &str) {
    let src = p.s.player_source();
    assert!(p.s.perform(src, command).0, "command refused: {command}");
}

#[test]
fn framed_map_is_sent_and_marked_until_its_frame_is_killed() {
    let (mut p, _dir) = open("framed");
    let map = p.s.map_create(8.0, 8.0, 0, true, false);
    p.run("setblock 7 -59 8 minecraft:stone\n");
    run(
        &mut p,
        &format!(
            "summon minecraft:item_frame 8 -59 8 {{Facing:5b,Item:{{id:\"minecraft:filled_map\",count:1,components:{{\"minecraft:map_id\":{map}}}}}}}"
        ),
    );
    let frame_id = p
        .s
        .entities
        .values()
        .flatten()
        .find(|(_, n)| n.get("id").and_then(Nbt::as_str) == Some("minecraft:item_frame"))
        .map(|(id, _)| *id)
        .expect("frame kept");
    p.take_events();
    next_frame_tick(&mut p);
    let sent = p.take_events().into_iter().any(|e| matches!(e, Event::MapData(d) if d.id == map));
    assert!(sent, "the framed map was not sent to a player who does not carry it");
    let m = p.s.maps.maps.get(&map).expect("map loaded");
    let marker = format!("frame-{frame_id}");
    assert!(m.decorations.iter().any(|(k, d)| *k == marker && d.kind == "minecraft:frame"), "no frame marker");
    assert_eq!(m.frames, vec![MapFrame { pos: [8, -59, 8], rotation: 270, entity_id: frame_id }]);
    // Nine ticks later nothing is due; the tenth shows it again.
    for _ in 0..9 {
        next_frame_tick(&mut p);
        assert!(p.s.deco.frame_maps_due.is_empty(), "framed map due before its 10 ticks");
    }
    next_frame_tick(&mut p);
    assert_eq!(p.s.deco.frame_maps_due.len(), 1, "framed map not due on the tenth tick");
    run(&mut p, "kill @e[type=minecraft:item_frame]");
    let m = p.s.maps.maps.get(&map).expect("map loaded");
    assert!(m.frames.is_empty(), "frame entry kept after the kill");
    assert!(!m.decorations.iter().any(|(k, _)| *k == marker), "frame marker kept after the kill");
}

/// A frame in a loaded chunk where entities do not tick shows nothing and its clock stands
/// still: back in range, it counts on from where it stopped.
#[test]
fn framed_map_waits_while_its_chunk_does_not_tick_entities() {
    let (mut p, _dir) = open("still");
    let map = p.s.map_create(8.0, 8.0, 0, true, false);
    p.run("setblock 7 -59 8 minecraft:stone\n");
    run(
        &mut p,
        &format!(
            "summon minecraft:item_frame 8 -59 8 {{Facing:5b,Item:{{id:\"minecraft:filled_map\",count:1,components:{{\"minecraft:map_id\":{map}}}}}}}"
        ),
    );
    next_frame_tick(&mut p);
    assert_eq!(p.s.deco.frame_maps_due.len(), 1, "framed map not shown on its first tick");
    let near = p.s.pos;
    p.s.pos = [near[0] + 16.0 * 64.0, near[1], near[2]];
    assert!(p.s.chunks.contains_key(&(0, 0)), "the frame's chunk was unloaded");
    assert!(!p.s.entities_tick_in((0, 0)), "the frame's chunk still ticks entities");
    // 31 ticks away, not 30: a clock that went on counting while away (32 on the way back) is due
    // at the ninth tick back, while a stopped one (1) waits for the tenth; after 30 both wait for it.
    for _ in 0..31 {
        next_frame_tick(&mut p);
        assert!(p.s.deco.frame_maps_due.is_empty(), "framed map shown from a chunk that does not tick entities");
    }
    p.s.pos = near;
    for _ in 0..9 {
        next_frame_tick(&mut p);
        assert!(p.s.deco.frame_maps_due.is_empty(), "the frame's clock moved while its chunk did not tick");
    }
    next_frame_tick(&mut p);
    assert_eq!(p.s.deco.frame_maps_due.len(), 1, "framed map not due ten counted ticks after the first");
}

/// Two stone blocks with a frame holding map `map` on the east side of each (z 8 and z 10): their
/// entity identifiers, in that order.
fn two_framed_maps(p: &mut Probe, map: i32) -> [i32; 2] {
    for z in [8, 10] {
        p.run(&format!("setblock 7 -59 {z} minecraft:stone\n"));
        run(
            p,
            &format!(
                "summon minecraft:item_frame 8 -59 {z} {{Facing:5b,Item:{{id:\"minecraft:filled_map\",count:1,components:{{\"minecraft:map_id\":{map}}}}}}}"
            ),
        );
    }
    let at = |p: &Probe, z: f64| {
        (p.s.entities.values().flatten())
            .find(|(_, n)| {
                n.get("id").and_then(Nbt::as_str) == Some("minecraft:item_frame")
                    && crate::nbtio::f64s::<3>(n.get("Pos")).is_some_and(|q| (q[2] - (z + 0.5)).abs() < 0.6)
            })
            .map(|(id, _)| *id)
            .expect("frame kept")
    };
    [at(p, 8.0), at(p, 10.0)]
}

/// With `entity_drops` off, damage from no one empties a frame and its map forgets it, like the
/// game; damage from a player does not. Before: neither forgot it.
#[test]
fn frame_emptied_by_no_one_without_drops_frees_its_map() {
    let (mut p, _dir) = open("emptied-no-drops");
    let map = p.s.map_create(8.0, 8.0, 0, true, false);
    let [anonymous, by_player] = two_framed_maps(&mut p, map);
    run(&mut p, "gamerule entity_drops false");
    next_frame_tick(&mut p);
    assert_eq!(p.s.maps.maps.get(&map).expect("map loaded").frames.len(), 2, "both frames known to the map");
    let player = Some(crate::mobs::mob::Ent::Player);
    assert_eq!(p.s.deco_hurt(by_player, "minecraft:player_attack", 1.0, player, None), Some(true));
    assert_eq!(p.s.maps.maps.get(&map).expect("map loaded").frames.len(), 2, "forgotten after a player's hit");
    assert_eq!(p.s.deco_hurt(anonymous, "minecraft:cactus", 1.0, None, None), Some(true));
    let m = p.s.maps.maps.get(&map).expect("map loaded");
    assert_eq!(m.frames.iter().map(|f| f.entity_id).collect::<Vec<_>>(), vec![by_player], "frame entry kept");
    assert!(!m.decorations.iter().any(|(k, _)| *k == format!("frame-{anonymous}")), "frame marker kept");
}

/// A frame emptied after the maps due were drawn up (a LAN guest reads them later in the tick)
/// leaves the list: the guest does not mark a frame that holds nothing; the other frames stay.
/// Before: the stale entry stayed.
#[test]
fn frame_emptied_leaves_the_maps_due() {
    let (mut p, _dir) = open("emptied-due");
    let map = p.s.map_create(8.0, 8.0, 0, true, false);
    let [first, second] = two_framed_maps(&mut p, map);
    next_frame_tick(&mut p);
    let due = |p: &Probe| p.s.deco.frame_maps_due.iter().map(|f| f.frame.entity_id).collect::<Vec<_>>();
    assert_eq!(due(&p).len(), 2, "both frames due");
    assert_eq!(p.s.deco_hurt(first, "minecraft:cactus", 1.0, None, None), Some(true));
    assert_eq!(due(&p), vec![second], "the emptied frame is still due");
}

/// Same with commands run after the maps due were drawn up: a frame killed and a frame whose data
/// loses its item leave the list, and showing the maps again (a LAN guest's turn) does not mark
/// them. Before: the guest's turn put back the marker of a frame gone for good.
#[test]
fn frame_killed_or_emptied_by_a_command_leaves_the_maps_due() {
    let (mut p, _dir) = open("command-due");
    let map = p.s.map_create(8.0, 8.0, 0, true, false);
    let [first, second] = two_framed_maps(&mut p, map);
    next_frame_tick(&mut p);
    let nearest = |z: f64| format!("@e[type=minecraft:item_frame,x=8.0,y=-58.5,z={z},sort=nearest,limit=1]");
    let left = |p: &mut Probe| {
        p.s.frame_maps_for_player();
        let due = p.s.deco.frame_maps_due.iter().map(|f| f.frame.entity_id).collect::<Vec<_>>();
        let m = p.s.maps.maps.get(&map).expect("map loaded");
        let marked = |id: i32| m.decorations.iter().any(|(k, _)| *k == format!("frame-{id}"));
        (due, m.frames.iter().map(|f| f.entity_id).collect::<Vec<_>>(), [marked(first), marked(second)])
    };
    let (due, frames, marks) = left(&mut p);
    assert_eq!((due.len(), frames.len(), marks), (2, 2, [true, true]), "both frames shown");
    run(&mut p, &format!("kill {}", nearest(8.5)));
    assert_eq!(left(&mut p), (vec![second], vec![second], [false, true]), "the killed frame is shown again");
    run(&mut p, &format!("data remove entity {} Item", nearest(10.5)));
    assert_eq!(left(&mut p), (vec![], vec![], [false, false]), "the emptied frame is shown again");
}

/// A map held by a frame at the block of a world, and the frame's entity number.
fn framed(p: &mut Probe) -> (i32, i32) {
    let map = p.s.map_create(8.0, 8.0, 0, true, false);
    p.run("setblock 7 -59 8 minecraft:stone\n");
    run(
        p,
        &format!(
            "summon minecraft:item_frame 8 -59 8 {{Facing:5b,Item:{{id:\"minecraft:filled_map\",count:1,components:{{\"minecraft:map_id\":{map}}}}}}}"
        ),
    );
    let frame_id = p
        .s
        .entities
        .values()
        .flatten()
        .find(|(_, n)| n.get("id").and_then(Nbt::as_str) == Some("minecraft:item_frame"))
        .map(|(id, _)| *id)
        .expect("frame kept");
    (map, frame_id)
}

/// The list of due maps is drawn up once per world tick, then each player of the world shows it
/// in turn: a frame that is gone (or holds no map any more) by the time a player's turn comes
/// leaves no marker and no entry, and its map is not marked for saving.
#[test]
fn a_frame_gone_since_the_list_was_drawn_up_leaves_no_marker() {
    for kill in [true, false] {
        let (mut p, _dir) = open(if kill { "gone-killed" } else { "gone-emptied" });
        let (map, frame_id) = framed(&mut p);
        p.s.tick += 1;
        p.s.frames_of_world_tick();
        assert_eq!(p.s.deco.frame_maps_due.len(), 1, "the frame is due on its first tick");
        if kill {
            run(&mut p, "kill @e[type=minecraft:item_frame]");
        } else {
            p.s.deco_edit(frame_id, |e| crate::nbtio::remove(e, "Item"));
        }
        p.s.maps.maps.get_mut(&map).expect("map loaded").dirty = false;
        p.s.frame_maps_for_player();
        let m = p.s.maps.maps.get(&map).expect("map loaded");
        assert!(!m.decorations.iter().any(|(k, _)| k.starts_with("frame-")), "marker of a frame that is gone");
        assert!(m.frames.is_empty(), "entry of a frame that is gone");
        assert!(!m.dirty, "the map marked for saving for a frame that is gone");
    }
}
