//! Rules on entities, block entities and trades: 1450, 1451.2, 1451.3 (first rule), 1451.7, 1456 to
//! 1460, 1488.

use crate::map::{Layouts, Schema};
use crate::ranges::v1_21_2::json::Json;
use crate::ranges::*;
use crate::tables::{Tables, tables};
use crate::walk::visit;

pub(crate) const RULES: &[Rule] = &[
    rule(1450, 0, Kind::BlockState, replace_old_state),
    rule(1451, 2, Kind::BlockEntity, piston_block_to_state).layouts(&[Kind::BlockEntity]),
    // The second one, on filled maps, is in `super::items`.
    rule(1451, 3, Kind::Entity, entity_block_to_state).layouts(&[Kind::Entity]),
    rule(1451, 7, Kind::VillagerTrade, trade_plain_pumpkins),
    rule(1456, 0, Kind::Entity, turn_item_frame),
    fallible_rule(1458, 0, Kind::Entity, wrap_entity_name).layouts(&[Kind::Entity]),
    rule(1458, 0, Kind::ItemStack, wrap_item_name).nth(1),
    fallible_rule(1458, 0, Kind::BlockEntity, wrap_container_name).nth(2).layouts(&[Kind::BlockEntity]),
    rule(1460, 0, Kind::Entity, complete_painting_name),
    // No text holds a block state yet, so that the block rename is only two lines.
    rule(1488, 0, Kind::BlockName, |name, _| rename_id(name, KELP_BLOCKS)),
    rule(1488, 0, Kind::BlockState, |state, _| rename_id_in(state, "Name", KELP_BLOCKS)),
    rule(1488, 0, Kind::ItemName, |name, _| rename_id(name, KELP_ITEM)).nth(1),
    fallible_rule(1488, 0, Kind::BlockEntity, wrap_command_block_name).nth(2).layouts(&[Kind::BlockEntity]),
    rule(1488, 0, Kind::Entity, wrap_command_minecart_name).nth(3),
    rule(1488, 0, Kind::StructureFeature, forget_igloo_pieces).nth(4),
];

// ---- Numbered blocks ----

/// 1450: a state in a structure file that is exactly one of the old ones becomes the new one.
fn replace_old_state(state: &mut Nbt, _: &Step<'_>) {
    if let Some(tables) = tables()
        && let Some(entry) = tables.entry_of_old_state(state)
    {
        *state = tables.state(entry).clone();
    }
}

/// The new state of a block number and its data, air for a number out of the table.
fn state_of(tables: &Tables, block: i32, data: i32) -> Nbt {
    tables.state(tables.entry((block << 4) | (data & 15))).clone()
}

/// 1451.2: the block a piston moves, air when it does not say.
fn piston_block_to_state(block_entity: &mut Nbt, _: &Step<'_>) {
    if text_or(block_entity, "id", "") != "minecraft:piston" {
        return;
    }
    let Some(tables) = tables() else { return };
    let state = state_of(tables, int_or(block_entity, "blockId", 0), int_or(block_entity, "blockData", 0));
    remove(block_entity, "blockId");
    remove(block_entity, "blockData");
    set(block_entity, "blockState", state);
}

/// 1451.3: the block an entity holds, shows or is stuck in becomes a state; a thrown one forgets
/// it. The old field leaves the map: the engine gives it back at the end as it was read.
fn entity_block_to_state(entity: &mut Nbt, _: &Step<'_>) {
    let Some(tables) = tables() else { return };
    match text_or(entity, "id", "") {
        "minecraft:falling_block" => falling_block_to_state(entity, tables),
        "minecraft:enderman" => block_to_state(entity, tables, ["carried", "carriedData", "carriedBlockState"]),
        "minecraft:arrow" | "minecraft:spectral_arrow" => {
            block_to_state(entity, tables, ["inTile", "inData", "inBlockState"]);
        }
        "minecraft:minecart"
        | "minecraft:chest_minecart"
        | "minecraft:commandblock_minecart"
        | "minecraft:furnace_minecart"
        | "minecraft:hopper_minecart"
        | "minecraft:spawner_minecart"
        | "minecraft:tnt_minecart" => block_to_state(entity, tables, ["DisplayTile", "DisplayData", "DisplayState"]),
        "minecraft:egg"
        | "minecraft:ender_pearl"
        | "minecraft:fireball"
        | "minecraft:potion"
        | "minecraft:small_fireball"
        | "minecraft:snowball"
        | "minecraft:wither_skull"
        | "minecraft:xp_bottle" => {
            remove(entity, "inTile");
        }
        _ => {}
    }
}

