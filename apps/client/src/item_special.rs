//! Icons of special models (`docs/specs/items.md`, `minecraft:special` types): heads and
//! skulls, patterned banners, shields, chests, Shulker boxes. The geometry comes from the
//! extracted entity model layers (cubes baked on the CPU), the textures are
//! added to the sheet of the item atlas; the item's transformation (`transformation`
//! in the JSON) then the display of the base model are applied by the atlas.

use hashbrown::HashMap;

use glam::{Mat4, Vec3};
use rc_assets::texture::Image;
use rc_data::{EntityCube, EntityLayer};
use rc_proto::Reader;
use rc_proto::varint::read_varint;

use crate::block_entities::{DYES, dye_rgb};

/// Textures and layers of the special models, loaded at startup.
#[derive(Default)]
pub struct SpecialAssets {
    /// Images (added to the item atlas sheet), by name (`entity/banner/base`).
    pub images: Vec<Image>,
    index: HashMap<String, usize>,
    layers: HashMap<String, EntityLayer>,
    /// Names of the images, in the order of `images` (to find their place in the sheet of the
    /// entities).
    pub names: Vec<String>,
    /// Sherd pattern of each item of the registry (decorated pot), by item id.
    pub sherds: Vec<Option<String>>,
    /// Names of the chest images, by index (first data of a chest layer).
    chests: Vec<String>,
}

/// What is known of a player head.
struct Head {
    /// `textures` property.
    textures: String,
    /// Default skin of its profile.
    default: u8,
    /// The icons asked for both.
    asked: bool,
}

/// Player heads seen, by head identity (`head_data`): read by the entity renderer to request the skin.
static HEADS: std::sync::Mutex<Option<HashMap<u128, Head>>> = std::sync::Mutex::new(None);

/// The icons have no skin any more (new resources): each head asks for its own again the next time it is shown.
pub fn forget_dressed_heads() {
    if let Ok(mut heads) = HEADS.lock() {
        heads.iter_mut().flat_map(HashMap::values_mut).for_each(|head| head.asked = false);
    }
}

/// Remembered `textures` property of a head identity.
pub fn head_textures(key: u128) -> Option<String> {
    HEADS.lock().ok()?.as_ref()?.get(&key).map(|h| h.textures.clone())
}

/// Default skin of a head identity: that of its profile, shown until its skin arrives, or for good if
/// it has none (the identity is then the id of the profile).
pub fn head_default_skin(key: u128) -> u8 {
    let known = HEADS.lock().ok().and_then(|g| Some(g.as_ref()?.get(&key)?.default));
    known.unwrap_or_else(|| crate::entity_render::default_skin(key))
}

/// `profile` component read: (id, username, `textures` property, complete profile, number of
/// properties, texture of the skin patch).
#[allow(clippy::type_complexity)]
pub(crate) fn parse_profile(
    b: &[u8],
) -> Option<(Option<u128>, Option<String>, Option<String>, bool, usize, Option<String>)> {
    let mut r = Reader::new(b);
    let mut uuid = None;
    let mut name = None;
    let full = r.u8().ok()? == 1;
    if full {
        uuid = Some(u128::from_be_bytes(r.take_array().ok()?));
        name = Some(rc_proto::read_str(&mut r, 16).ok()?.to_owned());
    } else {
        if r.u8().ok()? == 1 {
            name = Some(rc_proto::read_str(&mut r, 16).ok()?.to_owned());
        }
        if r.u8().ok()? == 1 {
            uuid = Some(u128::from_be_bytes(r.take_array().ok()?));
        }
    }
    let n = rc_proto::read_len(&mut r, 16).ok()?;
    let mut textures = None;
    for _ in 0..n {
        let name = rc_proto::read_str(&mut r, 64).ok()?;
        let value = rc_proto::read_str(&mut r, 32767).ok()?;
        if r.u8().ok()? == 1 {
            rc_proto::read_str(&mut r, 1024).ok()?;
        }
        if name == "textures" {
            textures = Some(value.to_owned());
        }
    }
    // Skin patch: texture (resource id), cape, elytra, model, each one
    // optional; only the texture matters for a head. Absent (old format): none.
    let patch = match r.u8() {
        Ok(1) => Some(rc_proto::read_str(&mut r, 32767).ok()?.to_owned()),
        _ => None,
    };
    Some((uuid, name, textures, full, n, patch))
}

/// "Dynamic" profile: reduced to a username or an id (only one of the two), without
/// property; resolved later by the profile service.
pub(crate) fn dynamic(full: bool, props: usize, uuid: Option<u128>, name: Option<&str>) -> bool {
    !full && props == 0 && uuid.is_some() != name.is_some()
}

