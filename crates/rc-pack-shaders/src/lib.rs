//! Shaders and screen effects of the game that resource packs replace (`docs/specs/resource-packs.md`,
//! § 6.1), whether the game accepts them ([`Judge`]), and the modules our cards draw with instead
//! ([`Judge::translate`]), and the atlases these shaders read ([`Atlas`]). No graphics card here: everything can be
//! tested without a screen. Nothing of this crate runs for a stack whose packs have no shader ([`scan`] answers
//! `None` from their file lists alone).

mod atlas;
mod cache;
mod chain;
mod compiler;
mod include;
mod judge;
mod library;
mod link;
mod pass;
mod reflect;
mod rewrite;
mod scan;
mod stitch;
#[cfg(test)]
mod tests_ecarts_sh02;
#[cfg(test)]
mod tests_ecarts_sh03;
#[cfg(test)]
mod tests_ecarts_sh05;
#[cfg(test)]
mod tests_ecarts_sh07;
#[cfg(test)]
mod tests_ecarts_sh13;
mod translate;

use std::collections::BTreeMap;

pub use atlas::{Atlas, AtlasSettings, Placed, SPRITE_BLOCK};
pub use chain::{Chain, Input, InputSource, Pass, Target, Uniform};
pub use judge::{Judge, Verdict};
pub use pass::{FRAME, FRAME_BLOCK, SIZES_BLOCK, resource_of};
pub use rewrite::TEXELS_PER_ROW;
pub use scan::{PackShaders, Replaced, game_sources, may_replace, scan};
pub use stitch::{Piece, Placement, stitch};
pub use translate::{Content, Orientation, Slot, SlotKind, Translated, VertexInput};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Stage {
    Vertex,
    Fragment,
}

/// One shader program: identifier (`minecraft:core/terrain`) and stage.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Program {
    pub id: String,
    pub stage: Stage,
}

/// Every shader and effect of a stack, the way the game loads them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sources {
    pub programs: BTreeMap<Program, String>,
    /// By identifier, extension included (`minecraft:fog.glsl`).
    pub includes: BTreeMap<String, String>,
    /// Effects that can be read: the game does not know the others.
    pub chains: BTreeMap<String, Chain>,
}

impl Sources {
    /// Text an `#include` line asks for by `name`; `None` (no such file, or not an identifier) is an error of
    /// the program that asks, not of the pack.
    pub fn include(&self, name: &str) -> Option<&str> {
        self.includes.get(&rc_assets::source::parse_id(name)?).map(String::as_str)
    }
}
