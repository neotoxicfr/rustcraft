//! Saved hotbars written by the Rustcraft of 26.3: the components it had no saved form for (`container`,
//! `trim`, `consumable`…) are there as network bytes, with the numbers 26.3 gave to the entries of the
//! registries. They are brought here to the form the 26.3 game saves, before the conversion of the file.
//!
//! The entries of 26.3 kept their order: those that came since are enough to number them again. The
//! sounds alone were sorted anew; a component that numbers one is left out.

use rc_commands::component_net::{self, RegistryIds};
use rc_proto::nbt::Nbt;

use super::{Names, SAVED_AS_NETWORK};

pub(super) const DATA_VERSION: i32 = 5023;

/// Stands for a sound, until the component that holds it is left out.
const LOST: &str = "rustcraft:lost";

/// Entries that came after 26.3, by registry: to be completed when the game's version changes.
#[rustfmt::skip]
pub(super) const SINCE: &[(&str, &[&str])] = &[
    ("minecraft:item", &[
        "minecraft:calcite_pillar", "minecraft:calcite_slab", "minecraft:calcite_stairs",
        "minecraft:calcite_wall", "minecraft:polished_calcite", "minecraft:polished_calcite_slab",
        "minecraft:polished_calcite_stairs", "minecraft:polished_calcite_wall",
        "minecraft:polished_calcite_bricks", "minecraft:polished_calcite_brick_slab",
        "minecraft:polished_calcite_brick_stairs", "minecraft:polished_calcite_brick_wall",
        "minecraft:snow_bricks", "minecraft:snow_brick_stairs", "minecraft:snow_brick_slab",
        "minecraft:snow_brick_wall", "minecraft:chiseled_soulshale", "minecraft:packed_ice_bricks",
        "minecraft:packed_ice_brick_slab", "minecraft:packed_ice_brick_stairs",
        "minecraft:packed_ice_brick_wall", "minecraft:chiseled_packed_ice", "minecraft:brittle_ice",
        "minecraft:ice_ball", "minecraft:frostbite_spawn_egg", "minecraft:music_disc_flurry",
        "minecraft:ice_crystal", "minecraft:icicle",
    ]),
    ("minecraft:block", &[
        "minecraft:snow_bricks", "minecraft:snow_brick_slab", "minecraft:snow_brick_stairs",
        "minecraft:snow_brick_wall", "minecraft:packed_ice_bricks", "minecraft:packed_ice_brick_slab",
        "minecraft:packed_ice_brick_stairs", "minecraft:packed_ice_brick_wall",
        "minecraft:chiseled_packed_ice", "minecraft:brittle_ice", "minecraft:ice_crystal",
        "minecraft:calcite_pillar", "minecraft:calcite_slab", "minecraft:calcite_stairs",
        "minecraft:calcite_wall", "minecraft:polished_calcite", "minecraft:polished_calcite_slab",
        "minecraft:polished_calcite_stairs", "minecraft:polished_calcite_wall",
        "minecraft:polished_calcite_bricks", "minecraft:polished_calcite_brick_slab",
        "minecraft:polished_calcite_brick_stairs", "minecraft:polished_calcite_brick_wall",
        "minecraft:chiseled_soulshale", "minecraft:icicle",
    ]),
    ("minecraft:data_component_type", &[
        "minecraft:dispense_behavior",
    ]),
    ("minecraft:entity_type", &[
        "minecraft:frostbite", "minecraft:ice_ball",
    ]),
    ("minecraft:mob_effect", &[
        "minecraft:freezing",
    ]),
    ("minecraft:potion", &[
        "minecraft:freezing", "minecraft:long_freezing",
    ]),
    ("minecraft:jukebox_song", &[
        "minecraft:flurry",
    ]),
    ("minecraft:block_transformer", &[
        "minecraft:honeycomb",
    ]),
];

/// Names behind the numbers of 26.3.
struct Numbers<'a>(&'a Names<'a>);

impl RegistryIds for Numbers<'_> {
    /// Nothing is written with these numbers any more.
    fn id(&self, _: &str, _: &str) -> Option<i32> {
        None
    }

    fn name(&self, registry: &str, id: i32) -> Option<&str> {
        if registry == "minecraft:sound_event" {
            return Some(LOST);
        }
        let since = SINCE.iter().find(|(r, _)| *r == registry).map_or(&[][..], |(_, names)| names);
        let then = self.0.entries(registry).iter().filter(|n| !since.contains(&n.as_str()));
        then.map(String::as_str).nth(usize::try_from(id).ok()?)
    }
}

/// Every stack of the file in the form the 26.3 game saves; a component that cannot be is left out: was
/// there one?
pub(super) fn to_saved_form(file: &mut Nbt, names: &Names<'_>) -> bool {
    let mut left_out = false;
    super::for_each_components(file, |components| {
        let all = components.len();
        let read = std::mem::take(components).into_iter().filter_map(|(key, value)| {
            let (Some(name), Nbt::ByteArray(bytes)) = (key.strip_prefix(SAVED_AS_NETWORK), &value) else {
                return Some((key, value));
            };
            let mut value = component_net::decode_26_3(name, bytes, &Numbers(names))?;
            (!leave_out_lost(&mut value)).then(|| (name.to_owned(), value))
        });
        *components = read.collect();
        left_out |= components.len() < all;
    });
    left_out
}

/// Leaves out the components of the held stacks that name [`LOST`]; is it named elsewhere in `v`?
fn leave_out_lost(v: &mut Nbt) -> bool {
    match v {
        Nbt::String(s) => s == LOST,
        Nbt::List(l) => l.iter_mut().fold(false, |lost, v| leave_out_lost(v) | lost),
        Nbt::Compound(fields) => {
            let stack = fields.iter().any(|(k, _)| k == "id");
            fields.iter_mut().fold(false, |lost, (k, v)| match v {
                Nbt::Compound(components) if stack && k == "components" => {
                    components.retain_mut(|(_, v)| !leave_out_lost(v));
                    lost
                }
                v => leave_out_lost(v) | lost,
            })
        }
        _ => false,
    }
}
