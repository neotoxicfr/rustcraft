//! Entities and block entities needed by block behaviours: falling blocks
//! (`entities.md`, falling block), primed TNT and explosion, container inventories
//! (comparator outputs, hoppers, droppers).

use rc_client::{EntityEvent, Event};
use rc_data::PropKey;
use rc_physics::Aabb;
use rc_physics::body::{Body, Heft};
use rc_physics::piston::PistonTarget;
use rc_proto::nbt::Nbt;

use super::{Dir, Kind, P, above, below, flag, rel};
use crate::blocks::rules::*;
use crate::commands::loose_ents::Loose;
use crate::common_fields::{GLOWING, Kept, OwnTick};
use crate::drops::Common;
use crate::mobs::mob::Ent;
use crate::mobs::recent::vibration::Src;
use crate::server::Server;
use crate::vitals::Thing;

/// Ticker family of a block entity read with its chunk (from its id).
#[derive(Clone, Copy)]
enum LoadedBe {
    /// Hopper or daylight detector, with its saved transfer cooldown.
    Hopper(i32),
    Hive,
    Heart,
    Ear,
    Spawner,
    Furnace(u8),
    Brewing,
    /// Campfire, jukebox, gateway, beacon, conduit, potent sulfur, bell, lectern: told apart by
    /// the block.
    ByBlock,
    Other,
}

impl LoadedBe {
    fn of(id: &str, cooldown: i32) -> LoadedBe {
        match id {
            "minecraft:hopper" | "minecraft:daylight_detector" => LoadedBe::Hopper(cooldown),
            "minecraft:beehive" => LoadedBe::Hive,
            "minecraft:creaking_heart" => LoadedBe::Heart,
            "minecraft:brewing_stand" => LoadedBe::Brewing,
            "minecraft:mob_spawner" | "minecraft:trial_spawner" | "minecraft:vault" => LoadedBe::Spawner,
            "minecraft:campfire"
            | "minecraft:jukebox"
            | "minecraft:lectern"
            | "minecraft:end_gateway"
            | "minecraft:beacon"
            | "minecraft:conduit"
            | "minecraft:potent_sulfur"
            | "minecraft:crafter"
            | "minecraft:sculk_catalyst"
            | "minecraft:bell" => LoadedBe::ByBlock,
            _ if crate::mobs::recent::vibration::block_ear(id).is_some() => LoadedBe::Ear,
            _ => crate::containers::furnace_kind(id).map_or(LoadedBe::Other, LoadedBe::Furnace),
        }
    }
}

/// Order in which the game registers the tickers of a chunk it loads: its block entities sit in
/// an open-addressing table keyed by position (32 slots, doubled once more than 3/4 full; home
/// slot = mixed hash of the position, a taken slot passes to the next one), walked from the last
/// slot down. `at`: positions in the order of the chunk's block-entity list, which is the
/// insertion order (it only matters for collisions). Returns indices into `at`; a repeated
/// position keeps its first slot and takes the later entry.
pub(crate) fn chunk_be_order(at: &[P]) -> Vec<usize> {
    fn home(p: P, mask: usize) -> usize {
        let code = p[1].wrapping_add(p[2].wrapping_mul(31)).wrapping_mul(31).wrapping_add(p[0]);
        let h = code.wrapping_mul(0x9E37_79B9_u32 as i32);
        ((h ^ ((h as u32 >> 16) as i32)) as u32 as usize) & mask
    }
    /// Puts entry `i` in its slot; false if its position was already there (entry replaced).
    fn place(table: &mut [Option<usize>], at: &[P], i: usize) -> bool {
        let mask = table.len() - 1;
        let mut s = home(at[i], mask);
        while let Some(j) = table[s] {
            if at[j] == at[i] {
                table[s] = Some(i);
                return false;
            }
            s = (s + 1) & mask;
        }
        table[s] = Some(i);
        true
    }
    // Table length for `expected` entries at load factor 3/4 (power of two, at least 2).
    let length = |expected: usize| (expected * 4).div_ceil(3).next_power_of_two().max(2);
    let mut table: Vec<Option<usize>> = vec![None; 32];
    let mut size = 0;
    for i in 0..at.len() {
        if !place(&mut table, at, i) {
            continue; // same position again
        }
        let n = table.len();
        let max_fill = (n * 3).div_ceil(4).min(n - 1);
        let full = size >= max_fill;
        size += 1;
        if full {
            // Re-inserted from the last slot down, like the walk.
            let old: Vec<usize> = table.iter().rev().flatten().copied().collect();
            table = vec![None; length(size + 1)];
            for j in old {
                place(&mut table, at, j);
            }
        }
    }
    table.iter().rev().flatten().copied().collect()
}

/// Block entity saved "packed" (`keepPacked` set): never promoted by its chunk yet.
fn is_packed(b: &Nbt) -> bool {
    b.get("keepPacked").and_then(Nbt::as_i64).is_some_and(|v| v != 0)
}

/// Placeholder entry (id `DUMMY`) the game's world generator writes for a block whose entity it
/// does not build (the deep dark's sculk sensors, shriekers and catalysts): promoted, it becomes
/// a new block entity of the block's own type.
fn is_placeholder(b: &Nbt) -> bool {
    b.get("id").and_then(Nbt::as_str) == Some("DUMMY")
}

/// Position of a block entity entry.
fn entry_pos(b: &Nbt) -> P {
    let i = |k: &str| crate::nbtio::int(b, k).unwrap_or(0) as i32;
    [i("x"), i("y"), i("z")]
}

/// L9-TICK: order in which the game promotes the "packed" block entities of a chunk (`keepPacked`
/// set: saved before the chunk ever ticked). They wait in a chained hash table keyed by position
/// (16 buckets at first, doubled past 3/4 full, and doubled when a bucket would hold a ninth entry
/// below 64 buckets; bucket = position hash folded on its high half), filled in the order of the
/// chunk's list and walked bucket by bucket, each in insertion order. `at`: positions in list
/// order; returns indices into `at`, a repeated position keeping its first place. Not modelled:
/// the order inside a bucket of nine entries or more at 64 buckets and beyond (never seen in a
/// chunk's list).
pub(crate) fn java_hash_order(at: &[P]) -> Vec<usize> {
    let spread = java_spread;
    let mut keys: Vec<usize> = Vec::with_capacity(at.len());
    let mut seen: hashbrown::HashSet<P> = hashbrown::HashSet::with_capacity(at.len());
    let mut cap = 16usize;
    // Entries per bucket at the current size (recounted when the table grows).
    let mut fill = vec![0u32; cap];
    for (i, &p) in at.iter().enumerate() {
        if !seen.insert(p) {
            continue; // same position: its value is replaced in place
        }
        let bucket = spread(p) & (cap - 1);
        let before = fill[bucket];
        fill[bucket] += 1;
        keys.push(i);
        let mut grown = false;
        if before >= 8 && cap < 64 {
            cap *= 2; // long bucket: the table grows instead
            grown = true;
        }
        if keys.len() > cap * 3 / 4 {
            cap *= 2;
            grown = true;
        }
        if grown {
            fill.clear();
            fill.resize(cap, 0);
            for &k in &keys {
                fill[spread(at[k]) & (cap - 1)] += 1;
            }
        }
    }
    keys.sort_by_key(|&k| spread(at[k]) & (cap - 1));
    keys
}

/// Hash of a position folded on its high half, as the game's hash tables use it.
fn java_spread(p: P) -> usize {
    let h = p[1].wrapping_add(p[2].wrapping_mul(31)).wrapping_mul(31).wrapping_add(p[0]) as u32;
    (h ^ (h >> 16)) as usize
}

/// L9-TICK: order in which a chunk save promotes the packed block entities still waiting. The
/// save walks a new set of every block entity position of the chunk (the waiting ones copied
/// first, in their table's order, into a table sized for them, 16 buckets at least, then the
/// others added, the table doubling past 3/4 full): the waiting ones come out bucket by bucket
/// of the final size, each bucket in their table's order. `waiting`: positions in their table's
/// order; `total`: distinct positions of the chunk, waiting ones included. Returns indices into
/// `waiting`. Not modelled: a doubling caused by a bucket of nine entries (never seen in a chunk).
pub(crate) fn java_save_order(waiting: &[P], total: usize) -> Vec<usize> {
    let mut cap = (waiting.len().max(12) * 4).div_ceil(3).next_power_of_two();
    while total > cap * 3 / 4 {
        cap *= 2;
    }
    let mut keys: Vec<usize> = (0..waiting.len()).collect();
    keys.sort_by_key(|&k| java_spread(waiting[k]) & (cap - 1));
    keys
}

/// Entity simulated by the block behaviours.
#[derive(Debug, Clone)]
pub(crate) struct SimEntity {
    pub id: i32,
    pub kind: EntKind,
    pub pos: [f64; 3],
    pub old: [f64; 3],
    pub vel: [f64; 3],
    pub on_ground: bool,
    pub time: i32,
    pub removed: bool,
    /// Physics shared with the client (`rc_physics::body`).
    pub body: Option<Box<Body>>,
    /// Network tracking (official server rules), the clients holding it, and the fuse of a primed
    /// TNT they were last sent.
    pub track: crate::mobs::track::Tracker,
    pub observers: crate::mobs::track::Observers,
    pub sent_fuse: i32,
    /// Falling block: fall distance.
    pub fall: f64,
    /// Falling block: it went through water. It never looks at the fluids around it, so that this
    /// keeps forgetting its fall until it lands.
    pub fell_in_water: bool,
    /// Falling block: dropped as an item when it cannot be placed (`DropItem`).
    pub drop_item: bool,
    /// Falling block: broken on arrival, without an item (`CancelDrop`).
    pub cancel_drop: bool,
    /// Falling block: data given to the block entity it becomes (`TileEntityData`), kept as read.
    pub block_data: Option<Box<Nbt>>,
    /// Falling block: damage per block of fall and cap (`HurtEntities`, anvil).
    pub hurt: Option<(f32, i32)>,
    /// Primed TNT: who primed it (`owner`), kept as read whether or not that entity is in the
    /// world; the explosion is attributed to them if they still are.
    pub owner: Option<u128>,
    /// Primed TNT that went through a portal ("took a portal" flag, not saved): its explosion does not
    /// break the Nether portal and loses no power there.
    pub used_portal: bool,
    /// Primed TNT: explosion power (`explosion_power`, 4 by default, 0 to 128) and block it
    /// shows (`block_state`; `None`: the TNT block).
    pub power: f32,
    pub block: Option<u32>,
    /// Rank in the entity walk (`walk::next_rank`), stamped when it enters the list.
    pub rank: u64,
    pub uuid: u128,
    /// Rotation read from its compound or given by a command: nothing else turns it.
    pub rot: [f32; 2],
    /// `Fire`, kept as read: neither ever burns.
    pub fire: i32,
    pub common: Common,
    /// Name, tags, silence… (`common_fields.rs`).
    pub kept: Kept,
    /// Removed because its copy went on in another dimension: its scores and its team follow it.
    pub went_through_portal: bool,
    /// Set in its slot while its tick works on a copy.
    pub own_tick: OwnTick,
}

impl SimEntity {
    fn new(id: i32, kind: EntKind, pos: [f64; 3], vel: [f64; 3]) -> SimEntity {
        SimEntity {
            id,
            kind,
            pos,
            old: pos,
            vel,
            on_ground: false,
            time: 0,
            removed: false,
            body: None,
            track: Default::default(),
            observers: Default::default(),
            sent_fuse: if let EntKind::Tnt(fuse) = kind { fuse } else { 0 },
            fall: 0.0,
            fell_in_water: false,
            drop_item: true,
            cancel_drop: false,
            block_data: None,
            hurt: None,
            owner: None,
            used_portal: false,
            power: 4.0,
            block: None,
            rank: crate::walk::next_rank(),
            uuid: crate::common_fields::new_uuid(id),
            rot: [0.0; 2],
            fire: 0,
            common: Common::default(),
            kept: Kept::default(),
            went_through_portal: false,
            own_tick: OwnTick::default(),
        }
    }

    pub(crate) fn type_name(&self) -> &'static str {
        match self.kind {
            EntKind::Tnt(_) => "minecraft:tnt",
            EntKind::Falling(_) => "minecraft:falling_block",
        }
    }

    /// Shared flags (data 0): neither ever shows burning.
    pub(crate) fn shared_flags(&self) -> i8 {
        self.kept.shared_flags(0) & GLOWING
    }

    /// Data its pairing carries, defaults left out: the common fields, then for a primed TNT the
    /// fuse last sent (80) and the block it shows (the TNT block).
    fn announced_data(&self) -> Vec<(u8, rc_packets::entity::Meta)> {
        use rc_packets::entity::Meta;
        let mut values = self.kept.announced_data(self.shared_flags());
        if matches!(self.kind, EntKind::Tnt(_)) {
            if self.sent_fuse != 80 {
                values.push((8, Meta::Int(self.sent_fuse)));
            }
            if let Some(b) = self.block {
                values.push((9, Meta::State(b as i32)));
            }
        }
        values
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum EntKind {
    /// Falling block: carried state.
    Falling(u32),
    /// Primed TNT: remaining fuse.
    Tnt(i32),
}

#[derive(Default)]
pub(crate) struct Entities {
    pub list: Vec<SimEntity>,
    pub next_id: i32,
}

/// Block-entity id of a block (those the behaviours create).
pub fn block_entity_id(block: &str) -> Option<&'static str> {
    let n = block.strip_prefix("minecraft:").unwrap_or(block);
    Some(match n {
        "comparator" => "minecraft:comparator",
        "hopper" => "minecraft:hopper",
        "dispenser" => "minecraft:dispenser",
        "dropper" => "minecraft:dropper",
        "chest" => "minecraft:chest",
        "trapped_chest" => "minecraft:trapped_chest",
        "barrel" => "minecraft:barrel",
        "furnace" => "minecraft:furnace",
        "blast_furnace" => "minecraft:blast_furnace",
        "smoker" => "minecraft:smoker",
        "daylight_detector" => "minecraft:daylight_detector",
        "crafter" => "minecraft:crafter",
        _ if n.ends_with("shulker_box") => "minecraft:shulker_box",
        // S5: families whose block entity does not carry the block's name.
        "command_block" | "chain_command_block" | "repeating_command_block" => "minecraft:command_block",
        _ if n.ends_with("_hanging_sign") => "minecraft:hanging_sign",
        _ if n.ends_with("_sign") => "minecraft:sign",
        _ if n.ends_with("_bed") => "minecraft:bed",
        _ if n.ends_with("_banner") => "minecraft:banner",
        _ if n.ends_with("_skull") || (n.ends_with("_head") && n != "piston_head") => "minecraft:skull",
        "campfire" | "soul_campfire" => "minecraft:campfire",
        "beehive" | "bee_nest" => "minecraft:beehive",
        "spawner" => "minecraft:mob_spawner",
        "suspicious_sand" | "suspicious_gravel" => "minecraft:brushable_block",
        "beacon"
        | "brewing_stand"
        | "enchanting_table"
        | "jukebox"
        | "lectern"
        | "structure_block"
        | "jigsaw"
        | "bell"
        | "conduit"
        | "decorated_pot"
        | "chiseled_bookshelf"
        | "sculk_sensor"
        | "calibrated_sculk_sensor"
        | "sculk_catalyst"
        | "sculk_shrieker"
        | "trial_spawner"
        | "vault"
        | "creaking_heart"
        | "end_gateway"
        | "end_portal"
        | "ender_chest"
        | "test_block"
        | "test_instance_block"
        | "potent_sulfur" => return Some(leak_name(n)),
        // Wooden shelves: a single block-entity type for all wood species.
        _ if n.ends_with("_shelf") => "minecraft:shelf",
        // F06: copper chests (block entity "chest") and copper golem statues.
        _ if n.ends_with("copper_chest") => "minecraft:chest",
        _ if n.ends_with("copper_golem_statue") => "minecraft:copper_golem_statue",
        // G6-F01: wooden shelves.
        _ if n.ends_with("_shelf") => "minecraft:shelf",
        _ => return None,
    })
}

/// Container family: its own face and placement rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Cont {
    Plain,
    Furnace,
    Brewing,
    Shulker,
    Jukebox,
    Pot,
    Crafter,
    /// Chiseled bookshelf: one book per slot, each write told by the block's state.
    Bookshelf,
    /// Shelf of any wood: three ordinary slots shown to the clients.
    Shelf,
}

/// What a hopper fills when it takes from the container above it: a hopper block, or a hopper
/// minecart (taken out of the minecart list while it ticks).
pub(crate) enum HopperReceiver<'a> {
    Block(P),
    Cart(&'a mut crate::minecart::Cart),
}

/// All slots, in order (container without a face rule).
const FLAT: [usize; 27] = {
    let mut a = [0; 27];
    let mut i = 0;
    while i < 27 {
        a[i] = i;
        i += 1;
    }
    a
};

/// Slots offered by a face; without a face, or an ordinary container:
/// all of them. Furnace: top the ingredient, bottom the result then the fuel, sides the
/// fuel. Brewing stand: top the reagent, bottom the bottles then the reagent, sides the
/// bottles and the powder.
fn face_slots(kind: Cont, size: usize, face: Option<Dir>) -> &'static [usize] {
    match (kind, face) {
        (Cont::Furnace, Some(Dir::Up)) => &[0],
        (Cont::Furnace, Some(Dir::Down)) => &[2, 1],
        (Cont::Furnace, Some(_)) => &[1],
        (Cont::Brewing, Some(Dir::Up)) => &[3],
        (Cont::Brewing, Some(Dir::Down)) => &[0, 1, 2, 3],
        (Cont::Brewing, Some(_)) => &[0, 1, 2, 4],
        _ => &FLAT[..size.min(27)],
    }
}

