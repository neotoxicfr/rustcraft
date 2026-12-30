//! Rules on items and what they are made from, among 1451.3 to 1451.6: numbered variants become
//! items of their own, one spawn egg per mob, the layers of flat worlds and the records of
//! jukeboxes named, dyes numbered the other way round.

use crate::ranges::*;
use crate::tables::{Tables, tables};

pub(crate) const RULES: &[Rule] = &[
    rule(1451, 3, Kind::ItemStack, map_number_into_tag).nth(1),
    rule(1451, 4, Kind::BlockName, name_block).layouts(&[Kind::BlockName]),
    rule(1451, 4, Kind::ItemStack, name_variant).nth(1),
    // Flower pots and note blocks stay in the map until the last of these three: tags are read
    // again with the map before the step.
    fallible_rule(1451, 5, Kind::ItemStack, remove_plain_block_from_tag),
    rule(1451, 5, Kind::Entity, remove_plain_block_from_falling_block).same_pass(),
    rule(1451, 5, Kind::Structure, remove_plain_blocks_from_structure).layouts(&[Kind::BlockEntity]),
    rule(1451, 5, Kind::ItemStack, name_spawn_egg).nth(1),
    rule(1451, 5, Kind::Entity, reverse_collar_colour).nth(2),
    rule(1451, 5, Kind::BlockEntity, reverse_banner_colours).nth(3),
    fallible_rule(1451, 5, Kind::Level, name_flat_layers).nth(4),
    rule(1451, 6, Kind::BlockEntity, record_into_item).nth(1),
];

// ---- Numbers to names ----

/// 1451.3: a filled map keeps its number in its tag. `Damage` goes with the next step.
fn map_number_into_tag(stack: &mut Nbt, _: &Step<'_>) {
    if text_or(stack, "id", "") != "minecraft:filled_map" {
        return;
    }
    let number = int_or(stack, "Damage", 0);
    if let Some(tag) = child_mut(stack, "tag") {
        set(tag, "map", Nbt::Int(number));
    }
}

/// 1451.4: a block number or an old block name becomes the new name of the block. The number is the
/// one of a state (block * 16 + data), whatever the writer meant: 1 is air.
fn name_block(name: &mut Nbt, _: &Step<'_>) {
    let Some(tables) = tables() else { return };
    let entry = match &*name {
        Nbt::String(old) => tables.entry_of_old_name(old),
        number => as_i32(number).map(|number| tables.entry(number)),
    };
    if let Some(entry) = entry {
        *name = text(tables.name(entry));
    }
}

/// 1451.4: the variant of an item, its damage value, goes into its name, and the wear of a tool
/// into its tag. The damage value of any other item is lost.
fn name_variant(stack: &mut Nbt, _: &Step<'_>) {
    let Some(tables) = tables() else { return };
    let Some(old) = stack.get("id").and_then(Nbt::as_str) else { return };
    let damage = int_or(stack, "Damage", 0);
    let (new, wears) = (tables.item(old, damage), wears_out(old));
    if let Some(new) = new {
        set(stack, "id", text(new));
    }
    if wears && let Some(tag) = child_mut(stack, "tag") {
        set(tag, "Damage", Nbt::Int(damage));
    }
    remove(stack, "Damage");
}

/// The 52 items whose damage value is their wear.
fn wears_out(item: &str) -> bool {
    let Some(item) = item.strip_prefix("minecraft:") else { return false };
    match item.split_once('_') {
        Some((
            "chainmail" | "diamond" | "golden" | "iron" | "leather",
            "helmet" | "chestplate" | "leggings" | "boots",
        )) => true,
        Some(("diamond" | "golden" | "iron" | "stone" | "wooden", "axe" | "hoe" | "pickaxe" | "shovel" | "sword")) => {
            true
        }
        _ => matches!(
            item,
            "bow" | "carrot_on_a_stick" | "elytra" | "fishing_rod" | "flint_and_steel" | "shears" | "shield"
        ),
    }
}

