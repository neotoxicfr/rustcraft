//! `/clone`, `/place`, `/locate poi`, `/worldborder` and the game master blocks: dimensions, order
//! of the checks, features named or written inline, points of interest of chunks nothing surveyed
//! yet, mode of a structure block and of a test block loaded from data, what a saved template
//! holds, precision and rounding of the border. Fresh flat world of a fixed seed: the 26.3 cache
//! and the client jar are required (absent: FAILURE).

use std::path::PathBuf;
use std::sync::Arc;

use rc_client::Event;
use rc_proto::nbt::Nbt;
use rc_proto::{BlockPos, Reader};
use rc_proto_v777::special::{StructureBlock, write_set_structure_block};

use crate::blocks::probe::{Probe, state_string};
use crate::commands::ents::E;
use crate::newworld::{NewWorld, Preset, create_world};

/// First free height above the ground of the flat world.
const Y: i32 = -60;

struct W {
    p: Probe,
    dir: PathBuf,
}

fn data() -> Arc<rc_data::VersionData> {
    let data = Arc::new(rc_testdata::version_data().expect("26.3 data cache missing"));
    assert!(crate::registries::client_jar(&data).is_some(), "26.3 client jar missing");
    data
}

fn created(tag: &str, preset: Preset) -> (PathBuf, Arc<rc_data::VersionData>) {
    let data = data();
    let dir = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-clone-place-{tag}-{}", std::process::id())));
    let mut nw = NewWorld::new(tag);
    nw.seed = 7;
    nw.preset = preset;
    nw.allow_commands = true;
    nw.generate_structures = false;
    create_world(&dir, &data, &nw).expect("world creation");
    (dir, data)
}

/// The world of `dir` opened with the player at `at`, the chunks -2..=3 around its own loaded.
fn opened(dir: PathBuf, data: Arc<rc_data::VersionData>, at: [f64; 3]) -> W {
    let mut p = Probe::open(&dir, data);
    p.s.pos = at;
    p.s.game_mode = 1;
    let (cx, cz) = ((at[0] as i32) >> 4, (at[2] as i32) >> 4);
    let around: Vec<(i32, i32)> = (-2..=3).flat_map(|x| (-2..=3).map(move |z| (cx + x, cz + z))).collect();
    p.s.load_now(&around);
    assert!(around.iter().all(|c| p.s.chunks.get(c).is_some_and(Option::is_some)), "chunks around the player");
    let _ = p.take_events();
    W { p, dir }
}

fn world(tag: &str) -> W {
    let (dir, data) = created(tag, Preset::Flat);
    opened(dir, data, [8.5, f64::from(Y), 8.5])
}

impl W {
    fn run(&mut self, text: &str) -> (bool, i32) {
        let src = self.p.s.player_source();
        self.p.s.perform(src, text)
    }

    /// Result of a command that must succeed.
    fn cmd(&mut self, text: &str) -> i32 {
        let _ = self.p.take_events();
        let (ok, n) = self.run(text);
        assert!(ok, "command refused: {text}: {}", self.chat());
        n
    }

    /// The command must fail with the message `key`.
    fn refused(&mut self, text: &str, key: &str) {
        let _ = self.p.take_events();
        let (ok, _) = self.run(text);
        let chat = self.chat();
        assert!(!ok && chat.contains(&format!("\"{key}\"")), "{text}: {key} expected, got {ok} {chat}");
    }

    fn chat(&self) -> String {
        let text = |e: &Event| match e {
            Event::Chat { component, .. } => Some(format!("{component:?}")),
            _ => None,
        };
        self.p.take_events().iter().filter_map(text).collect::<Vec<_>>().join("\n")
    }

    fn name(&self, at: [i32; 3]) -> String {
        state_string(&self.p.s, self.p.s.get(at))
    }

    fn be(&self, at: [i32; 3]) -> Nbt {
        self.p.s.be_get(at).cloned().expect("block entity")
    }

    fn mode(&self, at: [i32; 3]) -> Option<String> {
        self.be(at).get("mode").and_then(Nbt::as_str).map(str::to_owned)
    }

