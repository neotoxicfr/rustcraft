//! Maps (S8, `docs/specs/maps.md`): map data (`data/minecraft/maps/<n>.dat`,
//! last number `maps/last_id.dat`), blank map used, colours sampled around the
//! player holding it (average of the colours per scale cell, relief,
//! water, Nether ceiling), markers (player, off-map, banners, targets of exploration
//! maps), `map_item_data` packets (modified rectangle, markers every 5
//! updates), enlarging and locking post-processing, exploration maps.

use std::path::Path;

use hashbrown::HashMap;

use rc_client::Event;
use rc_proto::nbt::Nbt;
use rc_packets::map::{MapDecoration, MapItemData, MapPatch};
use smallvec::SmallVec;

use crate::commands::snbt::{java_order_in, java_table_grown};
use crate::items::{component, remove_component, set_component};
use crate::player::Stack;
use crate::server::Server;

/// Useful map colours.
const NONE: u8 = 0;
const WATER: u8 = 12;
const DIRT: u8 = 10;
const STONE: u8 = 11;
const COLOR_ORANGE: u8 = 15;
const COLOR_BROWN: u8 = 26;
/// Brightnesses.
const LOW: u8 = 0;
const NORMAL: u8 = 1;
const HIGH: u8 = 2;
const LOWEST: u8 = 3;

/// Most chunks a held map loads in one tick: their reading stays short on the server's thread.
const CHUNKS_ASKED_PER_TICK: usize = 4;

/// Map item: the filled map and the 16 exploration maps (treasure, mansion…) are
/// all the same kind of item in game 26.3; these are exactly the identifiers ending in
/// `_map` (the blank map, `minecraft:map`, is another item).
pub(crate) fn is_map_item(id: &str) -> bool {
    id.ends_with("_map")
}

fn packed(color: u8, b: u8) -> u8 {
    color << 2 | (b & 3)
}

// The `exploration_map` function of loot tables and trades.
mod exploration;
pub(crate) use exploration::ExplorationSettings;

// Maps held in item frames: their markers, the file's frame list, the data sent.
mod frames;
pub(crate) use frames::FramedMap;
pub use frames::MapFrame;

// Marker counting, Nether spin of banner and target markers, banner replaced by a changed one.
#[cfg(test)]
mod marker_tests;
#[cfg(test)]
mod tests_ecarts_m09;

// Order of the banners and frames in the file, locked copy, clicks that count for nothing.
#[cfg(test)]
mod table_order_tests;

#[derive(Debug, Clone, PartialEq)]
pub struct Deco {
    pub kind: String,
    pub x: i8,
    pub y: i8,
    pub rot: u8,
    pub name: Option<Nbt>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Banner {
    pub pos: [i32; 3],
    pub color: String,
    pub name: Option<Nbt>,
}

/// What came of a map used on a block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BannerUse {
    /// Not a banner: the click goes on.
    NotABanner,
    /// Banner noted or taken off, or map without data: the use counts.
    Done,
    /// Banner off the map, or too many markers: the click ends there and counts for nothing.
    Refused,
}

/// Capacity of a new Java hash table.
const NEW_TABLE: usize = 16;

/// Capacity of a Java hash table created as the copy of one holding `len` keys.
fn copied_table(len: usize) -> usize {
    if len == 0 { NEW_TABLE } else { (len * 4).div_ceil(3).next_power_of_two() }
}

/// Order in which a Java hash table of capacity `cap` walks `keys`, given in the order they were
/// added.
fn table_order(keys: &[String], cap: usize) -> Vec<usize> {
    java_order_in(&keys.iter().map(String::as_str).collect::<Vec<_>>(), cap)
}

impl Banner {
    fn id(&self) -> String {
        format!("banner-{},{},{}", self.pos[0], self.pos[1], self.pos[2])
    }
}

/// Tracking of the player holding the map.
#[derive(Debug, Clone)]
pub struct Holding {
    /// Key of the player's marker.
    name: String,
    /// The player entity it stands for has left the game (gone, or replaced at a respawn): dropped
    /// at the map's next tick, never used again.
    gone: bool,
    dirty_data: bool,
    min: (i32, i32),
    max: (i32, i32),
    dirty_deco: bool,
    tick: i32,
    pub step: i32,
}

impl Holding {
    fn new(name: &str) -> Holding {
        let name = name.to_owned();
        Holding { name, gone: false, dirty_data: true, min: (0, 0), max: (127, 127), dirty_deco: true, tick: 0, step: 0 }
    }
}

/// A player in game as a map sees it: where it stands, whether it has the map on it (hotbar, main
/// storage, armour, off hand, body, saddle), whether what it wears hides it from the others on maps.
#[derive(Debug, Clone)]
struct InGame {
    uuid: u128,
    name: String,
    world: String,
    pos: [f64; 2],
    yaw: f32,
    carries: bool,
    hidden: bool,
}

#[derive(Debug, Clone)]
pub struct MapData {
    pub cx: i32,
    pub cz: i32,
    pub dim: String,
    pub scale: u8,
    pub colors: Vec<u8>,
    pub tracking: bool,
    pub unlimited: bool,
    pub locked: bool,
    pub banners: Vec<Banner>,
    /// Frames holding it (one per block), in the order they were added.
    pub frames: Vec<MapFrame>,
    /// Capacities of the game's hash tables of banners and of frames: with their keys, they give
    /// the order of both lists in the file, which is the order their markers are read back in,
    /// hence which of two overlapping markers is drawn on top.
    banner_table: usize,
    frame_table: usize,
    pub decorations: Vec<(String, Deco)>,
    pub tracked: i32,
    /// Players carrying it: UUID, sending state specific to each.
    pub holding: Vec<(u128, Holding)>,
    pub dirty: bool,
}