/// 1451.6: the record a jukebox holds as an item number becomes an item, over the one it may
/// already hold. Any item with variants passes for a record; the number of another item stays.
fn record_into_item(jukebox: &mut Nbt, _: &Step<'_>) {
    if text_or(jukebox, "id", "") != "minecraft:jukebox" {
        return;
    }
    let Some(tables) = tables() else { return };
    let number = int_or(jukebox, "Record", 0);
    if number > 0
        && let Some(record) = tables.item(tables.item_of_number(number), 0)
    {
        remove(jukebox, "Record");
        set(jukebox, "RecordItem", compound([("id", text(record)), ("Count", Nbt::Byte(1))]));
    }
}

// ---- Flower pots and note blocks, which are no longer block entities ----

fn is_plain_block(block_entity: &Nbt) -> bool {
    matches!(text_or(block_entity, "id", ""), "minecraft:noteblock" | "minecraft:flower_pot")
}

/// Removes the field `name` of `holder` when it is one of them.
fn remove_plain_block(holder: &mut Nbt, name: &str) {
    if holder.get(name).is_some_and(is_plain_block) {
        remove(holder, name);
    }
}

/// 1451.5: the one a stack holds goes; `tag` stays, even empty. It is then read again: what did
/// not read until now may do, and is converted by the next rules only (a trapped chest, unknown
/// before 1451).
fn remove_plain_block_from_tag(stack: &mut Nbt, step: &Step<'_>) -> Fixed {
    if !stack.get("tag").and_then(|tag| tag.get("BlockEntityTag")).is_some_and(is_plain_block) {
        return Ok(());
    }
    step.write_out(Kind::ItemStack, stack, &["tag"])?;
    if let Some(tag) = field_mut(stack, "tag") {
        remove(tag, "BlockEntityTag");
    }
    step.read_again(Kind::ItemStack, stack, &["tag"])
}

/// 1451.5: the one a falling block carries goes. The game reads the falling block and the blocks of
/// a structure again as well, but only the fields beside: nothing shows, so this does not.
fn remove_plain_block_from_falling_block(entity: &mut Nbt, _: &Step<'_>) {
    if text_or(entity, "id", "") == "minecraft:falling_block" {
        remove_plain_block(entity, "TileEntityData");
    }
}

/// 1451.5: those of a structure's blocks go, the blocks stay. Those left in a chunk (without their
/// block, or 1451.1 would have taken them) stay too, and 1466 fails on them.
fn remove_plain_blocks_from_structure(structure: &mut Nbt, _: &Step<'_>) {
    for block in list_mut(structure, "blocks").into_iter().flatten() {
        remove_plain_block(block, "nbt");
    }
}

// ---- Spawn eggs ----

/// The mobs that have a spawn egg of their own; some have another name at this step, and no
/// entity of this age is called that.
#[rustfmt::skip]
const MOBS_WITH_AN_EGG: &[&str] = &[
    "bat", "blaze", "cave_spider", "chicken", "cow", "creeper", "donkey", "elder_guardian", "ender_dragon",
    "enderman", "endermite", "evocation_illager", "ghast", "guardian", "horse", "husk", "iron_golem", "llama",
    "magma_cube", "mooshroom", "mule", "ocelot", "parrot", "pig", "polar_bear", "pufferfish", "rabbit", "sheep",
    "shulker", "silverfish", "skeleton", "skeleton_horse", "slime", "snow_golem", "spider", "squid", "stray",
    "turtle", "vex", "villager", "vindication_illager", "witch", "wither", "wither_skeleton", "wolf", "zombie",
    "zombie_horse", "zombie_pigman", "zombie_villager",
];

/// 1451.5: the egg takes the name of the mob it holds, the pig's when that mob has none. Without
/// an entity that reads, the game takes the first of its table: the wither.
fn name_spawn_egg(stack: &mut Nbt, _: &Step<'_>) {
    if text_or(stack, "id", "") != "minecraft:spawn_egg" {
        return;
    }
    let entity = stack.get("tag").and_then(|tag| tag.get("EntityTag"));
    let mob = entity.map_or("minecraft:wither", |entity| text_or(entity, "id", "minecraft:wither"));
    let own = mob.strip_prefix("minecraft:").filter(|mob| MOBS_WITH_AN_EGG.contains(mob));
    let egg = format!("minecraft:{}_spawn_egg", own.unwrap_or("pig"));
    set(stack, "id", text(egg));
}