    /// Saves (`mode` 0, `action` 1) or loads (1, 2) with the structure block at `at`.
    fn structure(&mut self, at: [i32; 3], load: bool, name: &str, offset: [i8; 3], size: [i8; 3]) {
        let s = StructureBlock {
            action: if load { 2 } else { 1 },
            mode: i32::from(load),
            name: name.into(),
            offset,
            size,
            mirror: 0,
            rotation: 0,
            data: String::new(),
            integrity: 1.0,
            seed: 0,
            // Entities kept (first bit off), bounding box shown.
            flags: 4,
        };
        let mut buf = Vec::new();
        write_set_structure_block(&mut buf, BlockPos::new(at[0], at[1], at[2]), &s);
        let id = self.p.s.peer.ids().set_structure_block;
        let _ = self.p.take_events();
        assert!(self.p.s.tech_packet(id, &mut Reader::new(&buf)), "packet not consumed");
        let done = if load { "structure_block.load_success" } else { "structure_block.save_success" };
        let chat = self.chat();
        assert!(chat.contains(done), "{done} expected: {chat}");
    }

    /// Saves the area of `size` two blocks east of (0, Y, 0) as `m21:<name>`; its file.
    fn saved(&mut self, name: &str, size: [i8; 3]) -> Nbt {
        self.cmd(&format!("setblock 0 {Y} 0 minecraft:structure_block[mode=save]"));
        self.structure([0, Y, 0], false, &format!("m21:{name}"), [2, 0, 0], size);
        let file = self.p.s.world.join("generated").join("m21").join("structure").join(format!("{name}.nbt"));
        crate::nbtio::read_dat(&file).expect("template file")
    }

    fn count(&self, ty: &str) -> usize {
        self.p.s.all_ents().into_iter().filter(|&e| e != E::Player && self.p.s.ent_type(e) == ty).count()
    }

    /// Saves, closes and opens the world again with the player at `at`.
    fn reopened(mut self, at: [f64; 3]) -> W {
        self.p.s.save(true);
        let data = self.p.s.data.clone();
        let W { p, dir } = self;
        drop(p);
        opened(dir, data, at)
    }

    fn finish(self) {
        let W { p, dir } = self;
        drop(p);
        let _ = std::fs::remove_dir_all(dir);
    }
}

/// `clone from <dimension>` without `to` copies into the dimension the command runs in. Before:
/// into the source dimension.
#[test]
fn clone_from_another_dimension_lands_in_the_dimension_of_the_command() {
    let mut w = world("from");
    let gold = w.p.s.default_state("minecraft:gold_block");
    w.p.s.in_world("minecraft:the_nether", |s| {
        s.load_now(&[(0, 0)]);
        s.set_block([4, 100, 4], gold, crate::blocks::flag::CLIENTS);
    });
    assert_eq!(w.cmd("clone from minecraft:the_nether 4 100 4 4 100 4 6 100 6"), 1);
    assert_eq!(w.name([6, 100, 6]), "minecraft:gold_block", "copied where the command runs");
    let left = w.p.s.in_world("minecraft:the_nether", |s| s.get([6, 100, 6]));
    assert_ne!(left, gold, "nothing written in the source dimension");
    w.finish();
}

/// `clone … masked` leaves out every air: a dug cave no longer hollows the destination. Before:
/// only the plain air was left out.
#[test]
fn clone_masked_leaves_out_every_air() {
    let mut w = world("masked");
    for air in ["cave_air", "void_air", "air"] {
        w.run(&format!("setblock 0 {Y} 20 minecraft:{air}"));
        assert_eq!(w.name([0, Y, 20]), format!("minecraft:{air}"));
        w.run(&format!("setblock 4 {Y} 20 minecraft:stone"));
        w.refused(&format!("clone 0 {Y} 20 0 {Y} 20 4 {Y} 20 masked"), "commands.clone.failed");
        assert_eq!(w.name([4, Y, 20]), "minecraft:stone", "{air}");
    }
    w.finish();
}