impl MapData {
    /// Centre aligned to the grid of the map size.
    pub fn fresh(x: f64, z: f64, scale: u8, tracking: bool, unlimited: bool, dim: &str) -> MapData {
        let size = 128 * (1i32 << scale);
        let ax = ((x + 64.0) / f64::from(size)).floor() as i32;
        let az = ((z + 64.0) / f64::from(size)).floor() as i32;
        MapData {
            cx: ax * size + size / 2 - 64,
            cz: az * size + size / 2 - 64,
            dim: dim.to_owned(),
            scale,
            colors: vec![0; 16384],
            tracking,
            unlimited,
            locked: false,
            banners: Vec::new(),
            frames: Vec::new(),
            banner_table: NEW_TABLE,
            frame_table: NEW_TABLE,
            decorations: Vec::new(),
            tracked: 0,
            holding: Vec::new(),
            dirty: true,
        }
    }

    /// Marker types counted in `tracked` (the count that caps new banners): players, frames,
    /// the two plain markers and banners. The targets of exploration maps (crosses, points and
    /// every structure icon) are not counted.
    fn counts_as_tracked(kind: &str) -> bool {
        let name = kind.strip_prefix("minecraft:").unwrap_or(kind);
        matches!(name, "player" | "player_off_map" | "player_off_limits" | "frame" | "red_marker" | "blue_marker")
            || name.starts_with("banner_")
    }

    /// Records `banner` and its marker at block coordinates (`x`, `z`). A banner already
    /// recorded at the same position (same id) is replaced, like the marker under its key.
    fn put_banner(&mut self, banner: Banner, game_time: Option<i64>, x: f64, z: f64) {
        let kind = format!("minecraft:banner_{}", banner.color);
        self.add_deco(&kind, game_time, &banner.id(), x, z, 180.0, banner.name.clone());
        match self.banners.iter().position(|b| b.pos == banner.pos) {
            Some(i) => self.banners[i] = banner,
            None => {
                self.banners.push(banner);
                self.banner_table = java_table_grown(self.banner_table, self.banners.len());
            }
        }
    }

    /// The marker cap is passed: no banner is noted any more, no frame takes the map.
    pub(crate) fn too_many_markers(&self) -> bool {
        self.tracked > 256
    }

    /// The banners in the order the game's table walks them.
    fn banners_in_table_order(&self) -> impl Iterator<Item = &Banner> {
        let keys: Vec<String> = self.banners.iter().map(Banner::id).collect();
        table_order(&keys, self.banner_table).into_iter().map(|i| &self.banners[i])
    }

    /// Sending state of the carrier `who`, named `name` (created on first carry).
    fn holding_of(&mut self, who: u128, name: &str) -> &mut Holding {
        let i = match self.holding.iter().position(|(uuid, h)| *uuid == who && !h.gone) {
            Some(i) => i,
            None => {
                self.holding.push((who, Holding::new(name)));
                self.holding.len() - 1
            }
        };
        &mut self.holding[i].1
    }

    /// The map ticks on player `me` (`players`: those in game, `me` among them), carried by it or
    /// shown to it by a frame (`framed`), like the game: `me` becomes a carrier, and every
    /// carrier's marker is brought up to date. One that left the game or no longer has the map
    /// (whoever a frame shows it to keeps it) is dropped with its marker, and the carrier after it
    /// waits for the next tick. Whoever wears an item that hides it has no marker for the others.
    fn carriers_tick(&mut self, me: u128, players: &[InGame], framed: bool, game_time: i64) {
        let Some(ticking) = players.iter().find(|p| p.uuid == me) else { return };
        self.holding_of(me, &ticking.name);
        if !ticking.carries {
            self.remove_deco(&ticking.name);
        }
        let mut i = 0;
        while let Some((uuid, h)) = self.holding.get(i) {
            let in_game = players.iter().find(|p| p.uuid == *uuid && !h.gone);
            match in_game.filter(|p| framed || p.carries) {
                Some(p) if !framed && p.world == self.dim && self.tracking => {
                    self.add_deco("minecraft:player", Some(game_time), &p.name, p.pos[0], p.pos[1], f64::from(p.yaw), None);
                }
                Some(_) => {}
                None => {
                    let (_, h) = self.holding.remove(i);
                    self.remove_deco(&h.name);
                }
            }
            if let Some(p) = in_game.filter(|p| p.uuid != me && p.hidden) {
                self.remove_deco(&p.name);
            }
            i += 1;
        }
    }

    fn remove_deco(&mut self, key: &str) {
        if let Some(i) = self.decorations.iter().position(|d| d.0 == key) {
            let (_, d) = self.decorations.remove(i);
            if Self::counts_as_tracked(&d.kind) {
                self.tracked -= 1;
            }
        }
        for (_, h) in &mut self.holding {
            h.dirty_deco = true;
        }
    }

    fn clamp_coord(d: f32) -> i8 {
        if d <= -63.0 {
            -128
        } else if d >= 63.0 {
            127
        } else {
            (f64::from(d * 2.0) + 0.5) as i32 as i8
        }
    }

    fn inside(xd: f32, yd: f32) -> bool {
        (-63.0..=63.0).contains(&xd) && (-63.0..=63.0).contains(&yd)
    }

    /// Marker rotation, in sixteenths of a turn. On a map of the Nether, a marker placed while
    /// the game runs (`game_time` given) spins with the game time whatever its `yaw`; a marker
    /// read back from the save (`None`) keeps its angle.
    fn rotation(&self, game_time: Option<i64>, yaw: f64) -> u8 {
        if let Some(t) = game_time
            && self.dim == "minecraft:the_nether"
        {
            let s = (t / 10) as i32;
            return ((s.wrapping_mul(s).wrapping_mul(34_187_121).wrapping_add(s.wrapping_mul(121)) >> 15) & 15) as u8;
        }
        let a = if yaw < 0.0 { yaw - 8.0 } else { yaw + 8.0 };
        (a * 16.0 / 360.0) as i32 as i8 as u8
    }