/// The number of a block the map lists, a number or an old name; 0 for an unknown name.
fn block_number(tables: &Tables, block: &Nbt) -> i32 {
    match block {
        Nbt::String(name) => tables.block_number(name),
        number => as_i32(number).unwrap_or(0),
    }
}

/// Names of the fields: the block, its data, its state from now on.
fn block_to_state(entity: &mut Nbt, tables: &Tables, [block, data, state]: [&str; 3]) {
    let value = int_or(entity, data, 0);
    remove(entity, data);
    // Without a block, a state that was there already is not visited.
    set_aside(entity, state);
    if let Some(block) = remove(entity, block) {
        set(entity, state, state_of(tables, block_number(tables, &block), value));
    }
}

/// A falling block always gets a state. Its number was in other fields before, `Tile` in a byte.
fn falling_block_to_state(entity: &mut Nbt, tables: &Tables) {
    let block = match remove(entity, "Block") {
        Some(block) => block_number(tables, &block),
        None => {
            let number = entity.get("TileID").and_then(as_i32);
            number.unwrap_or_else(|| int_or(entity, "Tile", 0) & 255)
        }
    };
    let state = state_of(tables, block, int_or(entity, "Data", 0));
    for old in ["Data", "TileID", "Tile"] {
        remove(entity, old);
    }
    set(entity, "BlockState", state);
}

// ---- Trades, item frames, paintings ----

/// 1451.7: the only pumpkin there was, carved since 1451.4, is a plain one in the trades.
const PLAIN_PUMPKIN: Renames = &[("minecraft:carved_pumpkin", "minecraft:pumpkin")];

/// 1451.7: the three stacks of a trade, not the ones they hold.
fn trade_plain_pumpkins(trade: &mut Nbt, _: &Step<'_>) {
    for stack in ["buy", "buyB", "sell"] {
        if let Some(stack) = field_mut(trade, stack) {
            rename_id_in(stack, "id", PLAIN_PUMPKIN);
        }
    }
}

/// 1456: the side of an item frame, one of four, becomes one of six.
fn turn_item_frame(entity: &mut Nbt, _: &Step<'_>) {
    if text_or(entity, "id", "") == "minecraft:item_frame" {
        let side = match int_or(entity, "Facing", 0) as i8 {
            0 => 3,
            1 => 4,
            3 => 5,
            _ => 2,
        };
        set(entity, "Facing", Nbt::Byte(side));
    }
}

/// 1460: the picture of a painting is an identifier.
fn complete_painting_name(entity: &mut Nbt, _: &Step<'_>) {
    if text_or(entity, "id", "") == "minecraft:painting"
        && let Some(Nbt::String(motive)) = field_mut(entity, "Motive")
    {
        let old = motive.to_lowercase();
        let name = match old.as_str() {
            "donkeykong" => "donkey_kong",
            "burningskull" => "burning_skull",
            "skullandroses" => "skull_and_roses",
            other => other,
        };
        *motive = namespaced_id(name).into_owned();
    }
}

// ---- Names ----

/// A plain text as the text component it becomes, which is JSON in a text: `{"text":"..."}`.
pub(crate) fn text_component(plain: &str) -> Nbt {
    text(Json::Object(vec![("text".to_owned(), Json::Text(plain.to_owned()))]).write(true))
}

/// [`text_component`] of a value that is a text, in place.
fn wrap(value: &mut Nbt) {
    if let Nbt::String(plain) = value {
        *value = text_component(plain);
    }
}

/// 1458: the name of an entity becomes a text component, but for a command block minecart, whose
/// turn comes at 1488. An empty name goes, and the entity is read again.
fn wrap_entity_name(entity: &mut Nbt, step: &Step<'_>) -> Fixed {
    let Some(name) = entity.get("CustomName").and_then(Nbt::as_str) else { return Ok(()) };
    if name.is_empty() {
        refuse_converted(Kind::Entity, entity, is_named_entity)?;
        step.write_out(Kind::Entity, entity, &[])?;
        remove(entity, "CustomName");
        step.read_again(Kind::Entity, entity, &[])?;
        return refuse_converted(Kind::Entity, entity, is_new_container);
    }
    if text_or(entity, "id", "") != "minecraft:commandblock_minecart" {
        let name = text_component(name);
        set(entity, "CustomName", name);
    }
    Ok(())
}

