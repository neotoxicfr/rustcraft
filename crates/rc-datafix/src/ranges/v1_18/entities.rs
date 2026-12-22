//! Rules on entities, items and the rest, among 3084 to 3448.

use crate::ranges::*;

pub(crate) const RULES: &[Rule] = &[
    rule(3084, 0, Kind::GameEventName, |name, _| rename_id(name, GAME_EVENTS)),
    fallible_rule(3086, 0, Kind::Entity, |cat, _| {
        name_variant(cat, "minecraft:cat", "CatType", CATS, Some("minecraft:tabby"))
    }),
    fallible_rule(3086, 0, Kind::Advancements, |file, _| rename_cat_criteria(file, CAT_TEXTURES)).nth(1),
    fallible_rule(3087, 0, Kind::Entity, |frog, _| name_variant(frog, "minecraft:frog", "Variant", FROGS, None)),
    rule(3090, 0, Kind::Entity, rename_painting_fields),
    rule(3093, 0, Kind::Entity, give_goats_their_horns),
    rule(3094, 0, Kind::ItemStack, name_goat_horn_instrument),
    fallible_rule(3097, 0, Kind::ItemStack, drop_filtered_book_texts),
    // The second one, on signs, is in `super::signs`.
    rule(3097, 0, Kind::Entity, rename_british_cats).nth(2),
    fallible_rule(3097, 0, Kind::Advancements, |file, _| rename_cat_criteria(file, BRITISH_CAT)).nth(3),
    rule(3097, 0, Kind::PoiChunk, drop_places_of_the_jobless).nth(4),
    rule(3209, 0, Kind::ItemStack, spawn_egg_of_its_entity),
    rule(3322, 0, Kind::Entity, count_active_ticks),
    rule(3322, 0, Kind::Player, count_active_ticks),
    rule(3322, 0, Kind::ItemStack, count_active_ticks_of_potions),
    rule(3438, 0, Kind::BlockEntity, |block, _| rename_id_in(block, "id", SUSPICIOUS_SAND))
        .layouts(&[Kind::BlockEntity]),
    rule(3438, 0, Kind::BlockEntity, rename_brushable_block_fields).nth(1),
    rule(3438, 0, Kind::ItemName, |name, _| rename_id(name, FIRST_POTTERY_SHARDS)).nth(2),
    rule(3440, 0, Kind::MultiNoiseParameterList, |name, _| rename_id(name, EXPERIMENTAL_OVERWORLD)),
    rule(3440, 0, Kind::LevelSummary, end_the_1_20_experiment).nth(1),
    rule(3447, 0, Kind::ItemName, shard_to_sherd),
    rule(3448, 0, Kind::BlockEntity, pot_shards_to_sherds).layouts(&[Kind::BlockEntity]),
];

/// 3084: events named after one mob or one block take the name of what happens.
const GAME_EVENTS: Renames = &[
    ("minecraft:block_press", "minecraft:block_activate"),
    ("minecraft:block_switch", "minecraft:block_activate"),
    ("minecraft:block_unpress", "minecraft:block_deactivate"),
    ("minecraft:block_unswitch", "minecraft:block_deactivate"),
    ("minecraft:drinking_finish", "minecraft:drink"),
    ("minecraft:elytra_free_fall", "minecraft:elytra_glide"),
    ("minecraft:entity_damaged", "minecraft:entity_damage"),
    ("minecraft:entity_dying", "minecraft:entity_die"),
    ("minecraft:entity_killed", "minecraft:entity_die"),
    ("minecraft:mob_interact", "minecraft:entity_interact"),
    ("minecraft:ravager_roar", "minecraft:entity_roar"),
    ("minecraft:ring_bell", "minecraft:block_change"),
    ("minecraft:shulker_close", "minecraft:container_close"),
    ("minecraft:shulker_open", "minecraft:container_open"),
    ("minecraft:wolf_shaking", "minecraft:entity_shake"),
];

// ---- Animals and paintings ----