    /// Adding a map marker (`game_time`: see `rotation`).
    #[allow(clippy::too_many_arguments)]
    fn add_deco(&mut self, kind: &str, game_time: Option<i64>, key: &str, x: f64, z: f64, yaw: f64, name: Option<Nbt>) {
        let s = (1i32 << self.scale) as f32;
        let xd = (x - f64::from(self.cx)) as f32 / s;
        let yd = (z - f64::from(self.cz)) as f32 / s;
        let (cxd, cyd) = (Self::clamp_coord(xd), Self::clamp_coord(yd));
        let ty = if kind == "minecraft:player" {
            if Self::inside(xd, yd) {
                Some(kind.to_owned())
            } else if xd.abs() < 320.0 && yd.abs() < 320.0 {
                Some("minecraft:player_off_map".to_owned())
            } else if self.unlimited {
                Some("minecraft:player_off_limits".to_owned())
            } else {
                None
            }
        } else if !Self::inside(xd, yd) && !self.unlimited {
            None
        } else {
            Some(kind.to_owned())
        };
        let Some(ty) = ty else {
            self.remove_deco(key);
            return;
        };
        let rot = self.rotation(game_time, yaw);
        let d = Deco { kind: ty, x: cxd, y: cyd, rot, name };
        let prev = match self.decorations.iter().position(|e| e.0 == key) {
            Some(i) => Some(std::mem::replace(&mut self.decorations[i].1, d.clone())),
            None => {
                self.decorations.push((key.to_owned(), d.clone()));
                None
            }
        };
        if prev.as_ref() != Some(&d) {
            if prev.as_ref().is_some_and(|p| Self::counts_as_tracked(&p.kind)) {
                self.tracked -= 1;
            }
            if Self::counts_as_tracked(&d.kind) {
                self.tracked += 1;
            }
            for (_, h) in &mut self.holding {
                h.dirty_deco = true;
            }
        }
    }

    fn set_color(&mut self, x: i32, y: i32, c: u8) {
        self.colors[(x + y * 128) as usize] = c;
        self.dirty = true;
        for (_, h) in &mut self.holding {
            if h.dirty_data {
                h.min = (h.min.0.min(x), h.min.1.min(y));
                h.max = (h.max.0.max(x), h.max.1.max(y));
            } else {
                h.dirty_data = true;
                h.min = (x, y);
                h.max = (x, y);
            }
        }
    }

    fn update_color(&mut self, x: i32, y: i32, c: u8) -> bool {
        if self.colors[(x + y * 128) as usize] != c {
            self.set_color(x, y, c);
            true
        } else {
            false
        }
    }

    pub fn to_nbt(&self) -> Nbt {
        let banners: Vec<Nbt> = self
            .banners_in_table_order()
            .map(|b| {
                let mut f =
                    vec![("pos".into(), Nbt::IntArray(b.pos.to_vec())), ("color".into(), Nbt::String(b.color.clone()))];
                if let Some(n) = &b.name {
                    f.push(("name".into(), n.clone()));
                }
                Nbt::Compound(f)
            })
            .collect();
        let data = Nbt::Compound(vec![
            ("dimension".into(), Nbt::String(self.dim.clone())),
            ("xCenter".into(), Nbt::Int(self.cx)),
            ("zCenter".into(), Nbt::Int(self.cz)),
            ("scale".into(), Nbt::Byte(self.scale as i8)),
            ("colors".into(), Nbt::ByteArray(self.colors.clone())),
            ("trackingPosition".into(), Nbt::Byte(i8::from(self.tracking))),
            ("unlimitedTracking".into(), Nbt::Byte(i8::from(self.unlimited))),
            ("locked".into(), Nbt::Byte(i8::from(self.locked))),
            ("banners".into(), Nbt::List(banners)),
            ("frames".into(), Nbt::List(self.frames_in_table_order().map(|f| f.to_nbt()).collect())),
        ]);
        Nbt::Compound(vec![("data".into(), data), ("DataVersion".into(), Nbt::Int(crate::chunk::DATA_VERSION))])
    }

    pub fn from_nbt(root: &Nbt) -> Option<MapData> {
        let d = root.get("data")?;
        let i = |k: &str| crate::nbtio::int(d, k);
        let flag = |k: &str, def: bool| i(k).map_or(def, |v| v != 0);
        let mut m = MapData {
            cx: i("xCenter")? as i32,
            cz: i("zCenter")? as i32,
            dim: d.get("dimension").and_then(Nbt::as_str).unwrap_or("minecraft:overworld").to_owned(),
            scale: i("scale").unwrap_or(0).clamp(0, 4) as u8,
            colors: vec![0; 16384],
            tracking: flag("trackingPosition", true),
            unlimited: flag("unlimitedTracking", false),
            locked: flag("locked", false),
            banners: Vec::new(),
            frames: Vec::new(),
            banner_table: NEW_TABLE,
            frame_table: NEW_TABLE,
            decorations: Vec::new(),
            tracked: 0,
            holding: Vec::new(),
            dirty: false,
        };
        if let Some(Nbt::ByteArray(c)) = d.get("colors")
            && c.len() == 16384
        {
            m.colors = c.clone();
        }
        for b in crate::nbtio::list(d.get("banners")) {
            let pos = match b.get("pos") {
                Some(Nbt::IntArray(a)) if a.len() == 3 => [a[0], a[1], a[2]],
                _ => continue,
            };
            let banner = Banner {
                pos,
                color: b.get("color").and_then(Nbt::as_str).unwrap_or("white").to_owned(),
                name: b.get("name").cloned(),
            };
            m.put_banner(banner, None, f64::from(pos[0]), f64::from(pos[2]));
        }
        m.read_frames(crate::nbtio::list(d.get("frames")));
        Some(m)
    }