/// 1458: the name of an item, even an empty one.
fn wrap_item_name(stack: &mut Nbt, _: &Step<'_>) {
    let display = field_mut(stack, "tag").and_then(|tag| field_mut(tag, "display"));
    if let Some(name) = display.and_then(|display| field_mut(display, "Name")) {
        wrap(name);
    }
}

/// Block entities a player can name from 1458 on. The banner had a name in the map before.
const NAMEABLE: [&str; 11] = [
    "minecraft:banner",
    "minecraft:beacon",
    "minecraft:brewing_stand",
    "minecraft:chest",
    "minecraft:dispenser",
    "minecraft:dropper",
    "minecraft:enchanting_table",
    "minecraft:furnace",
    "minecraft:hopper",
    "minecraft:shulker_box",
    "minecraft:trapped_chest",
];

/// 1458: the name of a container and the like.
fn wrap_container_name(block_entity: &mut Nbt, step: &Step<'_>) -> Fixed {
    if !NAMEABLE.contains(&text_or(block_entity, "id", "")) {
        return Ok(());
    }
    refuse_converted(Kind::BlockEntity, block_entity, is_named_entity)?;
    wrap_block_entity_name(block_entity, step)
}

/// 1488: the name of a command block.
fn wrap_command_block_name(block_entity: &mut Nbt, step: &Step<'_>) -> Fixed {
    if text_or(block_entity, "id", "") != "minecraft:command_block" {
        return Ok(());
    }
    wrap_block_entity_name(block_entity, step)
}

/// The name of a block entity becomes a text component; an empty one, or what is no text, goes.
/// Named or not, the block entity is read again.
fn wrap_block_entity_name(block_entity: &mut Nbt, step: &Step<'_>) -> Fixed {
    step.write_out(Kind::BlockEntity, block_entity, &[])?;
    match text_or(block_entity, "CustomName", "") {
        "" => {
            remove(block_entity, "CustomName");
        }
        name => {
            let name = text_component(name);
            set(block_entity, "CustomName", name);
        }
    }
    step.read_again(Kind::BlockEntity, block_entity, &[])
}

/// 1488: the name of a command block minecart, even an empty one.
fn wrap_command_minecart_name(entity: &mut Nbt, _: &Step<'_>) {
    if text_or(entity, "id", "") == "minecraft:commandblock_minecart"
        && let Some(name) = field_mut(entity, "CustomName")
    {
        wrap(name);
    }
}

/// 1458: the game writes out what it reads again in the form of before the step, and fails on a
/// value inside, `holder` included, that this step has already brought to its new form.
fn refuse_converted(kind: Kind, holder: &mut Nbt, converted: fn(Kind, &Nbt) -> bool) -> Fixed {
    visit(kind, holder, Layouts::of(Schema::of_version(1458)), &mut |kind, value| {
        if converted(kind, value) { Err("a value in its new form inside one still to write out") } else { Ok(()) }
    })
}

/// An entity with a name, by now a text component for the game (the minecart's too).
fn is_named_entity(kind: Kind, value: &Nbt) -> bool {
    kind == Kind::Entity && !text_or(value, "CustomName", "").is_empty()
}

/// A block entity that 1458 gives a name to in the map: in an entity read again it has its new
/// form, and [`wrap_container_name`] will have it written out in the old one.
fn is_new_container(kind: Kind, value: &Nbt) -> bool {
    let id = text_or(value, "id", "");
    kind == Kind::BlockEntity && id != "minecraft:banner" && NAMEABLE.contains(&id)
}

// ---- Kelp, igloos ----

/// 1488: the plant and its top; an old name is the new one of the other block.
const KELP_BLOCKS: Renames = &[("minecraft:kelp_top", "minecraft:kelp"), ("minecraft:kelp", "minecraft:kelp_plant")];

/// 1488: the item stays the same plant.
const KELP_ITEM: Renames = &[("minecraft:kelp_top", "minecraft:kelp")];

