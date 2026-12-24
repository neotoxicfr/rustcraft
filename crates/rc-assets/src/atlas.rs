//! Sprites of an atlas, found from its definition (`atlases/<atlas>.json`) like the game: one by name, or all of them
//! ([`sprites`]) for the two-dimensional atlases that the shaders of packs read.

use std::collections::BTreeMap;

use rayon::prelude::*;
use serde_json::Value;

use crate::mip::Strategy;
use crate::palette::Permutations;
use crate::source::{Assets, parse_id, read_id, read_int, split_id};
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

    /// Every sprite and its origin. `Err`: a source makes a name the game refuses, and the whole load with it.
    fn all(&self, assets: &Assets) -> Result<BTreeMap<String, Origin<'_>>, String> {
        let name = |made: String| parse_id(&made).ok_or_else(|| format!("sprite {made}: not an identifier"));
        let mut all: BTreeMap<String, Origin<'_>> = BTreeMap::new();
        for s in &self.sources {
            match s {
                Source::Filter(f) => all.retain(|sprite, _| {
                    let (ns, path) = split_id(sprite);
                    !f.hides(ns, path)
                }),
                Source::Directory { folder, prefix } => {
                    let inside = format!("textures/{folder}/");
                    for path in assets.list(&format!("assets/*/{inside}"), ".png") {
                        let file = path.strip_prefix("assets/").and_then(|p| p.strip_suffix(".png")?.split_once('/'));
                        let Some((ns, found)) = file.and_then(|(ns, p)| Some((ns, p.strip_prefix(&inside)?))) else {
                            continue;
                        };
                        // A file whose path is not an identifier is not seen at all.
                        if let Some(texture) = parse_id(&format!("{ns}:{folder}/{found}")) {
                            all.insert(name(format!("{ns}:{prefix}{found}"))?, Origin::Texture(texture));
                        }
                    }
                }
                Source::Single { texture, sprite } if assets.has(&file(texture)) => {
                    all.insert(sprite.clone(), Origin::Texture(texture.clone()));
                }
                Source::Unstitch { texture, size, regions } if assets.has(&file(texture)) => {
                    let origin = |rect: &[f64; 4]| Origin::Region(texture, *rect, *size);
                    all.extend(regions.iter().map(|(sprite, rect)| (sprite.clone(), origin(rect))));
                }
                Source::Permutations(p) => {
                    for (texture, sprite, palette) in p.all().filter(|p| assets.has(&file(p.0))) {
                        all.insert(name(sprite)?, Origin::Recoloured(p, texture, palette));
                    }
                }
                Source::Single { .. } | Source::Unstitch { .. } => {}
            }
        }
        Ok(all)
    }
}

/// A sprite as the game reads it for an atlas of two dimensions.
#[derive(Debug, Clone)]
pub struct Sprite {
    /// `<namespace>:<path>`.
    pub name: String,
    /// Size of a frame.
    pub width: u32,
    pub height: u32,
    /// The whole file: its frames row by row.
    pub image: Image,
    /// `None`: the file shows a single frame.
    pub animation: Option<Animation>,
    mip: (Strategy, f32),
}

impl Sprite {
    /// The missing texture, under its own name.
    pub fn missing() -> Sprite {
        Sprite::still(MISSING.to_owned(), Image::missing(16))
    }

    fn still(name: String, image: Image) -> Sprite {
        Sprite { name, width: image.width, height: image.height, image, animation: None, mip: Default::default() }
    }

    /// The image, its empty pixels coloured, then `levels` reductions of it, each half the size of the one before.
    pub fn levels(&self, levels: u32) -> Vec<Image> {
        let fill = !split_id(&self.name).1.starts_with("item/");
        crate::mip::generate_filled(self.image.clone(), levels, self.mip.0, self.mip.1, fill)
    }
}

/// Name of the sprite shown for those an atlas does not have.
pub const MISSING: &str = "minecraft:missingno";

/// Every sprite of the atlas `id` (`minecraft:blocks`), the missing texture first. Those that the game does not read
/// are left out, with a line in the log; `Err`: its whole load fails.
pub fn sprites(assets: &Assets, id: &str) -> Result<Vec<Sprite>, String> {
    let atlas = Atlas::load(assets, id);
    let all: Vec<_> = atlas.all(assets)?.into_iter().collect();
    let read = all.into_par_iter().map(|(name, origin)| read(assets, name, origin, id == "minecraft:gui"));
    Ok([Some(Sprite::missing())].into_par_iter().chain(read).flatten().collect())
}