/// Cat variants, by the number they had.
const CATS: &[&str] = &[
    "minecraft:tabby",
    "minecraft:black",
    "minecraft:red",
    "minecraft:siamese",
    "minecraft:british",
    "minecraft:calico",
    "minecraft:persian",
    "minecraft:ragdoll",
    "minecraft:white",
    "minecraft:jellie",
    "minecraft:all_black",
];

/// Frog variants, by the number they had.
const FROGS: &[&str] = &["minecraft:temperate", "minecraft:warm", "minecraft:cold"];

/// 3086 and 3087: the number of a variant, in `field`, gives the name in `variant`; what is no
/// number is copied. The old field stays. A number without a name gets `default`, or stops the
/// conversion.
fn name_variant(entity: &mut Nbt, id: &str, field: &str, names: &[&str], default: Option<&str>) -> Fixed {
    if text_or(entity, "id", "") != id {
        return Ok(());
    }
    let Some(old) = entity.get(field) else { return Ok(()) };
    let variant = match as_i32(old) {
        Some(number) => {
            let name = usize::try_from(number).ok().and_then(|number| names.get(number)).copied();
            text(name.or(default).ok_or("an unknown variant number")?)
        }
        None => old.clone(),
    };
    set(entity, "variant", variant);
    Ok(())
}

/// 3097: exactly this name, not the one without its namespace.
fn rename_british_cats(entity: &mut Nbt, _: &Step<'_>) {
    if text_or(entity, "id", "") == "minecraft:cat" && text_or(entity, "variant", "") == "minecraft:british" {
        set(entity, "variant", text("minecraft:british_shorthair"));
    }
}

/// 3086: the criteria for taming every cat were named after their textures.
const CAT_TEXTURES: Renames = &[
    ("textures/entity/cat/tabby.png", "minecraft:tabby"),
    ("textures/entity/cat/black.png", "minecraft:black"),
    ("textures/entity/cat/red.png", "minecraft:red"),
    ("textures/entity/cat/siamese.png", "minecraft:siamese"),
    ("textures/entity/cat/british_shorthair.png", "minecraft:british"),
    ("textures/entity/cat/calico.png", "minecraft:calico"),
    ("textures/entity/cat/persian.png", "minecraft:persian"),
    ("textures/entity/cat/ragdoll.png", "minecraft:ragdoll"),
    ("textures/entity/cat/white.png", "minecraft:white"),
    ("textures/entity/cat/jellie.png", "minecraft:jellie"),
    ("textures/entity/cat/all_black.png", "minecraft:all_black"),
];

/// 3097: the same criteria follow the name of the variant.
const BRITISH_CAT: Renames = &[("minecraft:british", "minecraft:british_shorthair")];

/// 3086 and 3097: the criteria of the advancement for taming every cat.
fn rename_cat_criteria(advancements: &mut Nbt, table: Renames) -> Fixed {
    let catalogue = field_mut(advancements, "minecraft:husbandry/complete_catalogue");
    match catalogue.and_then(|advancement| field_mut(advancement, "criteria")) {
        Some(criteria) => rename_keys(criteria, table),
        None => Ok(()),
    }
}

/// 3090: the picture of a painting is its `variant`, and its side is in lower case.
fn rename_painting_fields(entity: &mut Nbt, _: &Step<'_>) {
    if text_or(entity, "id", "") == "minecraft:painting" {
        rename(entity, "Motive", "variant");
        rename(entity, "Facing", "facing");
    }
}

/// 3093: every goat has both horns, whatever its data said.
fn give_goats_their_horns(entity: &mut Nbt, _: &Step<'_>) {
    if text_or(entity, "id", "") == "minecraft:goat" {
        set(entity, "HasLeftHorn", Nbt::Byte(1));
        set(entity, "HasRightHorn", Nbt::Byte(1));
    }
}

// ---- Items ----

