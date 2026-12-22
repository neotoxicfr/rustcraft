//! Rules on `level.dat` and the world border: 4544, 4548, 4657, 4658, 4766, 4771.

use crate::SavedData;
use crate::ranges::*;

pub(crate) const RULES: &[Rule] = &[
    rule(4544, 0, Kind::Level, gather_world_border),
    rule(4548, 0, Kind::Level, gather_world_spawn),
    rule(4548, 0, Kind::Player, complete_respawn_point).nth(1),
    rule(4657, 0, Kind::SavedData(SavedData::WorldBorder), border_warning_in_ticks),
    rule(4658, 0, Kind::Level, convert_game_rules),
    rule(4766, 0, Kind::Level, day_time_to_clock),
    rule(4771, 0, Kind::LevelSummary, gather_difficulty),
    rule(4771, 0, Kind::Level, prepare_saved_data).nth(1).layouts(&[Kind::Level]).whole(),
];

/// Removes field `name` and gives what `read` makes of it, `default` when it is not there or not
/// a number.
fn take<T>(value: &mut Nbt, name: &str, read: fn(&Nbt) -> Option<T>, default: T) -> T {
    remove(value, name).as_ref().and_then(read).unwrap_or(default)
}

fn flag(set: bool) -> Nbt {
    Nbt::Byte(i8::from(set))
}

/// Removes field `name` and gives it as a flag, false by default.
fn take_flag(value: &mut Nbt, name: &str) -> Nbt {
    flag(take(value, name, as_f64, 0.0) != 0.0)
}

/// [`rename`], the value moved being changed by `fix`.
fn rename_and_fix(value: &mut Nbt, from: &str, to: &str, fix: impl FnOnce(&mut Nbt)) {
    if let Some(mut moved) = remove(value, from) {
        fix(&mut moved);
        set(value, to, moved);
    }
}

/// 4544: the `Border...` fields become one compound, always there. The warning time stays in
/// seconds: the rule that makes it ticks (4657) is on the border's file only.
fn gather_world_border(level: &mut Nbt, _: &Step<'_>) {
    let border = compound([
        ("center_x", Nbt::Double(take(level, "BorderCenterX", as_f64, 0.0))),
        ("center_z", Nbt::Double(take(level, "BorderCenterZ", as_f64, 0.0))),
        // 5.999997E7 as a float.
        ("size", Nbt::Double(take(level, "BorderSize", as_f64, 59_999_968.0))),
        ("lerp_time", Nbt::Long(take(level, "BorderSizeLerpTime", as_i64, 0))),
        ("lerp_target", Nbt::Double(take(level, "BorderSizeLerpTarget", as_f64, 0.0))),
        ("safe_zone", Nbt::Double(take(level, "BorderSafeZone", as_f64, 5.0))),
        ("damage_per_block", Nbt::Double(take(level, "BorderDamagePerBlock", as_f64, 0.2))),
        ("warning_blocks", Nbt::Int(take(level, "BorderWarningBlocks", as_i32, 5))),
        ("warning_time", Nbt::Int(take(level, "BorderWarningTime", as_i32, 15))),
    ]);
    set(level, "world_border", border);
}

/// 4548: the `Spawn...` fields become one compound, always there.
fn gather_world_spawn(level: &mut Nbt, _: &Step<'_>) {
    let pos = ["SpawnX", "SpawnY", "SpawnZ"].map(|name| take(level, name, as_i32, 0));
    let spawn = compound([
        ("dimension", text("minecraft:overworld")),
        ("pos", Nbt::IntArray(pos.to_vec())),
        ("yaw", Nbt::Float(take(level, "SpawnAngle", as_f32, 0.0))),
        ("pitch", Nbt::Float(0.0)),
    ]);
    set(level, "spawn", spawn);
}