/// The corners and the destination of `clone` are checked one after the other in the order they
/// are typed: loaded, then inside the build height. The source box is checked from the first
/// corner to the second: typed from high to low it checks nothing in between, and the chunks
/// missing there are loaded.
#[test]
fn clone_checks_its_positions_like_the_game() {
    let mut w = world("order");
    w.refused(&format!("clone 0 {Y} 0 0 {Y} 0 0 5000 0"), "argument.pos.outofworld");
    w.refused(&format!("clone 0 5000 0 0 {Y} 0 90000 {Y} 0"), "argument.pos.outofworld");
    w.refused(&format!("clone 90000 {Y} 0 0 5000 0 0 5000 0"), "argument.pos.unloaded");
    // Chunk 8 loaded, 4 to 7 not.
    w.p.s.load_now(&[(8, 0)]);
    assert!(!w.p.s.is_loaded([96, 0, 0]), "the gap of the scenario");
    let ground = Y - 1;
    w.refused(&format!("clone 48 {ground} 0 130 {ground} 0 -32 {Y} 0"), "argument.pos.unloaded");
    assert_eq!(w.cmd(&format!("clone 130 {ground} 0 48 {ground} 0 -32 {Y} 0")), 83, "one row of ground");
    assert_eq!(w.name([50, Y, 0]), w.name([50, ground, 0]), "read in a chunk loaded for the copy");
    w.finish();
}

/// A chunk between the corners that can be neither read nor generated: nothing is copied, where
/// it was copied as air over what stood there.
#[test]
fn clone_refuses_a_source_it_cannot_read() {
    let mut w = world("clone-unreadable");
    let ground = Y - 1;
    w.p.s.load_now(&[(8, 0)]);
    // What the read of a damaged chunk leaves behind.
    w.p.s.chunks.insert((6, 0), None);
    let kept = w.name([0, Y, 0]);
    w.refused(&format!("clone 130 {ground} 0 48 {ground} 0 -32 {Y} 0"), "argument.pos.unloaded");
    assert_eq!(w.name([0, Y, 0]), kept, "nothing written");
    assert_eq!(w.name([-20, Y, 0]), kept, "nothing written");
    w.finish();
}

/// A debug world is recognised when it is opened, and announced as one to the host.
#[test]
fn a_debug_world_is_known_from_its_opening() {
    for (preset, tag, expected) in [(Preset::Debug, "debug-open", true), (Preset::Flat, "flat-open", false)] {
        let (dir, data) = created(tag, preset);
        let mut p = Probe::open(&dir, data);
        assert_eq!(p.s.debug_world, expected, "{tag}");
        p.s.join();
        let events = p.take_events();
        let announced = events.iter().find_map(|e| match e {
            Event::Joined { login, .. } => Some(login.spawn.debug),
            _ => None,
        });
        assert_eq!(announced, Some(expected), "{tag}");
        // Unknown to the registry: refused as the command is read, whatever the generator holds.
        let mut w = W { p, dir };
        w.refused("place feature minecraft:nope", "argument.resource_or_id.no_such_element");
        w.finish();
    }
}

/// World of every block state: no block changes, the commands that write blocks fail. Before:
/// they wrote.
#[test]
fn the_debug_world_refuses_block_changes() {
    let read = |preset: Preset, tag: &str| {
        let (dir, _) = created(tag, preset);
        let debug = crate::dims::GenSettings::read(&dir).is_debug("minecraft:overworld");
        let _ = std::fs::remove_dir_all(&dir);
        debug
    };
    assert!(read(Preset::Debug, "debug-settings"));
    let mut w = world("debug");
    assert!(!w.p.s.debug_world, "a flat world is not one");
    w.p.s.debug_world = true;
    w.refused(&format!("setblock 1 {Y} 1 minecraft:stone"), "commands.setblock.failed");
    w.refused(&format!("fill 1 {Y} 1 2 {Y} 2 minecraft:stone"), "commands.fill.failed");
    w.refused(&format!("clone 1 {} 1 2 {} 2 1 {Y} 1", Y - 1, Y - 1), "commands.clone.failed");
    let stone = w.p.s.default_state("minecraft:stone");
    assert!(!w.p.s.set_block([1, Y, 1], stone, crate::blocks::flag::CLIENTS), "whatever writes the block");
    assert_eq!(w.name([1, Y, 1]), "minecraft:air");
    w.finish();
}

