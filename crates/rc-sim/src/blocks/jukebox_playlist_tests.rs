//! Jukebox under a chest: discs of the chest played one after the other, and the menu the chest then
//! opens; every menu under its number of the game's registry. Fresh flat world of `g6f01_tests`: the
//! game's data and client jar are required.

use rc_client::Event;
use rc_data::PropKey;

use super::g6f01_tests::{W, Y, particles, stack, world};
use super::{Dir, P};

const BOX: P = [5, Y, 5];
const CHEST: P = [5, Y + 1, 5];

fn state(w: &W) -> [bool; 2] {
    let s = w.p.s.get(BOX);
    [PropKey::HasRecord, PropKey::PlaylistMode].map(|k| w.p.s.view().get_bool(s, k))
}

/// Item of the jukebox, and the discs of the chest by slot.
fn discs(w: &W) -> (Option<String>, Vec<(usize, String)>) {
    let inside = w.p.s.container_item(BOX, 0, 1).map(|s| s.id);
    let slots = w.p.s.container_slots_as_read(CHEST, 27).into_iter().enumerate();
    (inside, slots.filter_map(|(i, s)| s.filter(|s| s.id.contains("disc")).map(|s| (i, s.id))).collect())
}

fn kinds(evs: &[Event], kind: i32) -> usize {
    evs.iter().filter(|e| matches!(e, Event::LevelEvent { kind: k, pos, .. } if *k == kind && *pos == BOX)).count()
}

/// The song in progress is on its last tick.
fn last_tick(w: &mut W) {
    let finish = match w.p.s.bs.be_ticks.get(&BOX) {
        Some((_, super::level::BeTick::Jukebox(Some(song)))) => song.finish,
        _ => panic!("nothing playing"),
    };
    let be = w.p.s.be_get_mut(BOX).expect("jukebox");
    crate::nbtio::set(be, "ticks_since_song_started", rc_proto::nbt::Nbt::Long(finish));
}

const CAT: &str = "minecraft:music_disc_cat";
const THIRTEEN: &str = "minecraft:music_disc_13";

/// An empty jukebox takes the first disc of the chest above; at the end of each track it takes the
/// next one, coming back round, and leaves in its place the one it played.
#[test]
fn a_jukebox_plays_the_discs_of_the_chest_above() {
    let mut w = world("playlist");
    w.set(BOX, "minecraft:jukebox");
    assert_eq!(state(&w), [false, false]);
    let item = |slot: i32, id: &str| format!("{{Slot:{slot}b,id:\"{id}\",count:1}}");
    let items = [item(0, "minecraft:stone"), item(3, CAT), item(10, THIRTEEN)].join(",");
    w.cmd(&format!("setblock 5 {} 5 minecraft:chest{{Items:[{items}]}}", Y + 1));
    assert_eq!(state(&w), [false, true], "told by the chest");
    let mut evs = w.events();
    evs.clear();
    w.ticks(1, &mut evs);
    assert_eq!(discs(&w), (Some(CAT.into()), vec![(10, THIRTEEN.into())]));
    assert_eq!((state(&w), kinds(&evs, 1010)), ([true, true], 1));
    w.ticks(1, &mut evs);
    let notes = particles(&w, &evs, "minecraft:note");
    assert!((notes[0].pos[1] - (f64::from(Y) + 2.2)).abs() < 1e-6, "notes above the chest: {:?}", notes[0].pos);
    for (played, left) in [(THIRTEEN, CAT), (CAT, THIRTEEN)] {
        last_tick(&mut w);
        evs.clear();
        w.ticks(1, &mut evs);
        assert_eq!(discs(&w), (Some(played.into()), vec![(10, left.into())]));
        assert_eq!((kinds(&evs, 1011), kinds(&evs, 1010)), (1, 1));
        assert_eq!(w.p.s.jukebox_playlist_position(BOX), 10);
    }
    // Alone, the disc starts over.
    w.cmd(&format!("item replace block 5 {} 5 container.10 with minecraft:air", Y + 1));
    last_tick(&mut w);
    evs.clear();
    w.ticks(1, &mut evs);
    assert_eq!((discs(&w), kinds(&evs, 1010)), ((Some(CAT.into()), vec![]), 1));
    assert_eq!(w.p.s.jukebox_playlist_position(BOX), -1);
    // Taken out by hand: above the chest, and nothing starts again.
    w.hold(None);
    w.click(BOX, Dir::North, [0.5, 0.5, 0.0]);
    let out = w.p.s.life.drops.iter().find(|d| d.stack.id == CAT).expect("disc given back").pos;
    assert_eq!([out[0], out[2]], [5.5, 5.5]);
    assert!((out[1] - (f64::from(Y) + 2.2)).abs() < 1e-6, "at {out:?}");
    w.ticks(3, &mut evs);
    assert_eq!(state(&w), [false, true]);
    // Without the chest, a track that ends leaves its disc there, silent.
    w.set(CHEST, "minecraft:air");
    assert_eq!(state(&w), [false, false]);
}

