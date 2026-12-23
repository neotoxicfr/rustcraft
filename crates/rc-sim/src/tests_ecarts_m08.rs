//! Chunks that become active: the marked water, lava and plants of the generation, the saved
//! scheduled ticks, the forced chunks of the player's own world; ticks copied by `/clone`, the
//! `/schedule` queue and its suggestions. Fresh flat world; the 26.3 data cache and the client jar
//! are required (absent: FAILURE).

use rc_client::Event;
use rc_proto::nbt::Nbt;

use crate::blocks::probe::Probe;
use crate::commands::schedule::ScheduledFunctions;
use crate::nbtio;
use crate::tests_g3f13::{finish, open};

/// Where the crafted chunk arrives, outside the loaded area (chunks -2..=9 by -2..=2).
const AT: (i32, i32) = (12, 0);
/// Loaded chunk the crafted one is built in, 4 chunks to the west.
const WORKSHOP: (i32, i32) = (8, 0);

fn run(p: &mut Probe, command: &str) {
    let src = p.s.server_source();
    assert!(p.s.perform(src, command).0, "command refused: {command}");
}

fn game_ticks(p: &mut Probe, n: i32) {
    for _ in 0..n {
        p.s.game_tick();
        p.s.tick += 1;
    }
}

fn block(p: &Probe, at: [i32; 3]) -> &str {
    p.s.state_name(p.s.get(at))
}

/// Position in the crafted chunk of `[x, y, z]`, x and z counted from its corner.
fn here(x: i32, y: i32, z: i32) -> [i32; 3] {
    [AT.0 * 16 + x, y, AT.1 * 16 + z]
}

/// Builds in the workshop, x and z of the commands counted from its corner; no tick runs there.
fn build(p: &mut Probe, blocks: &[([i32; 3], &str)]) {
    for ([x, y, z], name) in blocks {
        let (x, z) = (WORKSHOP.0 * 16 + x, WORKSHOP.1 * 16 + z);
        run(p, &format!("setblock {x} {y} {z} {name} strict"));
    }
}

/// A copy of the workshop arrives at `AT` with `fields` in its compound, like a chunk read from the
/// disk or generated.
fn arrive(p: &mut Probe, fields: Vec<(&str, Nbt)>) {
    let mut c = p.s.chunks.get(&WORKSHOP).cloned().flatten().expect("workshop");
    (c.x, c.z) = AT;
    for (key, value) in fields {
        nbtio::set(&mut c.root, key, value);
    }
    p.s.chunks.insert(AT, Some(c));
    p.s.import_chunk_ticks(AT);
}

fn neighbours_arrive(p: &mut Probe) {
    let around: Vec<(i32, i32)> = (-1..=1).flat_map(|x| (-1..=1).map(move |z| (AT.0 + x, AT.1 + z))).collect();
    p.s.load_now(&around);
}

/// List of marked positions as the game saves it (x and z in the chunk, any y of the world).
fn marks(at: &[[i32; 3]]) -> Nbt {
    let mut sections = vec![Vec::new(); 24];
    for [x, y, z] in at {
        sections[((y + 64) >> 4) as usize].push(Nbt::Short((x | (y & 15) << 4 | z << 8) as i16));
    }
    Nbt::List(sections.into_iter().map(Nbt::List).collect())
}

/// Marks still held by the crafted chunk.
fn marks_left(p: &Probe) -> usize {
    let c = p.s.chunks.get(&AT).and_then(Option::as_ref).expect("crafted chunk");
    let Some(Nbt::List(sections)) = c.root.get("PostProcessing") else { return 0 };
    sections.iter().map(|s| if let Nbt::List(l) = s { l.len() } else { 0 }).sum()
}

