//! The file rules that move and delete files without opening one: four of data version 4772, and
//! the one of 4773.

use super::tree::Tree;
use super::{Operation, Upgrade, UpgradeError};

/// The world's own resource pack (4772).
pub(super) const RESOURCE_PACK: &[Operation] = &[Operation::Move("resources.zip", "resourcepacks/resources.zip")];

/// Every dimension in `dimensions`, and saved data in a folder per namespace (4772).
pub(super) const DIMENSIONS: &[Operation] = &[
    Operation::Run(custom_dimensions_data),
    Operation::Run(first_dimensions_data),
    Operation::Delete("DIM1/data"),
    Operation::Delete("DIM-1/data"),
    Operation::Run(world_data),
    Operation::Run(region_folders),
    Operation::Delete("DIM-1"),
    Operation::Delete("DIM1"),
];

/// The players' folders (4772). A `players` folder of before 1.7.6 keeps its files beside them.
pub(super) const PLAYERS: &[Operation] = &[
    Operation::Move("advancements", "players/advancements"),
    Operation::Move("playerdata", "players/data"),
    Operation::Move("stats", "players/stats"),
];

/// What no version reads any more, once the rule of 1493 has used the files of structures (4772).
pub(super) const OBSOLETE_FILES: &[Operation] = &[
    Operation::Delete("data/villages.dat"),
    Operation::Delete("data/villages_end.dat"),
    Operation::Delete("data/villages_nether.dat"),
    Operation::Delete("data/advancements"),
    Operation::Delete("data/functions"),
    Operation::Delete("data/Monument.dat"),
    Operation::Delete("data/Monument_index.dat"),
    Operation::Delete("data/Stronghold.dat"),
    Operation::Delete("data/Stronghold_index.dat"),
    Operation::Delete("data/Mineshaft.dat"),
    Operation::Delete("data/Mineshaft_index.dat"),
    Operation::Delete("data/Temple.dat"),
    Operation::Delete("data/Temple_index.dat"),
    Operation::Delete("data/Mansion.dat"),
    Operation::Delete("data/Mansion_index.dat"),
    Operation::Delete("data/Village.dat"),
    Operation::Delete("data/Village_index.dat"),
    Operation::Delete("data/Fortress.dat"),
    Operation::Delete("data/Fortress_index.dat"),
    Operation::Delete("data/EndCity.dat"),
    Operation::Delete("data/EndCity_index.dat"),
];

/// The structures saved in the world (4773).
pub(super) const SAVED_STRUCTURES: &[Operation] = &[Operation::Run(saved_structures)];

/// Moves entries of the folder `from` (`""`: the world) to the folder `to`, under a new name.
fn move_entries(tree: &mut Tree, from: &str, to: &str, names: &[(&str, &str)]) -> Result<(), UpgradeError> {
    for (old, new) in names {
        tree.rename(&format!("{from}/{old}"), &format!("{to}/{new}"))?;
    }
    Ok(())
}

/// The dimensions already in `dimensions`, those whose name holds no `/`: like the game, the others
/// keep their files where nothing reads them any more. So does the `raids_end.dat` of any of them.
fn custom_dimensions_data(upgrade: &mut Upgrade<'_>) -> Result<(), UpgradeError> {
    const FILES: &[(&str, &str)] =
        &[("chunks.dat", "chunk_tickets.dat"), ("raids.dat", "raids.dat"), ("world_border.dat", "world_border.dat")];
    let tree = &mut upgrade.tree;
    for namespace in tree.folders("dimensions") {
        for name in tree.folders(&format!("dimensions/{namespace}")) {
            let data = format!("dimensions/{namespace}/{name}/data");
            move_entries(tree, &data, &format!("{data}/minecraft"), FILES)?;
        }
    }
    Ok(())
}

/// The game's own three dimensions. A folder with both `raids.dat` and `raids_end.dat` stops the
/// upgrade: they go to the same place.
fn first_dimensions_data(upgrade: &mut Upgrade<'_>) -> Result<(), UpgradeError> {
    const FILES: &[(&str, &str)] = &[
        ("chunks.dat", "chunk_tickets.dat"),
        ("raids.dat", "raids.dat"),
        ("raids_end.dat", "raids.dat"),
        ("world_border.dat", "world_border.dat"),
    ];
    for (from, dimension) in [("data", "overworld"), ("DIM-1/data", "the_nether"), ("DIM1/data", "the_end")] {
        let to = format!("dimensions/minecraft/{dimension}/data/minecraft");
        move_entries(&mut upgrade.tree, from, &to, FILES)?;
    }
    Ok(())
}

