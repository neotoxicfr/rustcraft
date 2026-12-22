//! Rules on status effects, among 3564 to 3816.

use crate::ranges::*;

pub(crate) const RULES: &[Rule] = &[
    rule(3568, 0, Kind::BlockEntity, beacon_effects),
    rule(3568, 0, Kind::Entity, entity_effects),
    rule(3568, 0, Kind::Player, |player, _| move_effects(player, "ActiveEffects", "active_effects", effect_fields)),
    rule(3568, 0, Kind::ItemStack, stack_effects),
];

/// The effects numbered from 1 on.
#[rustfmt::skip]
const EFFECTS: &[&str] = &[
    "minecraft:speed", "minecraft:slowness", "minecraft:haste", "minecraft:mining_fatigue",
    "minecraft:strength", "minecraft:instant_health", "minecraft:instant_damage",
    "minecraft:jump_boost", "minecraft:nausea", "minecraft:regeneration", "minecraft:resistance",
    "minecraft:fire_resistance", "minecraft:water_breathing", "minecraft:invisibility",
    "minecraft:blindness", "minecraft:night_vision", "minecraft:hunger", "minecraft:weakness",
    "minecraft:poison", "minecraft:wither", "minecraft:health_boost", "minecraft:absorption",
    "minecraft:saturation", "minecraft:glowing", "minecraft:levitation", "minecraft:luck",
    "minecraft:unluck", "minecraft:slow_falling", "minecraft:conduit_power",
    "minecraft:dolphins_grace", "minecraft:bad_omen", "minecraft:hero_of_the_village",
    "minecraft:darkness",
];

/// The effect number in the field `from` becomes the effect's name in `to`. The number goes even
/// when it stands for no effect (0 or -1: none chosen), and nothing is written then.
fn name_effect(holder: &mut Nbt, from: &str, to: &str) {
    let number = remove(holder, from).as_ref().and_then(as_i32);
    let index = number.and_then(|number| usize::try_from(number).ok()?.checked_sub(1));
    if let Some(name) = index.and_then(|index| EFFECTS.get(index)) {
        set(holder, to, text(*name));
    }
}

/// The list of effects `from` becomes `to`, each effect changed by `change`. What is not a list is
/// lost.
fn move_effects(holder: &mut Nbt, from: &str, to: &str, change: fn(&mut Nbt)) {
    let Some(mut effects) = remove(holder, from) else { return };
    array_to_list(&mut effects);
    if let Nbt::List(items) = &mut effects {
        items.iter_mut().for_each(change);
        set(holder, to, effects);
    }
}

/// An effect at work, with the weaker ones it hides.
fn effect_fields(effect: &mut Nbt) {
    name_effect(effect, "Id", "id");
    rename(effect, "Ambient", "ambient");
    rename(effect, "Amplifier", "amplifier");
    rename(effect, "Duration", "duration");
    rename(effect, "ShowParticles", "show_particles");
    rename(effect, "ShowIcon", "show_icon");
    if let Some(mut hidden) = remove(effect, "HiddenEffect") {
        effect_fields(&mut hidden);
        set(effect, "hidden_effect", hidden);
    }
}

/// An effect a suspicious stew gives, or the mooshroom it is milked from.
fn stew_effect_fields(effect: &mut Nbt) {
    name_effect(effect, "EffectId", "id");
    rename(effect, "EffectDuration", "duration");
}

/// 3568: a beacon's two effects by name.
fn beacon_effects(block_entity: &mut Nbt, _: &Step<'_>) {
    if text_or(block_entity, "id", "") == "minecraft:beacon" {
        name_effect(block_entity, "Primary", "primary_effect");
        name_effect(block_entity, "Secondary", "secondary_effect");
    }
}

/// 3568: the effects of every entity, and those a mooshroom, an arrow or a cloud gives.
fn entity_effects(entity: &mut Nbt, _: &Step<'_>) {
    match text_or(entity, "id", "") {
        "minecraft:mooshroom" => {
            let mut effect = compound([]);
            for field in ["EffectId", "EffectDuration"] {
                if let Some(value) = remove(entity, field) {
                    set(&mut effect, field, value);
                }
            }
            stew_effect_fields(&mut effect);
            if effect != compound([]) {
                set(entity, "stew_effects", Nbt::List(vec![effect]));
            }
        }
        "minecraft:arrow" => move_effects(entity, "CustomPotionEffects", "custom_potion_effects", effect_fields),
        "minecraft:area_effect_cloud" => move_effects(entity, "Effects", "effects", effect_fields),
        _ => {}
    }
    move_effects(entity, "ActiveEffects", "active_effects", effect_fields);
}

/// 3568: the effects a suspicious stew, a potion or a tipped arrow gives.
fn stack_effects(stack: &mut Nbt, _: &Step<'_>) {
    let is_stew = match text_or(stack, "id", "") {
        "minecraft:suspicious_stew" => true,
        "minecraft:potion" | "minecraft:splash_potion" | "minecraft:lingering_potion" | "minecraft:tipped_arrow" => {
            false
        }
        _ => return,
    };
    let Some(tag) = field_mut(stack, "tag") else { return };
    if is_stew {
        move_effects(tag, "Effects", "effects", stew_effect_fields);
    } else {
        move_effects(tag, "CustomPotionEffects", "custom_potion_effects", effect_fields);
    }
}