/// Goat horn sounds, by the number they had.
const INSTRUMENTS: [&str; 8] = [
    "minecraft:ponder_goat_horn",
    "minecraft:sing_goat_horn",
    "minecraft:seek_goat_horn",
    "minecraft:feel_goat_horn",
    "minecraft:admire_goat_horn",
    "minecraft:call_goat_horn",
    "minecraft:yearn_goat_horn",
    "minecraft:dream_goat_horn",
];

/// 3094: the sound of a goat horn takes a name, the first one when its number has none. A horn
/// without a `tag` stays without a sound.
fn name_goat_horn_instrument(stack: &mut Nbt, _: &Step<'_>) {
    if text_or(stack, "id", "") != "minecraft:goat_horn" {
        return;
    }
    let Some(tag) = field_mut(stack, "tag") else { return };
    let sound = usize::try_from(int_or(tag, "SoundVariant", 0)).unwrap_or(0);
    remove(tag, "SoundVariant");
    set(tag, "instrument", text(INSTRUMENTS.get(sound).copied().unwrap_or(INSTRUMENTS[0])));
}

/// 3097: books lose their filtered texts, to be filtered again. The `tag` of every book that can
/// be written in or signed is read again.
fn drop_filtered_book_texts(stack: &mut Nbt, step: &Step<'_>) -> Fixed {
    if !matches!(text_or(stack, "id", ""), "minecraft:writable_book" | "minecraft:written_book") {
        return Ok(());
    }
    step.write_out(Kind::ItemStack, stack, &["tag"])?;
    if let Some(tag) = field_mut(stack, "tag") {
        remove(tag, "filtered_title");
        remove(tag, "filtered_pages");
    }
    step.read_again(Kind::ItemStack, stack, &["tag"])
}

/// Entities, without their namespace, whose pig egg becomes their own. The others keep it: the
/// game's list was already old. (It also has the pig, and three names that no entity has any more
/// at this version.)
#[rustfmt::skip]
const HATCHED_FROM_PIG_EGGS: &[&str] = &[
    "bat", "blaze", "cave_spider", "chicken", "cow", "creeper", "donkey", "elder_guardian",
    "ender_dragon", "enderman", "endermite", "ghast", "guardian", "horse", "husk", "iron_golem",
    "llama", "magma_cube", "mooshroom", "mule", "ocelot", "parrot", "polar_bear", "pufferfish",
    "rabbit", "sheep", "shulker", "silverfish", "skeleton", "skeleton_horse", "slime", "snow_golem",
    "spider", "squid", "stray", "turtle", "vex", "villager", "witch", "wither", "wither_skeleton",
    "wolf", "zombie", "zombie_horse", "zombie_villager",
];

/// 3209: a pig egg that spawns another entity becomes that entity's egg.
fn spawn_egg_of_its_entity(stack: &mut Nbt, _: &Step<'_>) {
    if text_or(stack, "id", "") != "minecraft:pig_spawn_egg" {
        return;
    }
    let entity = stack.get("tag").and_then(|tag| tag.get("EntityTag"));
    let entity = entity.and_then(|entity| text_or(entity, "id", "").strip_prefix("minecraft:"));
    if let Some(entity) = entity.filter(|entity| HATCHED_FROM_PIG_EGGS.contains(entity)) {
        let egg = format!("minecraft:{entity}_spawn_egg");
        set(stack, "id", text(egg));
    }
}

/// 3438: the first four pottery shards are named like the ones that follow.
const FIRST_POTTERY_SHARDS: Renames = &[
    ("minecraft:pottery_shard_archer", "minecraft:archer_pottery_shard"),
    ("minecraft:pottery_shard_prize", "minecraft:prize_pottery_shard"),
    ("minecraft:pottery_shard_arms_up", "minecraft:arms_up_pottery_shard"),
    ("minecraft:pottery_shard_skull", "minecraft:skull_pottery_shard"),
];

#[rustfmt::skip]
const POTTERY: &[&str] = &[
    "angler", "archer", "arms_up", "blade", "brewer", "burn", "danger", "explorer", "friend",
    "heart", "heartbreak", "howl", "miner", "mourner", "plenty", "prize", "sheaf", "shelter",
    "skull", "snort",
];

