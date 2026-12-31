//! F3 screen and debug tools: F3 kept over an open screen when the HUD is hidden, F3 without a
//! world, line of the integrated server's chunks and its map, screen effects, odd profile files,
//! textures dumped, command recreating an entity from the client's data.

use rc_proto::nbt::Nbt;
use rc_packets::entity::{AddEntity, Meta};
use rc_packets::item::ItemStack;

use crate::debug_options::{Toggle, toggle};
use crate::debug_screen::{
    DebugScreen, ENTRIES, Status, client_chunk_facts, effect_ids, groups, server_chunk_facts, writes_lines,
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
    front.open_notice(crate::notices::NoticeKind::Multiplayer);
    assert!(front.gives_way(), "warning about online play");
    front.open_notice(crate::notices::NoticeKind::Conduct("Be nice.".into()));
    assert!(!front.gives_way(), "code of conduct");
    front.symlink_world(&rc_text::Lang::default());
    assert!(front.gives_way(), "world refused for a symbolic link");
}

/// F3+F6 in a world: the end credits end before the options open, a question or the death screen
/// stays, a server dialog gives way if Escape closes it.
#[test]
fn f3_options_over_the_screens_of_a_world() {
    let none = Shown::default;
    let in_world = |shown: Shown| toggle(&shown, false, false, None);
    assert_eq!(in_world(none()), Toggle::Open);
    for poem in [true, false] {
        assert_eq!(in_world(Shown { win: Some(poem), ..none() }), Toggle::OverCredits);
    }
    assert_eq!(in_world(Shown { chat: true, ..none() }), Toggle::Open);
    assert_eq!(in_world(Shown { death: true, ..none() }), Toggle::Nothing);
    let dialog = || Shown { dialog: Some(true), death: true, ..none() };
    assert_eq!(toggle(&dialog(), false, true, None), Toggle::OverDialog);
    assert_eq!(toggle(&dialog(), false, false, None), Toggle::Nothing, "dialog Escape does not close");
    assert_eq!(toggle(&dialog(), false, true, Some(false)), Toggle::Nothing, "during configuration");
    assert_eq!(toggle(&dialog(), true, true, None), Toggle::OverDialog, "options under the dialog");
    assert_eq!(toggle(&none(), true, false, Some(true)), Toggle::CloseOptions);
    assert_eq!(toggle(&none(), false, false, Some(true)), Toggle::OverFront);
    assert_eq!(toggle(&none(), false, false, Some(false)), Toggle::Nothing);
    for question in [Shown { confirm: true, ..none() }, Shown { prompt: true, ..none() }] {
        assert_eq!(toggle(&question, true, true, None), Toggle::Nothing, "question over the options");
    }
}