/// 4548: a player's respawn point always says its dimension, and has two angles.
fn complete_respawn_point(player: &mut Nbt, _: &Step<'_>) {
    let Some(respawn) = field_mut(player, "respawn") else { return };
    let dimension = text(text_or(respawn, "dimension", "minecraft:overworld"));
    set(respawn, "dimension", dimension);
    let yaw = take(respawn, "angle", as_f32, 0.0);
    set(respawn, "yaw", Nbt::Float(yaw));
    set(respawn, "pitch", Nbt::Float(0.0));
}

/// 4657: the warning time of the border's file, in seconds, becomes ticks.
fn border_warning_in_ticks(file: &mut Nbt, _: &Step<'_>) {
    if let Some(time) = field_mut(file, "data").and_then(|data| field_mut(data, "warning_time")) {
        *time = Nbt::Int(as_i32(time).unwrap_or(15).wrapping_mul(20));
    }
}

// ---- Game rules ----

/// 4658: the game rules, all texts, take identifiers and typed values. A rule that is in no table
/// (a mod's) stays as it is.
fn convert_game_rules(level: &mut Nbt, _: &Step<'_>) {
    rename_and_fix(level, "GameRules", "game_rules", |rules| {
        let fire_spreads = is_true(text_or(rules, "doFireTick", "true"));
        let far_from_players = is_true(text_or(rules, "allowFireTicksAwayFromPlayer", "false"));
        // The new rule's default, within 128 blocks of a player, is not written.
        if !fire_spreads || far_from_players {
            let radius = if fire_spreads { -1 } else { 0 };
            set(rules, "minecraft:fire_spread_radius_around_player", Nbt::Int(radius));
        }
        for old in REMOVED_GAME_RULES {
            remove(rules, old);
        }
        for &(old, new, form) in GAME_RULES {
            rename_and_fix(rules, old, new, |value| *value = form.of(value));
        }
    });
}

/// What the text of a game rule becomes.
#[derive(Clone, Copy)]
enum Form {
    Flag,
    OppositeFlag,
    /// An int brought within these bounds; a value that is not one stays as it is.
    Int(i32, i32),
}

impl Form {
    fn of(self, value: &Nbt) -> Nbt {
        let text = value.as_str().unwrap_or("");
        match self {
            Form::Flag => flag(is_true(text)),
            Form::OppositeFlag => flag(!is_true(text)),
            Form::Int(min, max) => parse_int(text).map_or_else(|| value.clone(), |int| Nbt::Int(int.clamp(min, max))),
        }
    }
}

fn is_true(text: &str) -> bool {
    text.eq_ignore_ascii_case("true")
}

/// A text as the game reads an int: the decimal digits of every script are digits.
fn parse_int(text: &str) -> Option<i32> {
    let ascii = |c: char| {
        let digit = DIGIT_ZEROS.iter().map(|&zero| u32::from(c).wrapping_sub(zero)).find(|&digit| digit < 10);
        digit.and_then(|digit| char::from_digit(digit, 10)).unwrap_or(c)
    };
    text.chars().map(ascii).collect::<String>().parse().ok()
}

/// The digit zero of each script, which the nine others follow. To the game, a character of two
/// UTF-16 units is no digit: those are left out.
const DIGIT_ZEROS: [u32; 36] = [
    0x0660, 0x06F0, 0x07C0, 0x0966, 0x09E6, 0x0A66, 0x0AE6, 0x0B66, 0x0BE6, 0x0C66, 0x0CE6, 0x0D66, 0x0DE6, 0x0E50,
    0x0ED0, 0x0F20, 0x1040, 0x1090, 0x17E0, 0x1810, 0x1946, 0x19D0, 0x1A80, 0x1A90, 0x1B50, 0x1BB0, 0x1C40, 0x1C50,
    0xA620, 0xA8D0, 0xA900, 0xA9D0, 0xA9F0, 0xAA50, 0xABF0, 0xFF10,
];

/// The first three are gone, the two others are the radius fire spreads within.
const REMOVED_GAME_RULES: [&str; 5] = [
    "spawnChunkRadius",
    "entitiesWithPassengersCanUsePortals",
    "gameLoopFunction",
    "doFireTick",
    "allowFireTicksAwayFromPlayer",
];