    /// The markers a stack carries (`map_decorations`: exploration targets…) added when the map
    /// lacks them.
    fn add_static_decorations(&mut self, stack: &Stack, game_time: Option<i64>) {
        let Some(Nbt::Compound(statics)) = component(stack, "minecraft:map_decorations") else { return };
        for (key, e) in statics {
            if self.decorations.iter().any(|d| d.0 == *key) {
                continue;
            }
            let ty = e.get("type").and_then(Nbt::as_str).unwrap_or("minecraft:target_x").to_owned();
            let coordinate = |k: &str| match e.get(k) {
                Some(Nbt::Double(v)) => *v,
                Some(v) => v.as_i64().unwrap_or(0) as f64,
                None => 0.0,
            };
            let rot = match e.get("rotation") {
                Some(Nbt::Float(v)) => f64::from(*v),
                _ => 0.0,
            };
            self.add_deco(&ty, game_time, key, coordinate("x"), coordinate("z"), rot, None);
        }
    }
}

/// All maps of the world (independent of dimensions).
#[derive(Debug, Default)]
pub struct Maps {
    pub maps: HashMap<i32, MapData>,
    pub absent: hashbrown::HashSet<i32>,
    pub last_id: Option<i32>,
    pub last_id_dirty: bool,
}

fn maps_dir(world: &Path) -> std::path::PathBuf {
    world.join("data").join("minecraft").join("maps")
}

impl Maps {
    /// Scale of a loaded map (`None`: unknown).
    pub fn scale_of(&self, id: i32) -> Option<u8> {
        self.maps.get(&id).map(|m| m.scale)
    }

    /// Loaded map (read on demand).
    fn get(&mut self, world: &Path, id: i32) -> Option<&mut MapData> {
        if !self.maps.contains_key(&id) && !self.absent.contains(&id) {
            let path = maps_dir(world).join(format!("{id}.dat"));
            let root = crate::saved_data::read(&path, rc_datafix::SavedData::MapData);
            match root.as_ref().and_then(MapData::from_nbt) {
                Some(m) => {
                    self.maps.insert(id, m);
                }
                None => {
                    self.absent.insert(id);
                }
            }
        }
        self.maps.get_mut(&id)
    }

    /// Next number.
    fn next_id(&mut self, world: &Path) -> i32 {
        if self.last_id.is_none() {
            let path = maps_dir(world).join("last_id.dat");
            let v = crate::saved_data::read(&path, rc_datafix::SavedData::MapIndex)
                .and_then(|r| r.get("data").and_then(|d| crate::nbtio::int(d, "map")))
                .unwrap_or(-1) as i32;
            self.last_id = Some(v);
        }
        let id = self.last_id.unwrap_or(-1) + 1;
        self.last_id = Some(id);
        self.last_id_dirty = true;
        self.absent.remove(&id);
        id
    }

    /// The pending enlarging or locking of a crafted map, done on the stack itself (what a
    /// click takes, or a crafter's result): false when nothing was pending.
    pub(crate) fn post_process_stack(&mut self, world: &Path, s: &mut Stack) -> bool {
        let Some(kind) = component(s, "minecraft:map_post_processing").and_then(Nbt::as_i64) else { return false };
        remove_component(s, "minecraft:map_post_processing");
        if let Some(id) = component(s, "minecraft:map_id").and_then(Nbt::as_i64)
            && let Some(new) = self.post(world, id as i32, kind == 1)
        {
            set_component(s, "minecraft:map_id", Nbt::Int(new));
        }
        true
    }

    /// Map enlarging / map locking: new map, number returned.
    fn post(&mut self, world: &Path, id: i32, scale: bool) -> Option<i32> {
        let m = self.get(world, id)?.clone();
        let new = if scale {
            MapData::fresh(f64::from(m.cx), f64::from(m.cz), (m.scale + 1).min(4), m.tracking, m.unlimited, &m.dim)
        } else {
            let mut n = MapData::fresh(0.0, 0.0, m.scale, m.tracking, m.unlimited, &m.dim);
            n.cx = m.cx;
            n.cz = m.cz;
            n.locked = true;
            // Copied table to table: the copy receives them in the order the original walks them.
            n.banners = m.banners_in_table_order().cloned().collect();
            n.banner_table = copied_table(n.banners.len());
            n.decorations = m.decorations.clone();
            n.tracked = m.tracked;
            n.colors = m.colors.clone();
            n
        };
        let nid = self.next_id(world);
        self.maps.insert(nid, new);
        Some(nid)
    }
}

impl Server {
    /// Loaded map (read on demand).
    pub(crate) fn map_get(&mut self, id: i32) -> Option<&mut MapData> {
        self.maps.get(&self.world, id)
    }

    /// `Maps::post_process_stack` in this world.
    pub(crate) fn map_post_process_stack(&mut self, s: &mut Stack) -> bool {
        self.maps.post_process_stack(&self.world, s)
    }

    /// New map; returns its number.
    pub(crate) fn map_create(&mut self, x: f64, z: f64, scale: u8, tracking: bool, unlimited: bool) -> i32 {
        let m = MapData::fresh(x, z, scale, tracking, unlimited, &self.dim.name.clone());
        let id = self.maps.next_id(&self.world);
        self.maps.maps.insert(id, m);
        id
    }