/// 1488: a structure start forgets its igloo pieces. One that has no other, or none at all, is an
/// igloo.
fn forget_igloo_pieces(start: &mut Nbt, _: &Step<'_>) {
    let Some(pieces) = field_mut(start, "Children") else { return };
    array_to_list(pieces);
    let Nbt::List(pieces) = pieces else { return };
    pieces.retain(|piece| text_or(piece, "id", "") != "Iglu");
    if pieces.is_empty() {
        set(start, "id", text("Igloo"));
        remove(start, "Children");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Context;
    use crate::chain::apply_with;
    use crate::tests::snbt::{nbt, sorted};

    /// The file converted by the rules of this file alone; the version that stops it.
    fn converted(kind: Kind, file: &str, from: i32, to: i32) -> Result<Nbt, i32> {
        let mut root = nbt(file);
        let done = apply_with(RULES, kind, &mut root, from, to, &Context::default(), true);
        done.map(|_| sorted(&root)).map_err(|failure| failure.version)
    }

    /// Given by the game's converter, which cannot write out a value that holds another one in its
    /// new form.
    #[test]
    fn names_inside_what_is_read_again() {
        const CHEST: &str = r#"BlockEntityTag: {id: "minecraft:chest"}"#;
        const MINECART: &str = r#"EntityTag: {id: "minecraft:commandblock_minecart", CustomName: "@"}"#;
        let stack = |tag: &str| format!(r#"{{id: "minecraft:stone", Count: 1b, tag: {{{tag}}}}}"#);
        let holder =
            |fields: &str, tag: &str| format!(r#"{{id: "minecraft:zombie", HandItems: [{}], {fields}}}"#, stack(tag));
        let container =
            |id: &str, field: &str| holder("", &format!(r#"BlockEntityTag: {{id: "minecraft:{id}", {field}}}"#));
        let result =
            |entity: &str| converted(Kind::Player, &format!("{{ender_pearls: [{entity}]}}"), 1457, 1458).map(|_| ());
        let unnamed = r#"CustomName: """#;

        assert_eq!(result(&holder(unnamed, CHEST)), Err(1458));
        assert_eq!(result(&holder(r#"CustomName: "Z""#, CHEST)), Ok(()), "not read again");
        assert_eq!(result(&holder(unnamed, r#"BlockEntityTag: {id: "minecraft:banner"}"#)), Ok(()));
        assert_eq!(result(&holder(unnamed, r#"BlockEntityTag: {id: "minecraft:sign"}"#)), Ok(()));
        let on_top = format!("{unnamed}, Passengers: [{}]", holder("", CHEST));
        assert_eq!(result(&holder(&on_top, "")), Ok(()), "passengers are not read again");

        assert_eq!(result(&holder(unnamed, MINECART)), Err(1458));
        assert_eq!(result(&holder(unnamed, &MINECART.replace('@', ""))), Ok(()));
        assert_eq!(result(&container("chest", &format!("Items: [{}]", stack(MINECART)))), Err(1458));
        assert_eq!(result(&container("jukebox", &format!("RecordItem: {}", stack(MINECART)))), Ok(()));
        assert_eq!(result(&container("chest", &format!("Items: [{}]", stack(CHEST)))), Ok(()));
    }

    /// Given by the game's converter: sides and pictures written in unexpected ways.
    #[test]
    fn frames_and_paintings() {
        let after = |id: &str, field: &str| {
            let file = format!(r#"{{ender_pearls: [{{id: "minecraft:{id}", {field}}}]}}"#);
            converted(Kind::Player, &file, 1455, 1465)
        };
        let expected = |id: &str, field: &str| {
            Ok(sorted(&nbt(&format!(r#"{{ender_pearls: [{{id: "minecraft:{id}", {field}}}]}}"#))))
        };
        for (old, new) in [("259L", 5), ("-1b", 2), (r#""x""#, 3), ("3.9f", 5), ("1.5d", 4), ("[1]", 3), ("2b", 2)] {
            assert_eq!(
                after("item_frame", &format!("Facing: {old}")),
                expected("item_frame", &format!("Facing: {new}b"))
            );
        }
        for (old, new) in [
            ("DONKEYKONG", "minecraft:donkey_kong"),
            ("SkullAndRoses", "minecraft:skull_and_roses"),
            ("mymod:DonkeyKong", "mymod:donkeykong"),
            ("My Art", "my art"),
            ("", "minecraft:"),
            (":Kebab", "minecraft:kebab"),
        ] {
            let field = |motive: &str| format!(r#"Motive: "{motive}""#);
            assert_eq!(after("painting", &field(old)), expected("painting", &field(new)));
        }
        assert_eq!(after("painting", "Motive: 5"), expected("painting", "Motive: 5"));
    }

    /// Given by the game's converter: lists of pieces that are arrays, empty, or no list.
    #[test]
    fn igloos_with_odd_pieces() {
        let after = |start: &str| {
            converted(Kind::Chunk, &format!("{{Level: {{Structures: {{Starts: {{A: {start}}}}}}}}}"), 1487, 1488)
        };
        for (old, new) in [
            (r#"{id: "A", Children: [I; 1, 2]}"#, r#"{id: "A", Children: [1, 2]}"#),
            (r#"{id: "A", Children: [B;]}"#, r#"{id: "Igloo"}"#),
            (r#"{Children: [{id: "Iglu"}]}"#, r#"{id: "Igloo"}"#),
            (r#"{id: "A", Children: [{id: "Iglu"}, 1b]}"#, r#"{id: "A", Children: [1b]}"#),
            (r#"{id: "A", Children: [{id: "iglu"}, {}]}"#, r#"{id: "A", Children: [{id: "iglu"}, {}]}"#),
            (r#"{id: "A", Children: {}}"#, r#"{id: "A", Children: {}}"#),
            ("5", "5"),
        ] {
            let expected = nbt(&format!("{{Level: {{Structures: {{Starts: {{A: {new}}}}}}}}}"));
            assert_eq!(after(old), Ok(sorted(&expected)), "{old}");
        }
    }

    /// Given by the game's converter: odd blocks of entities in a structure file, where the old
    /// field stays as it was written.
    #[test]
    fn odd_blocks_of_entities() {
        if tables().is_none() {
            let required = rc_data::env_str!("RUSTCRAFT_OPT_REQUIRE") == Some("1");
            assert!(!required, "missing data: tables of the oldest worlds (RUSTCRAFT_OPT_REQUIRE=1)");
            eprintln!("missing data: tables of the oldest worlds, test skipped");
            return;
        }
        for (old, new) in [
            // A state no block gives: the kelp of 1488 is not renamed in it.
            (
                r#"{id: "minecraft:arrow", inTile: {}, inData: 3b, inBlockState: {Name: "minecraft:kelp_top"}}"#,
                r#"{id: "minecraft:arrow", inTile: {}, inBlockState: {Name: "minecraft:kelp_top"}}"#,
            ),
            (
                r#"{id: "minecraft:arrow", inTile: 1L, inData: "x", inBlockState: {Name: "minecraft:kelp_top"}}"#,
                r#"{id: "minecraft:arrow", inTile: 1L, inBlockState: {Name: "minecraft:stone"}}"#,
            ),
            (
                r#"{id: "minecraft:enderman", carriedBlockState: 5}"#,
                r#"{id: "minecraft:enderman", carriedBlockState: 5}"#,
            ),
            (
                r#"{id: "minecraft:enderman", carried: "log", carriedData: -1}"#,
                r#"{id: "minecraft:enderman", carried: "log", carriedBlockState: {Name: "minecraft:jungle_bark"}}"#,
            ),
            (
                r#"{id: "minecraft:falling_block", TileID: 12.7d, Tile: 1b, Data: 33}"#,
                r#"{id: "minecraft:falling_block", BlockState: {Name: "minecraft:red_sand"}}"#,
            ),
            (
                r#"{id: "minecraft:falling_block", Tile: 300.5f, Data: 1.9d}"#,
                r#"{id: "minecraft:falling_block",
                    BlockState: {Name: "minecraft:sandstone_slab", Properties: {type: "bottom"}}}"#,
            ),
            // Only the low bits of a number count.
            (
                r#"{id: "minecraft:falling_block", Block: 268435457}"#,
                r#"{id: "minecraft:falling_block", Block: 268435457, BlockState: {Name: "minecraft:stone"}}"#,
            ),
            (
                r#"{id: "minecraft:falling_block", Block: -1, TileID: 12}"#,
                r#"{id: "minecraft:falling_block", Block: -1, BlockState: {Name: "minecraft:air"}}"#,
            ),
            (
                r#"{id: "minecraft:potion", inTile: [1], inBlockState: {Name: "minecraft:kelp"}}"#,
                r#"{id: "minecraft:potion", inTile: [1], inBlockState: {Name: "minecraft:kelp"}}"#,
            ),
        ] {
            let file = |entity: &str| format!("{{entities: [{{nbt: {entity}}}]}}");
            assert_eq!(converted(Kind::Structure, &file(old), 1343, 1489), Ok(sorted(&nbt(&file(new)))), "{old}");
        }
    }
}
