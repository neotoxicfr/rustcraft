//! Entities created by the structures at placement (elder guardians, villagers, witches, drowned,
//! chest minecarts…): NBT compounds in the format of the entity chunks, read by singleplayer as by
//! the official server. Absent fields take their default value at load.

use rc_proto::nbt::Nbt;

use crate::decor_region::Region;

/// Mob at the given position (look `yaw`), persistent or not.
pub fn mob(id: &str, pos: [f64; 3], yaw: f32, persistent: bool) -> Nbt {
    let mut f = base(id, pos, yaw);
    if persistent {
        f.push(("PersistenceRequired".into(), Nbt::Byte(1)));
    }
    Nbt::Compound(f)
}

/// Persistent mob the game finalises as it places it: its follow bonus and its hand are drawn here,
/// from the region's randomness and in the game's order, since the draws that follow in the chunk
/// depend on them. The rest of the finalisation is done by the server at the mob's first load, from
/// the mark left with these two values.
pub fn finalized(r: &mut Region, id: &str, pos: [f64; 3]) -> Nbt {
    let spread = r.region_rng.next_double() - r.region_rng.next_double();
    let left_handed = r.region_rng.next_float() < 0.05;
    let drawn = vec![
        ("bonus".into(), Nbt::Double(0.114_850_000_000_000_01 * spread)),
        ("left".into(), Nbt::Byte(i8::from(left_handed))),
    ];
    with(mob(id, pos, 0.0, true), vec![("rc_finalize_structure".into(), Nbt::Compound(drawn))])
}

/// Common fields of an entity.
pub fn base(id: &str, pos: [f64; 3], yaw: f32) -> Vec<(String, Nbt)> {
    vec![
        ("id".into(), Nbt::String(id.into())),
        ("Pos".into(), Nbt::List(pos.iter().map(|v| Nbt::Double(*v)).collect())),
        ("Motion".into(), Nbt::List(vec![Nbt::Double(0.0); 3])),
        ("Rotation".into(), Nbt::List(vec![Nbt::Float(yaw), Nbt::Float(0.0)])),
    ]
}

/// Adds fields to a compound.
pub fn with(e: Nbt, extra: Vec<(String, Nbt)>) -> Nbt {
    match e {
        Nbt::Compound(mut f) => {
            f.extend(extra);
            Nbt::Compound(f)
        }
        o => o,
    }
}