/// Slots of the container a block of this name is, `None` for any other block.
pub(crate) fn container_slots(name: &str) -> Option<usize> {
    let n = name.strip_prefix("minecraft:").unwrap_or(name);
    Some(match n {
        "chest" | "trapped_chest" | "barrel" => 27,
        "hopper" => 5,
        "dispenser" | "dropper" | "crafter" => 9,
        "furnace" | "blast_furnace" | "smoker" => 3,
        "brewing_stand" => 5,
        "decorated_pot" | "jukebox" => 1,
        "chiseled_bookshelf" => 6,
        _ if n.ends_with("_shelf") => 3,
        _ if n.ends_with("shulker_box") || n.ends_with("copper_chest") => 27,
        _ => return None,
    })
}

/// NBT key of single-slot containers (jukebox: disc, decorated pot: item); `Items`
/// for the others.
/// Most slots `stored_slots_match` reads in place (a double chest's two halves are read apart);
/// a larger container is left to the decoding.
const MOST_STORED_SLOTS: usize = 54;

fn single_item_key(kind: Cont) -> Option<&'static str> {
    match kind {
        Cont::Jukebox => Some("RecordItem"),
        Cont::Pot => Some("item"),
        _ => None,
    }
}

/// `minecraft:<name>` id with a static lifetime (small fixed set of names).
fn leak_name(n: &str) -> &'static str {
    use hashbrown::HashMap;
    use std::sync::{Mutex, OnceLock};
    static NAMES: OnceLock<Mutex<HashMap<String, &'static str>>> = OnceLock::new();
    let m = NAMES.get_or_init(|| Mutex::new(HashMap::new()));
    let mut g = m.lock().unwrap_or_else(|e| e.into_inner());
    g.entry(n.to_owned()).or_insert_with(|| Box::leak(format!("minecraft:{n}").into_boxed_str()))
}

/// Width and height of a falling block and of primed TNT (single precision, as the game holds them).
pub(crate) const FALLING_SIZE: f64 = 0.98f32 as f64;

/// Primed TNT or falling block of slot `i` pushed by a moving block, its body `b` taken out of
/// it; the slot follows each push, then the blocks the push crossed act on it.
struct PushedSimEntity<'a> {
    s: &'a mut Server,
    i: usize,
    b: Box<Body>,
}

impl PistonTarget for PushedSimEntity<'_> {
    fn bbox(&self) -> Aabb {
        self.b.bounding_box()
    }
    fn position(&self) -> [f64; 3] {
        self.b.pos
    }
    fn grounded(&self) -> bool {
        self.b.on_ground
    }
    fn supported_by(&self, p: [i32; 3]) -> bool {
        self.b.support() == Some(p)
    }
    fn launch(&mut self, axis: usize, v: f64) {
        self.b.vel[axis] = v;
    }
    fn piston_push(&mut self, delta: [f64; 3]) {
        let from = self.b.pos;
        self.s.piston_move_body(&mut self.b, delta, Heft::BLOCK);
        let e = &mut self.s.bs.entities.list[self.i];
        (e.pos, e.vel, e.on_ground) = (self.b.pos, self.b.vel, self.b.on_ground);
        self.s.sim_block_effects_after_push(self.i, &self.b, from);
    }
}

impl Server {
    pub(crate) fn alloc_entity(&mut self) -> i32 {
        // The game has one counter and gives the entity a generator: so does the comparison probe.
        #[cfg(test)]
        if crate::compare_probe::next_seed().is_some() {
            self.next_entity += 1;
            return self.next_entity;
        }
        let e = &mut self.bs.entities;
        if e.next_id == 0 {
            e.next_id = 0x4000_0000;
        }
        e.next_id += 1;
        e.next_id
    }

    fn entity_type(&self, name: &str) -> i32 {
        self.data.registry("minecraft:entity_type").and_then(|r| r.entries.iter().position(|e| e == name)).unwrap_or(0)
            as i32
    }

    /// The clients that now see primed TNT or falling block `e` are given it, those that no longer
    /// do lose it.
    pub(crate) fn sim_show(&self, e: &mut SimEntity) {
        let at = (!e.removed).then(|| self.shown_with_riders(e.id, e.pos, 10));
        e.observers = self.update_shown(e.observers, e.id, at, |s| s.sim_pair(e));
    }

    /// Announces `e` as last sent, a TNT with its fuse.
    fn sim_pair(&self, e: &SimEntity) {
        let (pos, velocity) = e.track.announce_state(e.pos, e.vel);
        let add = rc_packets::entity::AddEntity {
            id: e.id,
            uuid: e.uuid,
            kind: self.entity_type(e.type_name()),
            pos,
            velocity,
            pitch: e.rot[1],
            yaw: e.rot[0],
            head_yaw: 0.0,
            data: if let EntKind::Falling(s) = e.kind { s as i32 } else { 0 },
        };
        let _ = self.send(Event::Entity(EntityEvent::Add(Box::new(add))));
        let values = e.announced_data();
        if !values.is_empty() {
            let _ = self.send(Event::Entity(EntityEvent::Data { id: e.id, values }));
        }
    }

    /// The block at `p` starts to fall.
    pub(crate) fn spawn_falling_block(&mut self, p: P, s: u32) {
        let v = self.view();
        let carried = if v.get_bool(s, PropKey::Waterlogged) { v.set_bool(s, PropKey::Waterlogged, false) } else { s };
        let id = self.alloc_entity();
        let pos = [f64::from(p[0]) + 0.5, f64::from(p[1]), f64::from(p[2]) + 0.5];
        let mut e = SimEntity::new(id, EntKind::Falling(carried), pos, [0.0; 3]);
        // The anvil hurts what it crushes (2 per block, 40 at most); suspicious sand and gravel
        // always break on arrival.
        match self.state_name(carried) {
            "minecraft:anvil" | "minecraft:chipped_anvil" | "minecraft:damaged_anvil" => e.hurt = Some((2.0, 40)),
            "minecraft:suspicious_sand" | "minecraft:suspicious_gravel" => e.cancel_drop = true,
            _ => {}
        }
        let rest = self.remaining_fluid_block(self.fluid_of(s));
        self.set_block(p, rest, flag::ALL);
        self.sim_show(&mut e);
        self.bs.entities.list.push(e);
    }

    /// Priming of a TNT at `p`.
    pub(crate) fn tnt_prime(&mut self, p: P) {
        self.spawn_tnt(p, false, None);
    }

    /// Priming attributed to `by` (the explosion will be attributed to them).
    pub(crate) fn tnt_prime_by(&mut self, p: P, by: Option<crate::mobs::mob::Ent>) {
        self.spawn_tnt(p, false, by);
    }

    /// Primed TNT in place of the block `p`; `blown_up`: by an explosion, with a short fuse (10 to 29
    /// ticks) drawn after the angle it leaves at.
    fn spawn_tnt(&mut self, p: P, blown_up: bool, owner: Option<crate::mobs::mob::Ent>) {
        // A full turn as the game writes it: 2π rounded to a float, then widened.
        let rot = self.bs.rng.next_double() * f64::from(std::f32::consts::TAU);
        let fuse = if blown_up { self.bs.rng.next_int_bound(80 / 4) + 80 / 8 } else { 80 };
        let id = self.alloc_entity();
        let pos = [f64::from(p[0]) + 0.5, f64::from(p[1]), f64::from(p[2]) + 0.5];
        let vel = [-rot.sin() * 0.02, 0.2f32 as f64, -rot.cos() * 0.02];
        let mut e = SimEntity::new(id, EntKind::Tnt(fuse), pos, vel);
        e.owner = self.blast_owner_uuid(owner, None);
        self.sim_show(&mut e);
        self.bs.entities.list.push(e);
    }

    /// Primed TNT or falling block summoned (`/summon`) or read with its chunk: simulated like those
    /// of the blocks, with the velocity (`Motion`, component beyond 10 read as 0), the fuse (`fuse`,
    /// a short, 80), power (`explosion_power`, 0 to 128) and block (`block_state`) of the TNT or
    /// the state (`BlockState`, sand by default and in place of air) and the duration (`Time`) of
    /// the NBT.
    pub(crate) fn summon_sim_entity(&mut self, ty: &str, pos: [f64; 3], nbt: Option<&Nbt>) -> Option<i32> {
        let kind = match ty {
            "minecraft:tnt" => EntKind::Tnt(80),
            "minecraft:falling_block" => {
                EntKind::Falling(self.states.state_of(&self.data, &Nbt::String("minecraft:sand".into()))?)
            }
            _ => return None,
        };
        let id = self.alloc_entity();
        let mut e = SimEntity::new(id, kind, pos, [0.0; 3]);
        if let Some(n) = nbt {
            e.uuid = crate::nbtio::uuid(n.get("UUID")).unwrap_or(e.uuid);
            self.read_sim_entity(&mut e, n);
            if let EntKind::Tnt(fuse) = e.kind {
                e.sent_fuse = fuse;
            }
        }
        self.sim_show(&mut e);
        self.bs.entities.list.push(e);
        Some(id)
    }

    /// Fields of a primed TNT or a falling block read from `n`, a missing one at its default, like
    /// the game's load (`/summon`, a chunk, `/data`); its UUID and its position stay.
    fn read_sim_entity(&mut self, e: &mut SimEntity, n: &Nbt) {
        use crate::nbtio::int;
        self.load_portal_cooldown(e.id, n);
        e.vel = crate::nbtio::motion(n.get("Motion")).unwrap_or_default();
        e.rot = crate::nbtio::entity_rot(n);
        (e.fire, e.on_ground, e.fall, e.common) = crate::drops::read_common(n);
        e.kept = Kept::read(n);
        match e.kind {
            EntKind::Falling(_) => {
                let sand = self.default_state("minecraft:sand");
                // Air is kept as read: such an entity is gone at its first tick.
                let state = n.get("BlockState").and_then(|b| self.states.state_of(&self.data, b));
                let s = state.unwrap_or(sand);
                e.kind = EntKind::Falling(s);
                e.time = int(n, "Time").unwrap_or(0) as i32;
                // Falling-block flags: the anvil hurts by default, but at 0 per block without
                // `FallHurtAmount`.
                let flag = |k: &str| int(n, k).map(|v| v != 0);
                let anvil = matches!(
                    self.state_name(s),
                    "minecraft:anvil" | "minecraft:chipped_anvil" | "minecraft:damaged_anvil"
                );
                let per = crate::nbtio::float(n, "FallHurtAmount").unwrap_or(0.0);
                let max = int(n, "FallHurtMax").unwrap_or(40) as i32;
                e.hurt = flag("HurtEntities").unwrap_or(anvil).then_some((per, max));
                e.drop_item = flag("DropItem").unwrap_or(true);
                e.cancel_drop = flag("CancelDrop").unwrap_or(false);
                e.block_data = n.get("TileEntityData").filter(|d| matches!(d, Nbt::Compound(_))).cloned().map(Box::new);
            }
            EntKind::Tnt(_) => {
                e.kind = EntKind::Tnt(int(n, "fuse").map_or(80, |f| i32::from(f as i16)));
                e.power = crate::nbtio::float(n, "explosion_power").map_or(4.0, |p| p.clamp(0.0, 128.0));
                let tnt = self.default_state("minecraft:tnt");
                let block = n.get("block_state").and_then(|b| self.states.state_of(&self.data, b));
                e.block = block.filter(|&s| s != tnt);
                e.owner = crate::nbtio::uuid(n.get("owner"));
            }
        }
    }

    /// The falling block or TNT of slot `i` read back from the compound of a `/data` change: the
    /// values that changed are sent (the fuse and the shown block of a TNT included).
    pub(crate) fn sim_entity_modified(&mut self, i: usize, n: &Nbt) {
        use rc_packets::entity::Meta;
        let was = self.bs.entities.list[i].clone();
        let mut e = was.clone();
        if e.own_tick.is_on() {
            let before = self.sim_entity_nbt(&was);
            e.own_tick.note(|c| c.rewritten(&before, n));
        }
        e.body = self.bs.entities.list[i].body.take();
        self.read_sim_entity(&mut e, n);
        e.pos = crate::nbtio::entity_pos(n);
        e.old = e.pos;
        e.track.needs_sync = true;
        let mut values = e.kept.data_changes(&was.kept);
        if e.shared_flags() != was.shared_flags() {
            values.insert(0, (0, Meta::Byte(e.shared_flags())));
        }
        if let (EntKind::Tnt(fuse), EntKind::Tnt(before)) = (e.kind, was.kind) {
            if fuse != before {
                values.push((8, Meta::Int(fuse)));
                e.sent_fuse = fuse;
            }
            if e.block != was.block {
                let shown = e.block.unwrap_or_else(|| self.default_state("minecraft:tnt"));
                values.push((9, Meta::State(shown as i32)));
            }
        }
        let (id, held) = (e.id, e.observers);
        self.bs.entities.list[i] = e;
        if !values.is_empty() {
            self.tell_holders(held, Event::Entity(EntityEvent::Data { id, values }));
        }
    }

    pub(crate) fn entity_box(e: &SimEntity) -> Aabb {
        Self::sim_box_at(e.pos)
    }

    fn sim_box_at(p: [f64; 3]) -> Aabb {
        let h = FALLING_SIZE / 2.0;
        Aabb { min: [p[0] - h, p[1], p[2] - h], max: [p[0] + h, p[1] + FALLING_SIZE, p[2] + h] }
    }

    /// Physics shared with the client (`rc_physics::body`), re-synced onto the entity.
    pub(crate) fn body_of(&self, e: &mut SimEntity) -> Box<Body> {
        let eye = if matches!(e.kind, EntKind::Tnt(_)) { 0.15 } else { 0.833 };
        let mut b = e
            .body
            .take()
            .unwrap_or_else(|| Box::new(Body::new(e.pos, e.vel, FALLING_SIZE, FALLING_SIZE, f64::from(eye as f32))));
        (b.pos, b.vel, b.on_ground) = (e.pos, e.vel, e.on_ground);
        b.fast_lava = self.fast_lava();
        b.server = true;
        b.no_gravity = e.kept.no_gravity;
        b
    }

    pub(crate) fn put_body(e: &mut SimEntity, b: Box<Body>) {
        (e.pos, e.vel, e.on_ground) = (b.pos, b.vel, b.on_ground);
        e.body = Some(b);
    }

    /// The falling blocks and primed TNT as their own walk (block probes, parked worlds): those
    /// born during it (a TNT primed by another) wait for the next tick.
    #[cfg(test)]
    pub(crate) fn tick_sim_entities(&mut self) {
        crate::server::phase("falling");
        let after = |s: &mut Self| {
            s.sim_post();
            s.sim_track();
        };
        self.walk_alone(crate::walk::bit(crate::walk::Fam::Sim), Self::sim_show_all, after);
    }

    /// Before the walk: who sees each falling block and primed TNT.
    pub(crate) fn sim_show_all(&mut self) {
        let mut list = std::mem::take(&mut self.bs.entities.list);
        for e in list.iter_mut().filter(|e| !e.removed) {
            self.sim_show(e);
            e.track.begin(e.pos, e.vel, e.on_ground);
        }
        self.bs.entities.list = list;
    }

    /// Official server tracking, once the world has ticked: those born since shown, then the falling
    /// block every 20 ticks (the client simulates the rest with the same physics), and the primed TNT
    /// on every tick its fuse burns, sent with it. In full when their last move hit something.
    pub(crate) fn sim_track(&mut self) {
        use crate::mobs::track::Exact;
        let mut list = std::mem::take(&mut self.bs.entities.list);
        for e in list.iter_mut().filter(|e| !e.removed) {
            if !e.track.seen() {
                self.sim_show(e);
            }
            let burnt = matches!(e.kind, EntKind::Tnt(fuse) if fuse != std::mem::replace(&mut e.sent_fuse, fuse));
            e.track.needs_sync |= burnt;
            let hit = e.body.as_ref().is_some_and(|b| b.horizontal_collision || b.vertical_collision);
            let exact = if hit { Exact::Hit } else { Exact::Never };
            let interval = if matches!(e.kind, EntKind::Tnt(_)) { 10 } else { 20 };
            if !e.observers.any() {
                e.track.unseen(e.pos, e.vel, e.on_ground, interval);
                continue;
            }
            self.to_audience(crate::lan::Audience::of(e.observers), || {
                self.track_turned(&mut e.track, e.id, e.pos, e.vel, e.on_ground, interval, e.rot, false, exact);
                if burnt {
                    let values = vec![(8, rc_packets::entity::Meta::Int(e.sent_fuse))];
                    let _ = self.send(Event::Entity(EntityEvent::Data { id: e.id, values }));
                }
            });
        }
        self.bs.entities.list = list;
    }