    /// Maps to write (modified) and last number.
    pub(crate) fn maps_save_jobs(&mut self, jobs: &mut Vec<crate::save::Job>) {
        let dir = maps_dir(&self.world);
        let dirty: Vec<i32> = self.maps.maps.iter().filter(|(_, m)| m.dirty).map(|(k, _)| *k).collect();
        if (!dirty.is_empty() || self.maps.last_id_dirty) && std::fs::create_dir_all(&dir).is_err() {
            return;
        }
        for id in dirty {
            if let Some(m) = self.maps.maps.get_mut(&id) {
                m.dirty = false;
                let nbt = crate::nbtio::encode_root(&m.to_nbt());
                jobs.push(crate::save::Job::Dat { path: dir.join(format!("{id}.dat")), nbt, backup: false });
            }
        }
        if self.maps.last_id_dirty {
            self.maps.last_id_dirty = false;
            let root = Nbt::Compound(vec![
                ("data".into(), Nbt::Compound(vec![("map".into(), Nbt::Int(self.maps.last_id.unwrap_or(-1)))])),
                ("DataVersion".into(), Nbt::Int(crate::chunk::DATA_VERSION)),
            ]);
            jobs.push(crate::save::Job::Dat {
                path: dir.join("last_id.dat"),
                nbt: crate::nbtio::encode_root(&root),
                backup: false,
            });
        }
    }

    // ---------- Use ----------

    /// Filled map centred on the player (scale 0, tracking).
    pub(crate) fn empty_map_use(&mut self, slot: usize) -> bool {
        let Some(s) = self.slots[slot].clone() else { return false };
        if s.id != "minecraft:map" {
            return false;
        }
        let creative = self.game_mode == 1;
        if !creative && let Some(st) = &mut self.slots[slot] {
            st.count -= 1;
            if st.count <= 0 {
                self.slots[slot] = None;
            }
        }
        // Sound attached to the player (it follows them).
        self.entity_sound(self.player_id, "minecraft:ui.cartography_table.take_result", 7, 1.0, 1.0);
        let (bx, bz) = (self.pos[0].floor(), self.pos[2].floor());
        let id = self.map_create(bx, bz, 0, true, false);
        let mut map = Stack { id: "minecraft:filled_map".into(), count: 1, components: None };
        set_component(&mut map, "minecraft:map_id", Nbt::Int(id));
        if self.slots[slot].is_none() {
            self.slots[slot] = Some(map);
        } else if !self.proj_give(map.clone()) {
            self.drop_from_player(map, false);
        }
        self.broadcast_menus();
        true
    }

    /// Map of slot `slot` used on block `p`: a banner there is noted, or taken off if it was.
    pub(crate) fn map_use_on_banner(&mut self, slot: usize, p: [i32; 3]) -> BannerUse {
        let name = self.state_name(self.st(p)).to_owned();
        if !self.block_tag_by_name("minecraft:banners", &name) {
            return BannerUse::NotABanner;
        }
        let map_id = self.slots[slot].as_ref().and_then(|s| component(s, "minecraft:map_id")).and_then(Nbt::as_i64);
        let Some(id) = map_id else { return BannerUse::Done };
        let be = self.block_entity(p).cloned();
        let color = name
            .trim_start_matches("minecraft:")
            .trim_end_matches("_wall_banner")
            .trim_end_matches("_banner")
            .to_owned();
        let cname = be.as_ref().and_then(|b| b.get("CustomName").cloned());
        let game_time = self.time;
        let Some(m) = self.map_get(id as i32) else { return BannerUse::Done };
        let (x, z) = (f64::from(p[0]) + 0.5, f64::from(p[2]) + 0.5);
        let s = f64::from(1i32 << m.scale);
        let (xd, yd) = ((x - f64::from(m.cx)) / s, (z - f64::from(m.cz)) / s);
        // A block a data pack added to the banners is none: it has no banner to note.
        if !(-63.0..=63.0).contains(&xd) || !(-63.0..=63.0).contains(&yd) || !name.ends_with("_banner") {
            return BannerUse::Refused;
        }
        let b = Banner { pos: p, color, name: cname };
        // The same banner clicked again comes off; one changed since (other name or colour)
        // takes the place of the recorded one.
        if let Some(i) = m.banners.iter().position(|o| *o == b) {
            m.banners.remove(i);
            m.remove_deco(&b.id());
        } else if m.too_many_markers() {
            return BannerUse::Refused;
        } else {
            m.put_banner(b, Some(game_time), x, z);
        }
        m.dirty = true;
        BannerUse::Done
    }

    // ---------- Tick ----------

    /// Maps of the inventory then packets.
    pub(crate) fn maps_tick(&mut self) {
        if self.life.vit.dead || self.player_is_hidden() {
            return;
        }
        // Game inventory: hotbar (0-8), main storage (9-35), armour, off hand, body, saddle.
        let order: Vec<usize> = (36..45).chain(9..36).chain([8, 7, 6, 5, 45, 46, 47]).collect();
        let main = 36 + self.held as usize;
        let mut seen = Vec::new();
        for &slot in &order {
            let Some(id) = self.slots[slot]
                .as_ref()
                .filter(|s| is_map_item(&s.id))
                .and_then(|s| component(s, "minecraft:map_id").and_then(Nbt::as_i64))
            else {
                continue;
            };
            let id = id as i32;
            let stack =
                self.slots[slot].clone().unwrap_or_else(|| Stack { id: String::new(), count: 0, components: None });
            self.map_carried(id, &stack);
            let hand = slot == main || slot == 45;
            if hand && self.map_get(id).is_some_and(|m| !m.locked) {
                self.map_update(id);
            }
            if !seen.contains(&id) {
                seen.push(id);
            }
        }
        for &slot in &order {
            let Some(id) =
                self.slots[slot].as_ref().and_then(|s| component(s, "minecraft:map_id").and_then(Nbt::as_i64))
            else {
                continue;
            };
            self.map_send(id as i32);
        }
    }

