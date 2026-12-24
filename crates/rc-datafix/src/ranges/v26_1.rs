//! Rules 4885 and 4888, for the worlds of 26.1.

use crate::ranges::*;

pub(crate) const RULES: &[Rule] = &[
    // The bed block entity stays in the map until the last of these four: values are read again
    // with the map before the step.
    fallible_rule(4885, 0, Kind::ItemStack, remove_bed_from_components),
    rule(4885, 0, Kind::Entity, remove_bed_from_falling_block).same_pass(),
    rule(4885, 0, Kind::Structure, remove_beds_from_structure),
    rule(4885, 0, Kind::Chunk, remove_beds_from_chunk).layouts(&[Kind::BlockEntity]),
    rule(4888, 0, Kind::DataComponents, |components, _| {
        rename_nameplate_distance(components, "minecraft:attribute_modifiers", "type");
    }),
    rule(4888, 0, Kind::Entity, |entity, _| rename_nameplate_distance(entity, "attributes", "id")),
    rule(4888, 0, Kind::Player, |player, _| rename_nameplate_distance(player, "attributes", "id")),
];

// ---- Beds, which are no longer block entities ----

fn is_bed(block_entity: &Nbt) -> bool {
    text_or(block_entity, "id", "") == "minecraft:bed"
}

/// Removes the field `name` of `holder` when it is a bed.
fn remove_bed(holder: &mut Nbt, name: &str) {
    if holder.get(name).is_some_and(is_bed) {
        remove(holder, name);
    }
}

/// 4885: the bed that an item stack holds as its block entity data goes; `components` stays, even
/// empty. They are then read again: what did not read until now may do, and is converted by the
/// next steps (an entity too recent for the version the file was written with).
fn remove_bed_from_components(stack: &mut Nbt, step: &Step<'_>) -> Fixed {
    let data = stack.get("components").and_then(|components| components.get("minecraft:block_entity_data"));
    if !data.is_some_and(is_bed) {
        return Ok(());
    }
    step.write_out(Kind::ItemStack, stack, &["components"])?;
    if let Some(components) = field_mut(stack, "components") {
        remove(components, "minecraft:block_entity_data");
    }
    step.read_again(Kind::ItemStack, stack, &["components"])
}

/// 4885: the bed a falling block carries goes. The game reads the falling block again as well, but
/// only the two fields its identifier gives it: nothing shows, so this does not. The same goes for
/// the blocks of a structure.
fn remove_bed_from_falling_block(entity: &mut Nbt, _: &Step<'_>) {
    if text_or(entity, "id", "") == "minecraft:falling_block" {
        remove_bed(entity, "TileEntityData");
    }
}

/// 4885: the beds of a structure's blocks go, the blocks stay.
fn remove_beds_from_structure(structure: &mut Nbt, _: &Step<'_>) {
    for block in list_mut(structure, "blocks").into_iter().flatten() {
        remove_bed(block, "nbt");
    }
}

/// 4885: the beds of a chunk go.
fn remove_beds_from_chunk(chunk: &mut Nbt, _: &Step<'_>) {
    if let Some(block_entities) = list_mut(chunk, "block_entities") {
        block_entities.retain(|block_entity| !is_bed(block_entity));
    }
}

// ---- Attributes ----

/// 4888: the attribute that the field `name` gives in each element of the list `attributes` of
/// `holder` takes its new name. The old one is compared as it is written, never completed.
fn rename_nameplate_distance(holder: &mut Nbt, attributes: &str, name: &str) {
    if let Some(attributes) = field_mut(holder, attributes) {
        array_to_list(attributes);
    }
    for attribute in list_mut(holder, attributes).into_iter().flatten() {
        if text_or(attribute, name, "") == "minecraft:nameplate_distance" {
            set(attribute, name, text("minecraft:name_tag_distance"));
        }
    }
}

/// What the official converter gives for stacks whose components are read again at 4885.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::snbt::{nbt, sorted};
    use crate::{CURRENT_VERSION, Context, Failure, FileKind, Outcome, upgrade_to};

    /// A player of 26.1 with a stack that holds these components.
    fn player_with(components: &str) -> Nbt {
        nbt(&format!(r#"{{Inventory: [{{id: "minecraft:red_bed", components: {{{components}}}}}]}}"#))
    }

    fn converted(components: &str) -> (Outcome, Nbt) {
        let mut player = player_with(&format!(r#""minecraft:block_entity_data": {{id: "bed"}}, {components}"#));
        let outcome = upgrade_to(FileKind::Player, &mut player, 4786, CURRENT_VERSION, &Context::default());
        remove(&mut player, "DataVersion");
        (outcome, player)
    }

    /// Stacks and falling blocks lose their beds in one pass: a bed that shows up when the
    /// components around it are read again (4786 did not know the cube) stays, and 4996 cannot
    /// write it.
    #[test]
    fn a_bed_found_by_reading_again_stops_the_conversion() {
        let outcome = |rider: &str| {
            converted(&format!(r#""minecraft:entity_data": {{id: "minecraft:sulfur_cube", Passengers: [{rider}]}}"#)).0
        };
        let falling_bed = r#"{id: "minecraft:falling_block", TileEntityData: {id: "minecraft:bed"}}"#;
        let bed_item = r#"{id: "minecraft:item",
            Item: {id: "minecraft:red_bed", components: {"minecraft:block_entity_data": {id: "minecraft:bed"}}}}"#;
        for rider in [falling_bed, bed_item] {
            let outcome = outcome(rider);
            assert!(matches!(outcome, Outcome::Failed(Failure { version: 4996, step: 0, .. })), "{rider}: {outcome:?}");
        }
        assert_eq!(outcome(r#"{id: "minecraft:pig"}"#), Outcome::Upgraded(4786));
    }

    /// Components that still do not read (a number among the stacks) stay out of the rules' sight.
    #[test]
    fn components_read_again_can_still_not_read() {
        let stick = |attribute: &str| {
            format!(
                r#"{{id: "minecraft:stick", components: {{"minecraft:attribute_modifiers": [{{type: "{attribute}"}}]}}}}"#
            )
        };
        let (old, new) = (stick("minecraft:nameplate_distance"), stick("minecraft:name_tag_distance"));
        let components = |projectile: &str| {
            format!(r#""minecraft:bundle_contents": [{old}, 5], "minecraft:charged_projectiles": [{projectile}]"#)
        };
        let (outcome, player) = converted(&components(&old));
        assert_eq!(outcome, Outcome::Upgraded(4786));
        assert_eq!(sorted(&player), sorted(&player_with(&components(&new))));
    }
}