    /// Falling block or TNT of slot `i`, at its rank in the entity walk (§ 1.2, step 11b).
    pub(crate) fn sim_visit(&mut self, i: usize) {
        let Some(e) = self.bs.entities.list.get(i).filter(|e| !e.removed) else { return };
        // G3-F13: outside a "ticking entities" chunk, frozen.
        let (ticking, mut rank) = (self.entity_ticks_at(e.pos), e.rank);
        let meet = self.meet(&mut rank, ticking, crate::walk::Fam::Sim);
        self.bs.entities.list[i].rank = rank;
        if meet != crate::walk::Meet::Tick {
            return;
        }
        self.bs.entities.list[i].common.count_down();
        // Copy ticked, the slot keeps the old state meanwhile (its physics body moves with the
        // copy: no allocation).
        let body = self.bs.entities.list[i].body.take();
        let mut e = self.bs.entities.list[i].clone();
        self.bs.entities.list[i].own_tick = OwnTick::DURING;
        e.body = body;
        e.old = e.pos;
        match e.kind {
            EntKind::Falling(s) => self.tick_falling(&mut e, s),
            EntKind::Tnt(fuse) => self.tick_tnt(&mut e, fuse),
        }
        self.sim_take_commanded(&mut e);
        if let Some(slot) = self.bs.entities.list.get_mut(i) {
            // Killed by a command during its own tick.
            e.removed |= slot.removed;
            *slot = e;
        }
    }

    /// Slot of `e` while its own tick works on the copy `e`.
    fn sim_own_slot(&mut self, e: &SimEntity) -> Option<&mut SimEntity> {
        self.bs.entities.list.iter_mut().find(|s| s.id == e.id && s.own_tick.is_on())
    }

    /// Before a part of the tick of `e` that may earn an advancement, whose reward function runs at
    /// once: its commands find `e` as it is now, gone if it is spent.
    fn sim_show_to_commands(&mut self, e: &SimEntity) {
        // Without a function, nothing runs a command there.
        if self.cmd.functions.is_empty() {
            return;
        }
        if let Some(slot) = self.sim_own_slot(e) {
            (slot.pos, slot.old, slot.vel, slot.on_ground) = (e.pos, e.old, e.vel, e.on_ground);
            (slot.kind, slot.time, slot.fall) = (e.kind, e.time, e.fall);
            slot.removed |= e.removed;
        }
    }

    /// What commands changed of `e` in its slot since its tick began goes on with `e`.
    fn sim_take_commanded(&mut self, e: &mut SimEntity) {
        let Some(mut c) = self.sim_own_slot(e).and_then(|s| s.own_tick.take()) else { return };
        if let Some(kept) = c.kept.take() {
            e.kept = kept;
        }
        if let Some(at) = c.place {
            (e.pos, e.old, e.vel, e.rot, e.on_ground) = (at.pos, at.pos, at.vel, at.rot, at.on_ground);
        }
        if !c.data.is_empty() {
            let n = c.over(self.sim_entity_nbt(e));
            self.read_sim_entity(e, &n);
            e.pos = crate::nbtio::entity_pos(&n);
            e.old = e.pos;
            e.track.needs_sync = true;
        }
    }

    /// Removed falling blocks and TNT, after the walk.
    pub(crate) fn sim_post(&mut self) {
        if !self.bs.entities.list.iter().any(|e| e.removed) {
            return;
        }
        let gone: Vec<SimEntity> = self.bs.entities.list.extract_if(.., |e| e.removed).collect();
        for e in gone.iter().filter(|e| !e.went_through_portal) {
            self.entity_scores_removed(e.uuid);
        }
        self.tell_gone(&gone.iter().map(|e| (e.id, e.observers)).collect::<Vec<_>>());
    }

    fn tick_falling(&mut self, e: &mut SimEntity, s: u32) {
        if self.view().is_air(s) {
            e.removed = true;
            return;
        }
        e.time += 1;
        let from = e.pos;
        let mut b = self.body_of(e);
        // The movement meets the solid entities it collides with (a shulker, a still happy ghast).
        b.fall_move(&self.world_for_room(Self::room_for_object(e.id, e.pos)), &self.phys);
        let (below, support) = (b.below(&self.phys, &self.world(), 0.2), b.support());
        let (stepped_on, bounced) = (b.stepped_on, std::mem::take(&mut b.bounced));
        Self::put_body(e, b);
        if bounced {
            self.bounced_off(e.pos, support, self.get(below), true, Src::Other);
            e.track.look_next(20);
        }
        if let Some(under) = stepped_on {
            self.object_step_on(under, e.pos, || Src::Other);
        }
        self.sim_contacts(e, from);
        // Its fall, once the blocks crossed have acted. On landing: damage from the anvil or the
        // dripstone, anvil wear.
        self.sim_fall_along(e);
        if e.on_ground && e.fall > 0.0 {
            self.sim_show_to_commands(e);
            self.falling_fall_on(e);
            self.sim_take_commanded(e);
            self.landing_effects(e.pos, below, support, Src::Other, e.kept.silent);
        }
        if e.on_ground {
            e.fall = 0.0;
        }
        // The original block (`s`) is used for loot and for breaking even if the anvil got damaged on
        // landing (26.3); the current state (possibly damaged) is used for placement.
        let orig = s;
        let s = match e.kind {
            EntKind::Falling(s) => s,
            EntKind::Tnt(_) => s,
        };
        // S6: portal; to or from the End, the old one keeps its last tick (26.3 duplication).
        if let Some(dupe) = self.falling_portal(e)
            && !dupe
        {
            return;
        }
        let mut p = [e.pos[0].floor() as i32, e.pos[1].floor() as i32, e.pos[2].floor() as i32];
        let concrete = self.view().kind(s) == Kind::ConcretePowder;
        let mut solidify = concrete && self.fluid_at(p).kind == 1;
        // Fast powder (more than one block per tick): ray from the position before the tick
        // (collision shapes, fluid sources); a water source it touches freezes it there.
        let v2 = e.vel[0] * e.vel[0] + e.vel[1] * e.vel[1] + e.vel[2] * e.vel[2];
        if concrete && v2 > 1.0 {
            let ray = crate::fluid_use::SimRay(self, true);
            let hit = rc_physics::ray::clip(&ray, e.old, e.pos, rc_physics::ray::Fluids::SourceOnly);
            if !hit.miss && self.fluid_at(hit.pos).kind == 1 {
                p = hit.pos;
                solidify = true;
            }
        }
        if !e.on_ground && !solidify {
            if (e.time > 100 && (p[1] <= self.dim.height.min_y || p[1] >= self.top_y())) || e.time > 600 {
                // Lost (out of the world or too long): dropped as an item according to `entity_drops`.
                if e.drop_item && self.rule("minecraft:entity_drops", true) {
                    self.falling_spawn_item(e, orig);
                }
                e.removed = true;
            }
        } else {
            let cur = self.get(p);
            e.vel = [e.vel[0] * 0.7, e.vel[1] * -0.5, e.vel[2] * 0.7];
            if self.view().kind(cur) != Kind::MovingPiston {
                let drops = e.drop_item && self.rule("minecraft:entity_drops", true);
                if e.cancel_drop {
                    // Suspicious sand or gravel, anvil worn down to the end: broken on arrival.
                    e.removed = true;
                    self.falling_broken(e, orig, p);
                } else {
                    let may_replace = self.view().replaceable(cur) || self.view().is_air(cur);
                    let continue_falling = self.is_free_below(p) && (!concrete || !solidify);
                    let v = self.view();
                    let mut st = if solidify { v.default_state(v.table.pair[v.block(s) as usize]) } else { s };
                    let survive = self.can_survive(st, p) && !continue_falling;
                    if may_replace && survive {
                        if self.view().has(st, PropKey::Waterlogged)
                            && self.fluid_at(p).kind == 1
                            && self.fluid_at(p).source
                        {
                            st = self.view().set_bool(st, PropKey::Waterlogged, true);
                        }
                        if self.set_block(p, st, flag::ALL) {
                            self.send_block(p);
                            e.removed = true;
                            self.on_land(p, st, cur, e.kept.silent);
                            self.falling_gives_block_data(e, p);
                        } else if drops {
                            e.removed = true;
                            self.falling_broken(e, orig, p);
                            self.falling_spawn_item(e, orig);
                        }
                    } else {
                        // Occupied slot (torch, slab...) or block that does not fit: item dropped.
                        e.removed = true;
                        if drops {
                            self.falling_broken(e, orig, p);
                            self.falling_spawn_item(e, orig);
                        }
                    }
                }
            }
        }
        // Single-precision drag, like the one the client foresees.
        e.vel = e.vel.map(|v| v * f64::from(0.98f32));
    }

    /// The data the falling block `e` carried go to the block entity it became at `p`, over what
    /// that one has.
    fn falling_gives_block_data(&mut self, e: &mut SimEntity, p: P) {
        if let Some(data) = e.block_data.take()
            && let Nbt::Compound(fields) = *data
            && let Some(mut be) = self.data_of_block(p)
        {
            for (key, value) in fields {
                crate::nbtio::set(&mut be, &key, value);
            }
            self.set_block_data(p, be);
        }
    }

    /// Fall distance of a primed TNT or a falling block once the blocks its last movements crossed
    /// have acted.
    fn sim_fall_along(&self, e: &mut SimEntity) {
        let Some(b) = e.body.as_deref_mut() else { return };
        let (fall, water) = b.fall_along(e.fall, e.fell_in_water, &self.world(), &self.phys);
        e.fall = fall;
        e.fell_in_water = water && matches!(e.kind, EntKind::Falling(_));
    }

    /// The same, then its landing on `below` (`support`: the block that holds it up).
    fn sim_falls(&mut self, e: &mut SimEntity, below: P, support: Option<P>) {
        self.sim_fall_along(e);
        if !e.on_ground {
            return;
        }
        if e.fall > 0.0 {
            self.landing_effects(e.pos, below, support, Src::Other, e.kept.silent);
        }
        e.fall = 0.0;
    }

    /// What the movements `moves` of an entity of the server crossed that acts on its fall
    /// (`box_at`: its box at a position; `touched`: see [`rc_physics::crossed_by_fall`]).
    pub(crate) fn crossed_by_fall(
        &mut self,
        moves: &[crate::inside_blocks::Move],
        box_at: impl Fn([f64; 3]) -> Aabb,
        touched: impl Fn(u32) -> bool,
    ) -> rc_physics::CrossedByFall {
        let mut seen = std::mem::take(&mut self.contact.fall_cells);
        let moves = moves.iter().map(crate::inside_blocks::Move::parts);
        let crossed = rc_physics::crossed_by_fall(moves, box_at, touched, &mut seen, &self.world(), &self.phys);
        self.contact.fall_cells = seen;
        crossed
    }

    /// Rest of the fall-damage check on landing of a non-living entity after a fall:
    /// effects of the block hit (farmland draws a random roll before testing the entity
    /// type, honey plays its slide), then the `hit_ground` game event (state of the main
    /// carrier block, otherwise of the block hit).
    pub(crate) fn landing_effects(&mut self, pos: [f64; 3], below: P, support: Option<P>, src: Src, silent: bool) {
        let on = self.get(below);
        match self.state_name(on) {
            "minecraft:farmland" => {
                let _ = self.bs.rng.next_float();
            }
            // "Neutral" category (non-living entity); a silent one plays nothing.
            "minecraft:honey_block" if !silent => self.play_sound("minecraft:block.honey_block.slide", 6, pos, 1.0, 1.0),
            _ => {}
        }
        let st = support.map_or(on, |p| self.get(p));
        self.game_event_src("minecraft:hit_ground", pos, Some(src), Some(st));
    }

    /// Falling block that reached the ground after a fall (the reaction to a fall onto a block of the block hit, then
    /// the fall damage): only the anvil and the dripstone hurt, the anvil wears down.
    fn falling_fall_on(&mut self, e: &mut SimEntity) {
        let EntKind::Falling(s) = e.kind else { return };
        let below = {
            let b = e.body.as_deref().map(|b| b.below(&self.phys, &self.world(), 0.2));
            b.unwrap_or_else(|| [e.pos[0].floor() as i32, (e.pos[1] - 0.2).floor() as i32, e.pos[2].floor() as i32])
        };
        let on = self.get(below);
        // Distance passed on by the block hit (the damage factor is ignored here).
        let rc_physics::FallRule::Damage(fall, ..) = self.phys.fall_rule(on, e.fall, false) else { return };
        let Some((per, max)) = e.hurt else { return };
        let n = (fall - 1.0).ceil() as i32;
        if n < 0 {
            return;
        }
        let block = self.state_name(s).to_owned();
        let anvil = matches!(block.as_str(), "minecraft:anvil" | "minecraft:chipped_anvil" | "minecraft:damaged_anvil");
        let ty = if anvil {
            "minecraft:falling_anvil"
        } else if matches!(self.view().kind(s), Kind::Speleothem { .. }) {
            "minecraft:falling_stalactite"
        } else {
            "minecraft:falling_block"
        };
        let damage = ((n as f32 * per).floor()).min(max as f32);
        // Living entities (neither creative nor spectator) in the block's box: the mobs, the
        // mannequins, the players.
        let bb = Self::entity_box(e);
        let thing = Some(Thing::its_own(self.loose_display(Loose::Sim(e))));
        let outer = self.proj.hitting.replace(e.id);
        let ids: Vec<i32> = self.mobs.list.iter().filter(|m| m.alive()).map(|m| m.id).collect();
        for id in ids {
            let Some(mb) = self.ent_bbox(crate::mobs::mob::Ent::Mob(id)) else { continue };
            if !mb.intersects(&bb) {
                continue;
            }
            let Some(i) = self.mob_index(id) else { continue };
            let Some(mut o) = self.mobs.list.take(i) else { continue };
            self.with_thing_named(thing.clone(), |s| s.mob_hurt(&mut o, ty, damage, None, Some(e.pos)));
            self.mobs.list.put(i, o);
        }
        for (id, k) in self.deco_touching(&bb, false) {
            if k == crate::decoration::DKind::Mannequin {
                self.deco_hurt(id, ty, damage, None, Some(e.pos));
            }
        }
        for seat in self.seats_of_players_touching(&bb) {
            self.as_player(seat, |s| s.falling_hurts_player(e.pos, thing.clone(), ty, damage));
        }
        self.proj.hitting = outer;
        if anvil && damage > 0.0 && self.bs.rng.next_float() < 0.05 + n as f32 * 0.05 {
            let next = match block.as_str() {
                "minecraft:anvil" => Some("minecraft:chipped_anvil"),
                "minecraft:chipped_anvil" => Some("minecraft:damaged_anvil"),
                _ => None,
            };
            match next {
                None => e.cancel_drop = true,
                Some(n) => {
                    let v = self.view();
                    let facing = v.get(s, PropKey::Facing).unwrap_or("north").to_owned();
                    let d = v.default_state(self.bs.t.block_id(n));
                    e.kind = EntKind::Falling(v.set(d, PropKey::Facing, &facing));
                }
            }
        }
    }

    /// The installed player struck by the block fallen at `from`, which is `thing`.
    fn falling_hurts_player(&mut self, from: [f64; 3], thing: Option<Thing>, ty: &str, damage: f32) {
        if !matches!(self.game_mode, 1 | 3) {
            let kb = Some((from[0] - self.pos[0], from[2] - self.pos[2]));
            self.prog.dmg_src.pos = Some(from);
            self.with_thing_named(thing, |s| s.player_hurt_kb(ty, damage, kb));
        }
    }

    /// Falling block dropped as an item at its position (pickup delay 10).
    fn falling_spawn_item(&mut self, e: &SimEntity, s: u32) {
        let name = self.state_name(s).to_owned();
        let known = self.data.registry("minecraft:item").is_some_and(|r| r.entries.contains(&name));
        if known && name != "minecraft:air" {
            let stack = crate::player::Stack { id: name, count: 1, components: None };
            self.spawn_item_random(e.pos, stack, 10);
        }
    }

    /// Falling block broken on arrival: sound of the anvil, of the
    /// dripstone (not when it is silent), or breaking of suspicious sand and gravel.
    fn falling_broken(&mut self, e: &SimEntity, s: u32, p: P) {
        let name = self.state_name(s).to_owned();
        let sound = |s: &mut Server, event: i32| {
            if !e.kept.silent {
                s.level_event(event, p, 0);
            }
        };
        match name.as_str() {
            "minecraft:anvil" | "minecraft:chipped_anvil" | "minecraft:damaged_anvil" => sound(self, 1029),
            "minecraft:pointed_dripstone" => sound(self, 1045),
            "minecraft:sulfur_spike" => sound(self, 1052),
            "minecraft:icicle" => sound(self, 1055),
            "minecraft:suspicious_sand" | "minecraft:suspicious_gravel" => {
                let b = Self::entity_box(e);
                let c = [(b.min[0] + b.max[0]) / 2.0, (b.min[1] + b.max[1]) / 2.0, (b.min[2] + b.max[2]) / 2.0];
                let at = [c[0].floor() as i32, c[1].floor() as i32, c[2].floor() as i32];
                // Silent, it still shows its pieces.
                self.level_event(if e.kept.silent { 2014 } else { 2001 }, at, s as i32);
                self.game_event_src(
                    "minecraft:block_destroy",
                    c,
                    Some(crate::mobs::recent::vibration::Src::Other),
                    None,
                );
            }
            _ => {}
        }
    }

    fn is_free_below(&self, p: P) -> bool {
        let s = self.get(below(p));
        let v = self.view();
        v.is_air(s)
            || matches!(v.kind(s), Kind::Fire | Kind::SoulFire)
            || v.info(s).has(rc_data::flags::LIQUID)
            || v.replaceable(s)
    }

