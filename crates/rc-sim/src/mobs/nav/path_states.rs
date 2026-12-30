//! Path type of a block state, resolved once per state (`RUSTCRAFT_OPT_PATH_TYPE_TABLE`).
//!
//! The `pathfinding/*` block tags come first ([`tagged_type`], kept per block with the tags).
//! The other rules depend on the state alone (names, `lit` and `open` properties, fluid,
//! walkability) except the fence and wall tags, which a data pack reload may change too. The
//! table keeps, per state, the verdict of the state-only rules and whether those two tags are
//! read before reaching it, so it stays valid after a reload.

use rc_data::VersionData;

use super::PathType;
use crate::tag_bits::TagId;

/// Path type of a block by its `pathfinding/*` tags: the first of them that holds it, in the
/// order of the path types.
pub(crate) fn tagged_type(in_tag: impl Fn(TagId) -> bool) -> Option<PathType> {
    [
        (TagId::PathfindingOpen, PathType::Open),
        (TagId::PathfindingDropDown, PathType::Trapdoor),
        (TagId::PathfindingPowderSnow, PathType::PowderSnow),
        (TagId::PathfindingRails, PathType::Rail),
        (TagId::PathfindingDamaging, PathType::Damaging),
        (TagId::PathfindingLeaves, PathType::Leaves),
        (TagId::PathfindingSticky, PathType::StickyHoney),
        (TagId::PathfindingAvoidInAir, PathType::Cocoa),
        (TagId::PathfindingDamageCautious, PathType::DamageCautious),
    ]
    .into_iter()
    .find_map(|(tag, path)| in_tag(tag).then_some(path))
}

/// Verdict of the state-only rules of a block without a `pathfinding/*` tag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct StateRule {
    pub(crate) verdict: PathType,
    /// The fence and wall tags (fence) come before the verdict.
    pub(crate) after_fences_and_walls: bool,
}

impl StateRule {
    const fn new(verdict: PathType) -> StateRule {
        StateRule { verdict, after_fences_and_walls: false }
    }

    /// One byte: verdict in the low 5 bits (27 path types), the tag check above.
    fn to_byte(self) -> u8 {
        self.verdict as u8 | (u8::from(self.after_fences_and_walls) << 5)
    }

    fn from_byte(b: u8) -> StateRule {
        StateRule { verdict: PathType::ALL[usize::from(b & 31)], after_fences_and_walls: b >> 5 != 0 }
    }

    /// Final path type, the tags answered by `in_tag` (block in the fence or wall tag).
    pub(crate) fn resolve(self, in_tag: impl Fn(TagId) -> bool) -> PathType {
        if self.after_fences_and_walls && (in_tag(TagId::Fences) || in_tag(TagId::Walls)) {
            return PathType::Fence;
        }
        self.verdict
    }
}

/// The path type rules of a state, tags left out (`fluid_mob`: kind of fluid as seen by mobs,
/// `land_ok`: walkable on foot). Same order and same tests as the rules by position.
pub(crate) fn state_rule(d: &VersionData, fluid_mob: &[u8], st: u32, land_ok: impl Fn(u32) -> bool) -> StateRule {
    let info = d.state(st);
    let name = d.block_of(st).map_or("minecraft:air", |b| b.name.as_str()).trim_start_matches("minecraft:");
    let fluid =
        info.map_or(0, |i| if i.fluid == 0 { 0 } else { fluid_mob.get(i.fluid as usize).copied().unwrap_or(0) });
    if fluid == 2 {
        return StateRule::new(PathType::Lava);
    }
    let has = |key: &str, value: &str| d.state_properties(st).any(|kv| kv == (key, value));
    let lit_campfire = (name == "campfire" || name == "soul_campfire") && has("lit", "true");
    if matches!(name, "fire" | "soul_fire" | "lava" | "magma_block" | "lava_cauldron") || lit_campfire {
        return StateRule::new(PathType::Fire);
    }
    if name.ends_with("_door") {
        let door = if has("open", "true") {
            PathType::DoorOpen
        } else if name == "iron_door" {
            PathType::DoorIronClosed
        } else {
            PathType::DoorWoodClosed
        };
        return StateRule::new(door);
    }
    // A closed fence gate is a fence whatever the fence and wall tags say.
    if name.ends_with("_fence_gate") && !has("open", "true") {
        return StateRule::new(PathType::Fence);
    }
    // The fence and wall tags come here, before walkability.
    let verdict = if !land_ok(st) {
        PathType::Blocked
    } else if fluid == 1 {
        PathType::Water
    } else {
        PathType::Open
    };
    StateRule { verdict, after_fences_and_walls: true }
}

/// The rules of every state, one byte each (≈ 30 KB), built once with the version data.
#[derive(Default)]
pub(crate) struct PathRules {
    bytes: Box<[u8]>,
}

impl PathRules {
    pub(crate) fn new(d: &VersionData, fluid_mob: &[u8], land_ok: impl Fn(u32) -> bool) -> PathRules {
        let bytes = (0..d.states.len() as u32).map(|st| state_rule(d, fluid_mob, st, &land_ok).to_byte()).collect();
        PathRules { bytes }
    }

    /// Rule of state `st`, `None` outside the table.
    pub(crate) fn get(&self, st: u32) -> Option<StateRule> {
        self.bytes.get(st as usize).map(|&b| StateRule::from_byte(b))
    }
}
