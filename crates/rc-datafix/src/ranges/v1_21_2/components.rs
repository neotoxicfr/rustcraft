//! Rules on item stacks and their components, among 4081 to 4311.

use super::blocks::is_broken_lock;
use crate::map::{Layouts, Schema};
use crate::ranges::*;
use crate::walk;

pub(crate) const RULES: &[Rule] = &[
    rule(4175, 0, Kind::DataComponents, equipment_asset),
    rule(4175, 0, Kind::DataComponents, custom_model_data_lists).nth(1),
    rule(4176, 0, Kind::DataComponents, remove_broken_lock).nth(1),
    fallible_rule(4299, 0, Kind::ItemStack, variants_to_components),
    fallible_rule(4307, 0, Kind::DataComponents, tooltip_display).layouts(&[Kind::DataComponents]),
];

/// 4175: the `model` of what can be worn is now its `asset_id`.
fn equipment_asset(components: &mut Nbt, _: &Step<'_>) {
    if let Some(equippable) = field_mut(components, "minecraft:equippable") {
        rename(equippable, "model", "asset_id");
    }
}

/// 4175: the number of `custom_model_data` becomes the first of a list; anything else counts for 0.
fn custom_model_data_lists(components: &mut Nbt, _: &Step<'_>) {
    if let Some(data) = field_mut(components, "minecraft:custom_model_data") {
        let number = as_f32(data).unwrap_or(0.0);
        *data = compound([("floats", Nbt::List(vec![Nbt::Float(number)]))]);
    }
}

/// 4176: a `lock` that locks nothing is removed.
fn remove_broken_lock(components: &mut Nbt, _: &Step<'_>) {
    if components.get("minecraft:lock").is_some_and(is_broken_lock) {
        remove(components, "minecraft:lock");
    }
}

// ---- Variants ----

/// 4299: the variant of the creature in a bucket, or of a painting, becomes a component.
fn variants_to_components(stack: &mut Nbt, step: &Step<'_>) -> Fixed {
    if stack.get("components").is_none() {
        return Ok(());
    }
    match text_or(stack, "id", "") {
        "minecraft:salmon_bucket" => salmon_size(stack),
        "minecraft:axolotl_bucket" => axolotl_variant(stack),
        "minecraft:tropical_fish_bucket" => tropical_fish_variant(stack),
        "minecraft:painting" => return painting_variant(stack, step),
        _ => {}
    }
    Ok(())
}

/// What a bucket keeps of its creature.
fn creature_of(bucket: &mut Nbt) -> Option<&mut Nbt> {
    field_mut(field_mut(bucket, "components")?, "minecraft:bucket_entity_data")
}

/// Takes the number `name` out of what a bucket keeps of its creature; it stays when it is none.
fn creature_number(bucket: &mut Nbt, name: &str) -> Option<i32> {
    let creature = creature_of(bucket)?;
    let number = creature.get(name).and_then(as_i32)?;
    remove(creature, name);
    Some(number)
}

fn set_component(stack: &mut Nbt, name: &str, component: Nbt) {
    if let Some(components) = field_mut(stack, "components") {
        set(components, name, component);
    }
}

fn salmon_size(bucket: &mut Nbt) {
    if let Some(size) = creature_of(bucket).and_then(|creature| remove(creature, "type")) {
        set_component(bucket, "minecraft:salmon/size", size);
    }
}

fn axolotl_variant(bucket: &mut Nbt) {
    let Some(number) = creature_number(bucket, "Variant") else { return };
    let variant = match number {
        1 => "wild",
        2 => "gold",
        3 => "cyan",
        4 => "blue",
        _ => "lucy",
    };
    set_component(bucket, "minecraft:axolotl/variant", text(variant));
}

/// The colors by number.
#[rustfmt::skip]
const DYE_COLORS: [&str; 16] = [
    "white", "orange", "magenta", "light_blue", "yellow", "lime", "pink", "gray",
    "light_gray", "cyan", "purple", "blue", "brown", "green", "red", "black",
];

/// A tropical fish's number: its pattern in the low 16 bits, then its two colors, a byte each.
fn tropical_fish_variant(bucket: &mut Nbt) {
    let Some(packed) = creature_number(bucket, "BucketVariantTag") else { return };
    let pattern = match packed & 0xFFFF {
        1 => "flopper",
        256 => "sunstreak",
        257 => "stripey",
        512 => "snooper",
        513 => "glitter",
        768 => "dasher",
        769 => "blockfish",
        1024 => "brinely",
        1025 => "betty",
        1280 => "spotty",
        1281 => "clayfish",
        _ => "kob",
    };
    let color = |shift: i32| text(DYE_COLORS.get(((packed >> shift) & 0xFF) as usize).copied().unwrap_or("white"));
    set_component(bucket, "minecraft:tropical_fish/pattern", text(pattern));
    set_component(bucket, "minecraft:tropical_fish/base_color", color(16));
    set_component(bucket, "minecraft:tropical_fish/pattern_color", color(24));
}