    fn on_land(&mut self, p: P, s: u32, replaced: u32, silent: bool) {
        // Anvil placed: landing sound.
        if !silent
            && matches!(self.state_name(s), "minecraft:anvil" | "minecraft:chipped_anvil" | "minecraft:damaged_anvil")
        {
            self.level_event(1031, p, 0);
        }
        // Block replaced in water, or water touching a face (except through a
        // full face).
        if self.view().kind(s) == Kind::ConcretePowder && self.powder_hardens(p, replaced) {
            let c = self.view().default_state(self.bs.t.pair[self.view().block(s) as usize]);
            self.set_block(p, c, flag::ALL);
        }
    }

    fn tick_tnt(&mut self, e: &mut SimEntity, fuse: i32) {
        // Portal first (mark of the previous tick). Gone elsewhere, the old one
        // still finishes its tick (fuse, explosion at 0 like game 26.3) then disappears.
        let gone = self.tnt_portal(e);
        // Same tick as the client: gravity, movement, friction, bounce, fuse, currents.
        let from = e.pos;
        let mut b = self.body_of(e);
        let mut fuse = fuse;
        // "In water" state read before the tick (updated at the end of the previous tick).
        let wet = b.was_in_water();
        // The movement meets the solid entities it collides with (a shulker, a still happy ghast).
        let alive = b.tick_tnt(&self.world_for_room(Self::room_for_object(e.id, e.pos)), &self.phys, &mut fuse);
        let (below, support) = (b.below(&self.phys, &self.world(), 0.2), b.support());
        let (stepped_on, honey_slides) = (b.stepped_on, b.honey_slides);
        let bounced = std::mem::take(&mut b.bounced);
        Self::put_body(e, b);
        e.kind = EntKind::Tnt(fuse);
        if bounced {
            self.bounced_off(e.pos, support, self.get(below), false, Src::Other);
            e.track.look_next(10);
        }
        // Gone elsewhere (removed): the blocks no longer have any effect.
        if !gone {
            if let Some(under) = stepped_on {
                self.object_step_on(under, e.pos, || Src::Other);
            }
            for _ in 0..honey_slides {
                self.object_honey_slide_effects(e.id, e.pos, e.kept.silent);
            }
            self.sim_contacts(e, from);
            // Its fall and its landing, before the explosion.
            self.sim_falls(e, below, support);
            // Portals touched by this movement, handled on the next tick.
            self.sim_entity_portal_mark(e);
        }
        if !alive {
            e.removed = true;
            // Without the `tnt_explodes` rule, the TNT fizzles out without computing anything.
            if self.rule("minecraft:tnt_explodes", true) {
                let c = [e.pos[0], e.pos[1] + FALLING_SIZE * 0.0625, e.pos[2]];
                // `explode` event emitted by the primed TNT (non-living entity), then
                // the common explosion: damage, knockback, loot, packet (particles and sound).
                self.game_event_src("minecraft:explode", c, Some(crate::mobs::recent::vibration::Src::Other), None);
                // Local network: primed by another player of this world, it explodes with them
                // installed, like a projectile of theirs (its owner is "the player").
                let walk_player = self.installed_seat();
                let seat = self.other_owner_seat_here(e.owner);
                if let Some(seat) = seat {
                    self.switch_installed_player(seat);
                }
                self.sim_show_to_commands(e);
                let owner = self.living_owner(e.owner);
                self.blast_direct_next(owner, e.id, |s| s.sim_entity_nbt(e)); // L10-COMBAT
                self.proj.blast_name_next = owner.is_none().then(|| self.loose_display(Loose::Sim(e)));
                self.proj.blast_silent_next = e.kept.silent;
                // In water: state at the end of the previous tick, like the game.
                self.tnt_explode(e.id, c, e.power, owner, wet, e.used_portal);
                if seat.is_some() {
                    self.switch_installed_player(walk_player);
                }
            }
        }
    }

    /// Primed TNT and falling blocks whose box touches `area`, each handed to `apply` (push,
    /// drag) with its body taken out of it.
    pub(crate) fn push_sim_entities(&mut self, area: &Aabb, apply: &dyn Fn(&mut dyn PistonTarget)) {
        for i in 0..self.bs.entities.list.len() {
            let e = &self.bs.entities.list[i];
            if e.removed || !Self::entity_box(e).intersects(area) {
                continue;
            }
            // The list is lent out only while the body is built: the effects of each push need it
            // back in place (the plates count the entity in its slot).
            let mut list = std::mem::take(&mut self.bs.entities.list);
            let b = self.body_of(&mut list[i]);
            self.bs.entities.list = list;
            let mut target = PushedSimEntity { s: self, i, b };
            apply(&mut target);
            let PushedSimEntity { b, .. } = target;
            Self::put_body(&mut self.bs.entities.list[i], b);
        }
    }

    /// The blocks crossed by the push of the TNT or falling block of slot `i` (body `b`) from
    /// `from`, as after its own movement: stepped on, honey slide (TNT), plates and tripwire. Its
    /// slot already holds its new position: the plates count it there.
    fn sim_block_effects_after_push(&mut self, i: usize, b: &Body, from: [f64; 3]) {
        let e = &self.bs.entities.list[i];
        if e.removed || b.no_physics {
            return;
        }
        let (id, pos, tnt, on_ground) = (e.id, e.pos, matches!(e.kind, EntKind::Tnt(_)), e.on_ground);
        let silent = e.kept.silent;
        if let Some(under) = b.stepped_on {
            self.object_step_on(under, pos, || Src::Other);
        }
        if tnt {
            for _ in 0..b.honey_slides {
                self.object_honey_slide_effects(id, pos, silent);
            }
        }
        self.contact_triggers(from, pos, FALLING_SIZE / 2.0, FALLING_SIZE, on_ground, Src::Other);
        if !tnt {
            self.falling_block_crushes_frogspawn();
        }
        // A push down adds to its fall, the ground lands it.
        let e = &self.bs.entities.list[i];
        if e.fall == 0.0 && pos[1] >= from[1] {
            return;
        }
        let (mut fall, water) = (e.fall, e.fell_in_water);
        let crossed = self.crossed_by_fall(&[crate::inside_blocks::Move::straight(from, pos)], Self::sim_box_at, |_| false);
        if crossed.forgotten {
            fall = 0.0;
        }
        let water = water || crossed.water;
        fall = rc_physics::fall_after(fall, pos[1] - from[1], water || b.was_in_water(), b.in_lava());
        if on_ground && fall > 0.0 {
            let below = b.below(&self.phys, &self.world(), 0.2);
            // An anvil hurts what it is pushed onto, and wears down, like at the end of its own fall.
            let mut landed = self.bs.entities.list[i].clone();
            landed.fall = fall;
            self.falling_fall_on(&mut landed);
            let e = &mut self.bs.entities.list[i];
            (e.kind, e.cancel_drop) = (landed.kind, landed.cancel_drop);
            self.landing_effects(pos, below, b.support(), Src::Other, silent);
        }
        let e = &mut self.bs.entities.list[i];
        e.fall = if on_ground { 0.0 } else { fall };
        e.fell_in_water = water && !tnt;
    }

    /// G5-F02e: plates and tripwire right after the movement from `from` (before the portal,
    /// the landing or the explosion); the entity, taken out of the list, counts at its current box.
    fn sim_contacts(&mut self, e: &SimEntity, from: [f64; 3]) {
        self.contact.ticking_sim = Some((e.id, Self::entity_box(e)));
        self.contact_triggers(from, e.pos, FALLING_SIZE / 2.0, FALLING_SIZE, e.on_ground, Src::Other);
        self.contact.ticking_sim = None;
        if matches!(e.kind, EntKind::Falling(_)) {
            self.falling_block_crushes_frogspawn();
        }
    }

    /// Primed TNT and falling blocks to write into the entity chunks, with the fields the game
    /// saves (common part, then fuse, block and power of the TNT, or state, duration and flags of
    /// the falling block). Never saved before: lost on reload.
    pub(crate) fn sim_entities_into_chunks(&self, by_chunk: &mut std::collections::BTreeMap<(i32, i32), Vec<Nbt>>) {
        for e in self.bs.entities.list.iter().filter(|e| !e.removed && !self.rides.carried(e.id)) {
            let c = ((e.pos[0].floor() as i32) >> 4, (e.pos[2].floor() as i32) >> 4);
            by_chunk.entry(c).or_default().push(self.with_passengers(e.id, self.sim_entity_nbt(e)));
        }
    }

    /// Saved compound of a primed TNT or a falling block.
    pub(crate) fn sim_entity_nbt(&self, e: &SimEntity) -> Nbt {
        let flag = |b: bool| Nbt::Byte(i8::from(b));
        let mut f: Vec<(String, Nbt)> = vec![("id".into(), Nbt::String(e.type_name().into()))];
        let part = crate::drops::Part {
            pos: e.pos,
            vel: e.vel,
            rot: e.rot,
            fall: e.fall,
            fire: e.fire,
            on_ground: e.on_ground,
            common: e.common,
            cooldown: self.portal_cooldown(e.id),
            uuid: e.uuid,
        };
        crate::drops::write_common(&mut f, part, &e.kept);
        match e.kind {
            EntKind::Tnt(fuse) => {
                f.push(("fuse".into(), Nbt::Short(fuse as i16)));
                let block = e.block.unwrap_or_else(|| self.default_state("minecraft:tnt"));
                // The game's common state form (bare id for a default state), like chunk palettes.
                f.push(("block_state".into(), self.states.palette_entry(&self.data, block)));
                if e.power != 4.0 {
                    f.push(("explosion_power".into(), Nbt::Float(e.power)));
                }
                if let Some(u) = e.owner {
                    f.push(("owner".into(), crate::nbtio::uuid_nbt(u)));
                }
            }
            EntKind::Falling(s) => {
                let (per, max) = e.hurt.unwrap_or((0.0, 40));
                f.push(("BlockState".into(), self.states.palette_entry(&self.data, s)));
                f.push(("Time".into(), Nbt::Int(e.time)));
                f.push(("DropItem".into(), flag(e.drop_item)));
                f.push(("HurtEntities".into(), flag(e.hurt.is_some())));
                f.push(("FallHurtAmount".into(), Nbt::Float(per)));
                f.push(("FallHurtMax".into(), Nbt::Int(max)));
                if let Some(d) = &e.block_data {
                    f.push(("TileEntityData".into(), (**d).clone()));
                }
                f.push(("CancelDrop".into(), flag(e.cancel_drop)));
            }
        }
        Nbt::Compound(f)
    }

    /// TNT block blown up by an explosion: primed with a short fuse, owned by
    /// the explosion's author (`owner`: the living entity behind it, see `explode_with`).
    pub(crate) fn tnt_was_exploded(&mut self, p: P, owner: Option<crate::mobs::mob::Ent>) {
        if self.rule("minecraft:tnt_explodes", true) {
            self.spawn_tnt(p, true, owner);
        }
    }

    /// Blast of an explosion on non-living entities:
    /// primed TNT (pushed from its feet, never hurt), falling block (pushed), item
    /// on the ground and orb (hurt, destroyed at 0 health, pushed). `exclude`: the TNT that
    /// explodes; `by`: author; `direct_wet`: direct source in water; `blocklike`: items
    /// on the ground that are hit (mob rule or destroyed blocks).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn explosion_hits_objects(
        &mut self,
        center: [f64; 3],
        radius: f32,
        exclude: Option<i32>,
        ty: &str,
        by: Option<crate::mobs::mob::Ent>,
        direct_wet: bool,
        blocklike: bool,
    ) {
        self.objects_blast(center, radius, exclude, blocklike, Some((ty, by)), 1.0);
        // Paintings, frames, armor stands, cushions.
        self.deco_explosion(center, radius, ty, by, direct_wet, blocklike);
    }

    /// Knockback alone of a burst (wind) on the same non-living entities, × `mult`.
    pub(crate) fn blast_push_objects(&mut self, center: [f64; 3], radius: f32, mult: f64, blocklike: bool) {
        self.objects_blast(center, radius, None, blocklike, None, mult);
    }

    /// Blast on primed TNT, falling blocks, items on the ground (`blocklike`) and orbs: damage
    /// of `hurt` (type, author) if any, knockback × `mult`. The objects in reach are
    /// gathered once with their slot and weighed together (`RUSTCRAFT_OPT_BLAST_OBJECTS_ONE_PASS`):
    /// only velocities and the items' and orbs' health change on the way, never a block nor a
    /// position, so every part can be worked out before the first push.
    fn objects_blast(
        &mut self,
        center: [f64; 3],
        radius: f32,
        exclude: Option<i32>,
        blocklike: bool,
        hurt: Option<(&str, Option<Ent>)>,
        mult: f64,
    ) {
        if !crate::mobs::visible_part::VisiblePartPaths::current().objects_one_pass {
            return self.objects_blast_one_by_one(center, radius, exclude, blocklike, hurt, mult);
        }
        let double = f64::from(radius * 2.0);
        let objects = self.objects_in_blast_reach(center, double, exclude, blocklike);
        let boxes: Vec<Aabb> = objects.iter().map(|o| o.bbox).collect();
        let parts = self.seen_percents(center, &boxes);
        for (o, part) in objects.iter().zip(parts) {
            let exposure = f64::from(part);
            let kp = (1.0 - o.dist) * exposure * mult;
            let kb = self.blast_push_of(o.id, o.dir, kp);
            match o.slot {
                BlastObjectSlot::Sim(i) => {
                    let hurt = hurt.is_some() && self.blast_may_hurt_object(self.bs.entities.list[i].uuid);
                    let e = &mut self.bs.entities.list[i];
                    e.vel = [e.vel[0] + kb[0], e.vel[1] + kb[1], e.vel[2] + kb[2]];
                    e.track.needs_sync = true;
                    // The falling block registers a hit (velocity returned right away); the TNT does not.
                    e.track.sync_velocity |= !matches!(e.kind, EntKind::Tnt(_)) && hurt;
                }
                BlastObjectSlot::Item(k) => {
                    let damage = blast_damage(o.dist, exposure, double);
                    let hurt = hurt.filter(|_| self.blast_may_hurt_object(self.life.drops[k].uuid));
                    let hit = hurt.is_some_and(|(ty, by)| self.item_hurt_at(k, ty, damage, by));
                    if let Some(d) = self.life.drops.get_mut(k).filter(|d| !d.is_removed()) {
                        d.push_sync(kb, hit);
                    }
                }
                BlastObjectSlot::Orb(k) => {
                    let damage = blast_damage(o.dist, exposure, double);
                    let hurt = hurt.filter(|_| self.blast_may_hurt_object(self.life.orbs[k].uuid));
                    let hit = hurt.is_some_and(|(ty, by)| self.orb_hurt_at(k, ty, damage, by));
                    if let Some(orb) = self.life.orbs.get_mut(k).filter(|orb| !orb.is_removed()) {
                        orb.push_sync(kb, hit);
                    }
                }
            }
        }
    }

    /// The objects within reach of an explosion (relative distance at most 1, `double`: twice
    /// its radius), in the order the blast takes them: primed TNT and falling blocks, then items
    /// on the ground (`blocklike`), then orbs, each in list order.
    fn objects_in_blast_reach(&self, center: [f64; 3], double: f64, exclude: Option<i32>, blocklike: bool) -> Vec<BlastObject> {
        let mut objects = Vec::new();
        let mut take = |slot, id, pos: [f64; 3], eye: f64, bbox| {
            let d = [pos[0] - center[0], pos[1] - center[1], pos[2] - center[2]];
            let dist = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt() / double;
            if dist > 1.0 {
                return;
            }
            let dir = crate::mobs::mth::normalize([pos[0] - center[0], pos[1] + eye - center[1], pos[2] - center[2]]);
            objects.push(BlastObject { slot, id, dist, dir, bbox });
        };
        for (i, e) in self.bs.entities.list.iter().enumerate() {
            if e.removed || Some(e.id) == exclude {
                continue;
            }
            let eye = if matches!(e.kind, EntKind::Tnt(_)) { 0.0 } else { f64::from(0.833f32) };
            take(BlastObjectSlot::Sim(i), e.id, e.pos, eye, Self::entity_box(e));
        }
        // Only the item on the ground escapes the blast when neither the rule nor the explosion
        // touch the blocks; the falling block and the orb always take it.
        if blocklike {
            for (k, d) in self.life.drops.iter().enumerate().filter(|(_, d)| !d.is_removed()) {
                take(BlastObjectSlot::Item(k), d.id, d.pos, f64::from(0.2125f32), ground_object_box(d.pos, 0.125, 0.25));
            }
        }
        for (k, o) in self.life.orbs.iter().enumerate().filter(|(_, o)| !o.is_removed()) {
            take(BlastObjectSlot::Orb(k), o.id, o.pos, f64::from(0.425f32), ground_object_box(o.pos, 0.25, 0.5));
        }
        objects
    }

    /// What a blast adds to the velocity of object `id`: nothing while it rides something.
    fn blast_push_of(&self, id: i32, dir: [f64; 3], power: f64) -> [f64; 3] {
        if self.rides.vehicle_of(id).is_some() { [0.0; 3] } else { dir.map(|v| v * power) }
    }

    /// The former object pass (`RUSTCRAFT_OPT_BLAST_OBJECTS_ONE_PASS=0`): every item and orb
    /// gathered, each object weighed alone, items and orbs searched for by identifier.
    fn objects_blast_one_by_one(
        &mut self,
        center: [f64; 3],
        radius: f32,
        exclude: Option<i32>,
        blocklike: bool,
        hurt: Option<(&str, Option<Ent>)>,
        mult: f64,
    ) {
        let double = f64::from(radius * 2.0);
        // Relative distance, direction (from `origin`) and visible part.
        let blast = |s: &Server, pos: [f64; 3], origin: [f64; 3], b: &Aabb| -> Option<(f64, [f64; 3], f64)> {
            let d = [pos[0] - center[0], pos[1] - center[1], pos[2] - center[2]];
            let dist = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt() / double;
            if dist > 1.0 {
                return None;
            }
            let dir = crate::mobs::mth::normalize([origin[0] - center[0], origin[1] - center[1], origin[2] - center[2]]);
            Some((dist, dir, f64::from(s.seen_percent(center, b))))
        };
        let damage = |dist: f64, exposure: f64| {
            let pow = (1.0 - dist) * exposure;
            ((pow * pow + pow) / 2.0 * 7.0 * double + 1.0) as f32
        };
        for i in 0..self.bs.entities.list.len() {
            let e = &self.bs.entities.list[i];
            if e.removed || Some(e.id) == exclude {
                continue;
            }
            let tnt = matches!(e.kind, EntKind::Tnt(_));
            let eye = if tnt { 0.0 } else { f64::from(0.833f32) };
            let Some((dist, dir, exposure)) =
                blast(self, e.pos, [e.pos[0], e.pos[1] + eye, e.pos[2]], &Self::entity_box(e))
            else {
                continue;
            };
            let kp = (1.0 - dist) * exposure * mult;
            let kb = self.blast_push_of(e.id, dir, kp);
            let hurt = hurt.is_some() && self.blast_may_hurt_object(e.uuid);
            let e = &mut self.bs.entities.list[i];
            e.vel = [e.vel[0] + kb[0], e.vel[1] + kb[1], e.vel[2] + kb[2]];
            e.track.needs_sync = true;
            // The falling block registers a hit (velocity returned right away); the TNT does not.
            e.track.sync_velocity |= !tnt && hurt;
        }
        // Only the item on the ground escapes the blast when neither the rule nor the explosion touch
        // the blocks; the falling block and the orb always take it.
        let items: Vec<(i32, u128, [f64; 3])> = if blocklike {
            self.life.drops.iter().filter(|d| !d.is_removed()).map(|d| (d.id, d.uuid, d.pos)).collect()
        } else {
            Vec::new()
        };
        for (id, uuid, pos) in items {
            let h = 0.125;
            let b = Aabb { min: [pos[0] - h, pos[1], pos[2] - h], max: [pos[0] + h, pos[1] + 0.25, pos[2] + h] };
            let Some((dist, dir, exposure)) = blast(self, pos, [pos[0], pos[1] + f64::from(0.2125f32), pos[2]], &b)
            else {
                continue;
            };
            let hurt = hurt.filter(|_| self.blast_may_hurt_object(uuid));
            let hit = hurt.is_some_and(|(ty, by)| self.item_hurt(id, ty, damage(dist, exposure), by));
            let kp = (1.0 - dist) * exposure * mult;
            let kb = self.blast_push_of(id, dir, kp);
            if let Some(d) = self.life.drops.iter_mut().find(|d| d.id == id && !d.is_removed()) {
                d.push_sync(kb, hit);
            }
        }
        let orbs: Vec<(i32, u128, [f64; 3])> =
            self.life.orbs.iter().filter(|o| !o.is_removed()).map(|o| (o.id, o.uuid, o.pos)).collect();
        for (id, uuid, pos) in orbs {
            let h = 0.25;
            let b = Aabb { min: [pos[0] - h, pos[1], pos[2] - h], max: [pos[0] + h, pos[1] + 0.5, pos[2] + h] };
            let Some((dist, dir, exposure)) = blast(self, pos, [pos[0], pos[1] + f64::from(0.425f32), pos[2]], &b)
            else {
                continue;
            };
            let hurt = hurt.filter(|_| self.blast_may_hurt_object(uuid));
            let hit = hurt.is_some_and(|(ty, by)| self.orb_hurt(id, ty, damage(dist, exposure), by));
            let kp = (1.0 - dist) * exposure * mult;
            let kb = self.blast_push_of(id, dir, kp);
            if let Some(o) = self.life.orbs.iter_mut().find(|o| o.id == id && !o.is_removed()) {
                o.push_sync(kb, hit);
            }
        }
    }

}