/// A block mined in survival in the debug world stays: the tool wears, but the block gives
/// neither loot, nor experience, nor its contents, however many times it is mined. The same
/// blocks give theirs in an ordinary world.
#[test]
fn a_block_mined_in_the_debug_world_gives_nothing() {
    let mut w = world("debug-mining");
    let (ore, chest) = ([1, Y, 1], [3, Y, 1]);
    w.cmd(&format!("setblock 1 {Y} 1 minecraft:diamond_ore"));
    w.cmd(&format!("setblock 3 {Y} 1 minecraft:chest{{Items:[{{Slot:0b,id:\"minecraft:apple\",count:1}}]}}"));
    let hand = 36 + w.p.s.held as usize;
    w.p.s.slots[hand] = Some(crate::player::Stack { id: "minecraft:diamond_pickaxe".into(), count: 1, components: None });
    w.p.s.game_mode = 0;
    w.p.s.debug_world = true;
    let mined = |w: &W| w.p.s.prog.stats.get("minecraft:mined", "minecraft:diamond_ore");
    for _ in 0..3 {
        assert!(w.p.s.player_destroy_block(ore) && w.p.s.player_destroy_block(chest));
    }
    assert_eq!((w.name(ore), w.p.s.life.drops.len(), w.p.s.life.orbs.len()), ("minecraft:diamond_ore".into(), 0, 0));
    assert!(w.name(chest).starts_with("minecraft:chest"));
    assert_eq!(crate::nbtio::list(w.be(chest).get("Items")).len(), 1, "contents kept");
    assert_eq!(mined(&w), 0, "not counted as mined");
    let damage = w.p.s.slots[hand].as_ref().and_then(|s| crate::items::component(s, "minecraft:damage")?.as_i64());
    assert_eq!(damage, Some(6), "the tool wears all the same");
    w.p.s.debug_world = false;
    assert!(w.p.s.player_destroy_block(ore) && w.p.s.player_destroy_block(chest));
    assert_eq!((w.name(ore), w.name(chest)), ("minecraft:air".into(), "minecraft:air".into()));
    assert_eq!(w.p.s.life.drops.len(), 3, "a diamond, the chest and its apple");
    assert_eq!(mined(&w), 1);
    w.finish();
}

/// The debug world has neither scheduled nor random ticks: without them its leaves would drop
/// their loot without end. The tick its sand waits for is still due once the world is an ordinary
/// one. The players are told what the world is.
#[test]
fn the_debug_world_ticks_no_block() {
    let mut w = world("debug-ticks");
    let (leaves, sand) = ([1, Y + 3, 1], [3, Y + 3, 1]);
    w.cmd("gamerule random_tick_speed 4096");
    w.cmd(&format!("setblock 1 {} 1 minecraft:oak_leaves[distance=7,persistent=false]", Y + 3));
    w.cmd(&format!("setblock 3 {} 1 minecraft:sand", Y + 3));
    w.p.s.debug_world = true;
    assert!(w.p.s.lan_spawn_info().debug);
    for _ in 0..40 {
        w.p.s.time += 1;
        w.p.s.tick_level_blocks(true);
    }
    assert!(w.name(leaves).starts_with("minecraft:oak_leaves"), "{}", w.name(leaves));
    assert_eq!((w.name(sand), w.p.s.life.drops.len()), ("minecraft:sand".into(), 0));
    w.p.s.debug_world = false;
    for _ in 0..40 {
        w.p.s.time += 1;
        w.p.s.tick_level_blocks(false);
    }
    assert_eq!((w.name(leaves), w.name(sand)), ("minecraft:air".into(), "minecraft:air".into()), "an ordinary world");
    w.finish();
}

/// `place feature` reads its features under the registry name of the game (so they are suggested
/// and an unknown one is refused when the server reads the command), places those nothing uses in the
/// dimension and those written inline. Before: no suggestion, the last two refused.
#[test]
fn place_feature_knows_every_feature() {
    let mut w = world("feature");
    assert!(w.p.s.cmd.data.contains("minecraft:worldgen/feature", "minecraft:ore_iron"));
    w.refused("place feature minecraft:nope", "argument.resource_or_id.no_such_element");
    w.refused("place feature 12", "argument.resource_or_id.no_such_element");
    w.refused("place feature \"minecraft:ore_iron\"", "argument.resource_or_id.failed_to_parse");
    // A melon patch belongs to the jungles, the crimson roots to the Nether.
    w.cmd(&format!("setblock 3 {} 3 minecraft:crimson_nylium", Y - 1));
    assert_eq!(w.cmd(&format!("place feature minecraft:crimson_roots 3 {Y} 3")), 1);
    assert_eq!(w.name([3, Y, 3]), "minecraft:crimson_roots");
    assert!(w.chat().contains("\"commands.place.feature.success\""));
    let gold = "{type:\"minecraft:simple_block\",to_place:{id:\"minecraft:gold_block\"}}";
    w.cmd(&format!("place feature {gold} 5 {Y} 5"));
    assert_eq!(w.name([5, Y, 5]), "minecraft:gold_block");
    assert!(w.chat().contains("\"commands.place.feature.success.inline\""));
    w.refused(&format!("place feature {{type:\"minecraft:nope\"}} 5 {Y} 5"), "argument.resource_or_id.failed_to_parse");
    w.refused("place feature minecraft:crimson_roots 3 5000 3", "argument.pos.outofworld");
    w.finish();
}