/// Water and lava marked by the generation start to flow as soon as the 8 neighbours of their
/// chunk are there, before any tick and frozen game included, not earlier; what they flow into then
/// waits for the ticks. Before: the marks were thrown away, a spring or an aquifer cut by a cave
/// stayed a wall of water until a block changed next to it.
#[test]
fn marked_fluids_flow_when_the_neighbours_are_there() {
    let (mut p, dir) = open("m08-flow");
    p.s.cmd.ticking.set_frozen(true);
    build(
        &mut p,
        &[([3, -60, 3], "minecraft:water"), ([11, -60, 11], "minecraft:lava"), ([3, -60, 11], "minecraft:water")],
    );
    arrive(&mut p, vec![("PostProcessing", marks(&[[3, -60, 3], [11, -60, 11]]))]);
    game_ticks(&mut p, 2);
    assert_eq!(block(&p, here(4, -60, 3)), "minecraft:air", "a neighbour is missing");
    assert_eq!(marks_left(&p), 2, "saved with its marks until then");
    neighbours_arrive(&mut p);
    p.s.wake_chunks();
    assert_eq!(block(&p, here(4, -60, 3)), "minecraft:water", "the marked water flows");
    assert_eq!(block(&p, here(12, -60, 11)), "minecraft:lava", "the marked lava flows");
    assert_eq!(block(&p, here(4, -60, 11)), "minecraft:air", "water without a mark stays still");
    assert_eq!(marks_left(&p), 0, "done once");
    game_ticks(&mut p, 10);
    assert_eq!(block(&p, here(5, -60, 3)), "minecraft:air", "frozen game: the next blocks wait");
    p.s.cmd.forced.insert(AT);
    p.s.cmd.ticking.set_frozen(false);
    game_ticks(&mut p, 5);
    assert_eq!(block(&p, here(5, -60, 3)), "minecraft:water", "then the water goes on");
    finish(p, dir);
}

/// The other marks: a full source over magma flows and starts its bubble column, a plant without
/// soil goes, a fence joins its neighbour, all without a neighbour update. A mark on air is
/// nothing.
#[test]
fn marked_blocks_take_their_shape() {
    let (mut p, dir) = open("m08-shape");
    let blocks = [
        ([3, -61, 3], "minecraft:magma_block"),
        ([3, -60, 3], "minecraft:water"),
        ([8, -50, 8], "minecraft:poppy"),
        ([8, -50, 10], "minecraft:poppy"),
        ([12, -60, 4], "minecraft:oak_fence"),
        ([13, -60, 4], "minecraft:stone"),
    ];
    build(&mut p, &blocks);
    let marked = [[3, -60, 3], [8, -50, 8], [12, -60, 4], [1, 100, 1]];
    arrive(&mut p, vec![("PostProcessing", marks(&marked))]);
    neighbours_arrive(&mut p);
    p.s.wake_chunks();
    assert_eq!(block(&p, here(3, -60, 3)), "minecraft:bubble_column");
    assert_eq!(block(&p, here(4, -60, 3)), "minecraft:water", "it flows first");
    assert_eq!(block(&p, here(8, -50, 8)), "minecraft:air", "marked plant without soil");
    assert_eq!(block(&p, here(8, -50, 10)), "minecraft:poppy", "without a mark, it stays");
    let fence = crate::blocks::probe::state_string(&p.s, p.s.get(here(12, -60, 4)));
    assert!(fence.contains("east=true") && fence.contains("west=false"), "{fence}");
    finish(p, dir);
}

fn tick(name: &str, at: [i32; 3], delay: Nbt, priority: Nbt) -> Nbt {
    let [x, y, z] = at.map(|v| Nbt::Double(f64::from(v)));
    let name = Nbt::String(name.into());
    let fields = [("i", name), ("x", x), ("y", y), ("z", z), ("t", delay), ("p", priority)];
    Nbt::Compound(fields.map(|(k, v)| (k.to_owned(), v)).into())
}

/// Delays of the ticks of the crafted chunk as a save would write them now.
fn saved_delays(p: &mut Probe, key: &str) -> Vec<i64> {
    p.s.export_chunk_ticks(AT);
    let c = p.s.chunks.get(&AT).and_then(Option::as_ref).expect("crafted chunk");
    nbtio::list(c.root.get(key)).iter().map(|t| nbtio::int(t, "t").expect("delay")).collect()
}