// ---- Dye colours, numbered the other way round ----

/// The new number of a colour, 0 when it is not a number. Any number passes, as in the game.
fn reversed(colour: &Nbt) -> i32 {
    15i32.wrapping_sub(as_i32(colour).unwrap_or(0))
}

/// 1451.5: the collar of a wolf.
fn reverse_collar_colour(entity: &mut Nbt, _: &Step<'_>) {
    if text_or(entity, "id", "") == "minecraft:wolf"
        && let Some(colour) = field_mut(entity, "CollarColor")
    {
        *colour = Nbt::Byte(reversed(colour) as i8);
    }
}

/// 1451.5: the base and the patterns of a banner.
fn reverse_banner_colours(banner: &mut Nbt, _: &Step<'_>) {
    if text_or(banner, "id", "") != "minecraft:banner" {
        return;
    }
    if let Some(base) = field_mut(banner, "Base") {
        *base = Nbt::Int(reversed(base));
    }
    if let Some(patterns) = field_mut(banner, "Patterns") {
        array_to_list(patterns);
    }
    for pattern in list_mut(banner, "Patterns").into_iter().flatten() {
        if let Some(colour) = field_mut(pattern, "Color") {
            *colour = Nbt::Int(reversed(colour));
        }
    }
}

// ---- Flat worlds ----

/// The options of a flat world that has none, or whose version is unknown.
const DEFAULT_OPTIONS: &str = "minecraft:bedrock,2*minecraft:dirt,minecraft:grass_block;1;village";

/// 1451.5: the layers of a flat world name their blocks.
fn name_flat_layers(level: &mut Nbt, _: &Step<'_>) -> Fixed {
    let Some(tables) = tables() else { return Ok(()) };
    if text_or(level, "generatorName", "").eq_ignore_ascii_case("flat")
        && let Some(Nbt::String(options)) = field_mut(level, "generatorOptions")
    {
        *options = flat_options(options, tables)?;
    }
    Ok(())
}

/// The options `version;layers;biome;structures`, of version 0 when there are only layers. The
/// version is not written again.
fn flat_options(options: &str, tables: &Tables) -> Result<String, &'static str> {
    if options.is_empty() {
        return Ok(DEFAULT_OPTIONS.to_owned());
    }
    let mut parts = options.splitn(5, ';');
    let first = parts.next().unwrap_or_default();
    let (version, layers) = match parts.next() {
        Some(layers) => (whole_number(first), layers),
        None => (0, first),
    };
    if !(0..=3).contains(&version) {
        return Ok(DEFAULT_OPTIONS.to_owned());
    }
    let layers = layers.split(',').map(|layer| flat_layer(layer, version == 3, tables));
    let mut named = layers.collect::<Result<Vec<_>, _>>()?.join(",");
    for part in parts {
        named.push(';');
        named.push_str(part);
    }
    Ok(named)
}

/// A layer: `[height*][minecraft:]name[:data]` when blocks are already `named` (version 3),
/// `[height x]number[:data]` before.
fn flat_layer(layer: &str, named: bool, tables: &Tables) -> Result<String, &'static str> {
    let (height, block) = match layer.split_once(if named { '*' } else { 'x' }) {
        Some((height, block)) => (whole_number(height), block),
        None => (1, layer),
    };
    let mut pieces = block.splitn(3, ':');
    let mut block = pieces.next().unwrap_or_default();
    if block == "minecraft" {
        block = pieces.next().ok_or("a flat world layer without its block")?;
    }
    let number = if named { tables.block_number(&format!("minecraft:{block}")) } else { whole_number(block) };
    let data = pieces.next().map_or(0, whole_number);
    let name = tables.name(tables.entry((number << 4) | data));
    Ok(if height == 1 { name.to_owned() } else { format!("{height}*{name}") })
}

