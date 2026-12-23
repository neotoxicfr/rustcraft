mod maps;
mod oracle;
pub(crate) mod snbt;

use rc_proto::nbt::Nbt;
use snbt::nbt;

use crate::chain::{CHAIN, OLDEST_CONVERTIBLE, apply_with};
use crate::kind::Kind;
use crate::map::{Layouts, Schema, can_hold};
use crate::walk;
use crate::{CURRENT_VERSION, Context, FileKind, Outcome, convert, data_version, data_version_or};
use crate::{requires_file_fixing, upgrade, upgrade_from, upgrade_from_or_unchanged, upgrade_to};

/// The game asks to move files first for any world before its last file move (4899).
#[test]
fn file_fixing_needed_below_the_last_file_move() {
    for (version, needed) in [
        (-1, true),
        (1343, true),
        (4771, true),
        (4772, true),
        (4898, true),
        (4899, false),
        (5023, false),
        (6000, false),
    ] {
        assert_eq!(requires_file_fixing(version), needed, "level.dat at {version}");
    }
}

/// A file without `DataVersion` takes its reader's default; any integer width is read.
#[test]
fn version_read_with_each_readers_default() {
    let empty = nbt("{}");
    for (kind, default) in [
        (FileKind::Chunk, -1),
        (FileKind::EntityChunk, -1),
        (FileKind::Player, -1),
        (FileKind::Level, -1),
        (FileKind::PoiChunk, 1945),
        (FileKind::Hotbar, 1343),
        (FileKind::Stats, 1343),
        (FileKind::Structure, 500),
        (FileKind::DebugProfile, 4649),
    ] {
        assert_eq!(data_version(&empty, kind), default, "{kind:?}");
    }
    assert_eq!(data_version(&nbt("{DataVersion: 4950s}"), FileKind::Chunk), 4950);
    assert_eq!(data_version(&nbt("{DataVersion: 4950L}"), FileKind::Chunk), 4950);
    assert_eq!(data_version_or(&empty, -1), -1);
    assert_eq!(data_version_or(&nbt("{DataVersion: 4950}"), -1), 4950);
}