    /// Tick of the held item (no frame).
    fn map_carried(&mut self, id: i32, stack: &Stack) {
        let (uuid, time) = (self.uuid, self.time);
        let players = self.map_players(stack);
        let Some(m) = self.map_get(id) else { return };
        m.carriers_tick(uuid, &players, false, time);
        m.add_static_decorations(stack, Some(time));
    }

    /// The players in game, the installed one first, as the map of `stack` sees them.
    fn map_players(&self, stack: &Stack) -> Vec<InGame> {
        let map = component(stack, "minecraft:map_id").and_then(Nbt::as_i64);
        let same = |s: &Stack| s.id == stack.id && component(s, "minecraft:map_id").and_then(Nbt::as_i64) == map;
        // The whole inventory, worn slots included: neither the crafting grid nor the cursor.
        let carries = |slots: &[Option<Stack>]| slots.iter().skip(5).flatten().any(same);
        let hidden = |slots: &[Option<Stack>]| {
            // Every equipment slot but the hands.
            let mut worn = (2..8).filter_map(|k| slots[crate::player::equipment_slot(0, k)].as_ref());
            worn.any(|s| self.item_tag(&s.id, "minecraft:map_invisibility_equipment"))
        };
        let me = InGame {
            uuid: self.uuid,
            name: self.name.clone(),
            world: self.dim.name.clone(),
            pos: [self.pos[0], self.pos[2]],
            yaw: self.yaw,
            carries: carries(&self.slots),
            hidden: hidden(&self.slots),
        };
        let others = self.kept_players().filter(|(_, c)| !c.vit.removed_after_death()).map(|(_, c)| InGame {
            uuid: c.uuid,
            name: c.name.clone(),
            world: c.client_world.clone(),
            pos: [c.pos[0], c.pos[2]],
            yaw: c.yaw,
            carries: carries(&c.slots),
            hidden: hidden(&c.slots),
        });
        std::iter::once(me).chain(others).collect()
    }

    /// The installed player's entity leaves the game (it goes, or a new one replaces it at a
    /// respawn): the maps drop it, and a player back later is a new carrier, sent them whole.
    pub(crate) fn maps_forget_player(&mut self) {
        let uuid = self.uuid;
        for (_, h) in self.maps.maps.values_mut().flat_map(|m| m.holding.iter_mut()).filter(|(who, _)| *who == uuid) {
            h.gone = true;
        }
    }

    /// Update packet for the player.
    fn map_send(&mut self, id: i32) {
        let kinds = self.data.registry("minecraft:map_decoration_type").map(|r| r.entries.clone()).unwrap_or_default();
        let uuid = self.uuid;
        let Some(m) = self.maps.maps.get_mut(&id) else { return };
        let Some(h) = m.holding.iter_mut().find(|(who, h)| *who == uuid && !h.gone).map(|x| &mut x.1) else { return };
        let patch = if h.dirty_data {
            h.dirty_data = false;
            let (x0, y0) = h.min;
            let (w, hh) = (h.max.0 + 1 - x0, h.max.1 + 1 - y0);
            let mut colors = vec![0u8; (w * hh) as usize];
            for x in 0..w {
                for y in 0..hh {
                    colors[(x + y * w) as usize] = m.colors[(x0 + x + (y0 + y) * 128) as usize];
                }
            }
            Some(MapPatch { x0: x0 as u8, y0: y0 as u8, width: w as u8, height: hh as u8, colors })
        } else {
            None
        };
        let decorations = if h.dirty_deco && {
            let t = h.tick;
            h.tick += 1;
            t % 5 == 0
        } {
            h.dirty_deco = false;
            Some(
                m.decorations
                    .iter()
                    .map(|(_, d)| MapDecoration {
                        kind: kinds.iter().position(|k| *k == d.kind).unwrap_or(0) as i32,
                        x: d.x,
                        y: d.y,
                        rot: d.rot & 15,
                        name: d.name.clone(),
                    })
                    .collect(),
            )
        } else {
            None
        };
        if patch.is_none() && decorations.is_none() {
            return;
        }
        let p = MapItemData { id, scale: m.scale as i8, locked: m.locked, decorations, patch };
        let _ = self.send(Event::MapData(p));
    }

    /// `WORLD_SURFACE` height (first free block above the highest non-empty block),
    /// recomputed: the heightmaps of modified chunks are not kept up to date.
    fn map_surface(&self, x: i32, z: i32) -> i32 {
        let min_y = self.dim.height.min_y;
        let Some(Some(c)) = self.chunks.get(&(x >> 4, z >> 4)) else { return min_y };
        for (i, sec) in c.sections.iter().enumerate().rev() {
            if sec.non_empty == 0 {
                continue;
            }
            for ly in (0..16).rev() {
                let y = min_y + i as i32 * 16 + ly;
                if !self.states.is_air(self.st([x, y, z])) {
                    return y + 1;
                }
            }
        }
        min_y
    }

    /// Map colour of a state (index).
    fn map_color_of(&self, s: u32) -> u8 {
        self.data.states.get(s as usize).map_or(NONE, |i| i.map_color)
    }