/// Online lookup of a dynamic profile, shared by heads and mannequins: the identity its skin is
/// kept under and what the profile service is asked (`name:<username>` or `id:<32 hex digits>`).
pub(crate) fn profile_lookup(name: Option<&str>, uuid: Option<u128>) -> Option<(u128, String)> {
    match (name, uuid) {
        (Some(n), _) => Some((rc_text::head_hash(&format!("name:{}", n.to_lowercase())), format!("name:{n}"))),
        (_, Some(u)) => Some((u, format!("id:{u:032x}"))),
        _ => None,
    }
}

/// The `profile` component is a dynamic profile (dedicated tooltip line).
pub fn profile_dynamic(b: &[u8]) -> bool {
    parse_profile(b).is_some_and(|(uuid, name, _, full, props, _)| dynamic(full, props, uuid, name.as_deref()))
}

/// Data of a player head: identity (4 words, high word first) if the profile carries the
/// `textures` property, otherwise nothing (default skin). Identity = fingerprint of the property
/// (like placed heads), never the UUID beside it: two heads of one player may carry two skins, both
/// drawn, and neither is the skin that player wears.
pub fn head_data(profile: Option<&[u8]>) -> Vec<u32> {
    let Some(b) = profile else { return Vec::new() };
    let Some((uuid, name, textures, full, props, patch)) = parse_profile(b) else { return Vec::new() };
    let hash = rc_text::head_hash;
    // Id of the profile: its own, otherwise that of an offline player of that name, otherwise the null one.
    let id = uuid.or_else(|| name.as_deref().map(rc_client::offline_uuid)).unwrap_or(0);
    let default = crate::entity_render::default_skin(id);
    // Complete profile or one with properties: skin from the `textures` property. Profile reduced to a username
    // or an id, without property: resolved by the profile service (like the game).
    let (key, spec) = match (patch, textures) {
        // Texture forced by the patch: it replaces the profile's skin (game resource).
        (Some(id), _) => {
            let spec = format!("asset:{id}");
            (hash(&spec), spec)
        }
        (None, Some(t)) => (hash(&t), t),
        (None, None) if dynamic(full, props, uuid, name.as_deref()) => {
            let Some(lookup) = profile_lookup(name.as_deref(), uuid) else { return Vec::new() };
            lookup
        }
        // Profile without textures: default skin drawn from its id (like the game).
        (None, None) => {
            dress_in_default(id, default);
            return (0..4).map(|i| (id >> (96 - 32 * i)) as u32).collect();
        }
    };
    let fresh = HEADS.lock().is_ok_and(|mut g| {
        let head = Head { textures: spec.clone(), default, asked: true };
        g.get_or_insert_with(HashMap::new).insert(key, head).is_none_or(|before| !before.asked)
    });
    // Skin request for the interface icon (world rendering goes through `head_textures`).
    if fresh && let Ok(mut w) = WANTED.lock() {
        if !w.iter().any(|h| h.0 == key) {
            w.push((key, spec));
        }
        dress_in_default(key, default);
    }
    (0..4).map(|i| (key >> (96 - 32 * i)) as u32).collect()
}

/// The icons of this head have this default skin, until another one arrives.
fn dress_in_default(key: u128, skin: u8) {
    if let Ok(mut d) = DEFAULT_HEADS.lock()
        && !d.iter().any(|h| h.0 == key)
    {
        d.push((key, skin));
    }
}

/// Skins requested by item icons (head identity, property or profile to resolve),
/// emptied by the main loop.
static WANTED: std::sync::Mutex<Vec<(u128, String)>> = std::sync::Mutex::new(Vec::new());

/// Heads whose profile has no textures, or whose skin is on its way: (identity, default skin of the
/// profile), emptied by the main loop which sends the default image to the icon atlas.
static DEFAULT_HEADS: std::sync::Mutex<Vec<(u128, u8)>> = std::sync::Mutex::new(Vec::new());

/// Heads to dress in their default skin.
pub fn take_default_heads() -> Vec<(u128, u8)> {
    DEFAULT_HEADS.lock().map(|mut w| std::mem::take(&mut *w)).unwrap_or_default()
}

/// Default skin (64 × 64) of an index of `default_skin`.
pub fn default_skin_image(assets: &rc_assets::Assets, skin: u8) -> Option<Image> {
    let kind = if skin < 9 { "slim" } else { "wide" };
    assets.image(&format!(
        "assets/minecraft/textures/entity/player/{kind}/{}.png",
        crate::entity_render::SKINS[skin as usize % 9]
    ))
}

/// Skin requests pending (once each, until the icons are made again).
pub fn take_wanted() -> Vec<(u128, String)> {
    WANTED.lock().map(|mut w| std::mem::take(&mut *w)).unwrap_or_default()
}

/// Head identity rebuilt from the `head_data` data.
pub fn head_key_of(data: &[u32]) -> Option<u128> {
    (data.len() == 4).then(|| data.iter().fold(0u128, |a, &w| a << 32 | u128::from(w)))
}

