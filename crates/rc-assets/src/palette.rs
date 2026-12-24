//! Textures recoloured by palette (armour trims).
//!
//! A palette is an image `textures/palettes/<id>.png` read pixel by pixel (row order).
//! A mapping associates each opaque colour of a base palette with the colour of the same
//! rank in a target palette; a recoloured image replaces each visible pixel whose colour
//! (without alpha) appears in the base, and multiplies its alpha by that of the target colour.
//!
//! Two uses, like the game: the permutations declared by the item atlas
//! (`atlases/items.json`, source `paletted_permutations`: `<texture><separator><suffix>`), and
//! the entity textures recoloured on demand (base declared by the `.png.mcmeta` of the
//! texture: `{"palette": {"base_palette": "<id>"}}`).

use hashbrown::HashMap;

use crate::source::{Assets, read_id, split_id};
use crate::texture::Image;

/// Colours of a palette, in RGBA.
pub type Palette = Vec<[u8; 4]>;

/// Palette `id` (`minecraft:trim/iron` → `assets/minecraft/textures/palettes/trim/iron.png`).
pub fn load_palette(assets: &Assets, id: &str) -> Option<Palette> {
    let (ns, path) = split_id(id);
    let img = assets.image(&format!("assets/{ns}/textures/palettes/{path}.png"))?;
    Some(img.rgba.as_chunks::<4>().0.to_vec())
}

fn rgb(c: [u8; 4]) -> u32 {
    u32::from(c[0]) << 16 | u32::from(c[1]) << 8 | u32::from(c[2])
}

/// Mapping base colour (without alpha) → target colour; empty if the sizes differ.
pub fn mapping(base: &[[u8; 4]], target: &[[u8; 4]]) -> HashMap<u32, [u8; 4]> {
    if base.len() != target.len() {
        return HashMap::new();
    }
    // Like a table filled in order: the last occurrence of a colour wins.
    base.iter().zip(target).filter(|(b, _)| b[3] != 0).map(|(&b, &t)| (rgb(b), t)).collect()
}

/// Recoloured copy of `img`.
pub fn apply(img: &Image, map: &HashMap<u32, [u8; 4]>) -> Image {
    let mut out = img.clone();
    for px in out.rgba.as_chunks_mut::<4>().0 {
        let a = px[3];
        if a == 0 {
            continue;
        }
        let key = rgb([px[0], px[1], px[2], 255]);
        let t = map.get(&key).copied().unwrap_or([px[0], px[1], px[2], 255]);
        px[..3].copy_from_slice(&t[..3]);
        px[3] = (u32::from(a) * u32::from(t[3]) / 255) as u8;
    }
    out
}

/// Base palette declared by the `.png.mcmeta` of a texture (`assets/…/x.png`).
pub fn base_palette(assets: &Assets, png_path: &str) -> Option<String> {
    let b = assets.read(&format!("{png_path}.mcmeta"))?;
    let v: serde_json::Value = serde_json::from_slice(&b).ok()?;
    let id = v["palette"]["base_palette"].as_str()?;
    Some(if id.contains(':') { id.to_owned() } else { format!("minecraft:{id}") })
}

/// An atlas `paletted_permutations` source.
#[derive(Debug, Clone)]
pub(crate) struct Permutations {
    textures: Vec<String>,
    key: String,
    /// (suffix, target palette), in file order.
    perms: Vec<(String, String)>,
    separator: String,
}

impl Permutations {
    /// Source read from the definition of an atlas; `None` if it is not conforming.
    pub(crate) fn read(s: &serde_json::Value) -> Option<Self> {
        let palettes = s.get("permutations")?.as_object()?.iter();
        Some(Permutations {
            textures: s.get("textures")?.as_array()?.iter().map(|t| read_id(Some(t))).collect::<Option<_>>()?,
            key: read_id(s.get("palette_key"))?,
            perms: palettes.map(|(k, p)| Some((k.clone(), read_id(Some(p))?))).collect::<Option<_>>()?,
            separator: match s.get("separator").filter(|v| !v.is_null()) {
                Some(v) => v.as_str()?.to_owned(),
                None => "_".to_owned(),
            },
        })
    }

    /// Every (texture, name, palette) of this source, the last of a name winning.
    pub(crate) fn all(&self) -> impl Iterator<Item = (&str, String, &str)> {
        self.textures.iter().flat_map(move |t| {
            self.perms.iter().map(move |(suffix, p)| (t.as_str(), format!("{t}{}{suffix}", self.separator), p.as_str()))
        })
    }

    /// (texture, palette) of the permutations named `name` (`minecraft:trims/items/helmet_trim_iron`),
    /// the texture written last first.
    fn named<'a, 'n>(&'a self, name: &'n str) -> impl Iterator<Item = (&'a str, &'a str)> + use<'a, 'n> {
        self.textures.iter().rev().filter_map(move |t| {
            let suffix = name.strip_prefix(t.as_str())?.strip_prefix(self.separator.as_str())?;
            Some((t.as_str(), self.perms.iter().find(|p| p.0 == suffix)?.1.as_str()))
        })
    }

    /// True if this source can give `name`.
    pub(crate) fn declares(&self, name: &str) -> bool {
        self.named(name).next().is_some()
    }

    /// (texture, palette) of the permutation `name`; a texture in no pack gives none.
    pub(crate) fn find(&self, assets: &Assets, name: &str) -> Option<(&str, &str)> {
        self.named(name).find(|(t, _)| {
            let (ns, path) = split_id(t);
            assets.has(&format!("assets/{ns}/textures/{path}.png"))
        })
    }

    /// Image of `texture` recoloured with `palette`.
    pub(crate) fn image(&self, assets: &Assets, texture: &str, palette: &str) -> Option<Image> {
        let (ns, path) = split_id(texture);
        // The game recolours the whole base image (no frame cut, whatever its `.mcmeta`).
        let base = assets.image(&format!("assets/{ns}/textures/{path}.png"))?;
        let (key, palette) = (load_palette(assets, &self.key)?, load_palette(assets, palette)?);
        // Palettes of different sizes: the game has no such image.
        (key.len() == palette.len()).then(|| apply(&base, &mapping(&key, &palette)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recolors_known_colors_and_keeps_others() {
        let base = vec![[10, 20, 30, 255], [1, 2, 3, 0], [40, 50, 60, 255]];
        let target = vec![[100, 110, 120, 128], [9, 9, 9, 255], [7, 8, 9, 255]];
        let map = mapping(&base, &target);
        // The transparent colour of the base maps to nothing.
        assert!(!map.contains_key(&rgb([1, 2, 3, 0])));
        let img =
            Image { width: 4, height: 1, rgba: vec![10, 20, 30, 255, 40, 50, 60, 200, 5, 5, 5, 255, 10, 20, 30, 0] };
        let out = apply(&img, &map);
        // Alpha multiplied by that of the target (255 × 128 / 255).
        assert_eq!(&out.rgba[0..4], &[100, 110, 120, 128]);
        assert_eq!(&out.rgba[4..8], &[7, 8, 9, 200]);
        // Unknown colour: unchanged; invisible pixel: intact.
        assert_eq!(&out.rgba[8..12], &[5, 5, 5, 255]);
        assert_eq!(&out.rgba[12..16], &[10, 20, 30, 0]);
    }

    #[test]
    fn different_sizes_give_no_mapping() {
        assert!(mapping(&[[1, 1, 1, 255]], &[]).is_empty());
    }
}