const NOT_NEGATIVE: Form = Form::Int(0, i32::MAX);
const ANY_INT: Form = Form::Int(i32::MIN, i32::MAX);

/// Old names, new ones and forms. `commandBlocksEnabled` comes after `enableCommandBlocks`, over
/// which it wins.
const GAME_RULES: &[(&str, &str, Form)] = &[
    ("allowEnteringNetherUsingPortals", "minecraft:allow_entering_nether_using_portals", Form::Flag),
    ("announceAdvancements", "minecraft:show_advancement_messages", Form::Flag),
    ("blockExplosionDropDecay", "minecraft:block_explosion_drop_decay", Form::Flag),
    ("commandBlockOutput", "minecraft:command_block_output", Form::Flag),
    ("enableCommandBlocks", "minecraft:command_blocks_work", Form::Flag),
    ("commandBlocksEnabled", "minecraft:command_blocks_work", Form::Flag),
    ("commandModificationBlockLimit", "minecraft:max_block_modifications", Form::Int(1, i32::MAX)),
    ("disableElytraMovementCheck", "minecraft:elytra_movement_check", Form::OppositeFlag),
    ("disablePlayerMovementCheck", "minecraft:player_movement_check", Form::OppositeFlag),
    ("disableRaids", "minecraft:raids", Form::OppositeFlag),
    ("doDaylightCycle", "minecraft:advance_time", Form::Flag),
    ("doEntityDrops", "minecraft:entity_drops", Form::Flag),
    ("doImmediateRespawn", "minecraft:immediate_respawn", Form::Flag),
    ("doInsomnia", "minecraft:spawn_phantoms", Form::Flag),
    ("doLimitedCrafting", "minecraft:limited_crafting", Form::Flag),
    ("doMobLoot", "minecraft:mob_drops", Form::Flag),
    ("doMobSpawning", "minecraft:spawn_mobs", Form::Flag),
    ("doPatrolSpawning", "minecraft:spawn_patrols", Form::Flag),
    ("doTileDrops", "minecraft:block_drops", Form::Flag),
    ("doTraderSpawning", "minecraft:spawn_wandering_traders", Form::Flag),
    ("doVinesSpread", "minecraft:spread_vines", Form::Flag),
    ("doWardenSpawning", "minecraft:spawn_wardens", Form::Flag),
    ("doWeatherCycle", "minecraft:advance_weather", Form::Flag),
    ("drowningDamage", "minecraft:drowning_damage", Form::Flag),
    ("enderPearlsVanishOnDeath", "minecraft:ender_pearls_vanish_on_death", Form::Flag),
    ("fallDamage", "minecraft:fall_damage", Form::Flag),
    ("fireDamage", "minecraft:fire_damage", Form::Flag),
    ("forgiveDeadPlayers", "minecraft:forgive_dead_players", Form::Flag),
    ("freezeDamage", "minecraft:freeze_damage", Form::Flag),
    ("globalSoundEvents", "minecraft:global_sound_events", Form::Flag),
    ("keepInventory", "minecraft:keep_inventory", Form::Flag),
    ("lavaSourceConversion", "minecraft:lava_source_conversion", Form::Flag),
    ("locatorBar", "minecraft:locator_bar", Form::Flag),
    ("logAdminCommands", "minecraft:log_admin_commands", Form::Flag),
    ("maxCommandChainLength", "minecraft:max_command_sequence_length", NOT_NEGATIVE),
    ("maxCommandForkCount", "minecraft:max_command_forks", NOT_NEGATIVE),
    ("maxEntityCramming", "minecraft:max_entity_cramming", NOT_NEGATIVE),
    ("minecartMaxSpeed", "minecraft:max_minecart_speed", ANY_INT),
    ("mobExplosionDropDecay", "minecraft:mob_explosion_drop_decay", Form::Flag),
    ("mobGriefing", "minecraft:mob_griefing", Form::Flag),
    ("naturalRegeneration", "minecraft:natural_health_regeneration", Form::Flag),
    ("playersNetherPortalCreativeDelay", "minecraft:players_nether_portal_creative_delay", NOT_NEGATIVE),
    ("playersNetherPortalDefaultDelay", "minecraft:players_nether_portal_default_delay", NOT_NEGATIVE),
    ("playersSleepingPercentage", "minecraft:players_sleeping_percentage", NOT_NEGATIVE),
    ("projectilesCanBreakBlocks", "minecraft:projectiles_can_break_blocks", Form::Flag),
    ("pvp", "minecraft:pvp", Form::Flag),
    ("randomTickSpeed", "minecraft:random_tick_speed", NOT_NEGATIVE),
    ("reducedDebugInfo", "minecraft:reduced_debug_info", Form::Flag),
    ("sendCommandFeedback", "minecraft:send_command_feedback", Form::Flag),
    ("showDeathMessages", "minecraft:show_death_messages", Form::Flag),
    ("snowAccumulationHeight", "minecraft:max_snow_accumulation_height", Form::Int(0, 8)),
    ("spawnMonsters", "minecraft:spawn_monsters", Form::Flag),
    ("spawnRadius", "minecraft:respawn_radius", ANY_INT),
    ("spawnerBlocksEnabled", "minecraft:spawner_blocks_work", Form::Flag),
    ("spectatorsGenerateChunks", "minecraft:spectators_generate_chunks", Form::Flag),
    ("tntExplodes", "minecraft:tnt_explodes", Form::Flag),
    ("tntExplosionDropDecay", "minecraft:tnt_explosion_drop_decay", Form::Flag),
    ("universalAnger", "minecraft:universal_anger", Form::Flag),
    ("waterSourceConversion", "minecraft:water_source_conversion", Form::Flag),
];

