//! Map files: banners and frames written in the order of the game's hash tables, which decides
//! the marker drawn on top once the map is read back; a map used on a banner it cannot note.
//! The flat world tests need the 26.3 data cache and the client jar: they fail without them.

use rc_proto::nbt::Nbt;

use super::{Banner, BannerUse, MapData, MapFrame, copied_table};
use crate::bench_kit::cmd;
use crate::blocks::probe::Probe;
use crate::items::set_component;
use crate::player::Stack;

fn fresh() -> MapData {
    MapData::fresh(0.0, 0.0, 0, true, false, "minecraft:overworld")
}

fn note(m: &mut MapData, x: i32) {
    m.put_banner(Banner { pos: [x, -60, 1], color: "red".into(), name: None }, None, x as f64, 1.0);
}

/// Column x of each entry of the list `name` of the map's file, in the order written.
fn written(m: &MapData, name: &str) -> Vec<i32> {
    let file = m.to_nbt();
    let list = crate::nbtio::list(file.get("data").and_then(|d| d.get(name)));
    let place = |e: &Nbt| match e.get("pos").or_else(|| e.get("Pos")) {
        Some(Nbt::IntArray(p)) => p[0],
        other => panic!("position of an entry of {name}: {other:?}"),
    };
    list.iter().map(place).collect()
}

fn markers(m: &MapData) -> Vec<&str> {
    m.decorations.iter().map(|(key, _)| key.as_str()).collect()
}

/// Orders computed apart from the hashes of the game's keys. Fails on the code before: both lists
/// were written in the order the entries were added.
#[test]
fn banners_and_frames_are_written_in_table_order() {
    let mut m = fresh();
    (1..=4).for_each(|x| note(&mut m, x));
    m.frames = (1..=4).map(|x| MapFrame { pos: [x, -60, 1], rotation: 0, entity_id: 70 + x }).collect();
    assert_eq!(written(&m, "banners"), [3, 1, 4, 2]);
    assert_eq!(written(&m, "frames"), [2, 1, 4, 3]);
    // The markers follow the file once read back.
    let read = MapData::from_nbt(&m.to_nbt()).expect("map read back");
    let expected = ["banner-3,-60,1", "banner-1,-60,1", "banner-4,-60,1", "banner-2,-60,1"];
    assert_eq!(markers(&read)[..4], expected);
    assert_eq!(markers(&read)[4..], ["frame-72", "frame-71", "frame-74", "frame-73"]);
}

/// The table grows beyond 12 banners and stays large once some are gone, until the map is read
/// back.
#[test]
fn a_table_that_grew_keeps_its_order() {
    let mut m = fresh();
    let banner = |x: i32| Banner { pos: [x, 64, 0], color: "red".into(), name: None };
    (0..13).for_each(|x| m.put_banner(banner(x), None, f64::from(x), 0.0));
    assert_eq!(written(&m, "banners"), [10, 5, 9, 0, 8, 3, 6, 11, 4, 7, 1, 12, 2]);
    m.banners.retain(|b| b.pos[0] < 3);
    assert_eq!(written(&m, "banners"), [0, 1, 2]);
    let read = MapData::from_nbt(&m.to_nbt()).expect("map read back");
    assert_eq!(written(&read, "banners"), [1, 0, 2]);
}

#[test]
fn a_copied_table_is_as_small_as_its_keys_allow() {
    let sizes: Vec<usize> = [0, 1, 3, 4, 6, 7, 12, 13].iter().map(|&n| copied_table(n)).collect();
    assert_eq!(sizes, [16, 2, 4, 8, 8, 16, 16, 32]);
}

/// First slot of the hotbar.
const HELD: usize = 36;

fn hold_map(p: &mut Probe, id: Option<i32>) {
    let mut stack = Stack { id: "minecraft:filled_map".into(), count: 1, components: None };
    if let Some(id) = id {
        set_component(&mut stack, "minecraft:map_id", Nbt::Int(id));
    }
    p.s.slots[HELD] = Some(stack);
}

/// A locked copy holds the banners in a table of its own size, filled in the order of the
/// original's: its file lists them in yet another order. Its markers keep the original's.
#[test]
fn a_locked_copy_has_its_own_table() {
    let (mut p, _dir) = crate::tests_g3f13::open("m23-locked-map");
    let id = p.s.map_create(0.0, 0.0, 0, true, false);
    let m = p.s.maps.maps.get_mut(&id).expect("new map");
    (1..=4).for_each(|x| note(m, x));
    let copy = p.s.map_post(id, false).expect("locked copy");
    let copy = p.s.maps.maps.get(&copy).expect("copy");
    assert!(copy.locked && copy.frames.is_empty());
    assert_eq!(copy.banners.iter().map(|b| b.pos[0]).collect::<Vec<_>>(), [3, 1, 4, 2]);
    assert_eq!(written(copy, "banners"), [1, 4, 3, 2]);
    assert_eq!(markers(copy), ["banner-1,-60,1", "banner-2,-60,1", "banner-3,-60,1", "banner-4,-60,1"]);
}

/// A click of the held map on a banner always ends there; it counts as a use of the map only when
/// the banner was noted or taken off, or when the map has no data. Fails on the code before: every
/// click counted.
#[test]
fn a_banner_the_map_cannot_note_is_no_use_of_the_map() {
    let (mut p, _dir) = crate::tests_g3f13::open("m23-banner-use");
    let at = [3, -60, 3];
    cmd(&mut p, "setblock 3 -60 3 minecraft:red_banner");
    cmd(&mut p, "setblock 5 -60 3 minecraft:stone");
    // Uses counted so far, clicked, and what the click says.
    let click = |p: &mut Probe, id: Option<i32>, at: [i32; 3]| {
        hold_map(p, id);
        let used = |p: &Probe| p.s.stat_value("minecraft:used", "minecraft:filled_map");
        let before = used(p);
        (p.s.proj_use_on(0, at, 1, [0.5; 3]), used(p) - before)
    };
    let near = p.s.map_create(0.0, 0.0, 0, true, false);
    let far = p.s.map_create(1000.0, 0.0, 0, true, false);
    assert_eq!(click(&mut p, Some(far), at), (true, 0), "banner off the map");
    p.s.maps.maps.get_mut(&near).expect("map").tracked = 257;
    assert_eq!(click(&mut p, Some(near), at), (true, 0), "too many markers");
    assert!(p.s.maps.maps[&near].banners.is_empty(), "noted beyond the cap");
    p.s.maps.maps.get_mut(&near).expect("map").tracked = 256;
    assert_eq!(click(&mut p, Some(near), at), (true, 1), "last marker allowed");
    assert_eq!(p.s.maps.maps[&near].banners.len(), 1);
    assert!(p.s.maps.maps[&near].too_many_markers(), "the count passed the cap");
    assert_eq!(click(&mut p, Some(near), at), (true, 1), "taken off even with too many markers");
    assert!(p.s.maps.maps[&near].banners.is_empty());
    assert_eq!(click(&mut p, None, at), (true, 1), "map without a number");
    assert_eq!(click(&mut p, Some(99_999), at), (true, 1), "map without data");
    assert_eq!(click(&mut p, Some(near), [5, -60, 3]), (false, 0), "not a banner");
    assert_eq!(p.s.map_use_on_banner(HELD, at), BannerUse::Done);
}
