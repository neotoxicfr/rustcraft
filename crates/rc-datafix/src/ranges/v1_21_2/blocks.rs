//! Rules on blocks and block entities, among 4081 to 4311.

use crate::ranges::*;

pub(crate) const RULES: &[Rule] = &[
    rule(4176, 0, Kind::BlockEntity, remove_broken_lock),
    // The game has one for each furnace; no block entity is concerned by two of them.
    rule(4181, 0, Kind::BlockEntity, furnace_timers),
    rule(4294, 0, Kind::BlockState, creaking_heart_state),
    rule(4305, 0, Kind::BlockState, test_block_mode),
];

// ---- Block entities ----

/// 4176: a lock that locks nothing is removed.
fn remove_broken_lock(block_entity: &mut Nbt, _: &Step<'_>) {
    if block_entity.get("lock").is_some_and(is_broken_lock) {
        remove(block_entity, "lock");
    }
}

/// What an older rule made of an empty lock: one that demands a key named `""`, and nothing else.
pub(super) fn is_broken_lock(lock: &Nbt) -> bool {
    let name = only_field(lock, "components").and_then(|components| only_field(components, "minecraft:custom_name"));
    name.and_then(Nbt::as_str) == Some("\"\"")
}

/// Field `name` of a compound that has no other.
fn only_field<'a>(value: &'a Nbt, name: &str) -> Option<&'a Nbt> {
    match value {
        Nbt::Compound(entries) if entries.len() == 1 => value.get(name),
        _ => None,
    }
}

/// 4181: the timers of the three furnaces take their new names. How long the fuel burns in all was
/// never saved: what is left of it stands for it.
fn furnace_timers(block_entity: &mut Nbt, _: &Step<'_>) {
    let id = text_or(block_entity, "id", "");
    if !matches!(id, "minecraft:furnace" | "minecraft:smoker" | "minecraft:blast_furnace") {
        return;
    }
    rename(block_entity, "CookTime", "cooking_time_spent");
    rename(block_entity, "CookTimeTotal", "cooking_total_time");
    rename(block_entity, "BurnTime", "lit_time_remaining");
    if let Some(remaining) = block_entity.get("lit_time_remaining").cloned() {
        set(block_entity, "lit_total_time", remaining);
    }
}

// ---- Block states ----

/// 4294: a creaking heart's `active` flag becomes one of its states.
fn creaking_heart_state(state: &mut Nbt, _: &Step<'_>) {
    rename_property(state, "minecraft:creaking_heart", "active", "creaking_heart_state", |active| {
        if active == "true" { "awake" } else { "uprooted" }
    });
}

/// 4305: a test block's `test_block_mode` is now its `mode`.
fn test_block_mode(state: &mut Nbt, _: &Step<'_>) {
    rename_property(state, "minecraft:test_block", "test_block_mode", "mode", |mode| mode);
}

/// Property `from` of `block` becomes `to`, with the value `fix` gives for the old one (empty when
/// it is no text).
fn rename_property(state: &mut Nbt, block: &str, from: &str, to: &str, fix: fn(&str) -> &str) {
    if namespaced_id(text_or(state, "Name", "")) != block {
        return;
    }
    if let Some(properties) = field_mut(state, "Properties")
        && let Some(old) = remove(properties, from)
    {
        set(properties, to, text(fix(old.as_str().unwrap_or_default())));
    }
}