/// A feature written inline is read with the command: a wrong one is refused with the place of the
/// error, even where nothing runs it, and a function that holds one does not load. A number does
/// for a boolean. Before: accepted without its required fields, refused only when run.
#[test]
fn an_inline_feature_is_checked_when_the_command_is_read() {
    let (dir, data) = created("feature-inline", Preset::Flat);
    let pack = dir.join("datapacks").join("m21");
    std::fs::create_dir_all(pack.join("data/m21/function")).expect("pack folder");
    let meta = r#"{"pack":{"description":"m21","pack_format":121,"min_format":121,"max_format":121}}"#;
    std::fs::write(pack.join("pack.mcmeta"), meta).expect("pack file");
    for (name, rest) in [("whole", ",exact:0b"), ("partial", "")] {
        let line = format!("place feature {{type:\"minecraft:end_gateway\"{rest}}} 5 {Y} 5\n");
        std::fs::write(pack.join(format!("data/m21/function/{name}.mcfunction")), line).expect("pack file");
    }
    let mut w = opened(dir, data, [8.5, f64::from(Y), 8.5]);
    let loaded = |name: &str| w.p.s.cmd.functions.contains_key(name);
    assert_eq!((loaded("m21:whole"), loaded("m21:partial")), (true, false));
    let failed = "argument.resource_or_id.failed_to_parse";
    let partial = "place feature {type:\"minecraft:end_gateway\"}";
    w.refused(partial, failed);
    w.refused(&format!("execute if block 0 {Y} 0 minecraft:stone run {partial}"), failed);
    let _ = w.p.take_events();
    let _ = w.run(partial);
    assert!(w.chat().contains("command.context.here"), "the place of the error");
    w.cmd(&format!("place feature {{type:\"minecraft:end_podium\",active:1}} 8 {} 8", Y + 10));
    assert_eq!(w.name([9, Y + 10, 8]), "minecraft:end_portal");
    let growth = "{type:\"minecraft:multiface_growth\",block:\"minecraft:glow_lichen\",search_range:1b,\
                  can_place_on_floor:1,can_be_placed_on:\"#minecraft:dirt\"}";
    w.cmd(&format!("setblock 2 {} 2 minecraft:dirt", Y - 1));
    w.cmd(&format!("place feature {growth} 2 {Y} 2"));
    assert!(w.name([2, Y, 2]).starts_with("minecraft:glow_lichen"), "{}", w.name([2, Y, 2]));
    w.finish();
}

/// The checks of `place` follow the game's order: position before the template, structure and pool
/// before the position; a position outside the world is refused.
#[test]
fn place_checks_in_the_order_of_the_game() {
    let mut w = world("place-order");
    w.refused("place template minecraft:igloo/top 0 5000 0", "argument.pos.outofworld");
    w.refused(&format!("place template x:nope 100000 {Y} 0"), "argument.pos.unloaded");
    w.refused(&format!("place template x:nope 0 {Y} 0"), "commands.place.template.invalid");
    w.refused("place structure minecraft:igloo 0 5000 0", "argument.pos.outofworld");
    w.refused(&format!("place jigsaw x:nope minecraft:empty 1 100000 {Y} 0"), "commands.place.jigsaw.invalid");
    let pool = "minecraft:pillager_outpost/base_plates";
    w.refused(&format!("place jigsaw {pool} minecraft:empty 1 100000 {Y} 0"), "argument.pos.unloaded");
    w.finish();
}