const SKULLS: [(&str, &str); 7] = [
    ("minecraft:skeleton_skull#main", "entity/skeleton/skeleton"),
    ("minecraft:wither_skeleton_skull#main", "entity/skeleton/wither_skeleton"),
    ("minecraft:zombie_head#main", "entity/zombie/zombie"),
    ("minecraft:creeper_head#main", "entity/creeper/creeper"),
    ("minecraft:dragon_skull#main", "entity/enderdragon/dragon"),
    ("minecraft:piglin_head#main", "entity/piglin/piglin"),
    ("minecraft:player_head#main", "entity/player/slim/steve"),
];

/// Textures of the copper golem by oxidation level.
const GOLEMS: [&str; 4] = [
    "entity/copper_golem/copper_golem",
    "entity/copper_golem/copper_golem_exposed",
    "entity/copper_golem/copper_golem_weathered",
    "entity/copper_golem/copper_golem_oxidized",
];

const LAYERS: [&str; 15] = [
    "minecraft:standing_banner#main",
    "minecraft:standing_banner#flag",
    "minecraft:shield#main",
    "minecraft:chest#main",
    "minecraft:double_chest_left#main",
    "minecraft:double_chest_right#main",
    "minecraft:shulker_box#main",
    "minecraft:conduit#shell",
    "minecraft:trident#main",
    "minecraft:decorated_pot_base#main",
    "minecraft:decorated_pot_sides#main",
    "minecraft:copper_golem#main",
    "minecraft:copper_golem_running#main",
    "minecraft:copper_golem_sitting#main",
    "minecraft:copper_golem_star#main",
];

/// Image drawn for a texture no resource gives (checkerboard).
pub const MISSING: &str = "rustcraft:missing";

/// Name of the image of a chest texture (`rc_assets::item::chest_textures`): its path, preceded by
/// its namespace unless it is `minecraft`.
pub fn chest_image(texture: &str) -> String {
    match texture.split_once(':') {
        Some((namespace, name)) => format!("{namespace}:entity/chest/{name}"),
        None => format!("entity/chest/{texture}"),
    }
}

impl SpecialAssets {
    pub fn load(assets: &rc_assets::Assets, data: &rc_data::VersionData) -> SpecialAssets {
        let mut names: Vec<String> = SKULLS.iter().map(|s| s.1.to_owned()).collect();
        let chests: Vec<String> = rc_assets::item::chest_textures(assets).iter().map(|t| chest_image(t)).collect();
        names.extend_from_slice(&chests);
        names.push("entity/shulker/shulker".to_owned());
        names.extend(DYES.iter().map(|d| format!("entity/shulker/shulker_{d}")));
        names.extend(["entity/trident/trident".to_owned(), "entity/conduit/base".to_owned()]);
        names.extend(GOLEMS.iter().map(|g| (*g).to_owned()));
        for dir in ["banner", "shield", "decorated_pot"] {
            let prefix = format!("assets/minecraft/textures/entity/{dir}/");
            for p in assets.list(&prefix, ".png") {
                if let Some(n) = p.strip_prefix("assets/minecraft/textures/").and_then(|n| n.strip_suffix(".png")) {
                    names.push(n.to_owned());
                }
            }
        }
        let sherds = data
            .registry("minecraft:item")
            .map(|r| {
                r.entries
                    .iter()
                    .map(|n| {
                        n.strip_prefix("minecraft:").and_then(|n| n.strip_suffix("_pottery_sherd")).map(str::to_owned)
                    })
                    .collect()
            })
            .unwrap_or_default();
        let mut s = SpecialAssets { sherds, chests, ..Default::default() };
        s.index.insert(MISSING.to_owned(), 0);
        s.names.push(MISSING.to_owned());
        s.images.push(Image::missing(16));
        for n in names {
            if s.index.contains_key(&n) {
                continue;
            }
            let id = if n.contains(':') { n.clone() } else { format!("minecraft:{n}") };
            if let Some(img) = rc_assets::texture::load(assets, &id) {
                s.index.insert(n.clone(), s.images.len());
                s.names.push(n);
                s.images.push(img);
            }
        }
        for l in SKULLS.iter().map(|s| s.0).chain(LAYERS) {
            if let Some(layer) = data.entity_layer(l) {
                s.layers.insert(l.to_owned(), layer.clone());
            }
        }
        s
    }
}

impl SpecialAssets {
    /// Copy without the images (already gone into the icon atlas): layers and names only,
    /// for rendering the special models in the world.
    pub fn geometry_only(&self) -> SpecialAssets {
        SpecialAssets {
            images: Vec::new(),
            index: self.index.clone(),
            layers: self.layers.clone(),
            names: self.names.clone(),
            sherds: self.sherds.clone(),
            chests: self.chests.clone(),
        }
    }
}