/// Half of a double chest and a barrel feed no jukebox; one placed under a chest knows it at once.
#[test]
fn only_a_single_chest_makes_a_playlist() {
    let mut w = world("playlist-chest");
    w.set(BOX, "minecraft:jukebox");
    for (above, playlist) in [
        ("chest[type=left]", false),
        ("barrel", false),
        ("trapped_chest", true),
        ("waxed_copper_chest", true),
        ("ender_chest", false),
    ] {
        w.set(CHEST, &format!("minecraft:{above}"));
        assert_eq!(state(&w)[1], playlist, "{above}");
    }
    w.set(BOX, "minecraft:air");
    w.set(CHEST, "minecraft:chest");
    w.hold(stack("minecraft:jukebox", 1));
    w.click([5, Y - 1, 5], Dir::Up, [0.5, 1.0, 0.5]);
    assert_eq!(state(&w), [false, true], "placed under a chest");
}

/// Each block opens the menu that has its name in the game's registry: `jukebox`, new in 26.4.1, came
/// in at 8 and moved the following ones by one. The chest above a jukebox opens that menu and sends
/// the place of the last disc.
#[test]
fn menus_have_their_number_of_the_registry() {
    let mut w = world("menus");
    let names = w.p.s.data.registry("minecraft:menu").expect("menus").entries.clone();
    let at = [6, Y, 8];
    let opened = |w: &mut W, block: &str| {
        w.set(at, "minecraft:air");
        w.set(at, &format!("minecraft:{block}"));
        assert!(w.p.s.use_block(at), "{block}");
        let menu = w.p.s.life.menu.as_ref().unwrap_or_else(|| panic!("{block}: no menu")).menu_type();
        w.p.s.close_menu(true);
        names[menu as usize].clone()
    };
    for (block, menu) in [
        ("chest", "generic_9x3"),
        ("dispenser", "generic_3x3"),
        ("crafter", "crafter_3x3"),
        ("anvil", "anvil"),
        ("beacon", "beacon"),
        ("blast_furnace", "blast_furnace"),
        ("brewing_stand", "brewing_stand"),
        ("crafting_table", "crafting"),
        ("enchanting_table", "enchantment"),
        ("furnace", "furnace"),
        ("grindstone", "grindstone"),
        ("hopper", "hopper"),
        ("loom", "loom"),
        ("shulker_box", "shulker_box"),
        ("smithing_table", "smithing"),
        ("smoker", "smoker"),
        ("cartography_table", "cartography_table"),
        ("stonecutter", "stonecutter"),
    ] {
        assert_eq!(opened(&mut w, block), format!("minecraft:{menu}"), "{block}");
    }
    let number = |name: &str| names.iter().position(|n| n == name).expect("menu") as i32;
    assert_eq!(super::lectern::MENU_TYPE, number("minecraft:lectern"));
    assert_eq!(crate::menus::Menu::container(1, 17, vec![None; 5], false).menu_type(), number("minecraft:hopper"));
    w.set(BOX, "minecraft:jukebox");
    w.cmd(&format!("setblock 5 {} 5 minecraft:chest{{Items:[{{Slot:4b,id:\"{CAT}\",count:1}}]}}", Y + 1));
    assert!(w.p.s.use_block(CHEST));
    let menu = w.p.s.life.menu.as_ref().expect("menu");
    assert_eq!((menu.menu_type(), menu.data.clone()), (number("minecraft:jukebox"), vec![-1]));
    w.ticks(1, &mut Vec::new());
    w.p.s.station_menu_data();
    assert_eq!(w.p.s.life.menu.as_ref().expect("still open").data, [4]);
}

/// Whether the chunk of the jukebox is to be saved.
fn to_save(w: &mut W) -> &mut bool {
    &mut w.p.s.chunks.get_mut(&(0, 0)).and_then(Option::as_mut).expect("chunk").dirty
}