/// 3447: a pottery shard is now a pottery sherd.
fn shard_to_sherd(name: &mut Nbt, _: &Step<'_>) {
    let sherd = name.as_str().map(namespaced_id).and_then(|id| {
        let picture = id.strip_prefix("minecraft:")?.strip_suffix("_pottery_shard")?;
        POTTERY.contains(&picture).then(|| format!("minecraft:{picture}_pottery_sherd"))
    });
    if let Some(sherd) = sherd {
        *name = text(sherd);
    }
}

// ---- Effects ----

/// 3322: the effects of an entity or of a player.
fn count_active_ticks(holder: &mut Nbt, _: &Step<'_>) {
    for field in ["Effects", "ActiveEffects", "CustomPotionEffects"] {
        if let Some(effects) = field_mut(holder, field) {
            count_active_ticks_of(effects);
        }
    }
}

/// 3322: the effects of potions and tipped arrows.
fn count_active_ticks_of_potions(stack: &mut Nbt, _: &Step<'_>) {
    let holds_effects = matches!(
        text_or(stack, "id", ""),
        "minecraft:potion" | "minecraft:splash_potion" | "minecraft:lingering_potion" | "minecraft:tipped_arrow"
    );
    if holds_effects
        && let Some(effects) = field_mut(stack, "tag").and_then(|tag| field_mut(tag, "CustomPotionEffects"))
    {
        count_active_ticks_of(effects);
    }
}

/// An effect that fades in and out says for how many ticks it has been active, no longer when it
/// changed. What is no list becomes an empty one; an effect hidden behind another stays as it is.
fn count_active_ticks_of(effects: &mut Nbt) {
    array_to_list(effects);
    let Nbt::List(effects) = effects else {
        *effects = Nbt::List(Vec::new());
        return;
    };
    for effect in effects {
        let duration = int_or(effect, "Duration", -1);
        if let Some(factor) = field_mut(effect, "FactorCalculationData") {
            let changed_at = int_or(factor, "effect_changed_timestamp", -1);
            remove(factor, "effect_changed_timestamp");
            set(factor, "ticks_active", Nbt::Int(changed_at.wrapping_sub(duration)));
        }
    }
}

// ---- Block entities ----

/// 3438: one name for every block a brush finds things in.
const SUSPICIOUS_SAND: Renames = &[("minecraft:suspicious_sand", "minecraft:brushable_block")];

/// 3438: their fields take the names other containers use.
fn rename_brushable_block_fields(block_entity: &mut Nbt, _: &Step<'_>) {
    if text_or(block_entity, "id", "") == "minecraft:brushable_block" {
        rename(block_entity, "loot_table", "LootTable");
        rename(block_entity, "loot_table_seed", "LootTableSeed");
    }
}

/// 3448: the pieces of a decorated pot take the new name of the items. A pot is not read again: a
/// list it already had under that name is either replaced or left alone.
fn pot_shards_to_sherds(block_entity: &mut Nbt, _: &Step<'_>) {
    if text_or(block_entity, "id", "") == "minecraft:decorated_pot" {
        set_aside(block_entity, "sherds");
        rename(block_entity, "shards", "sherds");
    }
}

// ---- Points of interest, level ----

/// 3097: villagers without a job no longer have a place. A record without a type goes too.
fn drop_places_of_the_jobless(poi: &mut Nbt, _: &Step<'_>) {
    let Some(Nbt::Compound(sections)) = field_mut(poi, "Sections") else { return };
    for (_, section) in sections {
        let Some(records) = field_mut(section, "Records") else { continue };
        array_to_list(records);
        if let Nbt::List(records) = records {
            records.retain(|record| {
                let place = record.get("type").and_then(Nbt::as_str);
                place.is_some_and(|place| !matches!(place, "minecraft:unemployed" | "minecraft:nitwit"))
            });
        }
    }
}