/// Quad of a special model (item space): vertices, UV in the image, normal, image,
/// ARGB tint.
pub struct SQuad {
    pub pos: [[f32; 3]; 4],
    pub uv: [[f32; 2]; 4],
    pub normal: [f32; 3],
    pub image: usize,
    pub tint: u32,
}

/// Baked face: vertices (model pixels), UV, normal.
type Face = ([[f32; 3]; 4], [[f32; 2]; 4], [f32; 3]);

/// Faces of a cube (`entities.md` part 2 § 1.4), in model pixels, given one by one to `emit`.
fn cube(c: &EntityCube, tex: [u16; 2], mut emit: impl FnMut(Face)) {
    let [x0, y0, z0] = c.from;
    let [w, h, d] = c.size;
    let [gx, gy, gz] = c.grow;
    let (mut xa, mut xb) = (x0 - gx, x0 + w + gx);
    let (ya, yb) = (y0 - gy, y0 + h + gy);
    let (za, zb) = (z0 - gz, z0 + d + gz);
    if c.mirror {
        std::mem::swap(&mut xa, &mut xb);
    }
    let t = [[xa, ya, za], [xb, ya, za], [xb, yb, za], [xa, yb, za]];
    let l = [[xa, ya, zb], [xb, ya, zb], [xb, yb, zb], [xa, yb, zb]];
    let (u, v) = (c.uv[0].trunc(), c.uv[1].trunc());
    let (u0, u1, u2, u22, u3, u4) = (u, u + d, u + d + w, u + d + w + w, u + d + w + d, u + d + w + d + w);
    let (v0, v1, v2) = (v, v + d, v + d + h);
    let tw = f32::from(tex[0]) * c.tex_scale[0];
    let th = f32::from(tex[1]) * c.tex_scale[1];
    #[allow(clippy::type_complexity)]
    let faces: [(u8, [[f32; 3]; 4], [f32; 4], [f32; 3]); 6] = [
        (0, [l[1], l[0], t[0], t[1]], [u1, v0, u2, v1], [0.0, -1.0, 0.0]),
        (1, [t[2], t[3], l[3], l[2]], [u2, v1, u22, v0], [0.0, 1.0, 0.0]),
        (4, [t[0], l[0], l[3], t[3]], [u0, v1, u1, v2], [-1.0, 0.0, 0.0]),
        (2, [t[1], t[0], t[3], t[2]], [u1, v1, u2, v2], [0.0, 0.0, -1.0]),
        (5, [l[1], t[1], t[2], l[2]], [u2, v1, u3, v2], [1.0, 0.0, 0.0]),
        (3, [l[0], l[1], l[2], l[3]], [u3, v1, u4, v2], [0.0, 0.0, 1.0]),
    ];
    for (bit, mut pos, r, n) in faces {
        if c.faces & (1 << bit) == 0 {
            continue;
        }
        let mut uv = [[r[2] / tw, r[1] / th], [r[0] / tw, r[1] / th], [r[0] / tw, r[3] / th], [r[2] / tw, r[3] / th]];
        let mut normal = n;
        if c.mirror {
            pos.reverse();
            uv.reverse();
            if n[0] != 0.0 {
                normal[0] = -n[0];
            }
        }
        emit((pos, uv, normal));
    }
}

/// Matrix of a part: T · Rz · Ry · Rx · S (translation in pixels), with the library's sine and
/// cosine. Not the entity renderer's part chain on purpose: these faces are baked once into the
/// item's geometry, so the exact sine costs nothing and the frames are never shared with a layer.
fn library_part_matrix(p: &[f32; 9]) -> Mat4 {
    Mat4::from_translation(Vec3::new(p[0] / 16.0, p[1] / 16.0, p[2] / 16.0))
        * Mat4::from_rotation_z(p[5])
        * Mat4::from_rotation_y(p[4])
        * Mat4::from_rotation_x(p[3])
        * Mat4::from_scale(Vec3::new(p[6], p[7], p[8]))
}

thread_local! {
    /// Matrices of the parts of the layer being built, kept from one layer to the next: an enchanted
    /// shield or trident on screen is built again at every step of its glint.
    static PART_MATRICES: std::cell::RefCell<Vec<Mat4>> = const { std::cell::RefCell::new(Vec::new()) };
}