/// An empty jukebox under a chest without a disc looks for one at every tick and changes nothing:
/// its chunk is not to be saved again. A disc that comes is still found, whichever way it is one.
#[test]
fn a_jukebox_waiting_for_a_disc_leaves_its_chunk_alone() {
    let mut w = world("playlist-idle");
    w.set(BOX, "minecraft:jukebox");
    let plain = format!("{{Slot:2b,id:\"{CAT}\",count:1,components:{{\"!minecraft:jukebox_playable\":{{}}}}}}");
    let up = Y + 1;
    w.cmd(&format!("setblock 5 {up} 5 minecraft:chest{{Items:[{{Slot:0b,id:\"minecraft:stone\",count:5}},{plain}]}}"));
    let mut evs = Vec::new();
    w.ticks(2, &mut evs);
    assert_eq!(state(&w), [false, true]);
    *to_save(&mut w) = false;
    w.ticks(10, &mut evs);
    assert!(!*to_save(&mut w), "marked without a change");
    assert_eq!(discs(&w), (None, vec![(2, CAT.into())]), "no longer a disc: left there");
    let stone = "minecraft:stone[jukebox_playable=\"minecraft:cat\"]";
    w.cmd(&format!("item replace block 5 {up} 5 container.7 with {stone}"));
    w.ticks(1, &mut evs);
    assert!(*to_save(&mut w));
    assert_eq!(w.p.s.container_item(BOX, 0, 1).map(|s| s.id).as_deref(), Some("minecraft:stone"));
    assert_eq!(w.p.s.jukebox_playlist_position(BOX), 7);
}

/// Hoppers around a jukebox in playlist. The one below is locked by its signal, that never stops; a
/// hopper minecart there empties the chest disc by disc through the jukebox. The one beside gives
/// its disc to the empty jukebox and only then. At every tick each disc is in one place.
#[test]
fn hoppers_give_and_take_the_discs_of_a_playlist() {
    let mut w = world("playlist-hoppers");
    let (beside, below) = ([4, Y, 5], [5, Y - 1, 5]);
    let held = |w: &W, at: P| -> Vec<String> {
        let size = if at == CHEST { 27 } else if at == BOX { 1 } else { 5 };
        w.p.s.container_slots_as_read(at, size).into_iter().flatten().flat_map(|s| vec![s.id; s.count as usize]).collect()
    };
    let item = |slot: i32, id: &str| format!("{{Slot:{slot}b,id:\"{id}\",count:1}}");
    let mut evs = Vec::new();
    // Out: two discs of the chest, one after the other.
    w.set(below, "minecraft:hopper[facing=down]");
    w.set(BOX, "minecraft:jukebox");
    w.cmd(&format!("setblock 5 {} 5 minecraft:chest{{Items:[{},{}]}}", Y + 1, item(3, CAT), item(10, THIRTEEN)));
    let in_cart = |w: &W| -> Vec<String> {
        w.p.s.carts.list.iter().flatten().flat_map(|c| c.items.iter().flatten().map(|s| s.id.clone())).collect()
    };
    for tick in 0..60 {
        if tick == 30 {
            assert_eq!((held(&w, BOX), held(&w, below)), (vec![CAT.to_owned()], vec![]), "locked by the signal");
            w.set(below, "minecraft:rail");
            w.cmd(&format!("summon minecraft:hopper_minecart 5.5 {} 5.5", Y - 1));
        }
        w.p.s.game_tick();
        w.p.s.tick += 1;
        evs.extend(w.events());
        let mut all = [held(&w, CHEST), held(&w, BOX), held(&w, below), in_cart(&w)].concat();
        all.sort();
        assert_eq!(all, [THIRTEEN, CAT], "tick {tick}");
    }
    assert_eq!(in_cart(&w), [CAT, THIRTEEN], "taken in the order they played");
    assert_eq!((state(&w), kinds(&evs, 1010), kinds(&evs, 1011)), ([false, true], 2, 2));
    w.cmd("kill @e[type=minecraft:hopper_minecart]");
    // In: the disc of the hopper enters the empty jukebox, then the chest's waits for its end.
    w.set(below, "minecraft:stone");
    evs.clear();
    w.cmd(&format!("setblock 4 {Y} 5 minecraft:hopper[facing=east]{{Items:[{}]}}", item(0, CAT)));
    w.ticks(20, &mut evs);
    assert_eq!((held(&w, BOX), held(&w, beside)), (vec![CAT.to_owned()], vec![]));
    assert_eq!(kinds(&evs, 1010), 1);
    w.cmd(&format!("item replace block 5 {} 5 container.0 with {THIRTEEN}", Y + 1));
    w.cmd(&format!("item replace block 4 {Y} 5 container.0 with minecraft:music_disc_blocks"));
    w.ticks(20, &mut evs);
    assert_eq!((held(&w, BOX), held(&w, beside).len()), (vec![CAT.to_owned()], 1), "full: takes nothing");
    last_tick(&mut w);
    w.ticks(20, &mut evs);
    assert_eq!((held(&w, BOX), held(&w, CHEST)), (vec![THIRTEEN.to_owned()], vec![CAT.to_owned()]));
    assert_eq!(held(&w, beside), ["minecraft:music_disc_blocks"]);
}
