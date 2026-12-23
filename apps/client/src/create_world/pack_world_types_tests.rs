//! World types, flat presets and biomes of the data packs chosen on the creation screen. The 26.3
//! data cache and the client jar are required.

use super::*;

const LANG: fn() -> rc_text::Lang = rc_text::Lang::default;
/// A flat world of gold, made of elements of the game alone.
const ISLES: &str = r#"{"dimensions":{"overworld":{"type":"minecraft:overworld","generator":{"type":"flat","settings":{
    "biome":"desert","layers":[{"block":"gold_block","height":3}]}}}}}"#;
const ISLES_FILE: &str = "data/t/worldgen/world_preset/isles.json";
const NORMAL_TAG: &str = "data/minecraft/tags/worldgen/world_preset/normal.json";
const ADDED: &str = r#"{"values":["t:isles"]}"#;
const REPLACED: &str = r#"{"replace":true,"values":["t:isles"]}"#;

/// Creation screen, with the packs of a folder at hand.
struct Screen {
    c: CreateWorld,
    folder: PathBuf,
}

impl Screen {
    fn new(name: &str) -> Option<Screen> {
        let data = Arc::new(rc_testdata::version_data()?);
        rc_testdata::need(rc_sim::storage::creation_data(&data).ok(), "game jar")?;
        let folder = rc_testdata::scratch(
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("test-m25-{name}")),
        );
        let mut c = CreateWorld::base(data);
        c.pack_folder = PackFolder(Some(folder.clone()));
        Some(Screen { c, folder })
    }

    /// Writes the pack `name`; `hidden`: files of the packs under it that it hides.
    fn pack(&self, name: &str, hidden: &[&str], files: &[(&str, &str)]) {
        let block: Vec<String> =
            hidden.iter().map(|path| format!(r#"{{"namespace":"minecraft","path":"{path}"}}"#)).collect();
        let meta = format!(
            r#"{{"pack":{{"description":"","min_format":121,"max_format":121}},"filter":{{"block":[{}]}}}}"#,
            block.join(",")
        );
        for (path, text) in [("pack.mcmeta", meta.as_str())].iter().chain(files) {
            let file = self.folder.join(name).join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        }
    }

    /// Chooses these packs over the game's; `false`: refused, the player is asked.
    fn choose(&mut self, packs: &[&str]) -> bool {
        self.c.read = read_packs(Some(&self.folder));
        let mut enabled = vec![VANILLA.to_owned()];
        enabled.extend(packs.iter().map(|name| format!("file/{name}")));
        let packs = Packs::of(&self.c.read, &enabled);
        self.c.validate(&LANG(), packs, Chooser::Packs);
        let Some(Sub::Validating(v)) = self.c.sub.pop() else { panic!("loading expected") };
        self.c.validated(&LANG(), v.loading.join().unwrap(), v.packs, v.from);
        self.c.sub.pop().is_none()
    }

    fn world_type(&self) -> &str {
        self.c.world_type.as_deref().unwrap_or("none")
    }
}

/// A type added to the ones of the game: offered last, under its own name, with its own
/// dimensions. Its pack removed, the first type of the list takes its place.
#[test]
fn a_type_added_by_a_pack_is_offered() {
    let Some(mut s) = Screen::new("added") else { return };
    s.pack("isles", &[], &[(ISLES_FILE, ISLES), (NORMAL_TAG, ADDED)]);
    assert!(s.choose(&["isles"]));
    assert_eq!(s.world_type(), NORMAL_TYPE, "the type chosen before stays");
    assert_eq!(s.c.new_world().preset, Preset::Normal);
    s.c.cycle_type(-1, false);
    assert_eq!((s.world_type(), s.c.preset_key().as_str()), ("t:isles", "generator.t.isles"));
    assert_eq!(s.c.new_world().preset, Preset::Named("t:isles".into()));
    assert!(!s.c.customizable() && !s.c.debug());
    assert!(s.c.asks_before_creating(), "generation data of a pack");
    // With Alt, the debug world comes after it.
    s.c.cycle_type(1, true);
    assert_eq!(s.world_type(), DEBUG_TYPE);
    s.c.cycle_type(-1, true);
    assert_eq!(s.world_type(), "t:isles");
    assert!(s.choose(&[]));
    assert_eq!(s.world_type(), NORMAL_TYPE);
    assert_eq!(s.c.offered_types(false), GAME_TYPES[..GAME_NORMAL_TYPES]);
}

/// A list replaced by a pack holds its types alone. The game's own still exist: the one chosen stays
/// until the button is used.
#[test]
fn a_pack_replaces_the_types_offered() {
    let Some(mut s) = Screen::new("replaced") else { return };
    s.pack("isles", &[], &[(ISLES_FILE, ISLES), (NORMAL_TAG, REPLACED)]);
    assert!(s.choose(&["isles"]));
    assert_eq!(s.c.offered_types(false), ["t:isles"]);
    assert_eq!(s.c.offered_types(true), ["t:isles", DEBUG_TYPE]);
    assert_eq!(s.world_type(), NORMAL_TYPE);
    s.c.cycle_type(1, false);
    assert_eq!(s.world_type(), "t:isles");
    // An empty list: every type there is.
    s.pack("empty", &[], &[(NORMAL_TAG, r#"{"replace":true,"values":[]}"#)]);
    assert!(s.choose(&["isles", "empty"]));
    let all = s.c.offered_types(false);
    assert!(all.len() > GAME_TYPES.len() && all.contains(&"t:isles".to_owned()), "{all:?}");
}

/// The types with a screen of their own keep the player's settings through a loading, even when a
/// pack takes the type away: the world is then named after the first type, and still made of them.
#[test]
fn a_customised_world_survives_the_packs() {
    let Some(mut s) = Screen::new("customised") else { return };
    s.c.cycle_type(1, false);
    let mut settings = default_flat();
    set_layers(&mut settings, &[("minecraft:stone".into(), 5)]);
    s.c.set_flat(settings.clone());
    let chosen = |s: &Screen| match s.c.new_world().preset {
        Preset::Dimensions(d) => d,
        other => panic!("{other:?}"),
    };
    let before = chosen(&s);
    assert!(!s.c.asks_before_creating(), "still the game's dimensions");
    assert_eq!(generator_of(&before).unwrap().get("settings"), Some(&settings));
    assert!(before.get("minecraft:the_nether").is_some(), "its other dimensions stay");
    s.pack("isles", &["worldgen/world_preset/flat.json"], &[(ISLES_FILE, ISLES), (NORMAL_TAG, REPLACED)]);
    assert!(s.choose(&["isles"]));
    assert_eq!((s.world_type(), chosen(&s) == before), ("t:isles", true));
    assert!(!s.c.customizable());
    // Another type forgets them.
    s.c.cycle_type(1, false);
    assert_eq!(s.c.new_world().preset, Preset::Named("t:isles".into()));
}

/// A world made of an element of a pack: the pack cannot be removed any more, and a pack one of
/// whose types names a missing element is refused.
#[test]
fn elements_of_the_world_must_exist() {
    let Some(mut s) = Screen::new("elements") else { return };
    let with_type = ISLES.replace("minecraft:overworld", "t:low");
    let low = r#"{"min_y":0,"height":64,"logical_height":64,"coordinate_scale":1.0,"has_skylight":true,"has_ceiling":false,
        "ambient_light":0.0,"infiniburn":"minecraft:blaze","monster_spawn_block_light_limit":0,"monster_spawn_light_level":0}"#;
    s.pack("isles", &[], &[(ISLES_FILE, &with_type), (NORMAL_TAG, ADDED)]);
    assert!(!s.choose(&["isles"]), "type of dimension missing");
    s.pack("isles", &[], &[("data/t/dimension_type/low.json", low)]);
    assert!(s.choose(&["isles"]));
    s.c.cycle_type(-1, false);
    assert_eq!(s.world_type(), "t:isles");
    assert!(!s.choose(&[]), "the world needs the pack");
    assert_eq!((s.world_type(), s.c.packs.enabled.len()), ("t:isles", 2), "nothing changed");
}

/// The debug world is known by its generator: spectator, whatever the type is called.
#[test]
fn a_debug_type_of_a_pack_is_a_debug_world() {
    let Some(mut s) = Screen::new("debug") else { return };
    let debug = r#"{"dimensions":{"minecraft:overworld":{"type":"minecraft:overworld","generator":{"type":"minecraft:debug"}}}}"#;
    s.pack("isles", &[], &[(ISLES_FILE, debug), (NORMAL_TAG, REPLACED)]);
    assert!(s.choose(&["isles"]));
    assert!(!s.c.debug());
    s.c.cycle_type(1, false);
    assert_eq!((s.c.mode_key(), s.c.new_world().game_mode), ("spectator", 3));
}

/// The flat presets and the biomes come from the packs too, and the screens of the flat and single
/// biome worlds open on the settings of the type as the pack defines it.
#[test]
fn the_settings_screens_follow_the_packs() {
    let Some(mut s) = Screen::new("settings") else { return };
    let preset = r#"{"display":"minecraft:gold_block","settings":{"layers":[{"block":"gold_block","height":2}]}}"#;
    let single = r#"{"dimensions":{"minecraft:overworld":{"type":"minecraft:overworld","generator":{"type":"minecraft:noise",
        "settings":"minecraft:overworld","biome_source":{"type":"minecraft:fixed","biome":"minecraft:swamp"}}}}}"#;
    let reef = r##"{"has_precipitation":true,"temperature":0.5,"downfall":0.5,"effects":{"water_color":"#3f76e4"},
        "carvers":[],"features":[]}"##;
    s.pack(
        "isles",
        &[],
        &[
            ("data/t/worldgen/flat_level_generator_preset/gold.json", preset),
            (
                "data/minecraft/tags/worldgen/flat_level_generator_preset/visible.json",
                r#"{"replace":true,"values":["t:gold"]}"#,
            ),
            ("data/minecraft/worldgen/world_preset/flat.json", ISLES),
            ("data/minecraft/worldgen/world_preset/single_biome_surface.json", single),
            ("data/t/worldgen/biome/reef.json", reef),
        ],
    );
    assert!(s.choose(&["isles"]));
    let offered = s.c.offered().unwrap();
    assert_eq!(offered.flat_presets.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["t:gold"]);
    assert_eq!(flat_text(&offered.flat_presets[0].settings), "2*minecraft:gold_block;minecraft:plains");
    assert!(offered.biomes.contains(&"t:reef".to_owned()));
    s.c.cycle_type(1, false);
    s.c.customize();
    let Some(Sub::Flat(f)) = s.c.sub.pop() else { panic!("flat world screen") };
    assert_eq!(flat_text(&f.flat), "3*minecraft:gold_block;minecraft:desert");
    s.c.cycle_type(-2, false);
    assert_eq!(s.world_type(), SINGLE_BIOME_TYPE);
    s.c.customize();
    let Some(Sub::Buffet(b)) = s.c.sub.pop() else { panic!("single biome screen") };
    assert_eq!(b.biome, "minecraft:swamp");
    s.c.set_biome("t:reef".into());
    let Preset::Dimensions(d) = s.c.new_world().preset else { panic!("customised") };
    assert_eq!(first_biome(generator_of(&d), &offered.biomes), "t:reef");
}