impl SpecialAssets {
    /// Quads of a layer with the image named by `image` (its parts put end to end) and the tint
    /// `tint`; `pose` adjusts a part.
    fn layer(&self, name: &str, image: &[&str], tint: u32, pose: &dyn Fn(&str, &mut [f32; 9]), out: &mut Vec<SQuad>) {
        let image = rc_data::ids::with_key(image, |name| self.index.get(name).copied());
        let (Some(l), Some(image)) = (self.layers.get(name), image) else { return };
        PART_MATRICES.with_borrow_mut(|world| {
            world.clear();
            for p in &l.parts {
                let mut q = p.pose;
                pose(&p.name, &mut q);
                let parent = if p.parent == u32::MAX { Mat4::IDENTITY } else { world[p.parent as usize] };
                let m = parent * library_part_matrix(&q);
                world.push(m);
                let rot = Mat4::from_mat3(glam::Mat3::from_mat4(m));
                for c in &p.cubes {
                    cube(c, l.texture, |(pos, uv, n)| {
                        let pos = pos.map(|v| m.transform_point3(Vec3::from(v) / 16.0).to_array());
                        let normal = rot.transform_vector3(Vec3::from(n)).normalize_or_zero().to_array();
                        out.push(SQuad { pos, uv, normal, image, tint });
                    });
                }
            }
        });
    }

    /// Geometry of the special model `kind` (index + 1 in `SPECIAL_KINDS`) and of its data.
    pub fn quads(&self, kind: u16, data: &[u32], out: &mut Vec<SQuad>) {
        let white = 0xffff_ffff;
        let none = |_: &str, _: &mut [f32; 9]| {};
        match kind {
            // Head (kind 0..5) or player head (default skin).
            1 | 2 => {
                let k = if kind == 2 { 6 } else { data.first().map_or(0, |&k| (k as usize).min(5)) };
                let (layer, image) = SKULLS[k];
                self.layer(layer, &[image], white, &none, out);
            }
            // Banner: pole and flag (background), base colour, patterns.
            3 => {
                let flag_x = (-0.0125 + 0.01) * std::f32::consts::PI;
                let wave = move |n: &str, q: &mut [f32; 9]| {
                    if n == "flag" {
                        q[3] = flag_x;
                    }
                };
                self.layer("minecraft:standing_banner#main", &["entity/banner/banner_base"], white, &none, out);
                self.layer("minecraft:standing_banner#flag", &["entity/banner/banner_base"], white, &wave, out);
                let base = data.first().copied().unwrap_or(0);
                self.layer("minecraft:standing_banner#flag", &["entity/banner/base"], dye(base), &wave, out);
                let registry = crate::screens_work::PATTERNS.read().unwrap_or_else(|p| p.into_inner());
                for (p, c) in patterns(data.get(1..).unwrap_or(&[]), &registry) {
                    self.layer("minecraft:standing_banner#flag", &["entity/banner/", p], dye(c), &wave, out);
                }
            }
            // Shield: background (without pattern: own texture), base colour, patterns.
            4 => {
                let base = data.first().copied().unwrap_or(16);
                let registry = crate::screens_work::PATTERNS.read().unwrap_or_else(|p| p.into_inner());
                let mut pats = patterns(data.get(1..).unwrap_or(&[]), &registry).peekable();
                if base >= 16 && pats.peek().is_none() {
                    self.layer("minecraft:shield#main", &["entity/shield/shield_base_nopattern"], white, &none, out);
                    return;
                }
                self.layer("minecraft:shield#main", &["entity/shield/shield_base"], white, &none, out);
                if base < 16 {
                    self.layer("minecraft:shield#main", &["entity/shield/base"], dye(base), &none, out);
                }
                for (p, c) in pats {
                    self.layer("minecraft:shield#main", &["entity/shield/", p], dye(c), &none, out);
                }
            }
            // Chest: texture, lid opening and half fixed by the definition.
            5 => {
                let chosen = self.chests.get(data.first().map_or(0, |&k| k as usize));
                let image = chosen.filter(|n| self.index.contains_key(*n)).map_or(MISSING, String::as_str);
                let half = data.get(2).map_or(0, |&h| (h as usize).min(2));
                let layer =
                    ["minecraft:chest#main", "minecraft:double_chest_left#main", "minecraft:double_chest_right#main"];
                // Straight angle (the chest placed in the world eases it).
                let angle = -f32::from_bits(data.get(1).copied().unwrap_or(0)) * std::f32::consts::FRAC_PI_2;
                let lid = move |n: &str, q: &mut [f32; 9]| {
                    if matches!(n, "lid" | "lock") {
                        q[3] = angle;
                    }
                };
                self.layer(layer[half], &[image], white, &lid, out);
            }
            6 => {
                let c = data.first().copied().unwrap_or(16);
                let dyed = if c < 16 { ["_", DYES[c as usize]] } else { ["", ""] };
                let image = ["entity/shulker/shulker", dyed[0], dyed[1]];
                self.layer("minecraft:shulker_box#main", &image, white, &none, out);
            }
            7 => self.layer("minecraft:conduit#shell", &["entity/conduit/base"], white, &none, out),
            8 => self.layer("minecraft:trident#main", &["entity/trident/trident"], white, &none, out),
            // Decorated pot: base (neck, top, bottom), then each face (back, left, right, front)
            // with the pattern of its sherd; data = item ids + 1 (0: plain face).
            9 => {
                self.layer(
                    "minecraft:decorated_pot_base#main",
                    &["entity/decorated_pot/decorated_pot_base"],
                    white,
                    &none,
                    out,
                );
                const SIDES: [&str; 4] = ["back", "left", "right", "front"];
                for (i, side) in SIDES.into_iter().enumerate() {
                    let sherd = data
                        .get(i)
                        .and_then(|&id| id.checked_sub(1))
                        .and_then(|id| self.sherds.get(id as usize))
                        .and_then(Option::as_deref);
                    let image = match sherd {
                        Some(p) => ["entity/decorated_pot/", p, "_pottery_pattern"],
                        None => ["entity/decorated_pot/", "decorated_pot_side", ""],
                    };
                    let only = move |n: &str, q: &mut [f32; 9]| {
                        if SIDES.contains(&n) && n != side {
                            q[6..9].fill(0.0);
                        }
                    };
                    self.layer("minecraft:decorated_pot_sides#main", &image, white, &only, out);
                }
            }
            // Copper golem statue: pose then oxidation (root laid flat, like the
            // statue model).
            10 => {
                let pose = data.first().map_or(0, |&p| (p as usize).min(3));
                let ox = data.get(1).map_or(0, |&o| (o as usize).min(3));
                let layer = [
                    "minecraft:copper_golem#main",
                    "minecraft:copper_golem_running#main",
                    "minecraft:copper_golem_sitting#main",
                    "minecraft:copper_golem_star#main",
                ][pose];
                let root = |n: &str, q: &mut [f32; 9]| {
                    if n == "root" {
                        q[1] = 0.0;
                        q[5] = std::f32::consts::PI;
                    }
                };
                self.layer(layer, &[GOLEMS[ox]], white, &root, out);
            }
            _ => {}
        }
    }
}