    /// Sampling around the player (one column in 16 per tick, plus the
    /// columns neighbouring a change).
    fn map_update(&mut self, id: i32) {
        let min_y = self.dim.height.min_y;
        let ceiling =
            self.dim_type_field(&self.dim.name.clone(), "has_ceiling").and_then(|v| v.as_bool()).unwrap_or(false);
        let (px, pz) = (self.pos[0], self.pos[2]);
        let Some(m) = self.maps.maps.get(&id) else { return };
        if m.dim != self.dim.name {
            return;
        }
        let scale = 1i32 << m.scale;
        let (cx, cz) = (m.cx, m.cz);
        let player_x = ((px - f64::from(cx)).floor() as i32) / scale + 64;
        let player_y = ((pz - f64::from(cz)).floor() as i32) / scale + 64;
        let mut radius = 128 / scale;
        if ceiling {
            radius /= 2;
        }
        let step = {
            let m = self.maps.maps.get_mut(&id).expect("map");
            let h = m.holding_of(self.uuid, &self.name);
            h.step += 1;
            h.step
        };
        let water_state = self.default_state_of("minecraft:water");
        let lava_state = self.default_state_of("minecraft:lava");
        let mut missing: SmallVec<[(i32, i32); CHUNKS_ASKED_PER_TICK]> = SmallVec::new();
        let mut consecutive = false;
        for img_x in (player_x - radius + 1)..(player_x + radius) {
            if (img_x & 15) != (step & 15) && !consecutive {
                continue;
            }
            consecutive = false;
            let mut prev_height = 0.0f64;
            for img_y in (player_y - radius - 1)..(player_y + radius) {
                if !(img_x >= 0 && img_y >= -1 && img_x < 128 && img_y < 128) {
                    continue;
                }
                let dist2 = (img_x - player_x).pow(2) + (img_y - player_y).pow(2);
                let dither_black = dist2 > (radius - 2) * (radius - 2);
                let ax = (cx / scale + img_x - 64) * scale;
                let az = (cz / scale + img_y - 64) * scale;
                let chunk = (ax >> 4, az >> 4);
                match self.chunks.get(&chunk) {
                    Some(Some(_)) => {}
                    // Never asked for: drawn when its column comes back, 16 ticks later at best.
                    None if missing.len() < CHUNKS_ASKED_PER_TICK && !missing.contains(&chunk) => {
                        missing.push(chunk);
                        continue;
                    }
                    _ => continue,
                }
                let mut counts: Vec<(u8, i32)> = Vec::new();
                let mut add = |c: u8, n: i32| match counts.iter_mut().find(|e| e.0 == c) {
                    Some(e) => e.1 += n,
                    None => counts.push((c, n)),
                };
                let mut water_depth = 0;
                let mut avg_height = 0.0f64;
                if ceiling {
                    let mut noise = ax.wrapping_add(az.wrapping_mul(231_871));
                    noise = noise.wrapping_mul(noise).wrapping_mul(31_287_121).wrapping_add(noise.wrapping_mul(11));
                    if (noise >> 20) & 1 == 0 {
                        add(DIRT, 10);
                    } else {
                        add(STONE, 100);
                    }
                    avg_height = 100.0;
                } else {
                    for dx in 0..scale {
                        for dz in 0..scale {
                            let (bx, bz) = (ax + dx, az + dz);
                            // Height of the world surface + 1: first free block.
                            let mut col_y = self.map_surface(bx, bz);
                            let mut state;
                            if col_y <= min_y {
                                state = self.default_state_of("minecraft:bedrock").unwrap_or(0);
                            } else {
                                loop {
                                    col_y -= 1;
                                    state = self.st([bx, col_y, bz]);
                                    if !(self.map_color_of(state) == NONE && col_y > min_y) {
                                        break;
                                    }
                                }
                                let info = self.data.state(state);
                                let fluid = info.map_or(0, |i| i.fluid);
                                if col_y > min_y && fluid != 0 {
                                    let mut solid = col_y - 1;
                                    loop {
                                        let below = self.st([bx, solid, bz]);
                                        solid -= 1;
                                        water_depth += 1;
                                        let bf = self.data.state(below).map_or(0, |i| i.fluid);
                                        if !(solid > min_y && bf != 0) {
                                            break;
                                        }
                                    }
                                    // Fluid without a sturdy top face: fluid colour.
                                    let sturdy_up = info.is_some_and(|i| i.sturdy & 2 != 0);
                                    if !sturdy_up {
                                        let fname =
                                            self.data.fluids.get(fluid as usize).map(String::as_str).unwrap_or("");
                                        let legacy = if fname.contains("lava") { lava_state } else { water_state };
                                        if let Some(l) = legacy {
                                            state = l;
                                        }
                                    }
                                }
                            }
                            self.map_check_banners(id, bx, bz);
                            avg_height += f64::from(col_y) / f64::from(scale * scale);
                            add(self.map_color_of(state), 1);
                        }
                    }
                }
                water_depth /= scale * scale;
                // Most frequent colour (first encountered on a tie).
                let mut color = NONE;
                let mut best = 0;
                for (c, n) in &counts {
                    if *n > best {
                        best = *n;
                        color = *c;
                    }
                }
                let parity = f64::from((img_x + img_y) & 1);
                let bright = if color == WATER {
                    let diff = f64::from(water_depth) * 0.1 + parity * 0.2;
                    if diff < 0.5 {
                        HIGH
                    } else if diff > 0.9 {
                        LOW
                    } else {
                        NORMAL
                    }
                } else {
                    let diff = (avg_height - prev_height) * 4.0 / f64::from(scale + 4) + (parity - 0.5) * 0.4;
                    if diff > 0.6 {
                        HIGH
                    } else if diff < -0.6 {
                        LOW
                    } else {
                        NORMAL
                    }
                };
                prev_height = avg_height;
                if img_y >= 0 && dist2 < radius * radius && (!dither_black || (img_x + img_y) & 1 != 0) {
                    let m = self.maps.maps.get_mut(&id).expect("map");
                    consecutive |= m.update_color(img_x, img_y, packed(color, bright));
                }
            }
        }
        self.map_asks_for(&missing);
    }

