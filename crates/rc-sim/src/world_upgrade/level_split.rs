//! The file rule of data version 4772 that takes out of `level.dat` what has a file of its own since
//! then. The rules on `level.dat` itself gave these fields their names and shape just before.

use rc_datafix::FileKind;
use rc_proto::nbt::Nbt;

use super::{Operation, Upgrade, UpgradeError, Work};
use crate::mobs::mob::f64_of;
use crate::nbtio;

pub(super) const LEVEL_SETTINGS: &[Operation] = &[Operation::Run(split_level)];

/// Fields of `Data` written as they are, whatever their type, in a file that they replace.
const UNCHANGED: [(&str, &str); 7] = [
    ("dragon_fight", "dimensions/minecraft/the_end/data/minecraft/ender_dragon_fight.dat"),
    ("wandering_trader_migration_data", "data/minecraft/wandering_trader.dat"),
    ("CustomBossEvents", "data/minecraft/custom_boss_events.dat"),
    ("weather_data", "data/minecraft/weather.dat"),
    ("scheduled_events", "data/minecraft/scheduled_events.dat"),
    ("game_rules", "data/minecraft/game_rules.dat"),
    ("world_clocks", "data/minecraft/world_clocks.dat"),
];

/// The player of a world played alone, when its `level.dat` does not say who that is.
const UNKNOWN_PLAYER: &str = "players/data/00000000-0000-0000-0000-000000000000.dat";

fn split_level(upgrade: &mut Upgrade<'_>) -> Result<(), UpgradeError> {
    upgrade.progress.set_work(Work::Files);
    let Some(mut level) = upgrade.read_level()? else { return Ok(()) };
    for (field, file) in UNCHANGED {
        if let Some(value) = take_field(&mut level, field) {
            upgrade.write_saved_data(file, value);
        }
    }
    if let Some(player) = take_field(&mut level, "Player") {
        let uuid = split_player(upgrade, player)?;
        nbtio::set(&mut level, "singleplayer_uuid", uuid);
    }
    if let Some(border) = take_field(&mut level, "world_border") {
        split_border(upgrade, &border);
    }
    if let Some(mut settings) = take_field(&mut level, "world_gen_settings") {
        // `Data` still says which version wrote the world: the rules on `level.dat` left the inside
        // of this field as it was.
        let written = rc_datafix::data_version(&level, FileKind::Level);
        upgrade.convert(FileKind::WorldGenSettings, &mut settings, written)?;
        upgrade.write_saved_data("data/minecraft/world_gen_settings.dat", settings);
    }
    upgrade.write_level(level);
    Ok(())
}

/// The `UUID` of the player of `level.dat`, of any type. Its file is trusted to hold the same player,
/// like in the game: only a player without one is written.
fn split_player(upgrade: &mut Upgrade<'_>, mut player: Nbt) -> Result<Nbt, UpgradeError> {
    let written = rc_datafix::data_version(&player, FileKind::Player);
    upgrade.convert(FileKind::Player, &mut player, written)?;
    if let Some(uuid) = player.get("UUID") {
        return Ok(uuid.clone());
    }
    if !matches!(player, Nbt::Compound(_)) {
        return Err(UpgradeError::Unexpected("Player of level.dat is not a compound".into()));
    }
    upgrade.write_player(UNKNOWN_PLAYER, player);
    Ok(Nbt::IntArray(vec![0; 4]))
}

/// One border per dimension since then, with the centre in the dimension's own blocks. The size was
/// and stays the same number in all of them.
fn split_border(upgrade: &mut Upgrade<'_>, border: &Nbt) {
    for (dimension, scale) in [("overworld", 1.0), ("the_nether", 8.0), ("the_end", 1.0)] {
        let mut border = border.clone();
        for axis in ["center_x", "center_z"] {
            if let Some(center) = nbtio::get_mut(&mut border, axis) {
                *center = Nbt::Double(f64_of(center).unwrap_or(0.0) / scale);
            }
        }
        upgrade.write_saved_data(&format!("dimensions/minecraft/{dimension}/data/minecraft/world_border.dat"), border);
    }
}

