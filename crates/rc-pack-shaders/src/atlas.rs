//! The atlases of two dimensions of the game, with the images of the packs: what the shaders of packs read, while our own
//! drawing keeps its layers and its sheets. Made only for a family of shaders that reads one.

use std::collections::BTreeMap;

use rayon::prelude::*;
use rc_assets::Assets;
use rc_assets::atlas::{MISSING, sprites};
use rc_assets::texture::{Animation, Image};

use crate::stitch::{Piece, Placement, stitch};

/// The choices of the player that change the atlases.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AtlasSettings {
    /// Reductions wanted, 0 to 4.
    pub levels: u32,
    /// Exponent of the anisotropic filtering; 0 with another filtering.
    pub anisotropy: u32,
    /// Longest side of an atlas on this card, a power of two.
    pub max_size: u32,
}

/// An atlas ready to be drawn.
#[derive(Debug)]
pub struct Atlas {
    pub width: u32,
    pub height: u32,
    /// Around every image, on its four sides: the colours of its edge.
    pub margin: u32,
    /// Reductions really made, below level 0.
    pub levels: u32,
    /// By name (`minecraft:block/stone`); the missing texture is always there.
    pub sprites: BTreeMap<String, Placed>,
}

/// An image in its atlas.
#[derive(Debug)]
pub struct Placed {
    /// Corner, margin included.
    pub x: u32,
    pub y: u32,
    /// Size of a frame.
    pub width: u32,
    pub height: u32,
    pub animation: Option<Animation>,
    /// The whole file by level, its frames row by row.
    pub images: Vec<Image>,
}

impl Placed {
    /// Column and row of a frame in the image of level 0.
    pub fn frame(&self, index: u32) -> [u32; 2] {
        let per_row = self.images[0].width / self.width;
        [index % per_row * self.width, index / per_row * self.height]
    }
}

/// Size of the block that the sprite programs read ([`Atlas::block`]).
pub const SPRITE_BLOCK: usize = 144;

impl Atlas {
    /// Atlas `id` (`minecraft:blocks`). `Err`: with these packs, the game fails to load its resources.
    pub fn load(assets: &Assets, id: &str, settings: AtlasSettings) -> Result<Atlas, String> {
        let sprites = sprites(assets, id)?;
        // Only this one is reduced, as many times as its sprites allow.
        let wanted = if id == "minecraft:blocks" { settings.levels } else { 0 };
        let halves = |s: &rc_assets::atlas::Sprite| s.width.trailing_zeros().min(s.height.trailing_zeros());
        let levels = sprites.iter().map(halves).fold(wanted, u32::min);
        let pieces: Vec<_> =
            sprites.iter().map(|s| Piece { name: &s.name, width: s.width, height: s.height }).collect();
        let placement = stitch(&pieces, levels, settings.anisotropy, settings.max_size).map_err(|rank| {
            let Piece { name, width, height } = pieces[rank];
            format!("atlas {id}: no room for {name} ({width}x{height}), the resolution of the packs is too high")
        })?;
        let place = |&(rank, x, y): &(usize, u32, u32)| {
            let s = &sprites[rank];
            // A strip that shows a single frame: the game copies the whole of it where a frame goes, and fails.
            if s.animation.is_none() && (s.image.width, s.image.height) != (s.width, s.height) {
                return Err(format!("atlas {id}: {} is larger than its only frame", s.name));
            }
            let (width, height, animation) = (s.width, s.height, s.animation.clone());
            Ok((s.name.clone(), Placed { x, y, width, height, animation, images: s.levels(levels) }))
        };
        let sprites: BTreeMap<_, _> = placement.places.par_iter().map(place).collect::<Result<_, _>>()?;
        let Placement { width, height, margin, .. } = placement;
        if !sprites.contains_key(MISSING) || width.max(height) > settings.max_size {
            return Err(format!("atlas {id}: images too large"));
        }
        Ok(Atlas { width, height, margin, levels, sprites })
    }

    /// The sprite of this name, or the missing texture.
    pub fn sprite(&self, name: &str) -> &Placed {
        self.sprites.get(name).unwrap_or_else(|| &self.sprites[MISSING])
    }

    /// Texture coordinates of a sprite, margin left out: left, top, right, bottom.
    pub fn uv(&self, sprite: &Placed) -> [f32; 4] {
        let across = |x: u32| (x + self.margin) as f32 / self.width as f32;
        let down = |y: u32| (y + self.margin) as f32 / self.height as f32;
        let Placed { x, y, width, height, .. } = *sprite;
        [across(x), down(y), across(x + width), down(y + height)]
    }

    /// `SpriteAnimationInfo`: what the sprite programs need to draw a sprite and its margin on a level of the atlas.
    pub fn block(&self, sprite: &Placed, level: u32) -> [u8; SPRITE_BLOCK] {
        let at = |length: u32| (length >> level) as f32;
        let mut block = [0f32; SPRITE_BLOCK / 4];
        // Projection: pixels of the level to -1..1.
        (block[0], block[5], block[10]) = (2.0 / at(self.width), 2.0 / at(self.height), -1.0);
        block[12..16].copy_from_slice(&[-1.0, -1.0, 0.0, 1.0]);
        // Sprite: its square of side 1 to its place.
        let whole = |length: u32| at(length + 2 * self.margin);
        (block[16], block[21], block[26]) = (whole(sprite.width), whole(sprite.height), 1.0);
        block[28..32].copy_from_slice(&[at(sprite.x), at(sprite.y), 0.0, 1.0]);
        let share = |length: u32| self.margin as f32 / length as f32;
        block[32..34].copy_from_slice(&[share(sprite.width), share(sprite.height)]);
        let mut bytes = [0; SPRITE_BLOCK];
        for (bytes, value) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(block) {
            *bytes = value.to_le_bytes();
        }
        bytes[136..140].copy_from_slice(&level.to_le_bytes());
        bytes
    }
}