    /// A held map draws up to 128 blocks around its player, whatever the view distance: the chunks
    /// it lacks are loaded, or generated. The game waits for each of them on the spot; here a few
    /// at a time, none while many are being generated, those to show to the players among them.
    fn map_asks_for(&mut self, missing: &[(i32, i32)]) {
        let generating = self.generator.as_ref().map_or(0, |g| g.pending.len());
        if !missing.is_empty() && generating < 4 * CHUNKS_ASKED_PER_TICK {
            self.ensure_loaded(missing);
        }
    }

    /// Banner gone or changed → marker removed.
    fn map_check_banners(&mut self, id: i32, x: i32, z: i32) {
        let Some(m) = self.maps.maps.get(&id) else { return };
        let here: Vec<Banner> = m.banners.iter().filter(|b| b.pos[0] == x && b.pos[2] == z).cloned().collect();
        for b in here {
            let name = self.state_name(self.st(b.pos)).to_owned();
            let color = name
                .trim_start_matches("minecraft:")
                .trim_end_matches("_wall_banner")
                .trim_end_matches("_banner")
                .to_owned();
            let cname = self.block_entity(b.pos).and_then(|e| e.get("CustomName").cloned());
            let same = name.ends_with("_banner") && color == b.color && cname == b.name;
            if !same {
                let m = self.maps.maps.get_mut(&id).expect("map");
                m.banners.retain(|o| *o != b);
                m.remove_deco(&b.id());
                m.dirty = true;
            }
        }
    }

    /// A map just taken from a table or a grid becomes the enlarged or locked one at once, wherever
    /// the click left it: under the cursor, in the inventory, or thrown. A quick move has done it already,
    /// map after map (`Menu::move_result`).
    pub(crate) fn finish_taken_maps(&mut self, open: bool) {
        let mut dropped = std::mem::take(&mut self.life.pending.dropped);
        for d in &mut dropped {
            self.map_post_process_stack(&mut d.stack);
        }
        self.life.pending.dropped = dropped;
        for slot in 0..self.slots.len() {
            if let Some(mut s) = self.slots[slot].take() {
                self.map_post_process_stack(&mut s);
                self.slots[slot] = Some(s);
            }
        }
        if let Some(mut s) = self.life.cursor(open).and_then(Option::take) {
            self.map_post_process_stack(&mut s);
            if let Some(cursor) = self.life.cursor(open) {
                *cursor = Some(s);
            }
        }
    }

    /// Water outlines (biomes `water_on_map_outlines`).
    fn map_biome_preview(&mut self, id: i32) {
        let Some(m) = self.maps.maps.get(&id) else { return };
        let scale = 1i32 << m.scale;
        let (sx, sz) = (m.cx / scale - 64, m.cz / scale - 64);
        let sea = crate::mobs::surface::sea_level(self);
        let biomes = self.regs.entries("minecraft:worldgen/biome").to_vec();
        let watery_tag: Vec<String> = self.biome_tag_members("minecraft:water_on_map_outlines");
        let points: Vec<[i32; 3]> =
            (0..128).flat_map(|row| (0..128).map(move |col| [(sx + col) * scale, sea, (sz + row) * scale])).collect();
        // A loaded chunk gives the biome of its blocks; elsewhere the generator chooses it.
        let cells: Vec<[i32; 3]> = points
            .iter()
            .map(|p| {
                let (qx, qy, qz) = rc_worldgen::biome::zoom(self.wgs.zoom_seed, p[0], p[1], p[2]);
                [qx << 2, qy << 2, qz << 2]
            })
            .collect();
        let mut found = self.generated_biomes(&cells);
        for (biome, p) in found.iter_mut().zip(&points) {
            *biome = self.biome_at(*p).or(*biome);
        }
        let watery: Vec<bool> =
            found.iter().map(|b| b.and_then(|i| biomes.get(i)).is_some_and(|n| watery_tag.contains(n))).collect();
        let at = |x: i32, z: i32| watery[(z * 128 + x) as usize];
        let mut out = Vec::new();
        for mx in 1..127 {
            for mz in 1..127 {
                let mut n = 0;
                for dx in -1..2 {
                    for dz in -1..2 {
                        if (dx != 0 || dz != 0) && at(mx + dx, mz + dz) {
                            n += 1;
                        }
                    }
                }
                let mut b = LOWEST;
                let mut c = NONE;
                if at(mx, mz) {
                    c = COLOR_ORANGE;
                    if n > 7 && mz % 2 == 0 {
                        let k = (mx + (rc_physics::sin_t(mz as f32) * 7.0) as i32) / 8 % 5;
                        b = match k {
                            0 | 4 => LOW,
                            1 | 3 => NORMAL,
                            2 => HIGH,
                            _ => LOWEST,
                        };
                    } else if n > 7 {
                        c = NONE;
                    } else if n > 5 {
                        b = NORMAL;
                    } else if n > 1 {
                        b = LOW;
                    }
                } else if n > 0 {
                    c = COLOR_BROWN;
                    b = if n > 3 { NORMAL } else { LOWEST };
                }
                if c != NONE {
                    out.push((mx, mz, packed(c, b)));
                }
            }
        }
        if let Some(m) = self.maps.maps.get_mut(&id) {
            for (x, z, v) in out {
                m.set_color(x, z, v);
            }
        }
    }

    fn biome_tag_members(&self, tag: &str) -> Vec<String> {
        let names = self.regs.entries("minecraft:worldgen/biome");
        let short = tag.trim_start_matches("minecraft:");
        self.regs
            .tags
            .iter()
            .find(|(r, _)| r == "minecraft:worldgen/biome")
            .and_then(|(_, t)| t.iter().find(|(n, _)| n == tag || n.trim_start_matches("minecraft:") == short))
            .map(|(_, ids)| ids.iter().filter_map(|&i| names.get(i as usize).cloned()).collect())
            .unwrap_or_default()
    }
}
