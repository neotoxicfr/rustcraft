//! F3 screen and debug tools: F3 kept over an open screen when the HUD is hidden, F3 without a
//! world, line of the integrated server's chunks and its map, screen effects, odd profile files,
//! textures dumped, command recreating an entity from the client's data.

use rc_proto::nbt::Nbt;
use rc_proto_v777::entity::{AddEntity, Meta};
use rc_proto_v777::item::ItemStack;

use crate::debug_screen::{
    DebugScreen, ENTRIES, Status, client_chunks_line, post_line, server_chunks_line, writes_lines,
};
use crate::entities::{Entities, Entity};
use crate::front::Front;
use crate::options::Options;
use crate::pause::{Shown, Top, f3_drawn};
use crate::post_fx::Effect;

fn entry(id: &str) -> usize {
    ENTRIES.iter().position(|e| e.id == id).unwrap_or_else(|| panic!("entry {id}"))
}

/// HUD hidden (F1): F3 stays over any open screen, whatever it is, and goes with the last one; the
/// resource loading overlay is no screen.
#[test]
fn f3_shows_over_a_screen_with_the_hud_hidden() {
    let none = Shown::default;
    let screens = [
        ("link question", Shown { confirm: true, ..none() }),
        ("options, advancements, packs", Shown { full: true, ..none() }),
        ("menu", Shown { menu: Some(false), ..none() }),
        ("social interactions", Shown { menu: Some(true), ..none() }),
        ("end poem", Shown { win: Some(true), ..none() }),
        ("dialog", Shown { dialog: Some(false), ..none() }),
        ("death", Shown { death: true, ..none() }),
        ("sign", Shown { overlay: Some(Top::Sign), ..none() }),
        ("container", Shown { container: true, ..none() }),
        ("chat", Shown { chat: true, ..none() }),
        ("chat under the loading overlay", Shown { chat: true, reload: true, ..none() }),
    ];
    for (name, shown) in screens {
        assert!(f3_drawn(true, shown, false), "{name}");
    }
    assert!(!f3_drawn(true, none(), false), "no screen: hidden with the HUD");
    assert!(!f3_drawn(true, Shown { reload: true, ..none() }, false), "loading overlay alone");
    assert!(f3_drawn(true, none(), true), "game mode selector, screens outside a world");
    assert!(f3_drawn(false, none(), false), "HUD shown");
}

/// Without a world, F3 keeps the lines of the client itself and leaves out all that reads the world.
#[test]
fn f3_without_a_world_keeps_the_lines_of_the_client() {
    let written: Vec<&str> = ENTRIES.iter().filter(|e| writes_lines(e, true, false)).map(|e| e.id).collect();
    let anywhere = [
        "detailed_memory",
        "fps",
        "game_version",
        "gpu_utilization",
        "looking_at_entity",
        "looking_at_entity_tags",
        "memory",
        "particle_render_stats",
        "post_effects",
        "simple_performance_impactors",
        "sound_cache",
        "system_specs",
    ];
    assert_eq!(written, anywhere);
    for e in ENTRIES {
        assert_eq!(writes_lines(e, true, true), e.text, "{}: in a world, every text entry", e.id);
        assert!(!writes_lines(e, false, true), "{}: inactive", e.id);
    }
}

/// F3+F6 outside a world: it replaces the title screen and the screens Escape closes, never a wait.
#[test]
fn f3_options_replace_the_title_screen_not_a_wait() {
    let mut options = Options::default();
    options.set("onboardAccessibility", crate::options::Val::B(false));
    let mut front = Front::new(Vec::new(), "Player".into());
    front.open_title(&options, false);
    assert!(front.gives_way(), "title screen");
    front.open_multiplayer();
    assert!(front.gives_way(), "server list");
    front.open_connecting();
    assert!(!front.gives_way(), "connection in progress");
}