// ---- Clock, difficulty and what leaves `level.dat` ----

/// 4766: the time of day becomes the overworld's clock; the game time when there is none.
fn day_time_to_clock(level: &mut Nbt, _: &Step<'_>) {
    let game_time = long_or(level, "Time", 0);
    let ticks = take(level, "DayTime", as_i64, game_time);
    let clock = compound([("total_ticks", Nbt::Long(ticks)), ("paused", flag(false))]);
    set(level, "world_clocks", compound([("minecraft:overworld", clock)]));
}

/// 4771: the difficulty, its lock and the hardcore mode become one compound, always there.
fn gather_difficulty(level: &mut Nbt, _: &Step<'_>) {
    let difficulty = match take(level, "Difficulty", as_i32, 2) {
        0 => "peaceful",
        1 => "easy",
        3 => "hard",
        _ => "normal",
    };
    let settings = compound([
        ("difficulty", text(difficulty)),
        ("hardcore", take_flag(level, "hardcore")),
        ("locked", take_flag(level, "DifficultyLocked")),
    ]);
    set(level, "difficulty_settings", settings);
}

/// 4771: what 4772 takes out of `level.dat` gets the layout of the files it goes to. The wandering
/// trader, the weather and the scheduled events are always there; the trader's identifier is lost.
fn prepare_saved_data(level: &mut Nbt, _: &Step<'_>) {
    rename_and_fix(level, "DragonFight", "dragon_fight", |fight| {
        rename(fight, "NeedsStateScanning", "needs_state_scanning");
        rename(fight, "DragonKilled", "dragon_killed");
        rename(fight, "PreviouslyKilled", "previously_killed");
        rename(fight, "Dragon", "dragon_uuid");
        rename(fight, "ExitPortalLocation", "exit_portal_location");
        rename(fight, "Gateways", "gateways");
        if bool_or(fight, "IsRespawning", false) {
            set(fight, "respawn_stage", text("start"));
            set(fight, "respawn_time", Nbt::Int(0));
        }
        remove(fight, "IsRespawning");
    });

    let trader = compound([
        ("spawn_delay", Nbt::Int(take(level, "WanderingTraderSpawnDelay", as_i32, 24000))),
        ("spawn_chance", Nbt::Int(take(level, "WanderingTraderSpawnChance", as_i32, 25))),
    ]);
    remove(level, "WanderingTraderId");
    set(level, "wandering_trader_migration_data", trader);

    let weather = compound([
        ("clear_weather_time", Nbt::Int(take(level, "clearWeatherTime", as_i32, 0))),
        ("rain_time", Nbt::Int(take(level, "rainTime", as_i32, 0))),
        ("thunder_time", Nbt::Int(take(level, "thunderTime", as_i32, 0))),
        ("raining", take_flag(level, "raining")),
        ("thundering", take_flag(level, "thundering")),
    ]);
    set(level, "weather_data", weather);

    let mut events = remove(level, "ScheduledEvents").unwrap_or_else(|| Nbt::List(Vec::new()));
    array_to_list(&mut events);
    let mut events = if let Nbt::List(events) = events { events } else { Vec::new() };
    for event in &mut events {
        rename(event, "Name", "id");
        rename(event, "TriggerTime", "trigger_time");
        rename_and_fix(event, "Callback", "callback", |callback| {
            rename(callback, "Type", "type");
            rename(callback, "Name", "id");
        });
    }
    set(level, "scheduled_events", compound([("events", Nbt::List(events))]));

    rename_and_fix(level, "WorldGenSettings", "world_gen_settings", |settings| {
        rename(settings, "generate_features", "generate_structures");
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::snbt::{nbt, sorted};
    use crate::{Context, FileKind, Outcome, convert};

    /// Values the reference cases leave out: the version of the file, the field to look at, and
    /// what the official converter makes of it.
    #[test]
    fn odd_values_convert_like_the_games() {
        const BORDER: FileKind = FileKind::SavedData(SavedData::WorldBorder);
        let cases = [
            (
                FileKind::Level,
                4657,
                r#"{GameRules: {spawnRadius: "４２", minecartMaxSpeed: "-1٣", randomTickSpeed: "𝟓",
                    maxEntityCramming: "+-5"}}"#,
                "game_rules",
                r#"{"minecraft:respawn_radius": 42, "minecraft:max_minecart_speed": -13,
                    "minecraft:random_tick_speed": "𝟓", "minecraft:max_entity_cramming": "+-5"}"#,
            ),
            (FileKind::Level, 4770, "{ScheduledEvents: [I; 3, 4]}", "scheduled_events", "{events: [3, 4]}"),
            (
                FileKind::Level,
                4770,
                r#"{ScheduledEvents: [{callback: {Name: "x"}, Name: "a"},
                    {callback: {Name: "x"}, Callback: {Type: "t", type: "u"}}]}"#,
                "scheduled_events",
                r#"{events: [{callback: {Name: "x"}, id: "a"}, {callback: {type: "t"}}]}"#,
            ),
            (
                FileKind::Level,
                4770,
                r#"{DragonFight: {IsRespawning: "1", respawn_stage: "end", gateways: [1], Gateways: []}}"#,
                "dragon_fight",
                r#"{respawn_stage: "end", gateways: []}"#,
            ),
            // Put aside when read, it is there again once the rules have run.
            (FileKind::Level, 4770, "{CustomBossEvents: 5}", "CustomBossEvents", "5"),
            (BORDER, 4656, "{data: {warning_time: -2.5d}}", "data", "{warning_time: -40}"),
            (BORDER, 4656, r#"{data: "x", warning_time: 3}"#, "warning_time", "3"),
        ];
        for (kind, from, old, field, new) in cases {
            let mut data = nbt(old);
            assert_eq!(convert(kind, &mut data, from, from + 1, &Context::default()), Outcome::Upgraded(from), "{old}");
            assert_eq!(data.get(field).map(sorted), Some(sorted(&nbt(new))), "{old}");
        }
    }
}
