//! Sprites of an atlas, found from its definition (`atlases/<atlas>.json`) like the game.

use serde_json::Value;

use crate::palette::Permutations;
use crate::source::{Assets, read_id, split_id};
use crate::texture::{Animation, Image};

/// Definition of an atlas: the sources of the file of every pack, one after the other from the
/// lowest pack to the highest. A file with a single non-conforming source only loses the share of
/// its pack.
pub(crate) struct Atlas {
    sources: Vec<Source>,
}

enum Source {
    /// `textures/<folder>/<name>.png` of every namespace, under `<prefix><name>`.
    Directory {
        folder: String,
        prefix: String,
    },
    /// One texture, under its name or another (`<namespace>:<path>`).
    Single {
        texture: String,
        sprite: String,
    },
    /// Takes away what the sources before it gave.
    Filter(rc_data::pack_filter::Filter),
    /// Rectangles (x, y, width, height) of a texture, in the unit where it measures `size`.
    Unstitch {
        texture: String,
        size: [f64; 2],
        regions: Vec<(String, [f64; 4])>,
    },
    Permutations(Permutations),
}

/// Where a sprite comes from.
pub(crate) enum Origin<'a> {
    /// A texture as it is (`<namespace>:<path>`), with its `.mcmeta`.
    Texture(String),
    /// Rectangle of a texture (texture, rectangle, size of the texture in the same unit).
    Region(&'a str, [f64; 4], [f64; 2]),
    /// Texture recoloured with a palette (source, texture, palette).
    Recoloured(&'a Permutations, &'a str, &'a str),
}

fn source(s: &Value) -> Option<Source> {
    let text = |key: &str| s.get(key)?.as_str().map(str::to_owned);
    Some(match read_id(s.get("type"))?.strip_prefix("minecraft:")? {
        "directory" => Source::Directory { folder: text("source")?, prefix: text("prefix")? },
        "single" => {
            let texture = read_id(s.get("resource"))?;
            let sprite = match s.get("sprite").filter(|v| !v.is_null()) {
                Some(v) => read_id(Some(v))?,
                None => texture.clone(),
            };
            Source::Single { texture, sprite }
        }
        "filter" => {
            let pattern = s.get("pattern").filter(|p| p.is_object())?;
            Source::Filter(rc_data::pack_filter::filter(&serde_json::json!({"filter": {"block": [pattern]}}))?)
        }
        "unstitch" => {
            let divisor = |key: &str| s.get(key).filter(|v| !v.is_null()).map_or(Some(1.0), Value::as_f64);
            let region = |r: &Value| {
                let n = |key: &str| r.get(key)?.as_f64();
                Some((read_id(r.get("sprite"))?, [n("x")?, n("y")?, n("width")?, n("height")?]))
            };
            let regions: Vec<_> = s.get("regions")?.as_array()?.iter().map(region).collect::<Option<_>>()?;
            if regions.is_empty() {
                return None;
            }
            let size = [divisor("divisor_x")?, divisor("divisor_y")?];
            Source::Unstitch { texture: read_id(s.get("resource"))?, size, regions }
        }
        "paletted_permutations" => Source::Permutations(Permutations::read(s)?),
        _ => return None,
    })
}

/// File of a texture (`<namespace>:<path>`).
fn file(texture: &str) -> String {
    let (ns, path) = split_id(texture);
    format!("assets/{ns}/textures/{path}.png")
}

impl Atlas {
    /// Atlas `id` (`minecraft:blocks`), without any source if no pack defines it.
    pub(crate) fn load(assets: &Assets, id: &str) -> Atlas {
        let (ns, path) = split_id(id);
        let mut sources = Vec::new();
        for bytes in assets.read_all(&format!("assets/{ns}/atlases/{path}.json")).iter().rev() {
            let read = serde_json::from_slice::<Value>(bytes)
                .ok()
                .and_then(|v| v.get("sources")?.as_array()?.iter().map(source).collect::<Option<Vec<_>>>());
            match read {
                Some(read) => sources.extend(read),
                None => eprintln!("atlas {id}: non-conforming definition in a pack, ignored"),
            }
        }
        Atlas { sources }
    }

    /// True if a palette permutation of the atlas can bear this name.
    pub(crate) fn recolours(&self, sprite: &str) -> bool {
        self.sources.iter().any(|s| matches!(s, Source::Permutations(p) if p.declares(sprite)))
    }

    /// Origin of the sprite `<namespace>:<path>`: the last source that gives it wins, and one a
    /// filter takes away is only given back by a source after it. A source whose texture is in no
    /// pack gives nothing.
    pub(crate) fn origin(&self, assets: &Assets, sprite: &str) -> Option<Origin<'_>> {
        let (ns, path) = split_id(sprite);
        for s in self.sources.iter().rev() {
            match s {
                Source::Filter(f) if f.hides(ns, path) => return None,
                Source::Filter(_) => {}
                Source::Directory { folder, prefix } => {
                    let texture = path.strip_prefix(prefix.as_str()).map(|name| format!("{ns}:{folder}/{name}"));
                    if let Some(t) = texture.filter(|t| assets.has(&file(t))) {
                        return Some(Origin::Texture(t));
                    }
                }
                Source::Single { texture, sprite: name } => {
                    if name == sprite && assets.has(&file(texture)) {
                        return Some(Origin::Texture(texture.clone()));
                    }
                }
                Source::Unstitch { texture, size, regions } => {
                    // A sprite written twice: its last rectangle.
                    if let Some((_, rect)) = regions.iter().rev().find(|r| r.0 == sprite)
                        && assets.has(&file(texture))
                    {
                        return Some(Origin::Region(texture, *rect, *size));
                    }
                }
                Source::Permutations(p) => {
                    if let Some((texture, palette)) = p.find(assets, sprite) {
                        return Some(Origin::Recoloured(p, texture, palette));
                    }
                }
            }
        }
        None
    }

    /// Frames of a sprite and its animation: only a whole texture may have one.
    pub(crate) fn frames(&self, assets: &Assets, sprite: &str) -> Option<(Vec<Image>, Option<Animation>)> {
        match self.origin(assets, sprite)? {
            Origin::Texture(t) => crate::texture::load_frames(assets, &file(&t)),
            origin => Some((vec![Self::image(assets, origin)?], None)),
        }
    }

    /// Image of a sprite, the first frame of an animation; `None`: missing texture.
    pub(crate) fn sprite(&self, assets: &Assets, sprite: &str) -> Option<Image> {
        Self::image(assets, self.origin(assets, sprite)?)
    }

    fn image(assets: &Assets, origin: Origin<'_>) -> Option<Image> {
        match origin {
            Origin::Texture(t) => crate::texture::load_still(assets, &file(&t)),
            Origin::Region(t, rect, size) => {
                let img = assets.image(&file(t))?;
                let [x, y, w, h] = [0, 1, 2, 3].map(|i| {
                    let scale = f64::from(if i % 2 == 0 { img.width } else { img.height }) / size[i % 2];
                    (rect[i] * scale).floor()
                });
                let inside = x >= 0.0 && y >= 0.0 && w >= 1.0 && h >= 1.0;
                (inside && x + w <= f64::from(img.width) && y + h <= f64::from(img.height))
                    .then(|| crate::texture::cut(&img, x as u32, y as u32, w as u32, h as u32))
            }
            Origin::Recoloured(p, texture, palette) => p.image(assets, texture, palette),
        }
    }
}