fn dye(d: u32) -> u32 {
    let [r, g, b] = dye_rgb(d.min(15) as u8);
    0xff00_0000 | u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b)
}

/// Patterns encoded `n, (id + 1, colour)…` → (texture name in `registry`, colour), 16 at most.
pub(crate) fn patterns<'a>(
    d: &'a [u32],
    registry: &'a [(String, String, String)],
) -> impl Iterator<Item = (&'a str, u32)> {
    let n = d.first().copied().unwrap_or(0) as usize;
    (0..n.min(16)).filter_map(move |i| {
        let (id, c) = (*d.get(1 + 2 * i)?, *d.get(2 + 2 * i)?);
        let asset = &registry.get(id.checked_sub(1)? as usize)?.1;
        Some((asset.strip_prefix("minecraft:").unwrap_or(asset), c))
    })
}

/// Icon data of a stack (see `StackView::special_data`): item name without
/// namespace, bytes of the `banner_patterns` and `base_color` components.
pub fn data(kind: &str, name: &str, patterns: Option<&[u8]>, base_color: Option<&[u8]>) -> Vec<u32> {
    let dye_of = |prefix: &str| DYES.iter().position(|d| *d == prefix).map(|i| i as u32);
    match kind {
        "minecraft:head" => {
            let k = [
                "skeleton_skull",
                "wither_skeleton_skull",
                "zombie_head",
                "creeper_head",
                "dragon_head",
                "piglin_head",
            ]
            .iter()
            .position(|n| *n == name)
            .unwrap_or(0);
            vec![k as u32]
        }
        "minecraft:banner" | "minecraft:shield" => {
            let base = if kind == "minecraft:banner" {
                dye_of(name.strip_suffix("_banner").unwrap_or("white")).unwrap_or(0)
            } else {
                base_color.and_then(|b| read_varint(&mut Reader::new(b)).ok()).map_or(16, |v| v as u32)
            };
            let mut out = vec![base];
            let mut list = Vec::new();
            if let Some(b) = patterns {
                let mut r = Reader::new(b);
                let n = read_varint(&mut r).unwrap_or(0);
                for _ in 0..n {
                    let Ok(h) = read_varint(&mut r) else { break };
                    if h == 0 {
                        // Pattern written inline: not resolved (rare), read skipped.
                        let (Ok(_), Ok(_)) = (rc_proto::read_str(&mut r, 32767), rc_proto::read_str(&mut r, 32767))
                        else {
                            break;
                        };
                        let _ = read_varint(&mut r);
                        continue;
                    }
                    let Ok(c) = read_varint(&mut r) else { break };
                    list.push((h as u32, c as u32));
                }
            }
            out.push(list.len() as u32);
            out.extend(list.into_iter().flat_map(|(h, c)| [h, c]));
            out
        }

        "minecraft:shulker_box" => vec![name.strip_suffix("_shulker_box").and_then(dye_of).unwrap_or(16)],
        _ => Vec::new(),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// The tests that read the global queue of requested skins empty it: only one at a time,
    /// otherwise one takes the request expected by the other (parallel test threads).
    pub(crate) fn wanted_lock() -> std::sync::MutexGuard<'static, ()> {
        static L: std::sync::Mutex<()> = std::sync::Mutex::new(());
        L.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Banner and shield patterns: texture of each layer in the synchronised registry (its own
    /// namespace dropped, a pack's kept), unknown layers skipped, 16 at most.
    #[test]
    fn pattern_layers_name_their_textures() {
        let entry = |asset: &str| (String::new(), asset.to_owned(), String::new());
        let registry = [entry("minecraft:cross"), entry("pack:wave")];
        let read = |d: &[u32]| patterns(d, &registry).map(|(p, c)| (p.to_owned(), c)).collect::<Vec<_>>();
        assert_eq!(read(&[3, 2, 5, 9, 1, 1, 0]), [("pack:wave".to_owned(), 5), ("cross".to_owned(), 0)]);
        assert_eq!((read(&[]), read(&[2, 0, 0])), (Vec::new(), Vec::new()));
        let many: Vec<u32> = std::iter::once(20).chain([1, 0].repeat(20)).collect();
        assert_eq!(read(&many).len(), 16);
    }

    /// Every special model gives the same quads when it is built again after the others (the part
    /// matrices are kept between layers), with the textures its data name. Without an installed game:
    /// skipped.
    #[test]
    fn special_models_are_built_alike_after_one_another() {
        let installed = rc_data::locate(rc_data::game::VERSION).ok();
        let installed = installed.and_then(|i| rc_assets::Assets::for_install(&i.client_jar, &[], None).ok());
        let (assets, data) = (rc_testdata::need(installed, "installed game"), rc_testdata::version_data());
        let (Some(assets), Some(data)) = (assets, data) else { return };
        let special = SpecialAssets::load(&assets, &data);
        let sherd = |name: &str| {
            let found = special.sherds.iter().position(|s| s.as_deref() == Some(name));
            found.expect("sherd") as u32 + 1
        };
        let pot = [sherd("angler"), 0, 0, sherd("skull")];
        let models: [(u16, &[u32], &str); 13] = [
            (1, &[4], "entity/enderdragon/dragon"),
            (2, &[], "entity/player/slim/steve"),
            (3, &[14, 0], "entity/banner/base"),
            (4, &[16, 0], "entity/shield/shield_base_nopattern"),
            (4, &[3, 0], "entity/shield/base"),
            (5, &[0], &format!("entity/chest/{}", rc_assets::item::CHEST_TEXTURES[0])),
            (6, &[14], "entity/shulker/shulker_red"),
            (6, &[16], "entity/shulker/shulker"),
            (7, &[], "entity/conduit/base"),
            (8, &[], "entity/trident/trident"),
            (9, &pot, "entity/decorated_pot/angler_pottery_pattern"),
            (9, &pot, "entity/decorated_pot/decorated_pot_side"),
            (10, &[2, 3], "entity/copper_golem/copper_golem_oxidized"),
        ];
        let build = |(kind, data, texture): (u16, &[u32], &str)| {
            let mut quads = Vec::new();
            special.quads(kind, data, &mut quads);
            assert!(quads.iter().any(|q| special.names[q.image] == texture), "kind {kind} without {texture}");
            let bits = |q: &SQuad| {
                let floats = q.pos.iter().flatten().chain(q.uv.iter().flatten()).chain(&q.normal);
                (floats.map(|f| f.to_bits()).collect::<Vec<_>>(), q.image, q.tint)
            };
            quads.iter().map(bits).collect::<Vec<_>>()
        };
        let first = models.map(build);
        assert!(first == models.map(build));
    }

    /// "Dynamic profile" tooltip: username alone or id alone, without property.
    #[test]
    fn dynamic_profiles() {
        let partial = |name: Option<&str>, uuid: Option<u128>, props: u8| {
            let mut b = vec![0];
            match name {
                Some(n) => {
                    b.push(1);
                    rc_proto::write_str(&mut b, n);
                }
                None => b.push(0),
            }
            match uuid {
                Some(u) => {
                    b.push(1);
                    b.extend_from_slice(&u.to_be_bytes());
                }
                None => b.push(0),
            }
            b.push(props);
            for _ in 0..props {
                rc_proto::write_str(&mut b, "textures");
                rc_proto::write_str(&mut b, "v");
                b.push(0);
            }
            b
        };
        assert!(profile_dynamic(&partial(Some("Steve"), None, 0)));
        assert!(profile_dynamic(&partial(None, Some(7), 0)));
        assert!(!profile_dynamic(&partial(Some("Steve"), Some(7), 0)));
        assert!(!profile_dynamic(&partial(Some("Steve"), None, 1)));
        assert!(!profile_dynamic(&partial(None, None, 0)));
        let mut full = vec![1];
        full.extend_from_slice(&7u128.to_be_bytes());
        rc_proto::write_str(&mut full, "Steve");
        full.push(0);
        assert!(!profile_dynamic(&full));
    }

    /// Profile reduced to a username: head identity and `name:…` resolution request.
    #[test]
    fn name_only_profile_is_resolved_by_service() {
        let _q = wanted_lock();
        // Not complete, username "Notch", no id, no property.
        let b = [0u8, 1, 5, b'N', b'o', b't', b'c', b'h', 0, 0];
        let d = head_data(Some(&b));
        assert_eq!(d.len(), 4);
        let key = head_key_of(&d).expect("identity");
        assert_eq!(head_textures(key).as_deref(), Some("name:Notch"));
        assert!(take_wanted().iter().any(|(k, s)| *k == key && s == "name:Notch"));
    }

    /// Skin patch of the profile: its texture replaces the skin (game resource, never the
    /// profile service), identity specific to the texture.
    #[test]
    fn skin_patch_forces_the_texture() {
        let _q = wanted_lock();
        let id = b"minecraft:entity/player/wide/alex";
        let mut b = vec![0u8, 1, 5, b'P', b'a', b't', b'c', b'h', 0, 0, 1, id.len() as u8];
        b.extend(id);
        b.extend([0, 0, 0]);
        let d = head_data(Some(&b));
        let key = head_key_of(&d).expect("identity");
        assert_eq!(head_textures(key).as_deref(), Some("asset:minecraft:entity/player/wide/alex"));
        assert!(take_wanted().iter().any(|(k, s)| *k == key && s == "asset:minecraft:entity/player/wide/alex"));
        // Same profile without patch: resolved by username.
        let plain = head_data(Some(&b[..10]));
        assert_ne!(head_key_of(&plain), Some(key));
    }

    /// Two heads of one UUID with two `textures` properties: two identities, each skin asked once and
    /// kept beside the other, under neither the player's own identity.
    #[test]
    fn heads_of_one_player_keep_their_own_skins() {
        let _q = wanted_lock();
        let head = |textures: &str| {
            let mut b = vec![1u8];
            b.extend_from_slice(&0x5eed_u128.to_be_bytes());
            rc_proto::write_str(&mut b, "Steve");
            b.push(1);
            rc_proto::write_str(&mut b, "textures");
            rc_proto::write_str(&mut b, textures);
            b.push(0);
            head_key_of(&head_data(Some(&b))).expect("identity")
        };
        let (old, new) = (head("b2xk"), head("bmV3"));
        assert_eq!((head("b2xk"), head("bmV3")), (old, new));
        assert!(old != new && old != 0x5eed && new != 0x5eed);
        assert_eq!((head_textures(old).as_deref(), head_textures(new).as_deref()), (Some("b2xk"), Some("bmV3")));
        let mut asked = take_wanted();
        asked.retain(|(key, _)| [old, new].contains(key));
        assert_eq!(asked, [(old, "b2xk".to_owned()), (new, "bmV3".to_owned())]);
    }

    /// Skin on its way: the icon is dressed in the default one of the profile meanwhile, drawn from its id,
    /// otherwise from its name, otherwise from the null id.
    #[test]
    fn head_waits_in_the_default_skin_of_its_profile() {
        let _q = wanted_lock();
        let default = crate::entity_render::default_skin;
        // Username "Waits" alone, then with a property that is no skin.
        let name = [0u8, 1, 5, b'W', b'a', b'i', b't', b's', 0];
        let by_name = head_key_of(&head_data(Some(&[&name[..], &[0]].concat()))).expect("identity");
        let offline = rc_client::offline_uuid("Waits");
        assert!(by_name != offline && default(offline) != default(by_name));
        assert_eq!(head_default_skin(by_name), default(offline));
        assert!(take_default_heads().contains(&(by_name, default(offline))));
        let other = head_data(Some(&[&name[..], &[1, 1, b'a', 1, b'b', 0]].concat()));
        assert_eq!(head_key_of(&other), Some(offline));
        // Nothing at all: still a profile, whose skin is not that of a head without one.
        assert_eq!(head_key_of(&head_data(Some(&[0, 0, 0, 0]))), Some(0));
        assert!(head_data(None).is_empty());
    }

    /// Complete profile without `textures` property: default skin of the UUID, nothing to request
    /// from the profile service.
    #[test]
    fn full_profile_without_textures_gets_uuid_default() {
        let _q = wanted_lock();
        let mut b = vec![1u8];
        b.extend([0u8; 15]);
        b.push(7);
        b.extend([3, b'a', b'b', b'c', 0]);
        let d = head_data(Some(&b));
        assert_eq!(head_key_of(&d), Some(7));
        assert!(take_wanted().iter().all(|(k, _)| *k != 7));
        assert!(take_default_heads().contains(&(7, crate::entity_render::default_skin(7))));
    }
}