/// The delay of a saved tick runs from the moment its chunk can tick, not from its reading: until
/// the 8 neighbours are there it is saved again as it was, and the same tick is refused at its
/// position. Numbers of any type are read (decimals cut), fluids without their namespace too.
/// Before: the delay ran while the chunk waited, a tick written with decimals or a short fluid name
/// was dropped.
#[test]
fn saved_ticks_sleep_until_the_neighbours_are_there() {
    let (mut p, dir) = open("m08-asleep");
    build(&mut p, &[([5, -60, 5], "minecraft:sand"), ([9, -60, 9], "minecraft:water")]);
    let (sand_at, water_at) = (here(5, -60, 5), here(9, -60, 9));
    let sand = tick("minecraft:sand", sand_at, Nbt::Float(5.9), Nbt::Byte(0));
    let water = tick("water", water_at, Nbt::Long(3), Nbt::Short(0));
    arrive(&mut p, vec![("block_ticks", Nbt::List(vec![sand])), ("fluid_ticks", Nbt::List(vec![water]))]);
    p.s.cmd.forced.insert(AT);
    game_ticks(&mut p, 8);
    assert_eq!((saved_delays(&mut p, "block_ticks"), saved_delays(&mut p, "fluid_ticks")), (vec![5], vec![3]));
    let sand = u32::from(p.s.bs.t.block_id("minecraft:sand"));
    let now = p.s.time;
    assert!(!p.s.bs.block_ticks.schedule(sand_at, sand, now, 0, 0), "the same tick is refused");
    assert_eq!(block(&p, here(10, -60, 9)), "minecraft:air", "asleep");
    neighbours_arrive(&mut p);
    game_ticks(&mut p, 2);
    assert_eq!((saved_delays(&mut p, "block_ticks"), saved_delays(&mut p, "fluid_ticks")), (vec![3], vec![1]));
    assert_eq!(block(&p, here(10, -60, 9)), "minecraft:air", "not due yet");
    game_ticks(&mut p, 1);
    assert_eq!(block(&p, here(10, -60, 9)), "minecraft:water", "due 3 ticks after the last neighbour");
    game_ticks(&mut p, 2);
    assert_eq!(saved_delays(&mut p, "block_ticks"), [0i64; 0], "due 5 ticks after the last neighbour");
    finish(p, dir);
}

/// The chunks forced in the player's own world are loaded when the world opens, with the two rings
/// around them, and tick far from the player. Before: only those of the other worlds were, a farm
/// kept loaded stood still until the player came near.
#[test]
fn forced_chunks_of_the_players_own_world_tick_after_reopening() {
    let (mut p, dir) = crate::other_dimension_send_tests::new_world("m08-forced");
    run(&mut p, "forceload add 1000 1000");
    p.s.save(true);
    drop(p);
    let mut p = crate::other_dimension_send_tests::open_world(&dir);
    let present = |c: (i32, i32)| matches!(p.s.chunks.get(&c), Some(Some(_)));
    assert!((60..=64).all(|x| (60..=64).all(|z| present((x, z)))), "the forced chunk or a chunk around it is missing");
    run(&mut p, "setblock 1000 -50 1000 minecraft:sand");
    game_ticks(&mut p, 40);
    assert_eq!(block(&p, [1000, -50, 1000]), "minecraft:air", "the sand never fell");
    assert_eq!(block(&p, [1000, -60, 1000]), "minecraft:sand", "the sand did not land");
    finish(p, dir);
}

/// `/clone` copies the ticks already run in the current game tick too: a command block that copies
/// itself hands its own tick over, so the copy runs in turn on the next tick. Before: only the
/// ticks still waiting were copied, the chain stopped at the first copy.
#[test]
fn a_command_block_copying_itself_hands_its_tick_over() {
    let (mut p, dir) = open("m08-clone");
    let copy = "minecraft:command_block{Command:\"clone ~ ~ ~ ~ ~ ~ ~ ~ ~2\"}";
    run(&mut p, &format!("setblock 4 -60 4 {copy}"));
    run(&mut p, "setblock 5 -60 4 minecraft:redstone_block");
    let command_block = u32::from(p.s.bs.t.block_id("minecraft:command_block"));
    // A count of game ticks, not a duration: the powered block runs on the next one.
    for _ in 0..5 {
        game_ticks(&mut p, 1);
        if block(&p, [4, -60, 6]) == "minecraft:command_block" {
            break;
        }
    }
    assert_eq!(block(&p, [4, -60, 6]), "minecraft:command_block", "setup: the first copy");
    assert!(p.s.bs.block_ticks.has([4, -60, 6], command_block), "the copy got no tick");
    game_ticks(&mut p, 1);
    assert_eq!(block(&p, [4, -60, 8]), "minecraft:command_block", "the copy did not run in turn");
    finish(p, dir);
}

