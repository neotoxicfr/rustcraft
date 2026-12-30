//! Rule 1451.6 on statistics and scoreboard criteria: `stat.mineBlock.minecraft.grass` becomes a
//! type (`minecraft:mined`) and what is counted (`minecraft:grass_block`).

use crate::ranges::*;
use crate::tables::{Tables, tables};
use crate::walk::join_criterion;

pub(crate) const RULES: &[Rule] = &[
    rule(1451, 6, Kind::Stats, sort_by_type).layouts(&[Kind::Stats]).whole(),
    rule(1451, 6, Kind::Objective, name_criterion).layouts(&[Kind::Objective]).whole(),
];

/// The statistics of a player, by type then by what is counted. Nothing else of the file stays:
/// the achievements, statistics of no known name, values that are not numbers. When two old names
/// become the same one, the last of the file wins.
fn sort_by_type(file: &mut Nbt, _: &Step<'_>) {
    let Some(tables) = tables() else { return };
    let mut stats = compound([]);
    if let Nbt::Compound(old) = &*file {
        for (key, count) in old {
            // A byte is what `true` and `false` of a JSON file are read as.
            if !matches!(count, Nbt::Byte(_))
                && as_i32(count).is_some()
                && let Some((stat_type, id)) = statistic(key, tables)
                && let Some(of_type) = child_mut(&mut stats, stat_type)
            {
                set(of_type, &id, count.clone());
            }
        }
    }
    *file = compound([("stats", stats)]);
}

/// The criterion of an objective: one that is neither a statistic nor in [`is_special`] becomes
/// `dummy`, which nothing counts. An objective that is not a compound stops the conversion, as it
/// does not read again.
fn name_criterion(objective: &mut Nbt, _: &Step<'_>) {
    let Some(tables) = tables() else { return };
    let Some(old) = objective.get("CriteriaName").and_then(Nbt::as_str) else { return };
    if is_special(old) {
        return;
    }
    if let Some((stat_type, id)) = statistic(old, tables) {
        set(objective, "CriteriaType", compound([("type", text(stat_type)), ("id", text(id))]));
        join_criterion(objective);
    } else {
        set(objective, "CriteriaName", text("dummy"));
    }
}

/// A criterion that is no statistic.
fn is_special(criterion: &str) -> bool {
    match criterion.strip_prefix("killedByTeam.").or_else(|| criterion.strip_prefix("teamkill.")) {
        Some(team) => TEAM_COLOURS.contains(&team),
        None => matches!(
            criterion,
            "dummy"
                | "trigger"
                | "deathCount"
                | "playerKillCount"
                | "totalKillCount"
                | "health"
                | "food"
                | "air"
                | "armor"
                | "xp"
                | "level"
        ),
    }
}

#[rustfmt::skip]
const TEAM_COLOURS: &[&str] = &[
    "aqua", "black", "blue", "dark_aqua", "dark_blue", "dark_gray", "dark_green", "dark_purple", "dark_red",
    "gold", "gray", "green", "light_purple", "red", "white", "yellow",
];

/// The type and the identifier of an old statistic, `stat.<type>.<namespace>.<name>` or
/// `stat.<name>`; `None` when the game does not know it. The identifier has no namespace when the old
/// one had none.
fn statistic(key: &str, tables: &Tables) -> Option<(&'static str, String)> {
    let key = key.strip_prefix("stat.")?;
    let Some((group, counted)) = key.split_once('.') else {
        return Some(("minecraft:custom", format!("minecraft:{}", custom(key)?)));
    };
    let stat_type = match group {
        "mineBlock" => "minecraft:mined",
        "craftItem" => "minecraft:crafted",
        "useItem" => "minecraft:used",
        "breakItem" => "minecraft:broken",
        "pickup" => "minecraft:picked_up",
        "drop" => "minecraft:dropped",
        "entityKilledBy" => "minecraft:killed_by",
        "killEntity" => "minecraft:killed",
        _ => return None,
    };
    let old = counted.replace('.', ":");
    let new = match group {
        "mineBlock" => tables.entry_of_old_name(&old).map(|entry| tables.name(entry).to_owned()),
        "entityKilledBy" | "killEntity" => mob(&old).map(|mob| format!("minecraft:{mob}")),
        // The mob of the egg was not counted: it cannot become an egg of today.
        _ if counted == "minecraft.spawn_egg" => return None,
        _ => tables.item(&old, 0).map(str::to_owned),
    };
    Some((stat_type, new.unwrap_or(old)))
}