/// A point of interest placed or removed in a chunk read back from the disk before anything
/// searched there is known at once, and saved. Before: the change was forgotten, the bell taken
/// away was still found and the new one never.
#[test]
fn a_block_changed_before_the_first_survey_reaches_the_registry() {
    let at = [8.5, f64::from(Y), 8.5];
    let mut w = world("poi-change");
    w.cmd(&format!("setblock 3 {Y} 3 minecraft:bell"));
    assert_eq!(w.cmd("locate poi minecraft:meeting"), 7, "from (8, 8) to (3, 3)");
    let mut w = w.reopened(at);
    w.cmd(&format!("setblock 3 {Y} 3 minecraft:air"));
    w.cmd(&format!("setblock 8 {Y} 5 minecraft:bell"));
    // Written from the changed section, without a search.
    let mut w = w.reopened(at);
    assert_eq!(w.cmd("locate poi minecraft:meeting"), 3, "from (8, 8) to (8, 5)");
    w.cmd(&format!("setblock 8 {Y} 5 minecraft:air"));
    w.refused("locate poi minecraft:meeting", "commands.locate.poi.not_found");
    w.finish();
}

/// `locate poi` searches every chunk ever saved, loaded or not, even one no search had surveyed,
/// and loads none; what changes there afterwards is known too. Before: only the loaded chunks.
#[test]
fn locate_poi_reads_the_chunks_of_an_earlier_session() {
    let mut w = world("poi-disk");
    w.cmd(&format!("setblock 3 {Y} 3 minecraft:bell"));
    let far = [203.5, f64::from(Y), 3.5];
    let mut w = w.reopened(far);
    assert!(!w.p.s.is_loaded([3, 0, 3]));
    assert_eq!(w.cmd("locate poi minecraft:meeting"), 200);
    assert!(!w.p.s.is_loaded([3, 0, 3]), "searched without loading its blocks");
    w.p.s.load_now(&[(0, 0)]);
    assert_eq!(w.cmd("locate poi minecraft:meeting"), 200);
    w.cmd(&format!("setblock 3 {Y} 3 minecraft:air"));
    w.refused("locate poi minecraft:meeting", "commands.locate.poi.not_found");
    w.finish();
}

/// Test instance blocks of an earlier session, their chunks not loaded: `/test` reads their data,
/// so loads them, in every dimension of the save, even one not opened yet. Before: `locate` and
/// `clear…` found nothing, `run…` and `reset…` said there was no test instance there.
#[test]
fn test_reads_the_blocks_of_an_earlier_session() {
    let data = crate::gametest::Data::new(Some("minecraft:always_pass".into()), [1, 1, 1], rc_worldgen::template::Rot::None);
    let (here, there) = ([3, Y + 1, 3], [190, 60, 3]);
    let mut w = world("test-disk");
    let lay = |s: &mut crate::server::Server, at: [i32; 3]| {
        s.load_now(&[(at[0] >> 4, at[2] >> 4)]);
        let block = s.default_state("minecraft:test_instance_block");
        assert!(s.set_block(at, block, crate::blocks::flag::ALL));
        s.ti_set(at, &data);
    };
    lay(&mut w.p.s, here);
    w.p.s.in_world("minecraft:the_nether", |s| lay(s, there));
    let far = [203.5, f64::from(Y), 3.5];
    let mut w = w.reopened(far);
    assert!(!w.p.s.is_loaded(here) && w.p.s.dims.parked.is_empty(), "the scenario");
    assert_eq!(w.cmd("test locate minecraft:always_pass"), 2, "this world and the Nether");
    let mut w = w.reopened(far);
    assert!(!w.p.s.is_loaded(here));
    assert_eq!(w.cmd("test resetthese"), 1);
    // A test put back in place keeps its chunks loaded, in the next sessions too.
    w.cmd("forceload remove all");
    let mut w = w.reopened(far);
    assert!(!w.p.s.is_loaded(here));
    assert_eq!(w.cmd("test clearthese"), 1);
    assert_eq!(w.name(here), "minecraft:air");
    w.refused("test clearthese", "commands.test.clear.error.no_tests");
    w.finish();
}

