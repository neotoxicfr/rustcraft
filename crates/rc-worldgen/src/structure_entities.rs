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

/// Persistent mob the game finalises as it places it. The server does it at the mob's first load, from
/// the mark left; its draws are taken from the region's generator here too, since those that follow in
/// the chunk depend on them.
pub fn finalized(r: &mut Region, id: &str, pos: [f64; 3]) -> Nbt {
    let mark = finalize_later(r);
    if matches!(id, "minecraft:drowned" | "minecraft:cat") {
        r.region_rng_lost = true;
    } else {
        // Its follow bonus, its hand.
        for _ in 0..2 {
            r.region_rng.next_double();
        }
        r.region_rng.next_float();
    }
    with(mob(id, pos, 0.0, true), vec![mark])
}

/// The mark of a mob the server finalises with the draws of the region's generator: where it stands
/// or, once lost, "where the mob before left it". Placed into the live world by a command or a jigsaw
/// block, it takes the draws of that world, which nothing here knows.
pub fn finalize_later(r: &Region) -> (String, Nbt) {
    if r.live_log.is_some() {
        return ("rc_finalize_structure".into(), Nbt::Byte(1));
    }
    let from = if r.region_rng_lost {
        ("next".into(), Nbt::Byte(1))
    } else {
        ("random".into(), Nbt::LongArray(r.region_rng.state()))
    };
    ("rc_finalize_structure".into(), Nbt::Compound(vec![from]))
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