/// Current and newer data are left alone, data older than the chain too (byte for byte), and
/// converted data says the current version.
#[test]
fn only_data_the_chain_covers_is_converted() {
    let context = Context::default();
    let palette = r#"sections: [{Y: 0b, block_states: {palette: [{Name: "stone"}]}}]"#;
    for (version, expected) in [
        (CURRENT_VERSION, Outcome::Current),
        (6000, Outcome::Newer(6000)),
        (OLDEST_CONVERTIBLE - 1, Outcome::TooOld(OLDEST_CONVERTIBLE - 1)),
        (2000, Outcome::TooOld(2000)),
    ] {
        let original = nbt(&format!("{{DataVersion: {version}, {palette}}}"));
        let mut chunk = original.clone();
        assert_eq!(upgrade(FileKind::Chunk, &mut chunk, &context), expected);
        assert_eq!(chunk, original, "version {version}: data changed");
    }
    let mut absent = nbt(&format!("{{{palette}}}"));
    assert_eq!(upgrade(FileKind::Chunk, &mut absent, &context), Outcome::TooOld(-1));
    let mut old = nbt(&format!("{{DataVersion: {OLDEST_CONVERTIBLE}, {palette}}}"));
    assert_eq!(upgrade(FileKind::Chunk, &mut old, &context), Outcome::Upgraded(OLDEST_CONVERTIBLE));
    assert_eq!(old.get("DataVersion"), Some(&Nbt::Int(CURRENT_VERSION)));
    let state = &old.get("sections").unwrap();
    // A block state is untyped inside: its identifier keeps the form it was written in.
    assert_eq!(snbt::show(state), r#"[{"Y":0b,"block_states":{"palette":[{"id":"stone"}]}}]"#);
}

/// A file older than the chain covers is converted all the same when no rule changes it before the
/// first version covered: the newer rules then apply. Changed by one, it is left alone.
#[test]
fn files_unchanged_up_to_the_chain_are_converted() {
    let context = Context::default();
    let stats = |version: i32, kind: &str, item: &str| {
        nbt(&format!(r#"{{stats: {{"minecraft:{kind}": {{"minecraft:{item}": 3}}}}, DataVersion: {version}}}"#))
    };
    let upgraded = |mut root: Nbt| {
        let from = data_version(&root, FileKind::Stats);
        (upgrade_from_or_unchanged(FileKind::Stats, &mut root, from, &context), root)
    };
    let current = || stats(CURRENT_VERSION, "used", "ocean_monument_map");
    for from in [OLDEST_CONVERTIBLE, OLDEST_CONVERTIBLE - 1, 4786] {
        assert_eq!(upgraded(stats(from, "used", "ocean_explorer_map")), (Outcome::Upgraded(from), current()));
    }
    // Renamed in 1.17.
    let path = stats(2586, "mined", "grass_path");
    assert_eq!(upgraded(path.clone()), (Outcome::TooOld(2586), path));
    assert_eq!(upgraded(current()), (Outcome::Current, current()));
}

/// A conversion can stop at an older version: the rules after it do not apply, the file says that
/// version, and "current" and "newer" are relative to it.
#[test]
fn conversion_stops_at_the_version_asked() {
    let profile = |version: i32, name: &str| nbt(&format!(r#"{{DataVersion: {version}, custom: {{"{name}": "x"}}}}"#));
    let to = |from: i32, to: i32| {
        let mut profile = profile(from, "minecraft:post_effect");
        (upgrade_to(FileKind::DebugProfile, &mut profile, from, to, &Context::default()), profile)
    };
    assert_eq!(to(4950, 5000), (Outcome::Upgraded(4950), profile(5000, "minecraft:post_effect")));
    assert_eq!(to(4950, 5001), (Outcome::Upgraded(4950), profile(5001, "minecraft:post_effects")));
    assert_eq!(to(4950, 4950), (Outcome::Current, profile(4950, "minecraft:post_effect")));
    assert_eq!(to(4950, 4949), (Outcome::Newer(4950), profile(4950, "minecraft:post_effect")));
    assert_eq!(to(2000, 4950), (Outcome::TooOld(2000), profile(2000, "minecraft:post_effect")));
}

/// Data that do not read at all are left as they are and count as converted, like in the game.
#[test]
fn unreadable_data_are_left_as_they_are() {
    let context = Context::default();
    let mut root = Nbt::Int(3);
    let read = apply_with(&CHAIN, Kind::Player, &mut root.clone(), 4950, CURRENT_VERSION, &context, true);
    assert_eq!(read, Ok(false), "a player's rules reach the file, which does not read");
    assert_eq!(upgrade_from(FileKind::Player, &mut root, 4950, &context), Outcome::Upgraded(4950));
    assert_eq!(root, Nbt::Int(3));
}

/// A file no rule reaches is not read: only its version changes.
#[test]
fn a_file_out_of_reach_only_changes_version() {
    let settings = FileKind::SavedData(crate::SavedData::WorldGenSettings);
    let mut file = nbt("{DataVersion: 4950, data: 5}");
    assert_eq!(upgrade(settings, &mut file, &Context::default()), Outcome::Upgraded(4950));
    assert_eq!(file, nbt(&format!("{{DataVersion: {CURRENT_VERSION}, data: 5}}")));
}

/// The oldest versions need tables taken out of an installed game: without them their files are
/// left alone, except the client's two, which hold neither blocks nor items.
#[test]
fn the_oldest_versions_need_their_tables() {
    let context = Context::default();
    let expected = if crate::tables::tables().is_some() { Outcome::Upgraded(99) } else { Outcome::TooOld(99) };
    assert_eq!(convert(FileKind::EntityChunk, &mut nbt("{}"), 99, 100, &context), expected);
    assert_eq!(convert(FileKind::DebugProfile, &mut nbt("{}"), 99, 100, &context), Outcome::Upgraded(99));
    let mut options = nbt("{}");
    assert_eq!(convert(FileKind::Options, &mut options, 99, 100, &context), Outcome::Upgraded(99));
    assert_eq!(options, nbt("{}"), "the options' version is their reader's to write");
}

/// Skipping the walks of rules whose kind a file cannot hold changes nothing: every case of the
/// game's converter gives the same tree both ways (`RUSTCRAFT_OPT_DATAFIX_SKIP_WALKS_WITHOUT_TARGET`).
#[test]
fn skipped_walks_change_nothing() {
    for case in oracle::cases() {
        let context = Context { dimension: case.dimension, generator: None };
        let from = data_version(&nbt(case.input), case.kind);
        let [skipped, walked] = [true, false].map(|skip| {
            let mut root = nbt(case.input);
            apply_with(&CHAIN, case.kind.root_kind(), &mut root, from, CURRENT_VERSION, &context, skip).map(|_| root)
        });
        assert_eq!(skipped, walked, "{}", case.name);
    }
    // The file kinds that hold no item stack, and those that do.
    let holds = |holder: Kind, target: Kind| can_hold(holder, target, Layouts::of(Schema::of_version(4950)));
    assert!(!holds(Kind::Chunk, Kind::Chunk) && !holds(Kind::Chunk, Kind::DebugProfile));
    assert!(holds(Kind::Chunk, Kind::ItemStack) && holds(Kind::ItemStack, Kind::ItemStack));
    assert!(!holds(Kind::PoiChunk, Kind::ItemStack) && !holds(Kind::Level, Kind::BlockState));
}

/// Micro-bench (figures only, never checked): a chunk of 26.2 with 24 sections of 8 states, 20
/// chests of 27 stacks and 8 minecarts converted, rules walking every file or only those holding
/// their kind. `cargo test --release -p rc-datafix --lib -- --ignored --nocapture bench_chunk`
#[test]
#[ignore = "micro-bench"]
fn bench_chunk_conversion() {
    let state = r#"{Name: "minecraft:oak_stairs", Properties: {facing: "north", half: "top", shape: "straight"}}"#;
    let palette = [state; 8].join(", ");
    let sections: Vec<String> = (-4..20)
        .map(|y| {
            format!(r#"{{Y: {y}b, block_states: {{palette: [{palette}]}}, biomes: {{palette: ["minecraft:plains"]}}}}"#)
        })
        .collect();
    let stack = r#"{Slot: 0b, id: "minecraft:filled_map", count: 1, components: {"minecraft:map_decorations": {"+": {type: "minecraft:mansion"}},
        "minecraft:lore": [{text: "a"}], "minecraft:custom_name": {text: "b"}}}"#;
    let items = [stack; 27].join(", ");
    let chests: Vec<String> =
        (0..20).map(|i| format!(r#"{{id: "minecraft:chest", x: {i}, y: 64, z: 0, Items: [{items}]}}"#)).collect();
    let carts: Vec<String> = (0..8)
        .map(|_| format!(r#"{{id: "minecraft:chest_minecart", DisplayState: {state}, Items: [{items}]}}"#))
        .collect();
    let chunk = |block_entities: &[String], entities: &[String]| {
        nbt(&format!(
            r#"{{DataVersion: 4950, xPos: 0, zPos: 0, Status: "minecraft:full", sections: [{}], block_entities: [{}], entities: [{}]}}"#,
            sections.join(", "),
            block_entities.join(", "),
            entities.join(", ")
        ))
    };
    let filled = chunk(&chests, &carts);
    // Most chunks: terrain and a block entity or two.
    let typical = chunk(&chests[..2], &[]);
    let context = Context { dimension: Some("minecraft:overworld"), generator: None };
    let runs = 200;
    for (name, chunk) in [("20 chests and 8 minecarts", &filled), ("2 chests", &typical)] {
        let mut best = [f64::MAX; 2];
        for pass in 0..8 {
            let skip = pass % 2 == 1;
            let started = std::time::Instant::now();
            for _ in 0..runs {
                let mut c = chunk.clone();
                let done = apply_with(&CHAIN, Kind::Chunk, &mut c, 4950, CURRENT_VERSION, &context, skip);
                std::hint::black_box((&c, done)).1.expect("converted");
            }
            let converting = started.elapsed();
            // The copies of the input alone, taken out of the figure.
            let clone_start = std::time::Instant::now();
            for _ in 0..runs {
                std::hint::black_box(chunk.clone());
            }
            let per_chunk = converting.saturating_sub(clone_start.elapsed()).as_secs_f64() / f64::from(runs) * 1e6;
            best[usize::from(skip)] = best[usize::from(skip)].min(per_chunk);
        }
        eprintln!(
            "chunk conversion, {name}: every walk {:.0} us, walks skipped {:.0} us per chunk (best of 4, machine loaded)",
            best[0], best[1]
        );
    }
}

/// The walk reaches item stacks wherever the map puts them: in a chest, a shulker box item in
/// it, a bundle in that, a minecart's chest, a passenger's hand, a trade, a hover text.
#[test]
fn walk_reaches_every_nested_item_stack() {
    let mut chunk = nbt(r#"{block_entities: [{id: "minecraft:chest", Items: [
                {id: "minecraft:shulker_box", components: {"minecraft:container": [{slot: 0, item: {id: "minecraft:bundle",
                    components: {"minecraft:bundle_contents": [{id: "a"}, "b"]}}}]}}]}],
            entities: [{id: "minecraft:chest_minecart", Items: [{id: "c"}],
                Passengers: [{id: "minecraft:zombie", equipment: {mainhand: {id: "d"}},
                    Passengers: [{id: "minecraft:villager", Offers: {Recipes: [{buy: {id: "e"}, sell: {id: "f"}}]}}]}]},
                {id: "minecraft:text_display", text: {text: "x", hover_event: {action: "show_item", id: "g"}}},
                {id: "othermod:thing", Items: [{id: "not visited"}]}]}"#);
    let mut seen = Vec::new();
    let visited = walk::visit(Kind::Chunk, &mut chunk, at(CURRENT_VERSION), &mut |kind, node| {
        if kind == Kind::ItemStack {
            seen.push(node.get("id").and_then(Nbt::as_str).map_or_else(|| snbt::show(node), str::to_owned));
        }
        Ok(())
    });
    assert_eq!(visited, Ok(()));
    // In the map's order: chunk entities before block entities, passengers before their vehicle,
    // what an item holds before the item.
    assert_eq!(seen, ["e", "f", "d", "c", "g", "a", "\"b\"", "minecraft:bundle", "minecraft:shulker_box"]);
}

fn at(version: i32) -> Layouts<'static> {
    Layouts::of(Schema::of_version(version))
}

/// `text`, as data of `kind` of `version`, read before the rules.
fn read(kind: Kind, version: i32, text: &str) -> Nbt {
    let mut value = nbt(text);
    assert!(walk::read(kind, &mut value, at(version)), "{text}");
    value
}

/// Keys that start like the conversion's own marks come back as they were saved.
#[test]
fn saved_keys_starting_with_the_mark_are_kept() {
    let saved = r"{entities: 1, '\u0001unread:keep': 2, '\u0001unread:entities': 3, '\u0001x': {'\u0001\u0001y': 4}}";
    let mut chunk = read(Kind::Chunk, 4950, saved);
    assert_eq!(chunk.get("entities"), None, "not a list: put aside");
    walk::restore(&mut chunk);
    assert_eq!(snbt::sorted(&chunk), snbt::sorted(&nbt(saved)));
}

/// A list with one element that does not read is put aside whole; writing out brings it back.
#[test]
fn a_list_reads_whole_or_not_at_all() {
    let saved = r#"{Inventory: [{id: "stick"}, 5], EnderItems: [{id: "stick"}]}"#;
    let mut player = read(Kind::Player, 4950, saved);
    assert_eq!(player.get("Inventory"), None);
    assert_eq!(walk::unread(&player, "Inventory"), Some(&nbt(r#"[{id: "stick"}, 5]"#)));
    assert_eq!(player.get("EnderItems"), Some(&nbt(r#"[{id: "minecraft:stick"}]"#)));
    assert!(walk::write_out(Kind::Player, &mut player, &[], at(4950), at(4950)));
    assert_eq!(player.get("Inventory"), Some(&nbt(r#"[{id: "stick"}, 5]"#)));
}

/// Only the outermost value reads in part: of the hotbar's rows, those the game walks after one
/// that is no list are lost, and one with a bad element stays raw or loses it.
#[test]
fn rows_after_an_unreadable_one_are_lost() {
    let row = r#"[{id: "a"}]"#;
    let rows = |rows: &str| {
        let mut hotbar = read(Kind::Hotbar, 4950, rows);
        walk::restore(&mut hotbar);
        snbt::sorted(&hotbar)
    };
    let kept = r#"[{id: "minecraft:a"}]"#;
    assert_eq!(rows(&format!("{{'8': {row}, '1': 3, '0': {row}}}")), nbt(&format!("{{'0': {kept}, '1': 3}}")));
    assert_eq!(rows(r#"{"0": [{id: "a"}, 5]}"#), nbt(&format!("{{'0': {kept}}}")), "read before any unreadable row");
    assert_eq!(rows(r#"{"0": 3, "1": [{id: "a"}, 5]}"#), nbt(r#"{"0": 3, "1": [{id: "a"}, 5]}"#));
}

/// Until item stacks have components, the entity and the block entity of a stack's tag get the
/// identifier its item implies as they are read.
#[test]
fn a_tag_gets_the_identifiers_its_item_implies() {
    let saved = r#"{id: "minecraft:chest", tag: {BlockEntityTag: {x: 1}, EntityTag: {}}}"#;
    let chest = read(Kind::ItemStack, 3800, saved);
    let id = |field: &str| chest.get("tag").and_then(|tag| tag.get(field)).and_then(|held| held.get("id"));
    assert_eq!(id("BlockEntityTag"), Some(&Nbt::String("minecraft:chest".to_owned())));
    assert_eq!(id("EntityTag"), None, "a chest makes no entity");
    assert_eq!(read(Kind::ItemStack, 4000, saved), nbt(saved), "no tag any more");
    assert_eq!(read(Kind::ItemStack, 4000, "chest"), nbt(r#"{id: "minecraft:chest", count: 1}"#));
}

/// The rules see a criterion taken apart; it is one text again at the end.
#[test]
fn criteria_are_taken_apart_and_joined() {
    for (criterion, stat_type, id, joined) in [
        ("minecraft.used:minecraft.stone", "minecraft:used", "minecraft:stone", "minecraft.used:minecraft.stone"),
        ("killed:zombie", "minecraft:killed", "minecraft:zombie", "minecraft.killed:minecraft.zombie"),
        ("othermod.what:a", "othermod:what", "minecraft:a", "othermod.what:minecraft.a"),
        ("dummy", "_special", "dummy", "dummy"),
    ] {
        let saved = format!(r#"{{CriteriaName: "{criterion}", Name: "n"}}"#);
        let mut objective = read(Kind::Objective, 4950, &saved);
        let held = objective.get("CriteriaType").or_else(|| walk::unread(&objective, "CriteriaType"));
        assert_eq!(held, Some(&nbt(&format!(r#"{{type: "{stat_type}", id: "{id}"}}"#))));
        walk::join_criterion(&mut objective);
        walk::restore(&mut objective);
        assert_eq!(objective, nbt(&format!(r#"{{CriteriaName: "{joined}", Name: "n"}}"#)));
    }
}

/// Only the part at the path is read again: what does not read beside it stays put aside.
#[test]
fn a_part_is_read_again_alone() {
    let saved = r#"{id: 5, components: {"minecraft:container": 5, "minecraft:bundle_contents": 5}}"#;
    let mut stack = read(Kind::ItemStack, 4950, saved);
    assert!(walk::write_out(Kind::ItemStack, &mut stack, &["components"], at(4950), at(4950)));
    let components = crate::ranges::field_mut(&mut stack, "components").expect("a compound");
    crate::ranges::set(components, "minecraft:container", nbt("[]"));
    assert!(walk::read_again(Kind::ItemStack, &mut stack, &["components"], at(4950)));
    assert_eq!((stack.get("id"), walk::unread(&stack, "id")), (None, Some(&Nbt::Int(5))));
    let components = stack.get("components").expect("still there");
    assert_eq!(components.get("minecraft:container"), Some(&nbt("[]")));
    assert_eq!(components.get("minecraft:bundle_contents"), None);
    let before = stack.clone();
    assert!(walk::read_again(Kind::ItemStack, &mut stack, &["components", "minecraft:lore"], at(4950)));
    assert_eq!(stack, before, "not there");
}

/// Of two keys that become the same one, the last the game walks keeps its value: the last of the
/// file in a JSON file, the last of its table elsewhere (`b` then `minecraft:b`, `minecraft:c` then `c`).
#[test]
fn the_last_of_two_keys_wins() {
    let stats = read(Kind::Stats, 4950, r#"{stats: {"minecraft:used": {b: 1, "minecraft:b": 2}}}"#);
    assert_eq!(stats, nbt(r#"{stats: {"minecraft:used": {"minecraft:b": 2}}}"#));
    let stats = read(Kind::Stats, 4950, r#"{stats: {"minecraft:used": {"minecraft:b": 1, b: 2}}}"#);
    assert_eq!(stats, nbt(r#"{stats: {"minecraft:used": {"minecraft:b": 2}}}"#));
    let recipes =
        [r#"{b: 1, "minecraft:b": 2, c: 3, "minecraft:c": 4}"#, r#"{"minecraft:c": 4, "minecraft:b": 2, c: 3, b: 1}"#];
    for recipes in recipes {
        let furnace = read(Kind::BlockEntity, 4950, &format!(r#"{{id: "furnace", RecipesUsed: {recipes}}}"#));
        let used = furnace.get("RecipesUsed").map(snbt::sorted);
        assert_eq!(used, Some(nbt(r#"{"minecraft:b": 2, "minecraft:c": 3}"#)));
    }
}

/// An identifier known when the data were read, but no longer: the game cannot write them.
#[test]
fn an_identifier_that_left_the_map_cannot_be_written() {
    let saved = r#"{block_entities: [{id: "minecraft:chest"}, {id: "othermod:x"}, 5]}"#;
    let mut chunk = read(Kind::Chunk, 4950, saved);
    assert!(walk::writes(Kind::Chunk, &chunk, at(4950)), "unknown from the start: left alone");
    let block_entities = crate::ranges::list_mut(&mut chunk, "block_entities").expect("a list");
    block_entities.push(nbt(r#"{id: "minecraft:gone"}"#));
    assert!(!walk::writes(Kind::Chunk, &chunk, at(4950)));
    assert!(!walk::write_out(Kind::Chunk, &mut chunk, &[], at(4950), at(4950)));
}

/// An entity shares its compound with the list of its passengers: written out and read again, it
/// leaves them as they were, put aside or already converted.
#[test]
fn an_entity_is_read_again_without_its_passengers() {
    let saved = r#"{id: "minecraft:pig", CustomName: 5, Passengers: [{id: "othermod:x"}],
        equipment: {head: {id: "stick"}, body: 5}}"#;
    let mut pig = read(Kind::EntityTree, 4950, saved);
    assert!(walk::write_out(Kind::Entity, &mut pig, &[], at(4950), at(4950)));
    assert_eq!(pig.get("CustomName"), Some(&Nbt::Int(5)));
    assert_eq!(pig.get("equipment").and_then(|worn| worn.get("body")), Some(&Nbt::Int(5)));
    assert_eq!((pig.get("Passengers"), walk::unread(&pig, "Passengers").is_some()), (None, true));

    let saved = r#"{id: "minecraft:pig", Passengers: [{id: "minecraft:cow", CustomName: 5}]}"#;
    let mut pig = read(Kind::EntityTree, 4950, saved);
    let before = pig.clone();
    assert!(walk::write_out(Kind::Entity, &mut pig, &[], at(4950), at(4950)));
    assert!(walk::read_again(Kind::Entity, &mut pig, &[], at(4950)));
    assert_eq!(pig, before);
}

/// The game's order depends on the size of its table, which depends on how the table was made: read
/// from a file, `minecraft:overworld` comes first; copied from three entries, the nether does.
#[test]
fn entries_are_walked_like_the_games() {
    let order = |names: &[&str], places: usize| {
        let mut entries: Vec<_> = names.iter().map(|name| (format!("minecraft:{name}"), Nbt::Byte(0))).collect();
        walk::sort_like_the_game(&mut entries, places);
        entries.iter().map(|(name, _)| name["minecraft:".len()..].to_owned()).collect::<Vec<_>>()
    };
    let dimensions = ["the_end", "the_nether", "overworld"];
    assert_eq!(order(&dimensions, 16), ["overworld", "the_nether", "the_end"]);
    assert_eq!(order(&dimensions, 1), ["the_nether", "overworld", "the_end"]);
}

/// A dimension that does not read makes the game lose others, again each time they are read. Given
/// back, it comes before the converted ones.
#[test]
fn dimensions_after_an_unreadable_one_are_lost() {
    let saved = r#"{dimensions: {
        "minecraft:the_end": {generator: {type: "minecraft:debug"}},
        "minecraft:the_nether": {generator: {type: "minecraft:gone"}},
        "minecraft:overworld": {generator: {type: "minecraft:debug"}}}}"#;
    let names = |settings: &Nbt| match settings.get("dimensions") {
        Some(Nbt::Compound(entries)) => entries.iter().map(|(name, _)| name.clone()).collect::<Vec<_>>(),
        _ => Vec::new(),
    };
    let mut settings = read(Kind::WorldGenSettings, 4950, saved);
    let path = &["dimensions"];
    assert!(walk::write_out(Kind::WorldGenSettings, &mut settings, path, at(4950), at(4950)));
    assert_eq!(names(&settings), ["minecraft:the_nether", "minecraft:overworld"], "the end was walked last");
    assert!(walk::read_again(Kind::WorldGenSettings, &mut settings, path, at(4950)));
    walk::restore(&mut settings);
    assert_eq!(names(&settings), ["minecraft:the_nether"], "read again in the order given");
}