/// The entities the map lists a saddle for until 4300.
const MOUNTS: &[&str] = &[
    "minecraft:donkey",
    "minecraft:horse",
    "minecraft:llama",
    "minecraft:mule",
    "minecraft:skeleton_horse",
    "minecraft:trader_llama",
    "minecraft:zombie_horse",
];

/// The components of every painting are read again. An entity data left with nothing but its
/// identifier goes, whether it had a variant or not.
fn painting_variant(stack: &mut Nbt, step: &Step<'_>) -> Fixed {
    step.write_out(Kind::ItemStack, stack, &["components"])?;
    if let Some(components) = field_mut(stack, "components")
        && let Some(entity) = field_mut(components, "minecraft:entity_data")
        && text_or(entity, "id", "") == "minecraft:painting"
    {
        let variant = remove(entity, "variant");
        if matches!(entity, Nbt::Compound(fields) if fields.len() == 1) {
            remove(components, "minecraft:entity_data");
        }
        if let Some(variant) = variant {
            set(components, "minecraft:painting/variant", variant);
        }
    }
    step.read_again(Kind::ItemStack, stack, &["components"])?;

    // The game runs 4300 in the same pass. It cannot write a painting out once that rule has changed
    // a mount somewhere in it, nor go on with one it has just uncovered by reading it again.
    let Some(components) = field_mut(stack, "components") else { return Ok(()) };
    let layouts = Layouts::of(Schema::of_version(4299));
    walk::visit(Kind::DataComponents, components, layouts, &mut |kind, value| {
        let mount = kind == Kind::Entity && MOUNTS.contains(&text_or(value, "id", ""));
        if mount { Err("a painting item that holds a mount with a saddle slot") } else { Ok(()) }
    })
}

// ---- Tooltips ----

/// The components with a `show_in_tooltip` flag, and the field that is now the whole component.
const FLAGGED: &[(&str, Option<&str>)] = &[
    ("minecraft:trim", None),
    ("minecraft:unbreakable", None),
    ("minecraft:dyed_color", Some("rgb")),
    ("minecraft:attribute_modifiers", Some("modifiers")),
    ("minecraft:enchantments", Some("levels")),
    ("minecraft:stored_enchantments", Some("levels")),
    ("minecraft:jukebox_playable", Some("song")),
];

/// The components `hide_additional_tooltip` hides.
const ADDITIONAL: &[&str] = &[
    "minecraft:banner_patterns",
    "minecraft:bees",
    "minecraft:block_entity_data",
    "minecraft:block_state",
    "minecraft:bundle_contents",
    "minecraft:charged_projectiles",
    "minecraft:container",
    "minecraft:container_loot",
    "minecraft:firework_explosion",
    "minecraft:fireworks",
    "minecraft:instrument",
    "minecraft:map_id",
    "minecraft:painting/variant",
    "minecraft:pot_decorations",
    "minecraft:potion_contents",
    "minecraft:tropical_fish/pattern",
    "minecraft:written_book_content",
];

/// 4307: what the tooltip hides is told once, in `tooltip_display`, no longer in each component.
fn tooltip_display(components: &mut Nbt, step: &Step<'_>) -> Fixed {
    let mut hidden = Vec::new();
    for name in ["minecraft:can_place_on", "minecraft:can_break"] {
        step.write_out(Kind::DataComponents, components, &[name])?;
        // The predicates alone are left; without any, the component stays, flag included.
        if let Some(component) = field_mut(components, name)
            && let Some(predicates) = remove(component, "predicates")
        {
            if !bool_or(component, "show_in_tooltip", true) {
                hidden.push(name);
            }
            *component = predicates;
        }
        step.read_again(Kind::DataComponents, components, &[name])?;
    }
    for &(name, content) in FLAGGED {
        let Some(component) = field_mut(components, name) else { continue };
        if !bool_or(component, "show_in_tooltip", true) {
            hidden.push(name);
        }
        remove(component, "show_in_tooltip");
        if let Some(content) = content.and_then(|field| remove(component, field)) {
            *component = content;
        }
    }
    let hide_tooltip = remove(components, "minecraft:hide_tooltip").is_some();
    if remove(components, "minecraft:hide_additional_tooltip").is_some() {
        let present = |name: &str| components.get(name).is_some() || unread(components, name).is_some();
        hidden.extend(ADDITIONAL.iter().copied().filter(|&name| present(name)));
    }
    if hide_tooltip || !hidden.is_empty() {
        // The game gathers them in a hash table.
        let mut names: Vec<(String, Nbt)> = hidden.into_iter().map(|name| (name.to_owned(), text(name))).collect();
        sort_like_the_game(&mut names, 16);
        let display = compound([
            ("hide_tooltip", Nbt::Byte(i8::from(hide_tooltip))),
            ("hidden_components", Nbt::List(names.into_iter().map(|(_, name)| name).collect())),
        ]);
        set(components, "minecraft:tooltip_display", display);
    }
    Ok(())
}