/// The state of a structure block follows the mode of the data it loads, data mode without one.
/// Before: the state kept its mode, the block showed one and did another.
#[test]
fn structure_block_state_follows_the_loaded_mode() {
    let mut w = world("structure-mode");
    let at = [2, Y, 2];
    let mode = |w: &W| w.name(at).split("mode=").nth(1).map(|m| m.trim_end_matches(']').to_owned());
    w.cmd(&format!("setblock 2 {Y} 2 minecraft:structure_block[mode=load]{{mode:\"SAVE\",name:\"m21:a\"}}"));
    assert_eq!((mode(&w).as_deref(), w.mode(at).as_deref()), (Some("save"), Some("SAVE")));
    w.cmd(&format!("data merge block 2 {Y} 2 {{mode:\"CORNER\"}}"));
    assert_eq!((mode(&w).as_deref(), w.mode(at).as_deref()), (Some("corner"), Some("CORNER")));
    w.cmd(&format!("data modify block 2 {Y} 2 mode set value \"nope\""));
    assert_eq!((mode(&w).as_deref(), w.mode(at).as_deref()), (Some("data"), Some("DATA")));
    // Copied with its data by the item (middle click).
    let data = Nbt::Compound(vec![
        ("id".into(), Nbt::String("minecraft:structure_block".into())),
        ("mode".into(), Nbt::String("CORNER".into())),
    ]);
    let components = Nbt::Compound(vec![("minecraft:block_entity_data".into(), data)]);
    let slot = 36 + w.p.s.held as usize;
    w.p.s.slots[slot] =
        Some(crate::player::Stack { id: "minecraft:structure_block".into(), count: 1, components: Some(components) });
    w.p.s.use_item_on_block([5, Y - 1, 5], crate::blocks::Dir::Up, [0.5, 1.0, 0.5]);
    assert_eq!(w.name([5, Y, 5]), "minecraft:structure_block[mode=corner]");
    w.finish();
}

/// Data loaded without a readable mode puts a test block in fail mode, whatever its state shows.
/// Before: start.
#[test]
fn test_block_data_without_a_mode_loads_as_fail() {
    let mut w = world("test-mode");
    let at = [2, Y, 2];
    w.cmd(&format!("setblock 2 {Y} 2 minecraft:test_block[mode=start]{{message:\"x\"}}"));
    assert_eq!(w.mode(at).as_deref(), Some("fail"));
    assert_eq!(w.name(at), "minecraft:test_block[mode=start]", "the state is not touched");
    w.cmd(&format!("data merge block 2 {Y} 2 {{mode:\"log\"}}"));
    assert_eq!(w.mode(at).as_deref(), Some("log"));
    w.cmd(&format!("data merge block 2 {Y} 2 {{mode:\"nope\"}}"));
    assert_eq!(w.mode(at).as_deref(), Some("fail"));
    // Without data at all: the mode of its state.
    w.cmd(&format!("setblock 4 {Y} 2 minecraft:test_block[mode=accept]"));
    assert_eq!(w.mode([4, Y, 2]).as_deref(), Some("accept"));
    w.finish();
}

/// A template covering the structure block that loads it replaces the block: the block entity put
/// there keeps its own data. Before: the settings of the structure block were written into it.
#[test]
fn a_template_over_its_own_structure_block_keeps_its_data() {
    let mut w = world("over-itself");
    w.cmd(&format!("setblock 2 {Y} 0 minecraft:chest{{CustomName:\"mine\"}}"));
    let _ = w.saved("chest", [1, 1, 1]);
    let check = |w: &W, at: [i32; 3], how: &str| {
        assert!(w.name(at).starts_with("minecraft:chest"), "{how}: {}", w.name(at));
        let be = w.be(at);
        assert_eq!(be.get("CustomName").and_then(Nbt::as_str), Some("mine"), "{how}");
        for key in ["integrity", "mode", "sizeX", "author"] {
            assert!(be.get(key).is_none(), "{how}: {key} left in {be:?}");
        }
    };
    let (button, wired) = ([0, Y, 8], [0, Y, 14]);
    w.cmd(&format!("setblock 0 {Y} 8 minecraft:structure_block[mode=load]"));
    w.structure(button, true, "m21:chest", [0, 0, 0], [1, 1, 1]);
    check(&w, button, "from the screen");
    w.cmd(&format!("setblock 0 {Y} 14 minecraft:structure_block{{mode:\"LOAD\",name:\"m21:chest\",posY:0}}"));
    w.cmd(&format!("setblock 1 {Y} 14 minecraft:redstone_block"));
    check(&w, wired, "powered");
    w.finish();
}