/// 0 for a text that is not a whole number.
fn whole_number(text: &str) -> i32 {
    text.parse().unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chain::apply_with;
    use crate::tests::snbt::{nbt, sorted};
    use crate::{Context, Failure};

    /// `file` once these rules alone have run, `None` when the game leaves it as it is. Every
    /// expected result is the official converter's, less what other rules do.
    fn converted(kind: Kind, file: &str) -> Result<Option<Nbt>, Failure> {
        let mut root = nbt(file);
        let done = apply_with(RULES, kind, &mut root, 1343, 1451, &Context::default(), true)?;
        Ok(done.then(|| sorted(&root)))
    }

    /// A stack that holds `inner` where the game does not read it (no trapped chest before 1451)
    /// until the flower pot goes from the stack around.
    fn hidden(inner: &str, flower_pot: &str) -> String {
        format!(
            r#"{{Inventory: [{{id: "minecraft:stone", Count: 1b, tag: {{{flower_pot} Items: [{{id: "minecraft:stone",
            Count: 1b, tag: {{BlockEntityTag: {{id: "minecraft:trapped_chest", Items: [{inner}]}}}}}}]}}}}]}}"#
        )
    }

    const FLOWER_POT: &str = r#"BlockEntityTag: {id: "minecraft:flower_pot"},"#;

    /// What a tag read again uncovers is for the next rules only.
    #[test]
    fn a_tag_without_its_flower_pot_is_read_again() {
        let stack = |id: &str, tag: &str| format!(r#"{{id: "minecraft:{id}", Count: 1b, tag: {{{tag}}}}}"#);
        let old = [
            stack("spawn_egg", r#"EntityTag: {id: "minecraft:creeper"}"#),
            stack("stone", r#"EntityTag: {id: "minecraft:wolf", CollarColor: 14b}"#),
            stack("stone", r#"BlockEntityTag: {id: "minecraft:banner", Base: 1, Patterns: [{Color: 0}]}"#),
            stack("stone", r#"CanDestroy: ["minecraft:log"]"#),
        ];
        let new = [
            stack("creeper_spawn_egg", r#"EntityTag: {id: "minecraft:creeper"}"#),
            stack("stone", r#"EntityTag: {id: "minecraft:wolf", CollarColor: 1b}"#),
            stack("stone", r#"BlockEntityTag: {id: "minecraft:banner", Base: 14, Patterns: [{Color: 15}]}"#),
            stack("stone", r#"CanDestroy: ["minecraft:log"]"#),
        ];
        let expected = sorted(&nbt(&hidden(&new.join(", "), "")));
        assert_eq!(converted(Kind::Player, &hidden(&old.join(", "), FLOWER_POT)), Ok(Some(expected)));
        // The pot in it is not removed, falling block included: these data can no longer be written.
        for left in [
            stack("stone", r#"BlockEntityTag: {id: "minecraft:flower_pot"}"#),
            stack(
                "stone",
                r#"EntityTag: {id: "minecraft:falling_block", TileEntityData: {id: "minecraft:flower_pot"}}"#,
            ),
        ] {
            assert_eq!(converted(Kind::Player, &hidden(&left, FLOWER_POT)), Ok(None), "{left}");
        }
    }

    /// Note blocks and flower pots go from falling blocks and structures; nothing else does.
    #[test]
    fn plain_blocks_lose_their_block_entity() {
        let old = r#"{blocks: [{nbt: {id: "minecraft:noteblock", note: 1b}, state: 0}, {nbt: {id: "minecraft:chest"}},
            {nbt: {id: "Music"}}, {state: 3}], entities: [
            {nbt: {id: "minecraft:falling_block", TileEntityData: {id: "minecraft:flower_pot"}}},
            {nbt: {id: "minecraft:falling_block", TileEntityData: {id: "minecraft:nope"}}},
            {nbt: {id: "minecraft:pig", TileEntityData: {id: "minecraft:flower_pot"}}}]}"#;
        let new = r#"{blocks: [{state: 0}, {nbt: {id: "minecraft:chest"}}, {nbt: {id: "Music"}}, {state: 3}], entities: [
            {nbt: {id: "minecraft:falling_block"}},
            {nbt: {id: "minecraft:falling_block", TileEntityData: {id: "minecraft:nope"}}},
            {nbt: {id: "minecraft:pig", TileEntityData: {id: "minecraft:flower_pot"}}}]}"#;
        assert_eq!(converted(Kind::Structure, old), Ok(Some(sorted(&nbt(new)))));
    }

    /// Colours that are none count as 0, and none is kept within bounds.
    #[test]
    fn colours_out_of_bounds() {
        let old = r#"{Level: {Entities: [{id: "minecraft:wolf", CollarColor: "red"}, {id: "minecraft:wolf"},
            {id: "minecraft:wolf", CollarColor: 300}, {id: "minecraft:wolf", CollarColor: 2.9d},
            {id: "minecraft:pig", CollarColor: 14b}], TileEntities: [
            {id: "minecraft:banner", Base: "x", Patterns: 5}, {id: "minecraft:banner", Patterns: [I; 1, 2]},
            {id: "minecraft:banner", Base: -2147483648, Patterns: [{Pattern: "bo"}, {Color: "a"}, {Color: 20L}]}]}}"#;
        let new = r#"{Level: {Entities: [{id: "minecraft:wolf", CollarColor: 15b}, {id: "minecraft:wolf"},
            {id: "minecraft:wolf", CollarColor: -29b}, {id: "minecraft:wolf", CollarColor: 13b},
            {id: "minecraft:pig", CollarColor: 14b}], TileEntities: [
            {id: "minecraft:banner", Base: 15, Patterns: 5}, {id: "minecraft:banner", Patterns: [1, 2]},
            {id: "minecraft:banner", Base: -2147483633, Patterns: [{Pattern: "bo"}, {Color: 15}, {Color: -5}]}]}}"#;
        assert_eq!(converted(Kind::Chunk, old), Ok(Some(sorted(&nbt(new)))));
    }

    /// Texts no player would write.
    #[test]
    fn odd_layers_of_flat_worlds() {
        if tables().is_none() {
            let required = rc_data::env_str!("RUSTCRAFT_OPT_REQUIRE") == Some("1");
            assert!(!required, "missing data: tables of the oldest worlds (RUSTCRAFT_OPT_REQUIRE=1)");
            eprintln!("missing data: tables of the oldest worlds, test skipped");
            return;
        }
        let layers = |options: &str| {
            let level = format!(r#"{{generatorName: "FLAT", generatorOptions: "{options}"}}"#);
            let level = converted(Kind::Level, &level)?.expect("a level that reads");
            Ok::<_, Failure>(text_or(&level, "generatorOptions", "").to_owned())
        };
        for (old, new) in [
            ("", DEFAULT_OPTIONS),
            ("4;minecraft;1", DEFAULT_OPTIONS),
            ("-1;1;1", DEFAULT_OPTIONS),
            ("7,3x1,52x24:2", "minecraft:bedrock,3*minecraft:stone,52*minecraft:cut_sandstone"),
            (";;;;;;", "minecraft:air;;;;;"),
            ("3;5*minecraft:planks:3;12;a(b=2 c=9),d;e;f;g", "5*minecraft:jungle_planks;12;a(b=2 c=9),d;e;f;g"),
            (
                "3;x*minecraft:stone,*stone:1,2*stone:1:2,+3*stone:+1,minecraft:planks:3:x,1*sand:-1,2*3*stone",
                "0*minecraft:stone,0*minecraft:granite,2*minecraft:granite,3*minecraft:granite,minecraft:oak_planks,\
                 minecraft:air,2*minecraft:air",
            ),
            ("3;stone,minecraft:;1", "minecraft:stone,minecraft:air;1"),
            (
                "1;256,255:15,1:16,-1,2x-1:15,4294967296,3x,1x2x3,35:14:9,minecraft:35:14",
                "minecraft:air,minecraft:structure_block,minecraft:stone,minecraft:air,2*minecraft:air,minecraft:air,\
                 3*minecraft:air,minecraft:air,minecraft:red_wool,minecraft:red_wool",
            ),
        ] {
            assert_eq!(layers(old).as_deref(), Ok(new), "{old}");
        }
        assert_eq!(layers("3;stone,minecraft;1").map_err(|failure| (failure.version, failure.step)), Err((1451, 5)));
    }
}