/// Where an object an explosion reaches sits in its list.
#[derive(Clone, Copy)]
enum BlastObjectSlot {
    /// Primed TNT or falling block of `bs.entities.list`.
    Sim(usize),
    Item(usize),
    Orb(usize),
}

/// An object within reach of an explosion: its slot, relative distance, push direction (from the
/// centre to its eyes) and box.
struct BlastObject {
    slot: BlastObjectSlot,
    id: i32,
    dist: f64,
    dir: [f64; 3],
    bbox: Aabb,
}

/// Box of an item (half width 0.125, height 0.25) or an orb (0.25, 0.5) at `pos`.
fn ground_object_box(pos: [f64; 3], half_width: f64, height: f64) -> Aabb {
    Aabb {
        min: [pos[0] - half_width, pos[1], pos[2] - half_width],
        max: [pos[0] + half_width, pos[1] + height, pos[2] + half_width],
    }
}

/// Damage of an explosion at relative distance `dist` with visible part `exposure`, `double`
/// twice its radius.
fn blast_damage(dist: f64, exposure: f64, double: f64) -> f32 {
    let pow = (1.0 - dist) * exposure;
    ((pow * pow + pow) / 2.0 * 7.0 * double + 1.0) as f32
}

impl Server {
    /// Entities that trigger blocks (plates, tripwire) whose box touches `b`; `living`:
    /// living entities only (stone plates).
    pub(crate) fn count_entities_in(&self, b: &Aabb, living: bool) -> usize {
        self.entities_in(b, living, None, true)
    }

    /// Non-spectator entities whose box touches `b`: the players of this world, mobs, armor stands
    /// and mannequins, and, unless `living`, falling blocks, TNT, items on the ground, orbs, projectiles, effect
    /// clouds, llama spit, minecarts and boats. `except`: mob left out; `triggers`: without those
    /// that ignore trigger blocks (bats, marker armor stands); the decorations a trigger block
    /// feels (armor stands, mannequins, and unless `living` the hung or laid ones) count then.
    pub(crate) fn entities_in(&self, b: &Aabb, living: bool, except: Option<i32>, triggers: bool) -> usize {
        let hit = |o: &Aabb| (0..3).all(|i| o.max[i] > b.min[i] && o.min[i] < b.max[i]);
        let around = |pos: [f64; 3], w: f64, h: f64| Aabb {
            min: [pos[0] - w / 2.0, pos[1], pos[2] - w / 2.0],
            max: [pos[0] + w / 2.0, pos[1] + h, pos[2] + w / 2.0],
        };
        let mut n = 0;
        if self.game_mode != 3
            && self.player_stands_here()
            && self.ent_bbox(crate::mobs::mob::Ent::Player).is_some_and(|pb| hit(&pb))
        {
            n += 1;
        }
        n += self.other_players_in(b).len();
        n += self
            .mobs
            .list
            .iter()
            .filter(|m| {
                !m.removed
                    && Some(m.id) != except
                    && !(triggers && m.kind == crate::mobs::species::Kind::Bat)
                    && hit(&m.bbox())
            })
            .count();
        // G5-F02e: mob being ticked (taken out of the list) that touches a trigger block.
        if let Some((id, mb, ignores)) = self.contact.ticking
            && Some(id) != except
            && !(triggers && ignores)
            && hit(&mb)
        {
            n += 1;
        }
        n += if triggers { self.deco_trigger_count(b, living) } else { self.living_decorations_touching(&hit, false) };
        if !living {
            let c = &self.contact;
            // Falling block or TNT being ticked: its current box, not its stale slot.
            let ts = c.ticking_sim;
            n += self
                .bs
                .entities
                .list
                .iter()
                .filter(|e| !e.removed && ts.is_none_or(|t| t.0 != e.id) && hit(&Self::entity_box(e)))
                .count();
            n += usize::from(ts.is_some_and(|t| hit(&t.1)));
            // Items and orbs: the list (during a run with it taken out, the ones born since the
            // run began, the others' positions kept up to date as it goes on), and the one being
            // ticked out of its slot where it is now.
            let seen = |p: [f64; 3], gone: bool, w: f64| !gone && hit(&around(p, w, w));
            let live = |l: &[([f64; 3], bool)], w: f64| l.iter().filter(|&&(p, gone)| seen(p, gone, w)).count();
            let one = |t: Option<([f64; 3], bool)>, w: f64| usize::from(t.is_some_and(|(p, gone)| seen(p, gone, w)));
            n += self.life.drops.iter().filter(|d| !d.is_removed() && hit(&around(d.pos, 0.25, 0.25))).count();
            n += if c.items_taken { live(&c.live_items, 0.25) } else { one(c.ticking_item, 0.25) };
            n += self.life.orbs.iter().filter(|o| !o.is_removed() && hit(&around(o.pos, 0.5, 0.5))).count();
            n += if c.orbs_taken { live(&c.live_orbs, 0.5) } else { one(c.ticking_orb, 0.5) };
            // Projectile being ticked: its current box, not its slot still at the old place.
            let tp = c.ticking_proj;
            n += self
                .proj
                .list
                .iter()
                .filter(|p| !p.removed && tp.is_none_or(|t| t.0 != p.id) && hit(&p.bbox()))
                .count();
            n += usize::from(tp.is_some_and(|t| hit(&t.1)));
            // Bobbers (the one being ticked, out of its slot, is counted just above).
            n += self.proj.hooks.iter().flatten().filter(|h| !h.p.removed && hit(&h.p.bbox())).count();
            n += self.proj.clouds.iter().filter(|c| hit(&c.bbox())).count();
            n += self.mobs.end.crystals.iter().filter(|c| !c.removed && hit(&c.bbox())).count();
            // G5-F06: minecarts and boats, the one being ticked included.
            n += self.carts.list.iter().flatten().filter(|c| !c.removed && hit(&c.bbox())).count();
            n += usize::from(self.carts.ticking.is_some_and(|(p, kind)| hit(&crate::minecart::bbox_of(kind, p))));
        }
        n
    }

    // --- Container inventories. ---
    //
    // Single source of the contents: the simulated furnace or brewing stand (its block entity is only
    // rewritten before the save), otherwise the block entity's NBT (`Items`, or the single slot of the
    // jukebox and the decorated pot). The open menu rereads this source before every click and every
    // send (`pull_menu`): no copy can overwrite another.

    pub(crate) fn container_size(&self, s: u32) -> Option<usize> {
        container_slots(self.data.block_of(s).map_or("", |b| b.name.as_str()))
    }

    /// Items of the container in slot order (comparators).
    pub(crate) fn be_item_counts(&self, p: P) -> Vec<(String, i32)> {
        self.be_item_counts_full(p).into_iter().map(|e| (e.0, e.1)).collect()
    }

    /// Contents by increasing slot: id, count, stack size from the stack's
    /// `max_stack_size` component if set (clamped to 1..99 like the game), 1 if the patch
    /// removes it.
    pub(crate) fn be_item_counts_full(&self, p: P) -> Vec<(String, i32, Option<i32>)> {
        self.slots(p)
            .into_iter()
            .flatten()
            .filter_map(|it| {
                let id = it.get("id").and_then(Nbt::as_str).unwrap_or("").to_owned();
                let count = Self::item_count(&it);
                let comps = it.get("components");
                let own = match comps.and_then(|c| c.get("minecraft:max_stack_size")).and_then(Nbt::as_i64) {
                    Some(n) => Some(n.clamp(1, 99) as i32),
                    None => comps.and_then(|c| c.get("!minecraft:max_stack_size")).map(|_| 1),
                };
                (!id.is_empty() && count > 0).then_some((id, count, own))
            })
            .collect()
    }

    /// Family of the container at `s` (face and placement rules).
    fn cont_kind(&self, s: u32) -> Cont {
        let n = self.data.block_of(s).map_or("", |b| b.name.as_str());
        match n.strip_prefix("minecraft:").unwrap_or(n) {
            "furnace" | "blast_furnace" | "smoker" => Cont::Furnace,
            "brewing_stand" => Cont::Brewing,
            "jukebox" => Cont::Jukebox,
            "decorated_pot" => Cont::Pot,
            "crafter" => Cont::Crafter,
            "chiseled_bookshelf" => Cont::Bookshelf,
            n if n.ends_with("_shelf") => Cont::Shelf,
            n if n.ends_with("shulker_box") => Cont::Shulker,
            _ => Cont::Plain,
        }
    }

    /// Live slots of the simulated furnace or brewing stand at `p` (their only source of truth).
    pub(crate) fn live_items(&self, p: P) -> Option<&[Option<crate::player::Stack>]> {
        match self.cont_kind(self.get(p)) {
            Cont::Furnace => self.life.furnaces.get(&p).map(|f| &f.items[..]),
            Cont::Brewing => self.life.brewers.get(&p).map(|b| &b.items[..]),
            _ => None,
        }
    }

    pub(crate) fn max_stack(&self, item: &str) -> i32 {
        self.data
            .registry("minecraft:item")
            .and_then(|r| r.entries.iter().position(|e| e == item))
            .and_then(|i| self.data.items.get(i))
            .map_or(64, |i| i32::from(i.max_stack_size.max(1)))
    }

    /// Contents of the container at `p`, slot by slot (container size, empty otherwise).
    pub(crate) fn slots(&self, p: P) -> Vec<Option<Nbt>> {
        let s = self.get(p);
        let Some(size) = self.container_size(s) else { return Vec::new() };
        if let Some(live) = self.live_items(p) {
            return live.iter().map(|x| x.as_ref().map(|st| st.to_nbt(None))).collect();
        }
        let mut out = vec![None; size];
        let Some(be) = self.be_get(p) else { return out };
        match single_item_key(self.cont_kind(s)) {
            Some(k) => out[0] = be.get(k).filter(|it| crate::player::Stack::from_nbt(it).is_some()).cloned(),
            None => {
                for it in crate::nbtio::list(be.get("Items")) {
                    let slot = crate::nbtio::int(it, "Slot").unwrap_or(-1);
                    if (0..size as i64).contains(&slot) {
                        out[slot as usize] = Some(it.clone());
                    }
                }
            }
        }
        out
    }

    /// For a container whose block entity exists, the number of slots `slots(p)` gives and whether
    /// they decode to exactly the first ones of `menu`, read in place (nothing copied). The
    /// answer is `None` when only the decoding can tell: live furnace or brewing stand,
    /// single-item container, a patch the decoding would reduce, `menu` shorter than the container.
    /// No block entity or no container: no slot, nothing to compare.
    pub(crate) fn stored_slots_match(&self, p: P, menu: &[Option<crate::player::Stack>]) -> (usize, Option<bool>) {
        let Some(be) = self.be_get(p) else { return (0, Some(true)) };
        let s = self.get(p);
        let Some(size) = self.container_size(s) else { return (0, Some(true)) };
        if let Some(live) = self.live_items(p) {
            return (live.len(), None);
        }
        if single_item_key(self.cont_kind(s)).is_some() || size > MOST_STORED_SLOTS {
            return (size, None);
        }
        let Some(menu) = menu.get(..size) else { return (size, None) };
        // The last entry of a slot wins, as in `slots`.
        let mut by_slot: [Option<&Nbt>; MOST_STORED_SLOTS] = [None; MOST_STORED_SLOTS];
        for it in crate::nbtio::list(be.get("Items")) {
            let slot = crate::nbtio::int(it, "Slot").unwrap_or(-1);
            if (0..size as i64).contains(&slot) {
                by_slot[slot as usize] = Some(it);
            }
        }
        let mut all_equal = Some(true);
        for (raw, held) in by_slot.iter().zip(menu) {
            let equal = match raw {
                Some(it) => crate::player::Stack::decodes_to(it, held.as_ref()),
                None => Some(held.is_none()),
            };
            match equal {
                Some(false) => return (size, Some(false)),
                None => all_equal = None,
                Some(true) => {}
            }
        }
        (size, all_equal)
    }