/// 3440: the biomes of the experiment of 1.20 are the ones of every world.
const EXPERIMENTAL_OVERWORLD: Renames = &[("minecraft:overworld_update_1_20", "minecraft:overworld")];

/// 3440: the experiment of 1.20 is over: it goes from the features a world has turned on to the
/// ones it had once.
fn end_the_1_20_experiment(level: &mut Nbt, _: &Step<'_>) {
    const EXPERIMENT: &str = "minecraft:update_1_20";
    let mut taken = 0;
    if let Some(enabled) = field_mut(level, "enabled_features") {
        array_to_list(enabled);
        if let Nbt::List(enabled) = enabled {
            let before = enabled.len();
            enabled.retain(|feature| feature.as_str() != Some(EXPERIMENT));
            taken = before - enabled.len();
        }
    }
    let mut removed = level.get("removed_features").cloned().unwrap_or(Nbt::List(Vec::new()));
    array_to_list(&mut removed);
    let mut removed = if let Nbt::List(removed) = removed { removed } else { Vec::new() };
    removed.resize(removed.len() + taken, text(EXPERIMENT));
    if !removed.is_empty() {
        set(level, "removed_features", Nbt::List(removed));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Context;
    use crate::chain::{apply, apply_with};
    use crate::tests::snbt::{nbt, sorted};

    /// The reference cases say that the game fails; the rule that stops it is the one that stops us.
    #[test]
    fn each_failure_comes_from_its_rule() {
        let stopped_at = |kind: Kind, from: i32, file: &str| {
            apply(kind, &mut nbt(file), from, 3097, &Context::default()).map_err(|failure| failure.version)
        };
        let catalogue = |from: i32, criteria: &str| {
            let file = format!(r#"{{"minecraft:husbandry/complete_catalogue": {{criteria: {criteria}}}}}"#);
            stopped_at(Kind::Advancements, from, &file)
        };
        let both_reds = r#"{"textures/entity/cat/red.png": "a", "minecraft:red": "b"}"#;
        assert_eq!(catalogue(3085, both_reds), Err(3086));
        assert_eq!(catalogue(3086, both_reds), Ok(true));
        let both_british = r#"{"minecraft:british": "a", "minecraft:british_shorthair": "b"}"#;
        assert_eq!(catalogue(3096, both_british), Err(3097));
        let frog = r#"{Entities: [{id: "minecraft:frog", Variant: 3}]}"#;
        assert_eq!(stopped_at(Kind::EntityChunk, 3086, frog), Err(3087));
        assert_eq!(stopped_at(Kind::EntityChunk, 3087, frog), Ok(true));
    }

    /// Given by the game's converter: later rules do not see a list of `sherds` that was there
    /// before the pots had one.
    #[test]
    fn sherds_older_than_their_name_are_left_alone() {
        let scute = rule(3800, 0, Kind::ItemName, |name, _| {
            rename_id(name, &[("minecraft:scute", "minecraft:turtle_scute")]);
        });
        let chain: Vec<Rule> = RULES.iter().copied().chain([scute]).collect();
        let mut chunk = nbt(r#"{block_entities: [
            {id: "minecraft:decorated_pot", sherds: ["minecraft:scute"]},
            {id: "minecraft:decorated_pot", shards: ["minecraft:scute"], sherds: ["minecraft:brick"]},
            {id: "minecraft:decorated_pot", shards: 5, sherds: ["minecraft:scute"]}]}"#);
        let done = apply_with(&chain, Kind::Chunk, &mut chunk, 3447, 3800, &Context::default(), true);
        assert_eq!(done, Ok(true));
        let expected = nbt(r#"{block_entities: [
            {id: "minecraft:decorated_pot", sherds: ["minecraft:scute"]},
            {id: "minecraft:decorated_pot", shards: ["minecraft:scute"], sherds: ["minecraft:turtle_scute"]},
            {id: "minecraft:decorated_pot", shards: 5, sherds: ["minecraft:scute"]}]}"#);
        assert_eq!(sorted(&chunk), sorted(&expected));
    }
}