/// An entry of `/schedule` taken late forgets its id at the current tick, like the game: the entry
/// of the same id due right now still runs but `clear` no longer sees it, and the late id stays
/// behind. Before: the current one was still cleared.
#[test]
fn overdue_entry_forgets_the_same_id_due_now() {
    for ordered in [false, true] {
        let mut q = ScheduledFunctions::new(ordered);
        q.add(3, "a:x".into());
        q.add(8, "a:x".into());
        q.add(8, "a:y".into());
        assert_eq!(q.pop_due(8).as_deref(), Some("a:x"), "ordered: {ordered}");
        assert_eq!(q.names(), ["a:x", "a:y"], "the late id stays");
        assert_eq!(q.remove_named("a:x"), 1, "ordered: {ordered}: the late id only");
        assert_eq!(q.names(), ["a:y"], "ordered: {ordered}");
        assert_eq!(q.pop_due(8).as_deref(), Some("a:x"), "ordered: {ordered}: the entry due now still runs");
        assert_eq!(q.pop_due(8).as_deref(), Some("a:y"));
        assert_eq!(q.pop_due(8), None);
        assert!(q.is_empty() && q.names().is_empty(), "ordered: {ordered}");
    }
}

/// The due tick of a saved event is read from a number of any type, decimals cut. Before: an event
/// written with decimals was dropped.
#[test]
fn saved_events_read_any_number() {
    let world = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-m08-events-{}", std::process::id())));
    let file = crate::commands::schedule::file_path(&world);
    std::fs::create_dir_all(file.parent().expect("parent")).expect("data folder");
    let compound =
        |fields: Vec<(&str, Nbt)>| Nbt::Compound(fields.into_iter().map(|(k, v)| (k.to_owned(), v)).collect());
    let text = |t: &str| Nbt::String(t.to_owned());
    let event = |id: &str, due: Nbt| {
        let callback = compound(vec![("type", text("function")), ("id", text(id))]);
        compound(vec![("trigger_time", due), ("id", text(id)), ("callback", callback)])
    };
    let events = vec![
        event("a:double", Nbt::Double(8.9)),
        event("a:float", Nbt::Float(7.0)),
        event("a:byte", Nbt::Byte(6)),
        event("a:text", text("5")),
    ];
    let root = compound(vec![("data", compound(vec![("events", Nbt::List(events))]))]);
    std::fs::write(&file, nbtio::gzip(&nbtio::encode_root(&root))).expect("file");
    let mut q = ScheduledFunctions::new(true);
    q.read_saved(&world);
    let read: Vec<(i64, String)> = q.entries().into_iter().map(|(due, id, _)| (due, id)).collect();
    assert_eq!(read, [(6, "a:byte"), (7, "a:float"), (8, "a:double")].map(|(t, id)| (t, id.to_owned())));
}

/// Texts proposed for `text`; `None` when no answer leaves at all.
fn proposed(p: &mut Probe, text: &str) -> Option<Vec<String>> {
    let _ = p.take_events();
    p.s.answer_suggestions(1, text);
    p.take_events().into_iter().find_map(|e| match e {
        Event::CommandSuggestions(s) => Some(s.list.into_iter().map(|(text, _)| text).collect()),
        _ => None,
    })
}

/// `/schedule clear` proposes the waiting functions like any identifier: by their path without the
/// namespace too. A waiting tag makes the request fail in the game, no answer leaves. Before: `to`
/// proposed nothing, and tags were proposed although `clear` refuses them.
#[test]
fn schedule_clear_suggests_identifiers() {
    let (mut p, dir) = open("m08-suggest");
    p.s.cmd.op = 4;
    let due = p.s.time + 1000;
    p.s.cmd.scheduled.add(due, "minecraft:tock".into());
    p.s.cmd.scheduled.add(due, "a:tick/tower".into());
    let list = |l: &[&str]| Some(l.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>());
    assert_eq!(proposed(&mut p, "/schedule clear to"), list(&["a:tick/tower", "minecraft:tock"]));
    assert_eq!(proposed(&mut p, "/schedule clear minecraft:"), list(&["minecraft:tock"]));
    p.s.cmd.scheduled.add(due, "#a:all".into());
    assert_eq!(proposed(&mut p, "/schedule clear to"), None, "a waiting tag");
    assert!(proposed(&mut p, "/time set n").is_some_and(|l| !l.is_empty()), "the next requests are answered");
    finish(p, dir);
}