    /// Contents written back to their source (placing an item then the "to save" mark): comparators notified.
    pub(crate) fn store_slots(&mut self, p: P, slots: &[Option<Nbt>]) {
        let s = self.get(p);
        let kind = self.cont_kind(s);
        let stack = |i: usize| slots.get(i).cloned().flatten().as_ref().and_then(crate::player::Stack::from_nbt);
        // Jukebox: same placement as the click: `has_record` state, play or stop.
        if kind == Cont::Jukebox {
            self.jukebox_set_item(p, stack(0), s);
            self.container_changed(p);
            return;
        }
        // Chiseled bookshelf: a write of each slot that changed, with its state and event.
        if kind == Cont::Bookshelf {
            let before = self.be_get(p).map(|be| crate::containers::read_items(be, 6)).unwrap_or_default();
            for (i, old) in before.into_iter().enumerate() {
                let new = stack(i);
                if new != old {
                    self.bookshelf_set(p, i, new);
                }
            }
            self.container_changed(p);
            return;
        }
        let live = match kind {
            Cont::Furnace if self.life.furnaces.contains_key(&p) => {
                let input = stack(0);
                let (recipes, items) = (&self.life.recipes, &self.life.items);
                if let Some(f) = self.life.furnaces.get_mut(&p) {
                    f.set_input(input, recipes, items);
                    (f.items[1], f.items[2]) = (stack(1), stack(2));
                    f.dirty = true;
                }
                true
            }
            Cont::Brewing if self.life.brewers.contains_key(&p) => {
                if let Some(b) = self.life.brewers.get_mut(&p) {
                    for (k, it) in b.items.iter_mut().enumerate() {
                        *it = stack(k);
                    }
                    b.dirty = true;
                }
                true
            }
            _ => false,
        };
        if !live && let Some(be) = self.be_get_mut(p) {
            match single_item_key(kind) {
                Some(k) => match slots.first().cloned().flatten() {
                    Some(mut it) => {
                        crate::nbtio::remove(&mut it, "Slot");
                        crate::nbtio::set(be, k, it);
                    }
                    None => crate::nbtio::remove(be, k),
                },
                None => {
                    let list: Vec<Nbt> = slots
                        .iter()
                        .enumerate()
                        .filter_map(|(i, s)| {
                            let mut it = s.clone()?;
                            crate::nbtio::set(&mut it, "Slot", Nbt::Byte(i as i8));
                            Some(it)
                        })
                        .collect();
                    crate::nbtio::set(be, "Items", Nbt::List(list));
                }
            }
        }
        if kind == Cont::Shelf {
            // Its own mark: block event, contents sent to the clients.
            self.shelf_changed(p, Some("minecraft:block_activate"));
        } else {
            self.container_changed(p);
        }
    }

    /// The "to save" mark of a block entity: neighbouring comparators reread the signal.
    pub(crate) fn container_changed(&mut self, p: P) {
        let s = self.get(p);
        if self.view().has_analog(s) {
            let b = self.view().block(s);
            self.update_neighbour_for_output_signal(p, b);
        }
    }

    /// Stack in slot `i` of the container at `p` (`size`: its slot count) as the game's
    /// container reads it: the live furnace or brewing stand, the single slot of the jukebox
    /// and of the decorated pot, otherwise the `Items` list.
    pub(crate) fn container_item(&self, p: P, i: usize, size: usize) -> Option<crate::player::Stack> {
        if let Some(live) = self.live_items(p) {
            return live.get(i).cloned().flatten();
        }
        let be = self.be_get(p)?;
        match single_item_key(self.cont_kind(self.get(p))) {
            Some(key) => be.get(key).filter(|_| i == 0).and_then(crate::player::Stack::from_nbt),
            // `RUSTCRAFT_OPT_SLOTVIEW`: only the slot's entries are decoded, not the whole list.
            None if self.cmd.paths.slot_view => crate::containers::read_item_at(be, i, size),
            None => crate::containers::read_items(be, size).into_iter().nth(i).flatten(),
        }
    }

    /// Every slot of the container at `p`, each as `container_item` reads it, the `Items` list
    /// decoded once.
    pub(crate) fn container_slots_as_read(&self, p: P, size: usize) -> Vec<Option<crate::player::Stack>> {
        if let Some(live) = self.live_items(p) {
            return (0..size).map(|i| live.get(i).cloned().flatten()).collect();
        }
        let Some(be) = self.be_get(p) else { return vec![None; size] };
        match single_item_key(self.cont_kind(self.get(p))) {
            Some(key) => {
                (0..size).map(|i| be.get(key).filter(|_| i == 0).and_then(crate::player::Stack::from_nbt)).collect()
            }
            None => crate::containers::read_items(be, size),
        }
    }

    /// Sealed loot drawn the way the game's container read or write draws it (no player).
    /// The drawn stacks are slot writes, so the container is marked changed, except the
    /// decorated pot and the hopper, whose slot writes never mark it. True if it was drawn.
    pub(crate) fn unseal_for_access(&mut self, p: P) -> bool {
        let (randomizable, quiet) = match self.be_get(p) {
            Some(be) if be.get("LootTable").is_some() => {
                let id = be.get("id").and_then(Nbt::as_str).unwrap_or("");
                (crate::loot::be::randomizable(id), matches!(id, "minecraft:decorated_pot" | "minecraft:hopper"))
            }
            _ => return false,
        };
        let drawn = randomizable && self.unpack_loot(p, false);
        if drawn && !quiet {
            self.container_changed(p);
        }
        drawn
    }

    /// Slot `i` of the container at `p` overwritten and nothing else (the game's stack grown
    /// in place): live furnace or brewing stand, single-slot key, or the `Items` list.
    pub(crate) fn container_store_item(&mut self, p: P, i: usize, size: usize, item: Option<crate::player::Stack>) {
        let kind = self.cont_kind(self.get(p));
        let live = match kind {
            Cont::Furnace => self.life.furnaces.get_mut(&p).map(|f| (&mut f.items[..], &mut f.dirty)),
            Cont::Brewing => self.life.brewers.get_mut(&p).map(|b| (&mut b.items[..], &mut b.dirty)),
            _ => None,
        };
        if let Some((items, dirty)) = live {
            if let Some(slot) = items.get_mut(i) {
                *slot = item;
                *dirty = true;
            }
            return;
        }
        let Some(be) = self.be_get_mut(p) else { return };
        match single_item_key(kind) {
            Some(key) => match &item {
                Some(st) if i == 0 => crate::nbtio::set(be, key, st.to_nbt(None)),
                None if i == 0 => crate::nbtio::remove(be, key),
                _ => {}
            },
            None => {
                let mut items = crate::containers::read_items(be, size);
                if let Some(slot) = items.get_mut(i) {
                    *slot = item;
                    crate::containers::write_items(be, &items);
                }
            }
        }
    }

    /// The game's write of one container slot (commands `item` and `loot`), each family with
    /// its own rule. Sealed loot is drawn first. No block entity packet goes out: the game
    /// sends none for a slot write, except the shelf through its own change mark.
    pub(crate) fn container_set_item(&mut self, p: P, i: usize, size: usize, item: Option<crate::player::Stack>) {
        self.unseal_for_access(p);
        let id = self.be_get(p).and_then(|b| b.get("id")).and_then(Nbt::as_str).unwrap_or("").to_owned();
        match id.as_str() {
            "minecraft:furnace" | "minecraft:blast_furnace" | "minecraft:smoker" => {
                self.furnace_set_slot(p, i, size, item.map(|st| self.limited_to_container(st)));
            }
            // The disc goes in or out with its song and the `has_record` state.
            "minecraft:jukebox" => {
                if i == 0 {
                    self.jukebox_set_item(p, item, self.get(p));
                }
            }
            // No limit to the stack size and no change mark.
            "minecraft:decorated_pot" => self.container_store_item(p, i, size, item),
            "minecraft:chiseled_bookshelf" => self.bookshelf_write(p, i, item),
            _ => {
                if id == "minecraft:crafter" {
                    self.crafter_enable_slot(p, i);
                }
                self.container_store_item(p, i, size, item.map(|st| self.limited_to_container(st)));
                // The hopper's slot write marks nothing (comparators are not told).
                if id != "minecraft:hopper" {
                    self.container_mark_changed(p);
                }
            }
        }
    }

    /// The block entity's own "changed" mark: comparators reread it; the shelf also sends its
    /// block event and its data to the clients.
    pub(crate) fn container_mark_changed(&mut self, p: P) {
        if self.be_get(p).and_then(|b| b.get("id")).and_then(Nbt::as_str) == Some("minecraft:shelf") {
            self.shelf_changed(p, Some("minecraft:block_activate"));
        } else {
            self.container_changed(p);
        }
    }

    /// A stack cut to what a container slot holds: the item's own size, 99 at most.
    fn limited_to_container(&self, mut st: crate::player::Stack) -> crate::player::Stack {
        st.count = st.count.min(self.life.items.max_stack(&st).min(99));
        st
    }

    /// Furnace slot write: only a restarted cooking (another ingredient) marks it changed.
    fn furnace_set_slot(&mut self, p: P, i: usize, size: usize, item: Option<crate::player::Stack>) {
        let (recipes, items) = (&self.life.recipes, &self.life.items);
        match self.life.furnaces.get_mut(&p) {
            Some(f) if i < f.items.len() => {
                if f.set_slot(i, item, recipes, items) {
                    self.container_changed(p);
                }
            }
            Some(_) => {}
            None => self.container_store_item(p, i, size, item),
        }
    }

    /// Chiseled bookshelf slot write: a book goes in with the state update, an empty write
    /// removes (state updated only if a book was there), anything else is ignored.
    fn bookshelf_write(&mut self, p: P, i: usize, item: Option<crate::player::Stack>) {
        if i >= 6 {
            return;
        }
        match item {
            Some(st) if self.life.items.has_tag("minecraft:bookshelf_books", &st.id) => self.bookshelf_set(p, i, Some(st)),
            Some(_) => {}
            None => {
                if self.container_item(p, i, 6).is_some() {
                    self.bookshelf_set(p, i, None);
                }
            }
        }
    }

    /// Any write to a disabled crafter slot, an empty one included, enables it first (with its
    /// change mark), but only while the slot is still empty. Loading never leaves a disabled
    /// slot occupied (`keep_loadable_disabled_slots`); the one case is sealed loot drawn by the
    /// slot read just before the write, and then the slot stays disabled, as in the game.
    fn crafter_enable_slot(&mut self, p: P, i: usize) {
        if !self.crafter_slot_disabled(p, i) || self.container_item(p, i, 9).is_some() {
            return;
        }
        if let Some(be) = self.be_get_mut(p) {
            let kept: Vec<i32> = match be.get("disabled_slots") {
                Some(Nbt::IntArray(a)) => a.iter().copied().filter(|&k| k != i as i32).collect(),
                Some(Nbt::List(l)) => l.iter().filter_map(Nbt::as_i64).filter(|&k| k != i as i64).map(|k| k as i32).collect(),
                _ => Vec::new(),
            };
            crate::nbtio::set(be, "disabled_slots", Nbt::IntArray(kept));
        }
        self.container_changed(p);
    }

    pub(super) fn item_count(it: &Nbt) -> i32 {
        crate::nbtio::int(it, "count").unwrap_or(1) as i32
    }

    /// Same item and same components, whatever the order these were written in.
    pub(super) fn same_item(a: &Nbt, b: &Nbt) -> bool {
        a.get("id") == b.get("id")
            && match (a.get("components"), b.get("components")) {
                (Some(x), Some(y)) => crate::items::nbt_eq(x, y),
                (x, y) => x == y,
            }
    }

    /// Maximum stack size of item `it` (`max_stack_size` component included).
    fn max_of(&self, it: &Nbt) -> i32 {
        crate::player::Stack::from_nbt(it).map_or(64, |s| self.life.items.max_stack(&s))
    }

    /// The item carries component `name` (on the stack, otherwise by default and not removed).
    pub(crate) fn stack_has(&self, s: &crate::player::Stack, name: &str) -> bool {
        crate::items::component(s, name).is_some()
            || (crate::items::component(s, &format!("!{name}")).is_none()
                && !self.life.items.defaults(&s.id)[name].is_null())
    }

    /// Placement rule of a container (and the insertion-through-a-face test of Shulker
    /// boxes) for slot `i` of container `q`.
    fn can_place(&self, q: P, kind: Cont, i: usize, item: &crate::player::Stack, slots: &[Option<Nbt>]) -> bool {
        let count = |k: usize| slots.get(k).and_then(Option::as_ref).map_or(0, Self::item_count);
        match kind {
            Cont::Shulker => !item.id.ends_with("shulker_box"),
            Cont::Furnace => match i {
                2 => false,
                1 => {
                    let bucket_in = slots[1].as_ref().is_some_and(|s| s.get("id").and_then(Nbt::as_str) == Some("minecraft:bucket"));
                    self.stack_has(item, "minecraft:cooking_fuel") || (item.id == "minecraft:bucket" && !bucket_in)
                }
                _ => true,
            },
            Cont::Brewing => match i {
                4 => self.stack_has(item, "minecraft:brewing_fuel"),
                3 => self.life.stations.is_reagent(&self.life.items, item),
                _ => self.life.stations.is_potion_input(&self.life.items, item) && slots[i].is_none(),
            },
            Cont::Jukebox => self.stack_has(item, "minecraft:jukebox_playable") && slots[i].is_none(),
            Cont::Crafter => {
                let disabled = |k: usize| self.crafter_slot_disabled(q, k);
                let Some(cur) = slots[i].as_ref() else { return !disabled(i) };
                let c = Self::item_count(cur);
                // Smallest stack first: a following slot that is empty or smaller (same item)
                // refuses this one.
                !disabled(i)
                    && c < self.max_of(cur)
                    && !(i + 1..slots.len().min(9)).any(|k| {
                        !disabled(k)
                            && match slots[k].as_ref() {
                                None => true,
                                Some(o) => count(k) < c && Self::same_item(o, cur),
                            }
                    })
            }
            Cont::Bookshelf => {
                slots[i].is_none() && self.life.items.has_tag("minecraft:bookshelf_books", &item.id)
            }
            Cont::Shelf => slots[i].is_none() || count(i) < self.life.items.max_stack(item).min(99),
            Cont::Pot | Cont::Plain => true,
        }
    }

    /// Placement rule of slot `i` of the container at `q` outside any face (commands): that of
    /// the hoppers, except that Shulker boxes accept other boxes (they refuse them only
    /// through a face).
    pub(crate) fn command_can_place(&self, q: P, i: usize, item: &crate::player::Stack) -> bool {
        let kind = self.cont_kind(self.get(q));
        if matches!(kind, Cont::Plain | Cont::Pot | Cont::Shulker) {
            return true;
        }
        let slots = self.slots(q);
        i < slots.len() && self.can_place(q, kind, i, item, &slots)
    }

    /// Disabled slot of the crafter (`disabled_slots`).
    fn crafter_slot_disabled(&self, q: P, k: usize) -> bool {
        match self.be_get(q).and_then(|be| be.get("disabled_slots")) {
            Some(Nbt::IntArray(a)) => a.contains(&(k as i32)),
            Some(Nbt::List(l)) => l.iter().any(|v| v.as_i64() == Some(k as i64)),
            _ => false,
        }
    }

    /// Removal rule through a face (the removal test then the through-a-face removal test);
    /// `into`: receiving hopper (jukebox: it needs an empty slot; chiseled bookshelf: an empty
    /// slot or room on a pile of the same book).
    fn can_take(&self, kind: Cont, i: usize, it: &Nbt, face: Dir, into: &HopperReceiver) -> bool {
        let id = it.get("id").and_then(Nbt::as_str).unwrap_or("");
        match kind {
            Cont::Furnace => {
                !(face == Dir::Down && i == 1)
                    || self.life.items.has_tag("minecraft:furnace_fuel_bottom_takeable", id)
            }
            Cont::Brewing => i != 3 || id == "minecraft:glass_bottle",
            Cont::Jukebox => match into {
                HopperReceiver::Block(p) => self.slots(*p).iter().any(Option::is_none),
                HopperReceiver::Cart(c) => c.items.iter().any(Option::is_none),
            },
            Cont::Bookshelf => {
                let Some(book) = crate::player::Stack::from_nbt(it) else { return false };
                let fits = |slot: Option<&crate::player::Stack>| {
                    slot.is_none_or(|held| {
                        crate::items::same(held, &book)
                            && held.count + book.count <= self.life.items.max_stack(held).min(99)
                    })
                };
                match into {
                    HopperReceiver::Block(p) => {
                        let read = |x: &Option<Nbt>| x.as_ref().and_then(crate::player::Stack::from_nbt);
                        self.slots(*p).iter().any(|x| fits(read(x).as_ref()))
                    }
                    HopperReceiver::Cart(c) => c.items.iter().any(|x| fits(x.as_ref())),
                }
            }
            _ => true,
        }
    }

    /// One unit of `item` offered to a hopper: all its slots in order, like an item entering it.
    /// True if accepted.
    pub(crate) fn hopper_receive_one(&mut self, into: &mut HopperReceiver, item: &Nbt) -> bool {
        match into {
            HopperReceiver::Block(p) => self.insert_one(&[*p], item, None),
            HopperReceiver::Cart(c) => {
                let Some(st) = crate::player::Stack::from_nbt(item) else { return false };
                self.cart_insert(c, crate::player::Stack { count: 1, ..st }).is_none()
            }
        }
    }

    /// A hopper (block or minecart) under the block `a` takes one item from it, like the game:
    /// a composter gives only its bone meal (and never lets the items lying in it through), any
    /// other container one item through its bottom face. `None`: no container block at `a`.
    pub(crate) fn hopper_take_from_block(&mut self, a: P, into: &mut HopperReceiver) -> Option<bool> {
        if let Some(moved) = self.composter_take(a, into) {
            return Some(moved);
        }
        let src = self.container_at(a)?;
        self.unseal_all(&src); // S8: sealed loot drawn
        let mut put_back = false;
        for &q in &src {
            let kind = self.cont_kind(self.get(q));
            let mut slots = self.slots(q);
            for &i in face_slots(kind, slots.len(), Some(Dir::Down)) {
                let Some(it) = slots.get(i).cloned().flatten() else { continue };
                if !self.can_take(kind, i, &it, Dir::Down, into) {
                    continue;
                }
                if self.hopper_receive_one(into, &it) {
                    let c = Self::item_count(&it) - 1;
                    if c <= 0 {
                        slots[i] = None;
                    } else if let Some(x) = &mut slots[i] {
                        crate::nbtio::set(x, "count", Nbt::Int(c));
                    }
                    self.store_slots(q, &slots);
                    self.other_half_changed(&src, q);
                    return Some(true);
                }
                put_back |= kind == Cont::Shelf;
            }
        }
        // The game takes the item out before it offers it: a hopper that has no room for what
        // the shelf holds makes the shelf tell its change again at every try.
        if put_back {
            self.container_mark_changed(a);
        }
        Some(false)
    }