/// `gui`: sprite of the interface, whose stretching is read as well.
fn read(assets: &Assets, name: String, origin: Origin<'_>, gui: bool) -> Option<Sprite> {
    let refused = |why: &str| {
        eprintln!("atlas: sprite {name} left out, {why}");
        None
    };
    let texture = match origin {
        Origin::Texture(texture) => file(&texture),
        // An area out of the image gives a sprite under the name of the missing texture.
        Origin::Region(..) => {
            return Some(Atlas::image(assets, origin).map_or_else(Sprite::missing, |i| Sprite::still(name, i)));
        }
        Origin::Recoloured(..) => {
            let Some(image) = Atlas::image(assets, origin) else {
                return refused("no such palette, or of another size");
            };
            return Some(Sprite::still(name, image));
        }
    };
    let meta = match assets.read(&format!("{texture}.mcmeta")) {
        Some(bytes) => crate::packs::meta_json(&bytes).filter(|meta| conforming(meta, gui)),
        None => Some(Value::Object(Default::default())),
    };
    let Some(meta) = meta else { return refused("non-conforming .mcmeta") };
    let Some(image) = assets.image(&texture) else { return refused("unreadable image") };
    let mip = crate::texture::mip_meta(Some(&meta));
    let Some(section) = meta.get("animation") else { return Some(Sprite { mip, ..Sprite::still(name, image) }) };
    let (width, height) = crate::texture::declared_frame_size(section, image.width, image.height);
    if !image.width.is_multiple_of(width) || !image.height.is_multiple_of(height) {
        return refused("size that is not a multiple of that of a frame");
    }
    let animation = crate::texture::steps(section, (image.width / width) * (image.height / height));
    Some(Sprite { name, width, height, image, animation, mip })
}

/// The game reads what it knows of the `.mcmeta` of a sprite whole: one value it refuses, and it has no sprite.
fn conforming(meta: &Value, gui: bool) -> bool {
    let section = |name: &str, check: fn(&Value) -> bool| meta.get(name).is_none_or(check);
    meta.is_object()
        && section("animation", animation)
        && section("texture", texture)
        && (!gui || section("gui", |gui| optional(gui, "scaling", scaling)))
}

/// `v` is an object, and its field `key` passes `check` if it has one.
fn optional(v: &Value, key: &str, check: impl Fn(&Value) -> bool) -> bool {
    v.is_object() && v.get(key).filter(|v| !v.is_null()).is_none_or(check)
}

fn required(v: &Value, key: &str, check: impl Fn(&Value) -> bool) -> bool {
    v.get(key).is_some_and(check)
}

fn positive(v: &Value) -> bool {
    read_int(v).is_some_and(|n| n > 0)
}

fn natural(v: &Value) -> bool {
    read_int(v).is_some_and(|n| n >= 0)
}

fn animation(v: &Value) -> bool {
    let frame = |f: &Value| natural(f) || (required(f, "index", natural) && optional(f, "time", positive));
    optional(v, "frames", |f| f.as_array().is_some_and(|f| f.iter().all(frame)))
        && ["width", "height", "frametime"].iter().all(|key| optional(v, key, positive))
        && optional(v, "interpolate", Value::is_boolean)
}

fn texture(v: &Value) -> bool {
    ["blur", "clamp"].iter().all(|key| optional(v, key, Value::is_boolean))
        && optional(v, "mipmap_strategy", |s| s.as_str().is_some_and(|s| Strategy::parse(s).is_some()))
        && optional(v, "alpha_cutoff_bias", Value::is_number)
}

fn scaling(v: &Value) -> bool {
    let size = || required(v, "width", positive) && required(v, "height", positive);
    match v.get("type").and_then(Value::as_str) {
        Some("stretch") => true,
        Some("tile") => size(),
        Some("nine_slice") => {
            let int = |v: &Value, key: &str| v.get(key).and_then(read_int);
            let middle = |border: &Value| {
                let side =
                    |key: &str| int(border, key).filter(|n| *n >= 0).or_else(|| read_int(border).filter(|n| *n > 0));
                let between = |a: &str, b: &str, size: &str| Some(side(a)?.wrapping_add(side(b)?) < int(v, size)?);
                between("left", "right", "width") == Some(true) && between("top", "bottom", "height") == Some(true)
            };
            size() && required(v, "border", middle) && optional(v, "stretch_inner", Value::is_boolean)
        }
        _ => false,
    }
}