/// Re-creation: the types are those of the world's packs. Without the type its generator calls
/// for, the world is a "Custom" one, which keeps its dimensions and whose type cannot be changed.
#[test]
fn a_recreated_world_without_its_type_is_custom() {
    let Some(mut s) = Screen::new("recreated") else { return };
    s.pack("isles", &["worldgen/world_preset/flat.json"], &[(ISLES_FILE, ISLES), (NORMAL_TAG, REPLACED)]);
    assert!(s.choose(&["isles"]));
    let dimensions = s.c.offered().unwrap().dimensions("t:isles").unwrap().clone();
    s.c.set_recreated_type(overworld_generator(Some(&dimensions)).unwrap(), dimensions.clone());
    assert_eq!((s.c.world_type.as_ref(), s.c.preset_key().as_str()), (None, "generator.custom"));
    s.c.cycle_type(1, false);
    assert_eq!(s.c.new_world().preset, Preset::Dimensions(dimensions.clone()));
    // Other packs change nothing to it: without Nether nor End, it stays experimental.
    assert!(s.choose(&[]));
    assert!(s.c.asks_before_creating());
    assert_eq!((s.c.world_type.clone(), s.c.new_world().preset), (None, Preset::Dimensions(dimensions)));
}

/// The narrator names the type the button goes to: the one of the pack after the last of the game,
/// then the first again. Needs a GPU too, skipped without it.
#[test]
fn the_narrator_says_the_next_type_of_a_pack() {
    let Some(stage) = crate::tests_ecarts_m41::Stage::new() else { return };
    let Some(mut s) = Screen::new("narrated") else { return };
    s.pack("isles", &[], &[(ISLES_FILE, ISLES), (NORMAL_TAG, ADDED)]);
    assert!(s.choose(&["isles"]));
    s.c.tab = 1;
    let mut next = |d: i32| {
        s.c.cycle_type(d, false);
        s.c.relayout();
        s.c.layout(&stage.gui);
        s.c.panel.get_mut(TYPE).and_then(|w| w.say.as_ref()?.next.clone()).expect("next type")
    };
    let named = |key: &str| gv(&stage.gui, "selectWorld.mapType", &stage.t(key));
    assert_eq!(next(-1), named("generator.minecraft.normal"));
    assert_eq!(next(-1), named("generator.t.isles"));
}