/// The new name of a statistic that counts one thing only.
fn custom(old: &str) -> Option<String> {
    let new = match old {
        "cakeSlicesEaten" => "eat_cake_slice",
        "cauldronFilled" => "fill_cauldron",
        "cauldronUsed" => "use_cauldron",
        "armorCleaned" => "clean_armor",
        "bannerCleaned" => "clean_banner",
        "brewingstandInteraction" => "interact_with_brewingstand",
        "beaconInteraction" => "interact_with_beacon",
        "dropperInspected" => "inspect_dropper",
        "hopperInspected" => "inspect_hopper",
        "dispenserInspected" => "inspect_dispenser",
        "noteblockPlayed" => "play_noteblock",
        "noteblockTuned" => "tune_noteblock",
        "flowerPotted" => "pot_flower",
        "trappedChestTriggered" => "trigger_trapped_chest",
        "enderchestOpened" => "open_enderchest",
        "itemEnchanted" => "enchant_item",
        "recordPlayed" => "play_record",
        "furnaceInteraction" => "interact_with_furnace",
        "craftingTableInteraction" => "interact_with_crafting_table",
        "chestOpened" => "open_chest",
        "shulkerBoxOpened" => "open_shulker_box",
        _ => return CUSTOM_KEPT.contains(&old).then(|| in_snake_case(old)),
    };
    Some(new.to_owned())
}

/// Those that keep their name, written another way.
#[rustfmt::skip]
const CUSTOM_KEPT: &[&str] = &[
    "leaveGame", "playOneMinute", "timeSinceDeath", "sneakTime", "walkOneCm", "crouchOneCm", "sprintOneCm",
    "swimOneCm", "fallOneCm", "climbOneCm", "flyOneCm", "diveOneCm", "minecartOneCm", "boatOneCm", "pigOneCm",
    "horseOneCm", "aviateOneCm", "jump", "drop", "damageDealt", "damageTaken", "deaths", "mobKills",
    "animalsBred", "playerKills", "fishCaught", "talkedToVillager", "tradedWithVillager", "sleepInBed",
];

/// The identifier at this step of a mob that was counted by its old name.
fn mob(old: &str) -> Option<String> {
    let new = match old {
        "LavaSlime" => "magma_cube",
        "MushroomCow" => "mooshroom",
        "Ozelot" => "ocelot",
        "PigZombie" => "zombie_pigman",
        _ => return MOBS_KEPT.contains(&old).then(|| in_snake_case(old)),
    };
    Some(new.to_owned())
}

/// Those that keep their name, written another way. The others (the giant, the golems...) are not
/// known here, like in the game: what they are counted by stays as it is written.
#[rustfmt::skip]
const MOBS_KEPT: &[&str] = &[
    "Bat", "Blaze", "CaveSpider", "Chicken", "Cow", "Creeper", "Donkey", "ElderGuardian", "Enderman",
    "Endermite", "EvocationIllager", "Ghast", "Guardian", "Horse", "Husk", "Llama", "Mule", "Parrot", "Pig",
    "PolarBear", "Rabbit", "Sheep", "Shulker", "Silverfish", "SkeletonHorse", "Skeleton", "Slime", "Spider",
    "Squid", "Stray", "Vex", "Villager", "VindicationIllager", "Witch", "WitherSkeleton", "Wolf", "ZombieHorse",
    "ZombieVillager", "Zombie",
];