/// A saved template holds the furnace as it burns now. Before: as it was at the last save of the
/// world.
#[test]
fn a_saved_furnace_keeps_its_live_state() {
    let mut w = world("furnace");
    w.cmd(&format!(
        "setblock 2 {Y} 0 minecraft:furnace{{Items:[{{Slot:0b,id:\"minecraft:beef\",count:1}},\
         {{Slot:1b,id:\"minecraft:coal\",count:1}}]}}"
    ));
    for _ in 0..5 {
        w.p.tick();
    }
    let live = w.p.s.live_block_data([2, Y, 0]).and_then(|n| crate::nbtio::int(&n, "lit_time_remaining"));
    assert!(live.is_some_and(|v| v > 0), "burning: {live:?}");
    let root = w.saved("furnace", [1, 1, 1]);
    let blocks = crate::nbtio::list(root.get("blocks"));
    let nbt = blocks[0].get("nbt").expect("furnace data");
    assert_eq!(crate::nbtio::int(nbt, "lit_time_remaining"), live);
    assert_eq!(crate::nbtio::list(nbt.get("Items")).len(), 1, "the coal is burnt: {nbt:?}");
    w.finish();
}

/// A saved area holds a rider inside the entity it rides, and an empty entry of its own: placed,
/// the vehicle comes empty and the rider not at all. Before: the rider was placed next to it, and
/// a ridden mob lost its passengers in the file.
#[test]
fn a_saved_rider_is_not_placed_on_its_own() {
    let mut w = world("riders");
    w.cmd(&format!("summon minecraft:oak_boat 3.5 {Y} 1.5 {{Passengers:[{{id:\"minecraft:pig\",NoAI:1b}}]}}"));
    w.cmd(&format!(
        "summon minecraft:spider 3.5 {Y} 3.5 {{NoAI:1b,Passengers:[{{id:\"minecraft:skeleton\",NoAI:1b}}]}}"
    ));
    let types = ["oak_boat", "pig", "spider", "skeleton"].map(|t| format!("minecraft:{t}"));
    let counts = |w: &W| types.each_ref().map(|t| w.count(t));
    assert_eq!(counts(&w), [1, 1, 1, 1]);
    let root = w.saved("riders", [5, 4, 5]);
    let entries = crate::nbtio::list(root.get("entities"));
    let id = |n: &Nbt| n.get("id").and_then(Nbt::as_str).map(str::to_owned);
    let saved: Vec<(Option<String>, Vec<Option<String>>)> = entries
        .iter()
        .filter_map(|e| e.get("nbt"))
        .map(|n| (id(n), crate::nbtio::list(n.get("Passengers")).iter().map(id).collect()))
        .collect();
    assert_eq!(saved.len(), 4, "every entity has its entry: {saved:?}");
    assert_eq!(saved.iter().filter(|(id, _)| id.is_none()).count(), 2, "the riders' are empty: {saved:?}");
    for (vehicle, rider) in [(0, 1), (2, 3)] {
        let want = (Some(types[vehicle].clone()), vec![Some(types[rider].clone())]);
        assert!(saved.contains(&want), "{want:?} in {saved:?}");
    }
    w.cmd(&format!("place template m21:riders 20 {Y} 20"));
    assert_eq!(counts(&w), [2, 1, 2, 1], "vehicles placed empty");
    w.finish();
}

/// The border keeps its damage and its safe zone in double precision: 0.2 typed (single precision)
/// is not the 0.2 of a new world, so the first command is accepted and only the second refused.
/// Its messages round half up. Before: refused at once, half to even.
#[test]
fn border_settings_have_the_precision_and_rounding_of_the_game() {
    let mut w = world("border-precision");
    w.cmd("worldborder damage amount 0.2");
    assert!(w.chat().contains("\"0.20\""));
    w.refused("worldborder damage amount 0.2", "commands.worldborder.damage.amount.failed");
    w.refused("worldborder damage buffer 5", "commands.worldborder.damage.buffer.failed");
    w.cmd("worldborder damage buffer 0.125");
    assert!(w.chat().contains("\"0.13\""));
    w.cmd("worldborder set 10.25");
    assert!(w.chat().contains("\"10.3\""));
    w.cmd("worldborder set 10.5");
    assert_eq!(w.cmd("worldborder get"), 11);
    assert!(w.chat().contains("\"11\""));
    let w = w.reopened([0.5, f64::from(Y), 0.5]);
    assert_eq!((w.p.s.cmd.border.damage, w.p.s.cmd.border.buffer), (f64::from(0.2f32), 0.125), "saved as is");
    w.finish();
}