fn take_field(compound: &mut Nbt, name: &str) -> Option<Nbt> {
    let Nbt::Compound(fields) = compound else { return None };
    let index = fields.iter().position(|(field, _)| field == name)?;
    Some(fields.remove(index).1)
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::tests::{compound, world};
    use super::super::tree::Tree;
    use super::super::{Progress, WORK_FOLDER, read_compressed};
    use super::*;

    /// The files of a world, `level.dat` with this `Data` among them, once `rule` has run at `version`.
    pub(in crate::world_upgrade) fn after(
        tag: &str,
        rule: fn(&mut Upgrade<'_>) -> Result<(), UpgradeError>,
        version: i32,
        level: Nbt,
        files: &[(&str, Nbt)],
    ) -> Result<Tree, UpgradeError> {
        let world = world(tag);
        let write = |file: &str, root: &Nbt| {
            let path = world.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, nbtio::gzip(&nbtio::encode_root(root))).unwrap();
        };
        write("level.dat", &compound(&[("Data", level)]));
        for (file, root) in files {
            write(file, root);
        }
        let work = world.join(WORK_FOLDER);
        std::fs::create_dir(&work).unwrap();
        let progress = Progress::default();
        let mut upgrade = Upgrade { tree: Tree::of_world(&world, &work)?, progress: &progress, version };
        rule(&mut upgrade)?;
        Ok(upgrade.tree)
    }

    pub(in crate::world_upgrade) fn content(tree: &Tree, file: &str) -> Option<Nbt> {
        tree.read(file).unwrap().map(|bytes| read_compressed(file, &bytes).unwrap())
    }

    /// The rule on a `Data` of its own version: the shape older ones have by then.
    fn split(tag: &str, fields: &[(&str, Nbt)], files: &[(&str, Nbt)]) -> Result<Tree, UpgradeError> {
        let level = [&[("DataVersion", Nbt::Int(4772))][..], fields].concat();
        after(tag, split_level, 4772, compound(&level), files)
    }

    /// `level.dat` when the rule leaves these fields.
    fn level_with(fields: &[(&str, Nbt)]) -> Option<Nbt> {
        let level = [&[("DataVersion", Nbt::Int(4772))][..], fields].concat();
        Some(compound(&[("Data", compound(&level))]))
    }

    fn saved(data: Nbt) -> Option<Nbt> {
        Some(compound(&[("data", data), ("DataVersion", Nbt::Int(4772))]))
    }

    fn border_file(dimension: &str) -> String {
        format!("dimensions/minecraft/{dimension}/data/minecraft/world_border.dat")
    }

    #[test]
    fn every_setting_goes_to_its_file() {
        let border = |x: f64, z: f64| {
            compound(&[
                ("center_x", Nbt::Double(x)),
                ("center_z", Nbt::Double(z)),
                ("size", Nbt::Double(1000.0)),
                ("warning_time", Nbt::Int(15)),
            ])
        };
        let uuid = Nbt::IntArray(vec![1, 2, 3, 4]);
        let settings = compound(&[("seed", Nbt::Long(-7)), ("dimensions", compound(&[]))]);
        // Of any type: a number that says which field it was.
        let unchanged: Vec<(&str, Nbt)> =
            UNCHANGED.iter().zip(0..).map(|((field, _), n)| (*field, Nbt::Int(n))).collect();
        let others = [
            ("LevelName", Nbt::String("w".into())),
            ("Player", compound(&[("DataVersion", Nbt::Int(4772)), ("UUID", uuid.clone())])),
            ("world_border", border(80.5, -160.0)),
            ("world_gen_settings", settings.clone()),
            ("Foo", Nbt::Byte(1)),
        ];
        // The border of a dimension already has a file, as a snapshot would leave.
        let old_file = (border_file("the_nether"), compound(&[("beside", Nbt::Int(1))]));
        let files = [(old_file.0.as_str(), old_file.1)];
        let tree = split("split", &[&unchanged[..], &others[..]].concat(), &files).unwrap();

        for ((_, file), n) in UNCHANGED.iter().zip(0..) {
            assert_eq!(content(&tree, file), saved(Nbt::Int(n)), "{file}");
        }
        for (dimension, x, z) in
            [("overworld", 80.5, -160.0), ("the_nether", 10.0625, -20.0), ("the_end", 80.5, -160.0)]
        {
            assert_eq!(content(&tree, &border_file(dimension)), saved(border(x, z)), "{dimension}");
        }
        assert_eq!(content(&tree, "data/minecraft/world_gen_settings.dat"), saved(settings));
        // The player's own file is the one that counts, even missing.
        assert!(!tree.exists("players"));
        let left = [("LevelName", Nbt::String("w".into())), ("Foo", Nbt::Byte(1)), ("singleplayer_uuid", uuid)];
        assert_eq!(content(&tree, "level.dat"), level_with(&left));
    }

    #[test]
    fn a_player_without_a_uuid_gets_a_file() {
        let player = compound(&[("Health", Nbt::Float(3.0)), ("DataVersion", Nbt::Int(4772))]);
        let tree = split("split-player", &[("Player", player.clone())], &[]).unwrap();
        assert_eq!(content(&tree, UNKNOWN_PLAYER), Some(player));
        let nobody = Nbt::IntArray(vec![0; 4]);
        assert_eq!(content(&tree, "level.dat"), level_with(&[("singleplayer_uuid", nobody)]));

        // Of the wrong type, it is still one.
        let named = compound(&[("DataVersion", Nbt::Int(4772)), ("UUID", Nbt::String("me".into()))]);
        let tree = split("split-player", &[("Player", named)], &[]).unwrap();
        assert!(!tree.exists("players"));
        assert_eq!(content(&tree, "level.dat"), level_with(&[("singleplayer_uuid", Nbt::String("me".into()))]));

        assert!(split("split-player", &[("Player", Nbt::Int(1))], &[]).is_err());
    }

    /// The world of a server: no player, and nothing written for what is not there.
    #[test]
    fn missing_settings_make_no_file() {
        let tree = split("split-none", &[("LevelName", Nbt::String("w".into()))], &[]).unwrap();
        for folder in ["data", "dimensions", "players"] {
            assert!(!tree.exists(folder), "{folder}");
        }
        assert_eq!(content(&tree, "level.dat"), level_with(&[("LevelName", Nbt::String("w".into()))]));
    }

    /// With the fields of every compound in the order of their names.
    fn sorted(value: Nbt) -> Nbt {
        match value {
            Nbt::Compound(mut fields) => {
                fields.sort_by(|a, b| a.0.cmp(&b.0));
                Nbt::Compound(fields.into_iter().map(|(name, value)| (name, sorted(value))).collect())
            }
            Nbt::List(values) => Nbt::List(values.into_iter().map(sorted).collect()),
            other => other,
        }
    }

    const LEVEL_2230: &str = r#"{
        DataVersion: 2230, LevelName: "old", GameType: 0, hardcore: 1b, Difficulty: 3b,
        RandomSeed: 7L, generatorName: "default", generatorVersion: 1, MapFeatures: 0b,
        SpawnX: 1, SpawnY: 64, SpawnZ: -1, Time: 24000L, DayTime: 6000L, rainTime: 100,
        BorderCenterX: 800d, BorderCenterZ: -160d, BorderSize: 1000d, BorderWarningTime: 15d,
        GameRules: {keepInventory: "true"},
        Player: {DataVersion: 2225, Dimension: -1, UUIDMost: 0L, UUIDLeast: 2L}
    }"#;

    /// Structures were off in this world: `generate_features` says so to nobody, and they are back.
    const FILES_2230: &[(&str, &str)] = &[
        (
            "level.dat",
            r#"{Data: {
                DataVersion: 4772, LevelName: "old", GameType: 0, Time: 24000L, singleplayer_uuid: [I; 0, 0, 0, 0],
                spawn: {dimension: "minecraft:overworld", pos: [I; 1, 64, -1], yaw: 0f, pitch: 0f},
                difficulty_settings: {difficulty: "hard", hardcore: 1b, locked: 0b}
            }}"#,
        ),
        (
            UNKNOWN_PLAYER,
            r#"{DataVersion: 4772, Dimension: "minecraft:the_nether", UUIDMost: 0L, UUIDLeast: 2L, equipment: {}}"#,
        ),
        ("data/minecraft/game_rules.dat", r#"{DataVersion: 4772, data: {"minecraft:keep_inventory": 1b}}"#),
        ("dimensions/minecraft/the_end/data/minecraft/ender_dragon_fight.dat", "{DataVersion: 4772, data: {}}"),
        (
            "dimensions/minecraft/the_nether/data/minecraft/world_border.dat",
            "{DataVersion: 4772, data: {
                center_x: 100d, center_z: -20d, size: 1000d, lerp_time: 0L, lerp_target: 0d, safe_zone: 5d,
                damage_per_block: 0.2d, warning_blocks: 5, warning_time: 15
            }}",
        ),
        (
            "data/minecraft/world_gen_settings.dat",
            r#"{DataVersion: 4772, data: {bonus_chest: 0b, seed: 7L, generate_features: 0b, dimensions: {
                "minecraft:overworld": {type: "minecraft:overworld", generator: {
                    type: "minecraft:noise", settings: "minecraft:overworld", seed: 7L,
                    biome_source: {type: "minecraft:multi_noise", preset: "minecraft:overworld"}
                }},
                "minecraft:the_nether": {type: "minecraft:the_nether", generator: {
                    type: "minecraft:noise", settings: "minecraft:nether", seed: 7L,
                    biome_source: {type: "minecraft:multi_noise", preset: "minecraft:nether", seed: 7L}
                }},
                "minecraft:the_end": {type: "minecraft:the_end", generator: {
                    type: "minecraft:noise", settings: "minecraft:end", seed: 7L,
                    biome_source: {type: "minecraft:the_end", seed: 7L}
                }}
            }}}"#,
        ),
    ];

    const LEVEL_4543: &str = r#"{
        DataVersion: 4543, LevelName: "new", hardcore: 1b, Difficulty: 3b, SpawnX: 1, SpawnY: 64, SpawnZ: -1,
        BorderCenterX: 800d, BorderCenterZ: -160d, BorderWarningTime: 15d,
        GameRules: {spectatorsGenerateChunks: "false"}, DragonFight: {DragonKilled: 1b, Gateways: [I; 3, 1]},
        CustomBossEvents: {"a:b": {Name: {text: "B"}, Max: 10}},
        Player: {DataVersion: 4400, UUID: [I; 1, 2, 3, 4]},
        WorldGenSettings: {seed: 7L, generate_features: 0b, bonus_chest: 0b, dimensions: {}}
    }"#;

    const FILES_4543: &[(&str, &str)] = &[
        (
            "level.dat",
            r#"{Data: {
                DataVersion: 4772, LevelName: "new", singleplayer_uuid: [I; 1, 2, 3, 4],
                spawn: {dimension: "minecraft:overworld", pos: [I; 1, 64, -1], yaw: 0f, pitch: 0f},
                difficulty_settings: {difficulty: "hard", hardcore: 1b, locked: 0b}
            }}"#,
        ),
        (
            "data/minecraft/world_gen_settings.dat",
            "{DataVersion: 4772, data: {bonus_chest: 0b, seed: 7L, generate_structures: 0b, dimensions: {}}}",
        ),
        ("data/minecraft/game_rules.dat", r#"{DataVersion: 4772, data: {"minecraft:spectators_generate_chunks": 0b}}"#),
        (
            "data/minecraft/custom_boss_events.dat",
            r#"{DataVersion: 4772, data: {"a:b": {Name: {text: "B"}, Max: 10}}}"#,
        ),
    ];

    /// What the game's own converter makes at 4772 of `Data`, of its player and of its generation
    /// settings, each in its file. Refused as long as the rules in between are not all there.
    #[test]
    fn older_worlds_are_converted_as_they_are_split() {
        let parse = |text: &str| crate::commands::snbt::parse(text).unwrap();
        for (version, level, files) in [(2230, LEVEL_2230, FILES_2230), (4543, LEVEL_4543, FILES_4543)] {
            let result = after("split-older", split_level, 4772, parse(level), &[]);
            if version < rc_datafix::OLDEST_CONVERTIBLE {
                assert!(matches!(result, Err(UpgradeError::Unsupported(_))), "{version}");
                continue;
            }
            let tree = result.unwrap();
            for (file, expected) in files {
                assert_eq!(content(&tree, file).map(sorted), Some(sorted(parse(expected))), "{version}, {file}");
            }
        }
    }

    #[test]
    fn border_centres_become_doubles() {
        let given = compound(&[("center_x", Nbt::Int(-20)), ("center_z", Nbt::String("8".into()))]);
        let tree = split("split-border", &[("world_border", given)], &[]).unwrap();
        for (dimension, x) in [("overworld", -20.0), ("the_nether", -2.5), ("the_end", -20.0)] {
            let expected = compound(&[("center_x", Nbt::Double(x)), ("center_z", Nbt::Double(0.0))]);
            assert_eq!(content(&tree, &border_file(dimension)), saved(expected), "{dimension}");
        }
        // Without a centre, none is made up; anything else than a compound is copied.
        for given in [compound(&[("size", Nbt::Double(5.0))]), Nbt::Int(1)] {
            let tree = split("split-border", &[("world_border", given.clone())], &[]).unwrap();
            assert_eq!(content(&tree, &border_file("the_nether")), saved(given));
        }
    }
}