/// `CaveSpider` or `caveSpider` as `cave_spider`.
fn in_snake_case(name: &str) -> String {
    let mut snake = String::new();
    for c in name.chars() {
        if c.is_ascii_uppercase() && !snake.is_empty() {
            snake.push('_');
        }
        snake.push(c.to_ascii_lowercase());
    }
    snake
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chain::apply_with;
    use crate::tests::snbt::{nbt, sorted};
    use crate::{Context, SavedData};

    /// `file` once these rules alone have run, `None` without the tables of the installed game.
    /// Every expected result is the official converter's.
    fn converted(kind: Kind, file: &str) -> Option<Nbt> {
        tables()?;
        let mut root = nbt(file);
        assert_eq!(apply_with(RULES, kind, &mut root, 1343, 1451, &Context::default(), true), Ok(true));
        Some(sorted(&root))
    }

    /// Keys no game wrote, two names that become one, and values that are not counts.
    #[test]
    fn odd_statistics() {
        let old = r#"{"stat.mineBlock.stone": 1, "stat.mineBlock.minecraft.stone": 2, "stat.mineBlock.minecraft:stone": 3,
            "stat.mineBlock.minecraft.skull": 4, "stat.mineBlock.": 5, "stat.mineBlock..stone": 6,
            "stat.craftItem.minecraft.dye": 7, "stat.craftItem.dye": 8, "stat.useItem.minecraft:spawn_egg": 9,
            "stat.useItem.minecraft.spawn_egg": 10, "stat.drop.mymod.a.b.c": 11, "stat.drop": 12,
            "stat.killEntity.Zombie": 13, "stat.killEntity.zombie": 14, "stat.killEntity.minecraft.Zombie": 15,
            "stat..x": 16, "stat.": 17, "stat": 18, "Stat.jump": 19, "stat.jump.": 20, "stat.jump": -2.9d,
            "stat.deaths": 1000000000000L, "stat.leaveGame": true, "x.stat.jump": 1, DataVersion: 1343,
            "stat.mineBlock.minecraft.lit_furnace": 21, "stat.mineBlock.minecraft.furnace": 22}"#;
        let new = r#"{stats: {
            "minecraft:custom": {"minecraft:drop": 12, "minecraft:jump": -2, "minecraft:deaths": -727379968},
            "minecraft:crafted": {"minecraft:ink_sac": 7, "minecraft:dye": 8}, "minecraft:dropped": {"mymod:a:b:c": 11},
            "minecraft:mined": {"minecraft:stone": 6, "minecraft:%%FILTER_ME%%": 4, "minecraft:": 5, "minecraft:furnace": 22},
            "minecraft:used": {"minecraft:spawn_egg": 9},
            "minecraft:killed": {"minecraft:zombie": 14, "minecraft:Zombie": 15}}}"#;
        if let Some(ours) = converted(Kind::Stats, old) {
            assert_eq!(ours, sorted(&nbt(new)));
        }
    }

    /// The criterion an objective ends with; one that is no text stays.
    #[test]
    fn odd_criteria() {
        let cases = [
            (r#""stat.mineBlock.minecraft.skull""#, r#""minecraft.mined:minecraft.%%FILTER_ME%%""#),
            (r#""stat.mineBlock.mymod.deep.ore""#, r#""minecraft.mined:mymod.deep:ore""#),
            (r#""stat.mineBlock..stone""#, r#""minecraft.mined:minecraft.stone""#),
            (r#""stat.killEntity.Giant""#, r#""minecraft.killed:minecraft.Giant""#),
            (r#""stat.killEntity.PigZombie""#, r#""minecraft.killed:minecraft.zombie_pigman""#),
            (r#""stat.useItem.minecraft.Bad""#, r#""minecraft.used:minecraft.Bad""#),
            (r#""stat.playOneMinute""#, r#""minecraft.custom:minecraft.play_one_minute""#),
            (r#""killedByTeam.red""#, r#""killedByTeam.red""#),
            (r#""killedByTeam.pink""#, r#""dummy""#),
            (r#""teamkill.""#, r#""dummy""#),
            (r#""Trigger""#, r#""dummy""#),
            (r#"["stat.jump"]"#, r#"["stat.jump"]"#),
        ];
        let file = |criteria: Vec<&str>| {
            let objectives = criteria.iter().map(|c| format!("{{CriteriaName: {c}}}")).collect::<Vec<_>>().join(", ");
            format!("{{data: {{Objectives: [{objectives}]}}}}")
        };
        let (old, new) = cases.into_iter().unzip();
        if let Some(ours) = converted(Kind::SavedData(SavedData::Scoreboard), &file(old)) {
            assert_eq!(ours, sorted(&nbt(&file(new))));
        }
    }
}
