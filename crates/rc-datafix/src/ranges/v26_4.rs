//! Rules 5116 to 5138, for the worlds of 26.3. Those of the client's options (5117, 5121) are not
//! written: nothing imports the official client's options.

use crate::ranges::v26_3::status_of;
use crate::ranges::*;

pub(crate) const RULES: &[Rule] = &[
    rule(5116, 0, Kind::Chunk, biomes_to_noise_biomes).layouts(&[Kind::Chunk]),
    rule(5122, 0, Kind::Chunk, recreate_blending_data),
    // Nothing but a reading: the fluids of a chunk are known from now on.
    rule(5123, 0, Kind::Chunk, |_, _| {}).layouts(&[Kind::Chunk]).whole(),
    rule(5123, 0, Kind::FluidName, |name, _| rename_id(name, FLOWING_FLUIDS)).nth(1),
    rule(5125, 0, Kind::DataComponents, write_default_sounds),
    rule(5138, 0, Kind::Chunk, clear_height_maps),
];

// ---- Chunks ----

/// The steps of a chunk, in order.
const STEPS: [&str; 11] = [
    "minecraft:empty",
    "minecraft:structure_starts",
    "minecraft:structure_references",
    "minecraft:noise_biomes",
    "minecraft:biomes",
    "minecraft:terrain",
    "minecraft:features",
    "minecraft:initialize_light",
    "minecraft:light",
    "minecraft:spawn",
    "minecraft:full",
];
/// The number of steps, among [`STEPS`], before the one that gives each block its biome.
const BEFORE_BIOMES: usize = 4;

/// 5116: the biomes of a section, one for 4 x 4 x 4 blocks, are now its `noise_biomes`; `biomes`
/// gives each block its own. A chunk past the step that makes them out of the first ones goes back
/// before it, with this step to run again on its way to its old status.
fn biomes_to_noise_biomes(chunk: &mut Nbt, _: &Step<'_>) {
    for section in list_mut(chunk, "sections").into_iter().flatten() {
        // The map lists the new name from now on, but what is there was never read.
        set_aside(section, "noise_biomes");
        remove_unread(section, "biomes");
        rename(section, "biomes", "noise_biomes");
    }

    rename(chunk, "Status", "status");
    rename(chunk, "below_zero_retrogen", "retrogen");
    let mut status = status_of(chunk, "status", STEPS[0]);
    if status == STEPS[BEFORE_BIOMES] {
        // The old step of this name gave the noise biomes.
        STEPS[BEFORE_BIOMES - 1].clone_into(&mut status);
        set(chunk, "status", text(status.as_str()));
    }
    let has_biomes = !STEPS[..BEFORE_BIOMES].contains(&status.as_str());
    if has_biomes {
        set(chunk, "status", text(STEPS[BEFORE_BIOMES - 1]));
    }
    if let Some(retrogen) = field_mut(chunk, "retrogen") {
        let target = status_of(retrogen, "target_status", STEPS[0]);
        set(retrogen, "statuses_to_rerun", steps_to_rerun(&status, &target, has_biomes));
        set(retrogen, "has_below_zero_retrogen", Nbt::Byte(1));
    } else if has_biomes {
        let again = Nbt::List(vec![text(STEPS[BEFORE_BIOMES])]);
        set(chunk, "retrogen", compound([("statuses_to_rerun", again), ("target_status", text(status))]));
    }
}

/// The steps after `status` up to `target`, all those left when it is before or no known step, and
/// the one of the biomes when `biomes_too`, unless `target` comes before it.
fn steps_to_rerun(status: &str, target: &str, biomes_too: bool) -> Nbt {
    let mut steps = Vec::new();
    let mut after = false;
    for step in STEPS {
        if after || (biomes_too && step == STEPS[BEFORE_BIOMES]) {
            steps.push(text(step));
        }
        if step == target {
            break;
        }
        after |= step == status;
    }
    Nbt::List(steps)
}

/// 5122: the chunk's terrain blending data is dropped, then recreated in the overworld for a chunk
/// with a terrain, or one regenerated towards it: over the full height (sections -4 to 20), or over
/// the old one (sections 0 to 16) when it is regenerated under y = 0.
fn recreate_blending_data(chunk: &mut Nbt, step: &Step<'_>) {
    remove(chunk, "blending_data");
    if chunk.get("status").is_none() || step.dimension != Some("minecraft:overworld") {
        return;
    }
    let has_terrain = |status: &str| !STEPS[..=BEFORE_BIOMES].contains(&status);
    let (min, max) = if has_terrain(&status_of(chunk, "status", "empty")) {
        (-4, 20)
    } else if let Some(retrogen) = chunk.get("retrogen")
        && has_terrain(&status_of(retrogen, "target_status", "empty"))
    {
        if bool_or(retrogen, "has_below_zero_retrogen", false) { (0, 16) } else { (-4, 20) }
    } else {
        return;
    };
    set(chunk, "blending_data", compound([("min_section", Nbt::Int(min)), ("max_section", Nbt::Int(max))]));
}

/// 5123: water and lava are one fluid each, flowing or not.
const FLOWING_FLUIDS: Renames =
    &[("minecraft:flowing_water", "minecraft:water"), ("minecraft:flowing_lava", "minecraft:lava")];

/// 5138: the height maps of finished chunks are dropped, to be made again.
fn clear_height_maps(chunk: &mut Nbt, _: &Step<'_>) {
    if let Some(maps) = field_mut(chunk, "Heightmaps") {
        for map in ["WORLD_SURFACE", "OCEAN_FLOOR", "MOTION_BLOCKING", "MOTION_BLOCKING_NO_LEAVES"] {
            remove(maps, map);
        }
    }
}

// ---- Item stacks ----

/// 5125: the sounds that were the default ones of what is worn or eaten are written: without a
/// sound, there is none from now on.
fn write_default_sounds(components: &mut Nbt, _: &Step<'_>) {
    for (component, sound, default) in [
        ("minecraft:equippable", "equip_sound", "minecraft:item.armor.equip_generic"),
        ("minecraft:equippable", "shearing_sound", "minecraft:item.shears.snip"),
        ("minecraft:consumable", "sound", "minecraft:entity.generic.eat"),
    ] {
        if let Some(component) = field_mut(components, component)
            && component.get(sound).is_none()
        {
            set(component, sound, text(default));
        }
    }
}