    /// Container at the position. Double chest: its two halves in slot order, the "right" one
    /// first (the upper rows of the menu); a half whose neighbour does not match counts alone.
    pub(crate) fn container_at(&self, p: P) -> Option<Vec<P>> {
        let s = self.get(p);
        self.container_size(s)?;
        Some(match self.chest_partner(s, p) {
            Some(other) if self.view().get(s, PropKey::Type) == Some("right") => vec![p, other],
            Some(other) => vec![other, p],
            None => vec![p],
        })
    }

    /// A transfer that touched the half `touched` of the container `parts` marks the whole of it
    /// changed: the comparators behind the other half of a double chest reread the 54 slots too.
    fn other_half_changed(&mut self, parts: &[P], touched: P) {
        for &q in parts {
            if q != touched {
                self.container_changed(q);
            }
        }
    }

    /// Inserts one unit of `item` into the container `dest` through
    /// face `face` (none: all slots, like entering a hopper): the face's slots
    /// in their order, placement rules, empty slot or identical non-full stack. True if
    /// accepted.
    pub(crate) fn insert_one(&mut self, dest: &[P], item: &Nbt, face: Option<Dir>) -> bool {
        let Some(stack) = crate::player::Stack::from_nbt(item) else { return false };
        let max = self.life.items.max_stack(&stack);
        for &q in dest {
            let kind = self.cont_kind(self.get(q));
            let mut slots = self.slots(q);
            for &i in face_slots(kind, slots.len(), face) {
                if i >= slots.len() || !self.can_place(q, kind, i, &stack, &slots) {
                    continue;
                }
                match &mut slots[i] {
                    None => {
                        let mut it = item.clone();
                        crate::nbtio::set(&mut it, "count", Nbt::Int(1));
                        slots[i] = Some(it);
                        self.store_slots(q, &slots);
                        self.other_half_changed(dest, q);
                        return true;
                    }
                    Some(cur) if Self::same_item(cur, item) && Self::item_count(cur) < max => {
                        let c = Self::item_count(cur) + 1;
                        crate::nbtio::set(cur, "count", Nbt::Int(c));
                        self.store_slots(q, &slots);
                        self.other_half_changed(dest, q);
                        return true;
                    }
                    _ => {}
                }
            }
        }
        false
    }

    /// Inserts as much of `stack` as fits into the container `dest` through face `face`, in
    /// one pass over the face's slots: placement rules, an empty slot takes the whole stack,
    /// an identical stack is topped up to the item's stack size. Returns what is left.
    pub(crate) fn insert_stack(
        &mut self,
        dest: &[P],
        mut stack: crate::player::Stack,
        face: Option<Dir>,
    ) -> Option<crate::player::Stack> {
        let max = self.life.items.max_stack(&stack);
        // Id and components only (what `same_item` compares), encoded once.
        let identity = stack.to_nbt(None);
        for &q in dest {
            if stack.count <= 0 {
                break;
            }
            let kind = self.cont_kind(self.get(q));
            let mut slots = self.slots(q);
            let mut changed = false;
            for &i in face_slots(kind, slots.len(), face) {
                if stack.count <= 0 {
                    break;
                }
                if i >= slots.len() || !self.can_place(q, kind, i, &stack, &slots) {
                    continue;
                }
                match &mut slots[i] {
                    None => {
                        slots[i] = Some(stack.to_nbt(None));
                        stack.count = 0;
                        changed = true;
                    }
                    Some(cur) if Self::same_item(cur, &identity) && Self::item_count(cur) <= max => {
                        let moved = stack.count.min(max - Self::item_count(cur));
                        if moved > 0 {
                            crate::nbtio::set(cur, "count", Nbt::Int(Self::item_count(cur) + moved));
                            stack.count -= moved;
                            changed = true;
                        }
                    }
                    _ => {}
                }
            }
            if changed {
                self.store_slots(q, &slots);
                self.other_half_changed(dest, q);
            }
        }
        (stack.count > 0).then_some(stack)
    }

    /// Container full on the face's side: each slot of the face holds
    /// a full stack (no slot: full).
    fn container_full(&self, dest: &[P], face: Option<Dir>) -> bool {
        dest.iter().all(|&q| {
            let kind = self.cont_kind(self.get(q));
            let slots = self.slots(q);
            face_slots(kind, slots.len(), face).iter().all(|&i| {
                slots.get(i).and_then(Option::as_ref).is_some_and(|it| Self::item_count(it) >= self.max_of(it))
            })
        })
    }

    // --- Composter, a container without a block entity. ---

    /// Item entering the composter `c` through face `face` (hopper or dropper above):
    /// below level 7, a compostable item from the top adds its layer (event 1500).
    /// `None`: not a composter; otherwise true if the item is taken.
    pub(crate) fn composter_put(&mut self, c: P, item: &Nbt, face: Dir) -> Option<bool> {
        let s = self.get(c);
        if self.state_name(s) != "minecraft:composter" {
            return None;
        }
        let Some(st) = crate::player::Stack::from_nbt(item).filter(|st| self.stack_has(st, "minecraft:compostable")) else {
            return Some(false);
        };
        if face != Dir::Up || self.view().get_int(s, PropKey::Level) >= 7 {
            return Some(false);
        }
        let ns = self.composter_add_layer(c, s, &st, None);
        self.level_event(1500, c, i32::from(ns != s));
        Some(true)
    }

    /// Can the composter `c` receive through face `face`? (Hopper: otherwise it is
    /// "full" on that side.)
    fn composter_open(&self, c: P, face: Dir) -> bool {
        face == Dir::Up && self.view().get_int(self.get(c), PropKey::Level) < 7
    }

    /// Composter `c` above the hopper `hopper` (block or minecart): at level 8, the bone meal goes
    /// down and the composter empties (placement, `block_change` event, no sound). `None`: not a
    /// composter; otherwise true if an item moved (no suction of items on the ground).
    fn composter_take(&mut self, c: P, hopper: &mut HopperReceiver) -> Option<bool> {
        let s = self.get(c);
        if self.state_name(s) != "minecraft:composter" {
            return None;
        }
        if self.view().get_int(s, PropKey::Level) != 8 {
            return Some(false);
        }
        // Like the game: the bone meal is first removed from the output, which already empties the
        // composter (level 0, `block_change`), then only offered to the hopper. Hopper
        // that refuses it: the bone meal is lost (quirk). Success and failure both re-emit a
        // second `block_change` (new change signal of the output).
        let ns = self.view().set_int(s, PropKey::Level, 0);
        self.set_update(c, ns);
        self.game_event_block("minecraft:block_change", c, None, Some(ns));
        let meal = crate::player::Stack { id: "minecraft:bone_meal".into(), count: 1, components: None }.to_nbt(None);
        let moved = self.hopper_receive_one(hopper, &meal);
        self.game_event_block("minecraft:block_change", c, None, Some(ns));
        Some(moved)
    }

    // --- Hoppers (§ 3.17). ---

    // --- Shulker box lid (animation also held by the server). ---

    /// Lid event received (number of openers `count`): 0 closes,
    /// 1 opens; the box ticks from then on (like its block entity in the game).
    pub(crate) fn shulker_lid_event(&mut self, p: P, count: i32) {
        let status = match count {
            0 => 3,
            1 => 1,
            _ => return,
        };
        match self.bs.shulkers.get_mut(&p) {
            Some(e) => e.1 = status,
            None => {
                let id = self.add_ticker(p, super::ticks::TickerFamily::ShulkerLid);
                self.bs.shulkers.insert(p, (id, status, 0.0));
            }
        }
    }

    /// Shulker lid ticker: `None` if it is not one, otherwise alive as long as the
    /// box is there.
    pub(crate) fn shulker_ticker(&self, id: u64, p: P) -> Option<bool> {
        let &(own, ..) = self.bs.shulkers.get(&p)?;
        (own == id).then(|| self.state_name(self.get(p)).ends_with("shulker_box"))
    }

    /// The box at `p` is gone: its lid with it (one put back there starts closed).
    pub(crate) fn forget_shulker_lid(&mut self, p: P) {
        if self.bs.shulkers.remove(&p).is_some() {
            self.bs.lids.retain(|l| l.pos != p);
        }
    }

    /// Lid tick (step of 0.1 in 32-bit float): at the start and at
    /// the end of an opening or a closing, neighbouring shapes then neighbours notified; an
    /// opening lid then moves the entities it sweeps.
    pub(crate) fn shulker_tick(&mut self, p: P) {
        let Some(&(id, status, progress)) = self.bs.shulkers.get(&p) else { return };
        let old = progress;
        let (mut status, mut progress) = (status, progress);
        let opening = status == 1;
        let mut updates = 0;
        match status {
            1 => {
                progress += 0.1;
                updates += i32::from(old == 0.0);
                if progress >= 1.0 {
                    (status, progress) = (2, 1.0);
                    updates += 1;
                }
            }
            3 => {
                progress -= 0.1;
                updates += i32::from(old == 1.0);
                if progress <= 0.0 {
                    (status, progress) = (0, 0.0);
                    updates += 1;
                }
            }
            0 => progress = 0.0,
            _ => progress = 1.0,
        }
        self.bs.shulkers.insert(p, (id, status, progress));
        let s = self.get(p);
        let b = self.view().block(s);
        let facing = self.view().facing(s) as u8;
        if progress != old {
            self.bs.lids.retain(|l| l.pos != p);
            if progress > 0.0 {
                self.bs.lids.push(rc_physics::lid::Lid::new(p, s, facing, progress));
            }
        }
        for _ in 0..updates {
            self.update_neighbour_shapes(s, p, flag::ALL, 512);
            self.update_neighbors_at(p, b);
        }
        if opening {
            let (area, d) = rc_physics::lid::opening(p, facing, old, progress);
            self.shulker_shove(None, &area, d);
        }
    }

    pub(crate) fn hopper_ticker_alive(&self, id: u64, p: P) -> bool {
        self.bs.hoppers.get(&p).is_some_and(|h| h.0 == id)
            && matches!(self.view().kind(self.get(p)), Kind::Hopper | Kind::DaylightDetector)
    }

    /// Block entity created: the hoppers tick.
    pub(crate) fn after_block_entity_created(&mut self, p: P, s: u32) {
        if matches!(self.view().kind(s), Kind::Hopper | Kind::DaylightDetector) {
            let id = self.add_ticker(p, super::ticks::TickerFamily::Hopper);
            self.bs.hoppers.insert(p, (id, 0, i64::MIN));
        }
        // Furnaces and brewing stands tick as soon as they are created (and not on first opening): their
        // simulated state becomes the source of their contents.
        match self.cont_kind(s) {
            Cont::Furnace => self.ensure_furnace_at(p),
            Cont::Brewing => self.ensure_brewer(p),
            _ => {}
        }
        self.cmdblock_created(p, s); // S5: command blocks
        self.tech_created(p, s); // G6-F14: structure, jigsaw and test blocks
        // F11: beehive or bee nest placed.
        if block_entity_id(self.state_name(s)) == Some("minecraft:beehive") {
            self.hive_register(p);
        }
        self.rec_block_entity_created(p, s); // F14: creaking heart, shrieker
        self.spawner_blocks_register(p); // W9: cages, trials, vaults
        match self.view().kind(s) {
            Kind::Campfire => self.campfire_ticker_register(p), // G6-F01
            Kind::Beacon => self.beacon_ticker_register(p),     // G5-F11
            Kind::Bell => self.bell_ticker_register(p),         // G3-F13
            _ if self.view().block(s) == self.bs.t.id.conduit => self.conduit_ticker_register(p), // G6-F12
            _ if self.view().block(s) == self.bs.t.id.sculk_catalyst => self.ticker_register(p, super::level::BeTick::Catalyst),
            _ => {}
        }
        if self.state_name(s) == "minecraft:end_gateway" {
            self.gateway_ticker_register(p); // G5-F10
        }
    }

    /// Block-entity data replaced after its creation (command, components of the placed
    /// item): the simulated state of the furnace or brewing stand is reread from it, otherwise the empty state
    /// created with the block would mask then overwrite the given contents. The commands hand
    /// over the live state merged into the data (`live_block_data`), so cooking is not sent
    /// back to the last save.
    pub(crate) fn reload_live_be(&mut self, p: P) {
        if self.view().kind(self.get(p)) == Kind::Lectern {
            self.lectern_reloaded(p);
        }
        match self.cont_kind(self.get(p)) {
            Cont::Furnace => {
                self.life.furnaces.remove(&p);
                self.ensure_furnace_at(p);
            }
            // The fields the save leaves out (reagent at the start, last bottle bits) only
            // matter while brewing, and then the loaded data sets them again.
            Cont::Brewing => {
                self.life.brewers.remove(&p);
                self.ensure_brewer(p);
            }
            Cont::Crafter => {
                if let Some(be) = self.be_get_mut(p) {
                    crate::crafter::keep_loadable_disabled_slots(be);
                }
            }
            _ => {}
        }
    }

    /// Block entity data as the game saves it now: the stored NBT with the live state of a
    /// simulated furnace or brewing stand written over it (their NBT is only rewritten before
    /// a save, so it is stale in between), and the fields a sign does not hold yet.
    pub(crate) fn live_block_data(&self, p: P) -> Option<Nbt> {
        let mut n = self.be_get(p)?.clone();
        match self.cont_kind(self.get(p)) {
            Cont::Furnace => {
                if let Some(f) = self.life.furnaces.get(&p) {
                    f.write(&mut n);
                }
            }
            Cont::Brewing => {
                if let Some(b) = self.life.brewers.get(&p) {
                    b.write(&mut n);
                }
            }
            _ => {}
        }
        if crate::solo_packets::sign_lacks_fields(&n) {
            crate::solo_packets::settle_sign(&mut n);
        }
        Some(n)
    }

    /// Tickers of a chunk just read or generated, every family together, in the order the game
    /// walks the chunk's block entities (`chunk_be_order`): a furnace whose slot comes first
    /// ticks before the hopper under it, whatever their kinds (before: hoppers, then hives, ...,
    /// and the furnaces and brewing stands of a read chunk after all of them, never for a
    /// generated chunk).
    pub(crate) fn register_chunk_tickers(&mut self, ch: (i32, i32)) {
        let Some(Some(c)) = self.chunks.get(&ch) else { return };
        let mut found: Vec<(P, LoadedBe)> = Vec::with_capacity(c.block_entities.len());
        let mut packed: Vec<P> = Vec::new();
        let mut placeholders: Vec<P> = Vec::new();
        for b in &c.block_entities {
            // One pass over the fields (before: one search per field read).
            let Nbt::Compound(fields) = b else { continue };
            let (mut p, mut id, mut cooldown, mut keep) = ([0; 3], "", 0, false);
            let int = |v: &Nbt| v.as_i64().unwrap_or(0) as i32;
            for (k, v) in fields {
                match k.as_str() {
                    "x" => p[0] = int(v),
                    "y" => p[1] = int(v),
                    "z" => p[2] = int(v),
                    "id" => id = v.as_str().unwrap_or(""),
                    "TransferCooldown" => cooldown = int(v),
                    "keepPacked" => keep = int(v) != 0,
                    _ => {}
                }
            }
            if keep {
                packed.push(p);
            } else if id == "DUMMY" {
                placeholders.push(p);
            } else {
                found.push((p, LoadedBe::of(id, cooldown)));
            }
        }
        // An unpacked placeholder (a generated chunk's own) is promoted now, after the others.
        for p in placeholders {
            if let Some(id) = self.replace_placeholder_block_entity(ch, p) {
                found.push((p, LoadedBe::of(id, 0)));
            }
        }
        let at: Vec<P> = found.iter().map(|f| f.0).collect();
        for k in chunk_be_order(&at) {
            let (p, be) = found[k];
            self.register_loaded_ticker(p, be);
        }
        // L9-TICK: the packed ones wait for the chunk to tick (before, registered with the rest).
        if !packed.is_empty() {
            let order: Vec<P> = java_hash_order(&packed).into_iter().map(|k| packed[k]).collect();
            self.bs.packed.insert(ch, order);
        }
        self.promote_packed_near(ch);
    }

    /// L9-TICK: chunks around `ch` (itself included) holding packed block entities and whose
    /// 3 × 3 neighbourhood is now loaded: the chunk can tick, so like the game it promotes them,
    /// in the order of their table, after every block entity registered so far; promoted, a
    /// block entity is saved unpacked. A save promotes them too (`promote_packed_for_save`).
    /// Not modelled: the game also promotes one as soon as anything reads it (a hopper pulling
    /// from it, a comparator) before its chunk can tick.
    fn promote_packed_near(&mut self, ch: (i32, i32)) {
        if self.bs.packed.is_empty() {
            return;
        }
        let loaded = |s: &Self, c: (i32, i32)| matches!(s.chunks.get(&c), Some(Some(_)));
        for c in (-1..=1).flat_map(|dx| (-1..=1).map(move |dz| (ch.0 + dx, ch.1 + dz))) {
            if !self.bs.packed.contains_key(&c)
                || !(-1..=1).all(|dx| (-1..=1).all(|dz| loaded(self, (c.0 + dx, c.1 + dz))))
            {
                continue;
            }
            let list = self.bs.packed.remove(&c).unwrap_or_default();
            self.promote_packed(c, list);
        }
    }