/// World left: the server's reduced info no longer holds, the screens opened over it are gone.
#[test]
fn leaving_the_world_frees_f3() {
    let mut debug = DebugScreen::new(None);
    debug.set_overlay(true);
    debug.joined(10, true);
    assert!(debug.reduced() && !debug.is_on("player_position"));
    debug.left_world();
    assert!(!debug.reduced() && debug.is_on("player_position"));
}

/// Odd `debug-profile.json` files: accepted or refused as a whole, old names brought to today's.
#[test]
fn profile_file_edge_cases() {
    let read = |text: &str| {
        let mut debug = DebugScreen::new(None);
        // A file refused changes nothing.
        debug.set_status(entry("memory"), Status::AlwaysOn);
        let before = debug.to_json();
        let accepted = debug.parse(text);
        assert!(accepted || debug.to_json() == before, "{text}: changed although refused");
        accepted.then_some(debug)
    };
    let refused = [
        "[]",
        "{",
        r#"{"custom":{"minecraft:fps":"bogus"}}"#,
        r#"{"custom":{"minecraft:fps":1}}"#,
        r#"{"custom":{"Not an id":"never"}}"#,
        r#"{"custom":[]}"#,
        r#"{"custom":{"fps":"never","minecraft:fps":"alwaysOn"}}"#,
        r#"{"profile":"other"}"#,
        r#"{"profile":"default","custom":{"minecraft:fps":1}}"#,
        r#"{"DataVersion":4650,"custom":{"minecraft:fps":"inF3"}}"#,
    ];
    for text in refused {
        assert!(read(text).is_none(), "{text}");
    }
    let empty = read("{}").expect("neither profile nor entries: an empty list");
    assert!(empty.profile.is_none() && (0..ENTRIES.len()).all(|i| empty.status_of(i) == Status::Never));
    let status = |text: &str, id: &str| read(text).unwrap_or_else(|| panic!("{text}")).status_of(entry(id));
    let old = r#"{"custom":{"minecraft:fps":"inF3","minecraft:looking_at_block":"alwaysOn"}}"#;
    assert_eq!(status(old, "fps"), Status::InOverlay, "renamed status");
    assert_eq!(status(old, "looking_at_block_state"), Status::AlwaysOn, "renamed entry");
    let effects =
        |version: i32| format!(r#"{{"DataVersion":{version},"custom":{{"minecraft:post_effect":"alwaysOn"}}}}"#);
    assert_eq!(status(&effects(4950), "post_effects"), Status::AlwaysOn);
    assert_eq!(status(&effects(5023), "post_effects"), Status::Never, "today the old name is unknown");
    let kept = read(&effects(5023)).expect("accepted").to_json();
    assert!(kept.contains(r#""minecraft:post_effect":"alwaysOn""#), "{kept}");
    assert_eq!(status(r#"{"custom":{"fps":"alwaysOn"}}"#, "fps"), Status::AlwaysOn, "default namespace");
}

/// "Post" line: the effects of the last frame by their ids, nothing without one.
#[test]
fn post_line_names_the_effects_applied() {
    for effect in [Effect::Invert, Effect::Creeper, Effect::Spider, Effect::Blur] {
        assert_eq!(Effect::from_id(effect.id()), Some(effect));
    }
    assert_eq!(post_line(&[]), None);
    let line = post_line(&[Effect::Creeper, Effect::Blur]);
    assert_eq!(line.as_deref(), Some("Post: minecraft:creeper, minecraft:blur"));
}

/// Line of the client's chunks: the local player counts in the entities and in their sections, and
/// the last number is that of the chunks loaded, entities there or not.
#[test]
fn client_chunks_line_as_in_the_game() {
    let alone = [[8.5, 64.0, -0.5]];
    assert_eq!(client_chunks_line(16, 1057, alone.into_iter()), "Chunks[C] W: 1521, 1057 E: 1,1,1057");
    let three = [[8.5, 64.0, -0.5], [15.9, 79.9, -15.9], [16.0, 64.0, -0.5]];
    assert_eq!(client_chunks_line(1, 9, three.into_iter()), "Chunks[C] W: 121, 9 E: 3,2,9");
}

/// Line of the integrated server's chunks, under the client's.
#[test]
fn server_chunks_line_as_in_the_game() {
    assert_eq!(server_chunks_line([1225, 3, 3, 2, 9, 9, 0, 0]), "Chunks[S] W: 1225 E: 3,3,2,9,9,0,0");
}

/// Map of the server's chunks: one square of 4 pixels per chunk, one pixel apart, in the colour of
/// its status, over a red square at the player's chunk.
#[test]
fn server_chunk_map_cells_and_colours() {
    use crate::gui::tests_opt;
    use rc_sim::debug_chunks::{ChunkView, ServerChunk};
    use rc_sim::prep::Status as Stage;
    let Some(env) = tests_opt::env() else { return };
    let mut gui = tests_opt::gui(&env, tests_opt::ALL);
    gui.begin(tests_opt::W, tests_opt::H);
    let map = ChunkView::new((10, -4), 27, |c| {
        let status = [((-17, -31), Stage::Full), ((37, 23), Stage::Biomes)];
        let status = status.into_iter().find(|(at, _)| *at == c)?.1;
        Some(ServerChunk { level: 31, status: Some(status), stored: None })
    });
    crate::debug_render::server_chunks::draw_map(&mut gui, 401.0, 301.0, &map);
    let square = |argb: u32| {
        let [shapes, _] = tests_opt::corners_of_colour(&gui, argb);
        let bound = |axis: usize, pick: fn(f32, f32) -> f32| shapes.iter().map(|p| p[axis]).reduce(pick);
        [bound(0, f32::min), bound(1, f32::min), bound(0, f32::max), bound(1, f32::max)].map(Option::unwrap_or_default)
    };
    // 55 chunks × 5 pixels − 1 = 274 across, from the middle (200, 150) of the interface.
    assert_eq!(square(0xFFFF_FFFF), [63.0, 13.0, 67.0, 17.0], "first chunk: full");
    assert_eq!(square(0xFF00_0000 | 8_434_258), [333.0, 283.0, 337.0, 287.0], "last chunk: biomes");
    assert_eq!(square(0xFFFF_0000), [197.0, 147.0, 203.0, 153.0], "player's chunk");
}

/// F3+S: the message names the folder, whose click opens it.
#[test]
fn f3_s_reports_the_debug_folder() {
    let shown = std::path::Path::new("screenshots").join("debug");
    let dir = std::env::temp_dir().join(&shown);
    let message = crate::debug_keys::dumped_textures(&shown, &dir);
    let rc_text::Content::Translate { key, with, .. } = &message.content else { panic!("translated message") };
    assert_eq!(key, "debug.dump_dynamic_textures");
    let [rc_text::Arg::Component(link)] = with.as_slice() else { panic!("one argument") };
    assert_eq!(link.style.underlined, Some(true));
    let click = link.style.click.as_ref().expect("click");
    assert_eq!((click.action.as_str(), click.value.as_str()), ("open_file", dir.to_string_lossy().as_ref()));
}

/// An entity of `kind` as spawned by the server.
fn spawned(kind: &str) -> Entity {
    let mut all = Entities { type_names: vec![format!("minecraft:{kind}")], ..Default::default() };
    let add = AddEntity {
        id: 1,
        uuid: 1,
        kind: 0,
        pos: [1.5, 64.0, -2.25],
        velocity: [0.0; 3],
        pitch: 0.0,
        yaw: 0.0,
        head_yaw: 0.0,
        data: 0,
    };
    all.apply(rc_client::EntityEvent::Add(Box::new(add)));
    all.map.remove(&1).expect("spawned")
}

/// Shift+F3+I of an operator: the command carries what the client knows of the entity, its name,
/// colour, health, age and equipment; without the right, no data.
#[test]
fn recreate_command_carries_the_client_data() {
    use crate::tech_blocks::{client_entity, entity_command};
    let items = rc_data::Registry::new("minecraft:item", vec!["minecraft:air".into(), "minecraft:apple".into()]);
    let none = rc_data::Registry::new("", Vec::new());
    let names = client_entity::Names {
        stacks: crate::hotbars::Names {
            items: &items,
            components: &none,
            potions: &none,
            effects: &none,
            paintings: &[],
            instruments: &[],
            enchantments: &[],
            banner_patterns: &[],
            attributes: &none,
            entities: &none,
            block_entities: &none,
            blocks: &none,
            component_predicates: &none,
            trim_materials: &[],
            trim_patterns: &[],
            songs: &[],
            indexed: true,
        },
        variant: &|registry, id| Some(format!("{registry}/{}", id.unwrap_or(-1))),
        fixed: &|registry, id| (id >= 0).then(|| format!("{registry}/{id}")),
    };
    let mut sheep = spawned("sheep");
    for (i, value) in [
        (2, Meta::Text(Some(Nbt::String("Rosie".into())))),
        (3, Meta::Bool(true)),
        (9, Meta::Float(6.5)),
        (16, Meta::Bool(true)),
        (18, Meta::Byte(14)),
    ] {
        sheep.meta.insert(i, value);
    }
    sheep.equipment[0] = Some(ItemStack { item: 1, count: 2, added: Vec::new(), removed: Vec::new() });
    let tag = client_entity::tag(&sheep, &names);
    let command = entity_command("minecraft:sheep", sheep.pos, Some(&tag));
    assert!(command.starts_with("/summon minecraft:sheep 1.50 64.00 -2.25 {"), "{command}");
    let parts = [
        r#"CustomName: "Rosie""#,
        "CustomNameVisible: 1b",
        "Color: 14b",
        "Sheared: 0b",
        "Health: 6.5f",
        "Age: -1",
        r#"equipment: {mainhand: {"#,
        r#"id: "minecraft:apple""#,
        "count: 2",
        "Motion: [0.0d, 0.0d, 0.0d]",
        "Air: 300s",
    ];
    for part in parts {
        assert!(command.contains(part), "{part} missing from {command}");
    }
    for absent in ["Silent", "Glowing", "UUID", "Pos:", "NoGravity"] {
        assert!(!command.contains(absent), "{absent} in {command}");
    }
    assert_eq!(entity_command("minecraft:sheep", sheep.pos, None), "/summon minecraft:sheep 1.50 64.00 -2.25");
    let field = |kind: &str, i: u8, value: Meta, key: &str| {
        let mut e = spawned(kind);
        e.meta.insert(i, value);
        client_entity::tag(&e, &names).get(key).cloned()
    };
    let text = |s: &str| Some(Nbt::String(s.into()));
    assert_eq!(field("cow", 18, Meta::Variant(2, 23), "variant"), text("minecraft:cow_variant/2"));
    assert_eq!(field("frog", 2, Meta::Text(None), "variant"), text("minecraft:frog_variant/-1"), "never announced");
    assert_eq!(field("fox", 18, Meta::Int(1), "Type"), text("snow"));
    assert_eq!(field("slime", 16, Meta::Int(4), "Size"), Some(Nbt::Int(3)));
    assert_eq!(field("zombie", 16, Meta::Bool(true), "IsBaby"), Some(Nbt::Byte(1)));
    assert_eq!(field("dolphin", 9, Meta::Float(10.0), "Air"), Some(Nbt::Short(4800)));
    let villager = field("villager", 19, Meta::Villager([1, 4, 2]), "VillagerData").expect("villager data");
    assert_eq!(villager.get("profession"), text("minecraft:villager_profession/4").as_ref());
}