/// Saved data of the whole world.
fn world_data(upgrade: &mut Upgrade<'_>) -> Result<(), UpgradeError> {
    let tree = &mut upgrade.tree;
    tree.rename("data/scoreboard.dat", "data/minecraft/scoreboard.dat")?;
    tree.rename("data/stopwatches.dat", "data/minecraft/stopwatches.dat")?;
    for name in tree.names("data") {
        if let Some(folder) = command_storage_folder(&name) {
            tree.rename(&format!("data/{name}"), &format!("{folder}/command_storage.dat"))?;
        }
    }
    tree.rename("data/idcounts.dat", "data/minecraft/maps/last_id.dat")?;
    tree.rename_matching("data", map_place)?;
    tree.rename("data/random_sequences.dat", "data/minecraft/random_sequences.dat")
}

/// Where the command storage of one namespace goes, if `name` is such a file of `data`.
fn command_storage_folder(name: &str) -> Option<String> {
    let namespace = name.strip_prefix("command_storage_")?.strip_suffix(".dat")?;
    let valid = |b: u8| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'.' | b'-');
    if namespace.is_empty() || !namespace.bytes().all(valid) {
        return None;
    }
    Some(match namespace {
        // Namespaces that commands accepted, and that the game follows as paths.
        "." => "data".to_owned(),
        ".." => String::new(),
        _ => format!("data/{namespace}"),
    })
}

/// The new place in `data` of a map, whose number is kept as it is written.
fn map_place(name: &str) -> Option<String> {
    let number = name.strip_prefix("map_")?.strip_suffix(".dat")?;
    let is_number = !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit());
    is_number.then(|| format!("minecraft/maps/{number}.dat"))
}

/// Chunks, entities and points of interest of the game's own three dimensions.
fn region_folders(upgrade: &mut Upgrade<'_>) -> Result<(), UpgradeError> {
    const FOLDERS: &[(&str, &str)] = &[("region", "region"), ("entities", "entities"), ("poi", "poi")];
    for (from, dimension) in [("", "overworld"), ("DIM-1", "the_nether"), ("DIM1", "the_end")] {
        move_entries(&mut upgrade.tree, from, &format!("dimensions/minecraft/{dimension}"), FOLDERS)?;
    }
    Ok(())
}