    /// L9-TICK: a chunk about to be written promotes its packed block entities still waiting,
    /// like the game, whose save reads every block entity of the chunk (each one then registers
    /// its ticker and is written unpacked), in the order of `java_save_order`.
    pub(crate) fn promote_packed_for_save(&mut self, ch: (i32, i32)) {
        let Some(list) = self.bs.packed.remove(&ch) else { return };
        let Some(Some(c)) = self.chunks.get(&ch) else { return };
        let total = c.block_entities.iter().map(entry_pos).collect::<hashbrown::HashSet<P>>().len();
        let order: Vec<P> = java_save_order(&list, total).into_iter().map(|k| list[k]).collect();
        self.promote_packed(ch, order);
    }

    /// Promotes the packed block entities `list` of chunk `c`, in that order.
    fn promote_packed(&mut self, c: (i32, i32), list: Vec<P>) {
        for p in list {
            let Some(Some(chunk)) = self.chunks.get_mut(&c) else { break };
            // Still the packed entry (a block entity put there since then registered its own).
            let Some(b) = chunk.block_entities.iter_mut().find(|b| entry_pos(b) == p && is_packed(b)) else { continue };
            if is_placeholder(b) {
                if let Some(id) = self.replace_placeholder_block_entity(c, p) {
                    self.register_loaded_ticker(p, LoadedBe::of(id, 0));
                }
                continue;
            }
            crate::nbtio::set(b, "keepPacked", Nbt::Byte(0));
            let id = b.get("id").and_then(Nbt::as_str).unwrap_or("");
            let be = LoadedBe::of(id, crate::nbtio::int(b, "TransferCooldown").unwrap_or(0) as i32);
            self.register_loaded_ticker(p, be);
        }
    }

    /// The placeholder entry of chunk `c` at `p` promoted like the game: replaced in place by a
    /// new block entity of the block's own type (default data, unpacked), or dropped when the
    /// block has none, so that no placeholder is ever written back. The id the entry now has
    /// (`None`: dropped).
    fn replace_placeholder_block_entity(&mut self, c: (i32, i32), p: P) -> Option<&'static str> {
        let state = self.get(p);
        let id = block_entity_id(self.state_name(state));
        let fresh = self.new_block_entity_nbt(p, state);
        let Some(Some(chunk)) = self.chunks.get_mut(&c) else { return None };
        let i = chunk.block_entities.iter().position(|b| entry_pos(b) == p && is_placeholder(b))?;
        chunk.dirty = true;
        match fresh {
            Some(mut n) => {
                crate::nbtio::set(&mut n, "keepPacked", Nbt::Byte(0));
                chunk.block_entities[i] = n;
                id
            }
            None => {
                chunk.block_entities.remove(i);
                None
            }
        }
    }

    fn register_loaded_ticker(&mut self, p: P, be: LoadedBe) {
        match be {
            LoadedBe::Hopper(cd) => {
                let id = self.add_ticker(p, super::ticks::TickerFamily::Hopper);
                self.bs.hoppers.insert(p, (id, cd, i64::MIN));
            }
            LoadedBe::Hive => self.hive_register(p),              // F11
            LoadedBe::Heart => self.heart_register(p),            // F14
            LoadedBe::Ear => self.vib_block_register(p),          // F14: shriekers, sensors
            LoadedBe::Spawner => self.spawner_blocks_register(p), // W9: cages, trials, vaults
            LoadedBe::Furnace(k) => self.ensure_furnace(p, k),
            LoadedBe::Brewing => self.ensure_brewer(p),
            LoadedBe::ByBlock => {
                let s = self.get(p);
                match self.view().kind(s) {
                    Kind::Campfire => self.campfire_ticker_register(p), // G6-F01
                    _ if self.state_name(s) == "minecraft:end_gateway" => self.gateway_ticker_register(p),
                    Kind::Beacon => self.beacon_ticker_register(p), // G5-F11
                    _ if self.view().block(s) == self.bs.t.id.conduit => self.conduit_ticker_register(p), // G6-F12
                    Kind::PotentSulfur => self.potent_sulfur_ticker_sync(p, s), // G6-F09a
                    Kind::Bell => self.bell_ticker_register(p),     // G3-F13
                    Kind::Crafter => self.crafter_ticker_sync(p),
                    Kind::Lectern => self.lectern_reloaded(p),
                    Kind::Jukebox => {
                        self.jukebox_loaded_from_save(p);
                        self.jukebox_ticker_sync(p, s);
                    }
                    _ if self.view().block(s) == self.bs.t.id.sculk_catalyst => {
                        self.ticker_register(p, super::level::BeTick::Catalyst);
                    }
                    _ => {}
                }
            }
            LoadedBe::Other => {}
        }
    }

    pub(crate) fn hopper_tick(&mut self, p: P) {
        if self.view().kind(self.get(p)) == Kind::DaylightDetector {
            if self.time % 20 == 0 {
                self.daylight_update(p);
            }
            return;
        }
        let Some(&(id, cd, _)) = self.bs.hoppers.get(&p) else { return };
        let cd = cd - 1;
        self.bs.hoppers.insert(p, (id, cd, self.time));
        if cd > 0 {
            return;
        }
        self.bs.hoppers.insert(p, (id, 0, self.time));
        self.hopper_try_move(p, None);
    }

    /// Out of cooldown and lit: empty forward, then fill (from above, or from the item on the
    /// ground `item` that just entered the hopper); cooldown of 8 if something moved.
    pub(crate) fn hopper_try_move(&mut self, p: P, item: Option<&mut crate::drops::ItemEnt>) -> bool {
        let Some(&(_, cd, _)) = self.bs.hoppers.get(&p) else { return false };
        let s = self.get(p);
        if cd > 0 || !self.view().get_bool(s, PropKey::Enabled) {
            return false;
        }
        let mut changed = false;
        let mut holds = !self.be_item_counts(p).is_empty();
        // The game's emptiness test draws the loot of a hopper that is itself sealed.
        if !holds && self.unseal_for_access(p) {
            holds = !self.be_item_counts(p).is_empty();
        }
        if holds {
            changed = self.hopper_eject(p, s);
        }
        if !holds || !self.container_full(&[p], None) {
            changed |= match item {
                Some(d) => self.hopper_add_item(p, d),
                None => self.hopper_suck(p),
            };
        }
        if changed {
            if let Some(h) = self.bs.hoppers.get_mut(&p) {
                h.1 = 8;
            }
            self.be_set_int(p, "TransferCooldown", 8);
        }
        changed
    }

    fn hopper_eject(&mut self, p: P, s: u32) -> bool {
        let f = self.view().facing(s);
        let t = rel(p, f);
        let face = f.opposite();
        let composter = self.state_name(self.get(t)) == "minecraft:composter";
        let dest = if composter {
            if !self.composter_open(t, face) {
                return false;
            }
            Vec::new()
        } else {
            let Some(dest) = self.container_at(t) else {
                // G5-F06: chest or hopper minecart in the targeted slot.
                return self.cart_container_at(t).is_some_and(|cid| self.hopper_push_into_cart(p, cid));
            };
            self.unseal_all(&dest); // S8: sealed loot drawn
            if self.container_full(&dest, Some(face)) {
                return false;
            }
            dest
        };
        let mut slots = self.slots(p);
        for i in 0..slots.len() {
            let Some(it) = slots[i].clone() else { continue };
            let was_empty = self.hopper_is_empty(t);
            let taken = match self.composter_put(t, &it, face) {
                Some(taken) => taken,
                None => self.insert_one(&dest, &it, Some(face)),
            };
            if taken {
                let c = Self::item_count(&it) - 1;
                if c <= 0 {
                    slots[i] = None;
                } else if let Some(x) = &mut slots[i] {
                    crate::nbtio::set(x, "count", Nbt::Int(c));
                }
                self.store_slots(p, &slots);
                if was_empty {
                    self.hopper_filled(t, Some(p));
                }
                return true;
            }
        }
        false
    }

    /// Hopper at `t` is empty (false if it is not one).
    pub(crate) fn hopper_is_empty(&self, t: P) -> bool {
        self.view().kind(self.get(t)) == Kind::Hopper && self.slots(t).iter().all(Option::is_none)
    }

    /// Item entered the hopper `t` that was empty, coming from the hopper `from` or another
    /// container (dropper): transfer cooldown of 8, or 7 if `t` already ticked this tick after
    /// the source hopper; a longer cooldown (set by the data) is kept.
    pub(crate) fn hopper_filled(&mut self, t: P, from: Option<P>) {
        let mine = from.and_then(|p| self.bs.hoppers.get(&p)).map(|h| h.2);
        let Some(h) = self.bs.hoppers.get_mut(&t) else { return };
        if h.1 > 8 {
            return;
        }
        let skip = i32::from(mine.is_some_and(|m| h.2 >= m));
        h.1 = 8 - skip;
        self.be_set_int(t, "TransferCooldown", 8 - skip);
    }

    fn hopper_suck(&mut self, p: P) -> bool {
        let a = above(p);
        let mut into = HopperReceiver::Block(p);
        if let Some(moved) = self.hopper_take_from_block(a, &mut into) {
            return moved;
        }
        // Without a container above: container minecart (G5-F06), otherwise items on the ground resting on
        // the hopper or just above.
        if let Some(cid) = self.cart_container_at(a) {
            return self.hopper_pull_from_cart(&mut into, cid);
        }
        self.hopper_suck_items(p)
    }

    // --- Dispensers and droppers (§ 3.13). ---

    /// Tick of the triggered dispenser or dropper: slot drawn at random
    /// among the non-empty ones, item dispensed, slot rewritten with what remains. The crafter
    /// crafts instead (`crafter.rs`).
    pub(crate) fn dispense_from(&mut self, s: u32, p: P) {
        let kind = self.view().kind(s);
        if kind == Kind::Crafter {
            self.crafter_craft(s, p);
            return;
        }
        // Choosing a slot draws the loot still sealed (traps nobody opened), without a player.
        self.unseal_for_access(p);
        let slots = self.slots(p);
        // Uniform draw among the non-empty slots (reservoir).
        let mut chosen = None;
        let mut seen = 1;
        for (i, it) in slots.iter().enumerate() {
            if it.is_some() {
                if self.bs.rng.next_int_bound(seen) == 0 {
                    chosen = Some(i);
                }
                seen += 1;
            }
        }
        let Some(i) = chosen else {
            // Empty reservoir: failure click; the dispenser also emits `block_activate`.
            self.level_event(1001, p, 0);
            if kind != Kind::Dropper {
                self.game_event_block("minecraft:block_activate", p, None, Some(s));
            }
            return;
        };
        let Some(stack) = slots[i].as_ref().and_then(crate::player::Stack::from_nbt) else { return };
        let f = self.view().facing(s);
        let rest = if kind == Kind::Dropper { self.drop_from(p, f, stack) } else { self.dispense_item(p, f, i, stack) };
        let mut slots = self.slots(p);
        if let Some(slot) = slots.get_mut(i) {
            *slot = rest.filter(|r| r.count > 0).map(|r| r.to_nbt(None));
            self.store_slots(p, &slots);
        }
    }

    /// Dropper: one copy poured into the container in front, a block or else a container
    /// vehicle in that cell (chest or hopper minecart, chest boat; the same search as a hopper's)
    /// (no sound, stack untouched if refused), otherwise thrown like by the dispenser.
    fn drop_from(&mut self, p: P, f: Dir, stack: crate::player::Stack) -> Option<crate::player::Stack> {
        let front = rel(p, f);
        let one = crate::player::Stack { count: 1, ..stack.clone() }.to_nbt(None);
        let taken = match self.composter_put(front, &one, f.opposite()) {
            Some(t) => Some(t),
            None => match self.container_at(front) {
                Some(dest) => {
                    self.unseal_all(&dest); // S8: sealed loot drawn
                    let was_empty = self.hopper_is_empty(front);
                    let ok = self.insert_one(&dest, &one, Some(f.opposite()));
                    if ok && was_empty {
                        self.hopper_filled(front, None);
                    }
                    Some(ok)
                }
                None => self.cart_container_at(front).map(|cart| self.pour_one_into_cart(cart, &stack)),
            },
        };
        match taken {
            Some(true) => super::dispense_behaviors::shrink(stack),
            Some(false) => Some(stack),
            None => self.dispense_default(p, f, stack),
        }
    }

    // --- Rails: survival (powering of powered rails remains to be done). ---

    fn rail_survives(&self, s: u32, p: P) -> bool {
        let v = self.view();
        let holds = |q: P| v.rigid_up(self.support_state(q)) && self.lid_bears(q, Dir::Up);
        if !holds(below(p)) {
            return false;
        }
        let shape = v.get(s, PropKey::Shape).unwrap_or("");
        let up = match shape {
            "ascending_east" => Some(Dir::East),
            "ascending_west" => Some(Dir::West),
            "ascending_north" => Some(Dir::North),
            "ascending_south" => Some(Dir::South),
            _ => None,
        };
        up.is_none_or(|d| holds(rel(p, d)))
    }

    pub(crate) fn rail_on_place(&mut self, p: P, s: u32, moved: bool) {
        self.rail_placed(p, s, moved);
    }

    pub(crate) fn rail_neighbor_changed(&mut self, s: u32, p: P, from: u16) {
        if self.view().block(self.get(p)) != self.view().block(s) {
            return;
        }
        if !self.rail_survives(s, p) {
            // The loot of a destroyed block then removal: the rail falls as an item (without break particles).
            self.drop_resources(p, s, None);
            self.remove_block(p, false);
        } else {
            match self.view().kind(s) {
                Kind::PoweredRail => self.powered_rail_update(s, p),
                Kind::Rail => self.plain_rail_update(s, p, from),
                _ => {}
            }
        }
    }

    /// Powered / activator rail (§ 3.10): powered directly or linked to a powered rail.
    fn powered_rail_update(&mut self, s: u32, p: P) {
        let powered = self.view().get_bool(s, PropKey::Powered);
        let should = self.has_neighbor_signal(p) || self.rail_signal(p, s, true, 0) || self.rail_signal(p, s, false, 0);
        if should != powered {
            let ns = self.view().set_bool(s, PropKey::Powered, should);
            self.set_update(p, ns);
            let b = self.view().block(s);
            self.update_neighbors_at(below(p), b);
            if self.view().get(s, PropKey::Shape).is_some_and(|x| x.starts_with("ascending")) {
                self.update_neighbors_at(above(p), b);
            }
        }
    }

    fn rail_signal(&self, p: P, s: u32, forward: bool, depth: i32) -> bool {
        if depth >= 8 {
            return false;
        }
        let [mut x, mut y, mut z] = p;
        let mut below_ok = true;
        let shape = self.view().get(s, PropKey::Shape).unwrap_or("north_south").to_owned();
        let ns_axis = match shape.as_str() {
            "north_south" => {
                z += if forward { 1 } else { -1 };
                true
            }
            "east_west" => {
                x += if forward { -1 } else { 1 };
                false
            }
            "ascending_east" => {
                if forward {
                    x -= 1;
                } else {
                    x += 1;
                    y += 1;
                    below_ok = false;
                }
                false
            }
            "ascending_west" => {
                if forward {
                    x -= 1;
                    y += 1;
                    below_ok = false;
                } else {
                    x += 1;
                }
                false
            }
            "ascending_north" => {
                if forward {
                    z += 1;
                } else {
                    z -= 1;
                    y += 1;
                    below_ok = false;
                }
                true
            }
            "ascending_south" => {
                if forward {
                    z += 1;
                    y += 1;
                    below_ok = false;
                } else {
                    z -= 1;
                }
                true
            }
            _ => return false,
        };
        self.rail_same_powered([x, y, z], s, forward, depth, ns_axis)
            || (below_ok && self.rail_same_powered([x, y - 1, z], s, forward, depth, ns_axis))
    }

    fn rail_same_powered(&self, q: P, me: u32, forward: bool, depth: i32, ns_axis: bool) -> bool {
        let st = self.get(q);
        if self.view().block(st) != self.view().block(me) {
            return false;
        }
        let v = self.view();
        let shape = v.get(st, PropKey::Shape).unwrap_or("");
        let cross = if ns_axis {
            matches!(shape, "east_west" | "ascending_east" | "ascending_west")
        } else {
            matches!(shape, "north_south" | "ascending_north" | "ascending_south")
        };
        if cross || !self.view().get_bool(st, PropKey::Powered) {
            return false;
        }
        self.has_neighbor_signal(q) || self.rail_signal(q, st, forward, depth + 1)
    }

    pub(crate) fn rail_after_removal(&mut self, s: u32, p: P, moved: bool) {
        if !moved {
            let b = self.view().block(s);
            if self.view().get(s, PropKey::Shape).is_some_and(|x| x.starts_with("ascending")) {
                self.update_neighbors_at(above(p), b);
            }
            if matches!(self.view().kind(s), Kind::PoweredRail | Kind::DetectorRail) {
                self.update_neighbors_at(p, b);
                self.update_neighbors_at(below(p), b);
            }
        }
    }
}

#[cfg(test)]
#[path = "entities_tests.rs"]
mod tests;