/// A server dialog that gives way does what Escape does: its cancel action.
#[test]
fn dialog_replaced_by_the_options_runs_its_cancel_action() {
    use crate::dialog::{After, Dialog, Outcome, Screen};
    let text = |s: &str| Nbt::String(s.into());
    let dialog = |escape: bool| {
        let action = Nbt::Compound(vec![("type".into(), text("custom")), ("id".into(), text("a:left"))]);
        let button = Nbt::Compound(vec![("label".into(), text("Leave")), ("action".into(), action)]);
        let nbt = Nbt::Compound(vec![
            ("type".into(), text("multi_action")),
            ("title".into(), text("T")),
            ("can_close_with_escape".into(), Nbt::Byte(i8::from(escape))),
            ("actions".into(), Nbt::List(vec![button.clone()])),
            ("exit_action".into(), button),
        ]);
        Screen::new(Dialog::parse(&nbt, &[], &|_| Vec::new()).expect("dialog"), false)
    };
    assert!(dialog(false).leave_by_escape().is_none());
    let Some(Outcome::Run(Some(cancel), After::Close)) = dialog(true).leave_by_escape() else {
        panic!("cancel action expected")
    };
    assert_eq!((cancel.action.as_str(), cancel.value.as_str()), ("custom", "a:left"));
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
    assert_eq!(status(&effects(rc_data::game::DATA_VERSION), "post_effects"), Status::Never, "today the old name is unknown");
    let kept = read(&effects(rc_data::game::DATA_VERSION)).expect("accepted").to_json();
    assert!(kept.contains(r#""minecraft:post_effect":"alwaysOn""#), "{kept}");
    assert_eq!(status(r#"{"custom":{"fps":"alwaysOn"}}"#, "fps"), Status::AlwaysOn, "default namespace");
}

/// "Post Effects": the effects of the last frame by their ids, nothing without one.
#[test]
fn post_effects_are_named() {
    for effect in [Effect::Invert, Effect::Creeper, Effect::Spider, Effect::Blur] {
        assert_eq!(Effect::from_id(effect.id(None)), Some(effect));
    }
    assert_eq!(effect_ids(&[], None), None);
    let ids = effect_ids(&[Effect::Creeper, Effect::Blur], None);
    assert_eq!(ids.as_deref(), Some("minecraft:creeper, minecraft:blur"));
}

/// Facts of the client's chunks: the local player counts in the entities and in their sections, and
/// the last number is that of the chunks loaded, entities there or not.
#[test]
fn client_chunk_facts_as_in_the_game() {
    let shown = |facts: [(&'static str, String); 2]| facts.map(|(name, value)| (name, groups::unmarked(&value)));
    let expected = |chunks: &str, entities: &str| [("Client Chunks", chunks.into()), ("Client Entities", entities.into())];
    let alone = [[8.5, 64.0, -0.5]];
    assert_eq!(
        shown(client_chunk_facts(16, 1057, alone.into_iter())),
        expected("1057 loaded (1521 max)", "1 in 1 sections (1057 ticking chunks)")
    );
    let three = [[8.5, 64.0, -0.5], [15.9, 79.9, -15.9], [16.0, 64.0, -0.5]];
    assert_eq!(
        shown(client_chunk_facts(1, 9, three.into_iter())),
        expected("9 loaded (121 max)", "3 in 2 sections (9 ticking chunks)")
    );
}

/// Facts of the integrated server's chunks, under the client's.
#[test]
fn server_chunk_facts_as_in_the_game() {
    let facts = server_chunk_facts([1225, 3, 3, 2, 9, 9, 0, 0]).map(|(name, value)| (name, groups::unmarked(&value)));
    assert_eq!(facts, [("Server Chunks", "1225 loaded".into()), ("Server Entities", "3,3,2,9,9,0,0".into())]);
}

/// Map of the server's chunks: one square of 3 pixels per chunk, two pixels apart, in the colour of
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
    crate::debug_render::server_chunks::draw_map(&mut gui, 100, 20, &map);
    let square = |argb: u32| {
        let [shapes, _] = tests_opt::corners_of_colour(&gui, argb);
        let bound = |axis: usize, pick: fn(f32, f32) -> f32| shapes.iter().map(|p| p[axis]).reduce(pick);
        [bound(0, f32::min), bound(1, f32::min), bound(0, f32::max), bound(1, f32::max)].map(Option::unwrap_or_default)
    };
    // 55 chunks × 5 pixels − 1 = 274 across: its middle is 137 pixels from its corner.
    assert_eq!(square(0xFFFF_FFFF), [101.0, 21.0, 104.0, 24.0], "first chunk: full");
    assert_eq!(square(0xFF00_0000 | 8_434_258), [371.0, 291.0, 374.0, 294.0], "last chunk: biomes");
    assert_eq!(square(0xFFFF_0000), [234.0, 154.0, 240.0, 160.0], "player's chunk");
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

/// Data of `e`, with `all` around it, the ids of the variants and of the fixed registries as names.
fn client_data(e: &Entity, all: &Entities) -> Nbt {
    use crate::tech_blocks::client_entity;
    let items = rc_data::Registry::new("minecraft:item", vec!["minecraft:air".into(), "minecraft:apple".into()]);
    let data = rc_data::VersionData { registries: vec![items], ..Default::default() };
    let received = crate::creative::Received::default();
    let names = client_entity::Names {
        stacks: crate::hotbars::Names::of(&data, &received, true),
        variant: &|registry, id| Some(format!("{registry}/{}", id.unwrap_or(-1))),
        fixed: &|registry, id| (id >= 0).then(|| format!("{registry}/{id}")),
    };
    client_entity::tag(e, all, &names)
}

/// Data of an entity of `kind` that received `meta`.
fn data_of(kind: &str, meta: impl IntoIterator<Item = (u8, Meta)>) -> Nbt {
    let mut e = spawned(kind);
    for (i, value) in meta {
        e.meta.insert(i, value);
    }
    client_data(&e, &Entities::default())
}

fn yes(tag: &Nbt, key: &str) -> Option<bool> {
    tag.get(key).map(|v| *v == Nbt::Byte(1))
}

/// Slimes and their like have an age before their size: what they receive is a baby flag, an age
/// lock, then the size, which their save holds one less.
#[test]
fn recreate_command_of_a_slime_keeps_its_size() {
    for kind in ["slime", "magma_cube", "sulfur_cube"] {
        let received = [(16, Meta::Bool(false)), (17, Meta::Bool(false)), (18, Meta::Int(4))];
        assert_eq!(data_of(kind, received).get("Size"), Some(&Nbt::Int(3)), "{kind}");
        assert_eq!(data_of(kind, []).get("Size"), Some(&Nbt::Int(0)), "{kind}: smallest, never announced");
    }
    assert_eq!(data_of("slime", []).get("Age"), None, "no baby slime");
}

/// No AI and the left hand for the mobs, the age and its lock for those that grow up, the charge of
/// a creeper.
#[test]
fn recreate_command_of_a_mob_keeps_its_state() {
    let still = data_of("cow", [(15, Meta::Byte(3)), (17, Meta::Bool(true))]);
    assert_eq!((yes(&still, "NoAI"), yes(&still, "LeftHanded")), (Some(true), Some(true)));
    assert_eq!((still.get("Age"), yes(&still, "AgeLocked")), (Some(&Nbt::Int(1)), Some(true)));
    let plain = data_of("zombie", [(15, Meta::Byte(4))]);
    assert_eq!(
        (yes(&plain, "NoAI"), yes(&plain, "LeftHanded"), yes(&plain, "IsBaby")),
        (None, Some(false), Some(false))
    );
    let turning = data_of("skeleton", [(16, Meta::Bool(true))]);
    assert_eq!((turning.get("Age"), turning.get("IsBaby")), (None, None), "a skeleton has no baby flag");
    let creeper = data_of("creeper", [(17, Meta::Bool(true)), (18, Meta::Bool(false))]);
    assert_eq!((yes(&creeper, "powered"), yes(&creeper, "ignited")), (Some(true), Some(false)));
}

/// A posed armour stand comes back with its shape and the limbs that were moved.
#[test]
fn recreate_command_of_an_armor_stand_keeps_its_pose() {
    let stand = data_of(
        "armor_stand",
        [
            (0, Meta::Byte(0x20)),
            (15, Meta::Byte(1 | 4 | 8 | 16)),
            (16, Meta::Rotations([0.0; 3])),
            (18, Meta::Rotations([-10.0, 0.0, -10.0])),
            (19, Meta::Rotations([-90.0, 15.0, 0.0])),
        ],
    );
    for key in ["Invisible", "Small", "ShowArms", "NoBasePlate", "Marker"] {
        assert_eq!(yes(&stand, key), Some(true), "{key}");
    }
    let arm = Nbt::List([-90.0, 15.0, 0.0].map(Nbt::Float).to_vec());
    assert_eq!(stand.get("Pose"), Some(&Nbt::Compound(vec![("RightArm".into(), arm)])));
    assert_eq!(stand.get("LeftHanded"), None, "not a mob");
    let new = data_of("armor_stand", []);
    for key in ["Invisible", "Small", "ShowArms", "NoBasePlate"] {
        assert_eq!(yes(&new, key), Some(false), "{key}");
    }
    assert_eq!((new.get("Marker"), new.get("Pose")), (None, Some(&Nbt::Compound(Vec::new()))));
}

/// A frame comes back on its wall with its item, turned as it was; a painting on its wall.
#[test]
fn recreate_command_of_a_frame_keeps_its_item() {
    let apple = ItemStack { item: 1, count: 1, added: Vec::new(), removed: Vec::new() };
    for kind in ["item_frame", "glow_item_frame"] {
        let frame = data_of(
            kind,
            [(0, Meta::Byte(0x20)), (8, Meta::Direction(5)), (9, Meta::Item(Some(apple.clone()))), (10, Meta::Int(3))],
        );
        let item = frame.get("Item").and_then(|i| i.get("id"));
        assert_eq!(item, Some(&Nbt::String("minecraft:apple".into())), "{kind}");
        assert_eq!((frame.get("ItemRotation"), frame.get("Facing")), (Some(&Nbt::Byte(3)), Some(&Nbt::Byte(5))));
        assert_eq!(yes(&frame, "Invisible"), Some(true));
        assert_eq!(frame.get("block_pos"), Some(&Nbt::IntArray(vec![1, 64, -3])));
    }
    assert_eq!(data_of("item_frame", []).get("Item"), None, "empty frame");
    let west = data_of("painting", [(8, Meta::Direction(4))]);
    assert_eq!(west.get("facing"), Some(&Nbt::Byte(1)), "horizontal order");
}

/// Riders come along, with their own riders, their identity and their place; a player never does.
#[test]
fn recreate_command_keeps_the_riders() {
    let mut all = Entities::default();
    let mut add = |id: i32, kind: &str, passengers: &[i32]| {
        let mut e = spawned(kind);
        (e.id, e.uuid, e.passengers) =
            (id, 0xFFFF_FFFF_0000_0002_0000_0003_0000_0000 + id as u128, passengers.to_vec());
        e.pos[1] += f64::from(id);
        all.map.insert(id, e);
    };
    add(1, "spider", &[2, 3, 9]);
    add(2, "skeleton", &[4]);
    add(3, "player", &[]);
    // A loop, that no server announces, ends.
    add(4, "chicken", &[1]);
    let spider = client_data(&all.map[&1], &all);
    assert_eq!((spider.get("id"), spider.get("UUID")), (None, None));
    let Some(Nbt::List(riders)) = spider.get("Passengers") else { panic!("riders expected") };
    let [skeleton] = riders.as_slice() else { panic!("the skeleton alone: {riders:?}") };
    assert_eq!(skeleton.get("id"), Some(&Nbt::String("minecraft:skeleton".into())));
    assert_eq!(skeleton.get("UUID"), Some(&Nbt::IntArray(vec![-1, 2, 3, 2])));
    assert_eq!(skeleton.get("Pos"), Some(&Nbt::List([1.5, 66.0, -2.25].map(Nbt::Double).to_vec())));
    let Some(Nbt::List(above)) = skeleton.get("Passengers") else { panic!("rider of the rider") };
    assert_eq!(above[0].get("id"), Some(&Nbt::String("minecraft:chicken".into())));
    assert_eq!(above[0].get("Passengers"), None);
}

/// Shift+F3+I of an operator: the command carries what the client knows of the entity, its name,
/// colour, health, age and equipment; without the right, no data.
#[test]
fn recreate_command_carries_the_client_data() {
    use crate::tech_blocks::entity_command;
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
    let tag = client_data(&sheep, &Entities::default());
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
    let field = |kind: &str, i: u8, value: Meta, key: &str| data_of(kind, [(i, value)]).get(key).cloned();
    let text = |s: &str| Some(Nbt::String(s.into()));
    assert_eq!(field("cow", 18, Meta::Variant(2, 23), "variant"), text("minecraft:cow_variant/2"));
    assert_eq!(field("frog", 2, Meta::Text(None), "variant"), text("minecraft:frog_variant/-1"), "never announced");
    assert_eq!(field("fox", 18, Meta::Int(1), "Type"), text("snow"));
    assert_eq!(field("zombie", 16, Meta::Bool(true), "IsBaby"), Some(Nbt::Byte(1)));
    assert_eq!(field("dolphin", 9, Meta::Float(10.0), "Air"), Some(Nbt::Short(4800)));
    let villager = field("villager", 19, Meta::Villager([1, 4, 2]), "VillagerData").expect("villager data");
    assert_eq!(villager.get("profession"), text("minecraft:villager_profession/4").as_ref());
}