fn saved_structures(upgrade: &mut Upgrade<'_>) -> Result<(), UpgradeError> {
    let tree = &mut upgrade.tree;
    for namespace in tree.folders("generated") {
        let folder = format!("generated/{namespace}");
        tree.rename(&format!("{folder}/structures"), &format!("{folder}/structure"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};

    use super::super::tests::world;
    use super::super::{FileRule, Progress, has_hard_links, upgrade_with};
    use super::*;
    use crate::lock::SessionLock;

    /// The rules of this file, in the game's order.
    const RULES: [&[Operation]; 5] = [RESOURCE_PACK, DIMENSIONS, PLAYERS, OBSOLETE_FILES, SAVED_STRUCTURES];

    /// Old place, new place. The first four are in every test world.
    const MOVED: &[(&str, &str)] = &[
        ("region/r.0.0.mca", "dimensions/minecraft/overworld/region/r.0.0.mca"),
        ("region/r.-1.0.mca", "dimensions/minecraft/overworld/region/r.-1.0.mca"),
        ("DIM-1/region/r.0.0.mca", "dimensions/minecraft/the_nether/region/r.0.0.mca"),
        ("playerdata/a.dat", "players/data/a.dat"),
        ("resources.zip", "resourcepacks/resources.zip"),
        ("region/c.40.0.mcc", "dimensions/minecraft/overworld/region/c.40.0.mcc"),
        ("entities/r.0.0.mca", "dimensions/minecraft/overworld/entities/r.0.0.mca"),
        ("poi/r.0.0.mca", "dimensions/minecraft/overworld/poi/r.0.0.mca"),
        ("DIM-1/entities/r.0.0.mca", "dimensions/minecraft/the_nether/entities/r.0.0.mca"),
        ("DIM-1/poi/r.0.0.mca", "dimensions/minecraft/the_nether/poi/r.0.0.mca"),
        ("DIM1/region/r.0.0.mca", "dimensions/minecraft/the_end/region/r.0.0.mca"),
        ("DIM1/entities/r.0.0.mca", "dimensions/minecraft/the_end/entities/r.0.0.mca"),
        ("DIM1/poi/r.0.0.mca", "dimensions/minecraft/the_end/poi/r.0.0.mca"),
        ("data/chunks.dat", "dimensions/minecraft/overworld/data/minecraft/chunk_tickets.dat"),
        ("data/raids.dat", "dimensions/minecraft/overworld/data/minecraft/raids.dat"),
        ("data/world_border.dat", "dimensions/minecraft/overworld/data/minecraft/world_border.dat"),
        ("DIM-1/data/chunks.dat", "dimensions/minecraft/the_nether/data/minecraft/chunk_tickets.dat"),
        ("DIM-1/data/raids.dat", "dimensions/minecraft/the_nether/data/minecraft/raids.dat"),
        ("DIM-1/data/world_border.dat", "dimensions/minecraft/the_nether/data/minecraft/world_border.dat"),
        ("DIM1/data/chunks.dat", "dimensions/minecraft/the_end/data/minecraft/chunk_tickets.dat"),
        ("DIM1/data/raids_end.dat", "dimensions/minecraft/the_end/data/minecraft/raids.dat"),
        ("DIM1/data/world_border.dat", "dimensions/minecraft/the_end/data/minecraft/world_border.dat"),
        ("dimensions/foo/bar/data/chunks.dat", "dimensions/foo/bar/data/minecraft/chunk_tickets.dat"),
        ("dimensions/foo/bar/data/raids.dat", "dimensions/foo/bar/data/minecraft/raids.dat"),
        ("dimensions/foo/bar/data/world_border.dat", "dimensions/foo/bar/data/minecraft/world_border.dat"),
        ("data/scoreboard.dat", "data/minecraft/scoreboard.dat"),
        ("data/stopwatches.dat", "data/minecraft/stopwatches.dat"),
        ("data/random_sequences.dat", "data/minecraft/random_sequences.dat"),
        ("data/idcounts.dat", "data/minecraft/maps/last_id.dat"),
        ("data/map_0.dat", "data/minecraft/maps/0.dat"),
        ("data/map_0012.dat", "data/minecraft/maps/0012.dat"),
        ("data/command_storage_minecraft.dat", "data/minecraft/command_storage.dat"),
        ("data/command_storage_my.pack.dat", "data/my.pack/command_storage.dat"),
        ("data/command_storage_..dat", "data/command_storage.dat"),
        ("data/command_storage_...dat", "command_storage.dat"),
        ("advancements/a.json", "players/advancements/a.json"),
        ("stats/a.json", "players/stats/a.json"),
        ("generated/minecraft/structures/a.nbt", "generated/minecraft/structure/a.nbt"),
        ("generated/foo/structures/sub/b.nbt", "generated/foo/structure/sub/b.nbt"),
    ];

    const KEPT: &[&str] = &[
        // In every test world.
        "datapacks/pack/pack.mcmeta",
        "icon.png",
        "data/unknown.dat",
        "data/map_-1.dat",
        "data/map_.dat",
        "data/command_storage_ABC.dat",
        "data/command_storage_.dat",
        "data/functions/a.mcfunction",
        "data/loot_tables/a.json",
        "dimensions/foo/bar/region/r.0.0.mca",
        "dimensions/foo/bar/data/raids_end.dat",
        "dimensions/foo/a/b/data/raids.dat",
        "players/Steve.dat",
        "generated/note.txt",
        "DIM1/notes.txt",
    ];

    /// The files of structures of the three dimensions are deleted in `data` only.
    const DELETED: &[&str] = &[
        "DIM-1/data/.DS_Store",
        "data/advancements/.DS_Store",
        "data/villages.dat",
        "data/villages_end.dat",
        "data/villages_nether.dat",
        "data/Temple.dat",
        "data/Temple_index.dat",
        "data/Village.dat",
        "data/Fortress.dat",
        "data/EndCity_index.dat",
    ];

    /// A world that holds these files too, each with its own path as text, after some rules.
    fn upgraded(tag: &str, rules: &[&'static [Operation]], files: &[&str]) -> Result<PathBuf, UpgradeError> {
        let world = world(tag);
        for file in files {
            let path = world.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, file).unwrap();
        }
        let rules: Vec<FileRule> = rules.iter().map(|&operations| FileRule { version: 5000, operations }).collect();
        let lock = SessionLock::take(&world).unwrap();
        upgrade_with(&world, lock, &Progress::default(), &rules, 4903, has_hard_links)?.release();
        Ok(world)
    }

    /// The text of every file under `folder` (`""`, or ending with `/`), by path, but for the two
    /// the upgrade writes itself.
    fn read_files(world: &Path, folder: &str, found: &mut BTreeMap<String, String>) {
        for entry in std::fs::read_dir(world.join(folder)).unwrap() {
            let entry = entry.unwrap();
            let path = format!("{folder}{}", entry.file_name().to_str().unwrap());
            if entry.file_type().unwrap().is_dir() {
                read_files(world, &format!("{path}/"), found);
            } else if path != "level.dat" && path != "session.lock" {
                found.insert(path, std::fs::read_to_string(entry.path()).unwrap());
            }
        }
    }

    #[test]
    fn every_file_has_the_place_the_game_gives_it() {
        let old: Vec<&str> = MOVED.iter().map(|(old, _)| old).chain(KEPT).chain(DELETED).copied().collect();
        let world = upgraded("moves", &RULES, &old).unwrap();
        let mut found = BTreeMap::new();
        read_files(&world, "", &mut found);
        let kept = KEPT.iter().map(|path| (path, path));
        let expected: BTreeMap<String, String> = MOVED
            .iter()
            .map(|(old, new)| (new, old))
            .chain(kept)
            .map(|(new, old)| ((*new).to_owned(), (*old).to_owned()))
            .collect();
        assert_eq!(found, expected);
        // Emptied folders are gone, those that hold something stay.
        for (folder, stays) in [("DIM-1", false), ("DIM1/data", false), ("data/advancements", false), ("empty", true)] {
            assert_eq!(world.join(folder).exists(), stays, "{folder}");
        }
    }

    /// Nothing is made for what an old world does not have.
    #[test]
    fn a_bare_world_gets_no_new_folder() {
        let world = upgraded("moves-bare", &RULES, &[]).unwrap();
        for folder in ["data", "resourcepacks", "generated", "players/stats", "dimensions/minecraft/the_end"] {
            assert!(!world.join(folder).exists(), "{folder}");
        }
    }

    #[test]
    fn a_place_already_taken_stops_the_upgrade() {
        let cases: [(&'static [Operation], [&str; 2], &str); 5] = [
            (RESOURCE_PACK, ["resources.zip", "resourcepacks/resources.zip"], "resourcepacks/resources.zip"),
            (
                DIMENSIONS,
                ["DIM1/data/raids.dat", "DIM1/data/raids_end.dat"],
                "dimensions/minecraft/the_end/data/minecraft/raids.dat",
            ),
            (DIMENSIONS, ["poi/a", "dimensions/minecraft/overworld/poi/b"], "dimensions/minecraft/overworld/poi"),
            (PLAYERS, ["stats/a.json", "players/stats/b.json"], "players/stats"),
            (
                SAVED_STRUCTURES,
                ["generated/foo/structures/a.nbt", "generated/foo/structure/b.nbt"],
                "generated/foo/structure",
            ),
        ];
        for (rule, files, taken) in cases {
            let error = upgraded("moves-taken", &[rule], &files).unwrap_err();
            assert!(matches!(&error, UpgradeError::TargetExists(path) if path == taken), "{error}");
        }
    }

    /// The progress screen counts them.
    #[test]
    fn as_many_operations_as_in_the_game() {
        assert_eq!(RULES.map(<[Operation]>::len), [1, 8, 3, 21, 1]);
    }
}
