//! Client-side block entities (`docs/specs/block-entities.md` § 1): created from the block state,
//! data received with the chunk or through `block_entity_data`, local animations (`block_event`,
//! client tick). Only the types that have their own rendering (§ 2) are tracked.

mod lids;

use hashbrown::HashMap;

use rc_data::VersionData;
use rc_proto::nbt::Nbt;
use rc_packets::item::ItemStack;

use crate::geyser::GeyserLaunch;

/// Block entity types that are drawn (§ 2).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Kind {
    Sign,
    HangingSign,
    Chest,
    TrappedChest,
    EnderChest,
    ShulkerBox,
    Bell,
    Banner,
    Skull,
    DecoratedPot,
    Campfire,
    Shelf,
    Brushable,
    Spawner,
    TrialSpawner,
    Vault,
    Beacon,
    EndPortal,
    EndGateway,
    Conduit,
    EnchantingTable,
    Lectern,
    CopperGolemStatue,
    Piston,
    TestInstance,
    PotentSulfur,
}

impl Kind {
    /// Name in the `block_entity_type` registry.
    fn registry_name(self) -> &'static str {
        match self {
            Kind::Sign => "minecraft:sign",
            Kind::HangingSign => "minecraft:hanging_sign",
            Kind::Chest => "minecraft:chest",
            Kind::TrappedChest => "minecraft:trapped_chest",
            Kind::EnderChest => "minecraft:ender_chest",
            Kind::ShulkerBox => "minecraft:shulker_box",
            Kind::Bell => "minecraft:bell",
            Kind::Banner => "minecraft:banner",
            Kind::Skull => "minecraft:skull",
            Kind::DecoratedPot => "minecraft:decorated_pot",
            Kind::Campfire => "minecraft:campfire",
            Kind::Shelf => "minecraft:shelf",
            Kind::Brushable => "minecraft:brushable_block",
            Kind::Spawner => "minecraft:mob_spawner",
            Kind::TrialSpawner => "minecraft:trial_spawner",
            Kind::Vault => "minecraft:vault",
            Kind::Beacon => "minecraft:beacon",
            Kind::EndPortal => "minecraft:end_portal",
            Kind::EndGateway => "minecraft:end_gateway",
            Kind::Conduit => "minecraft:conduit",
            Kind::EnchantingTable => "minecraft:enchanting_table",
            Kind::Lectern => "minecraft:lectern",
            Kind::CopperGolemStatue => "minecraft:copper_golem_statue",
            Kind::Piston => "minecraft:piston",
            Kind::TestInstance => "minecraft:test_instance_block",
            Kind::PotentSulfur => "minecraft:potent_sulfur",
        }
    }

    /// Kinds with a client tick (animation, particles, sounds); moving pistons tick apart. Heads
    /// always tick: their animation counter only runs while powered.
    fn ticks_on_client(self) -> bool {
        matches!(
            self,
            Kind::Chest
                | Kind::TrappedChest
                | Kind::EnderChest
                | Kind::ShulkerBox
                | Kind::Bell
                | Kind::Skull
                | Kind::Campfire
                | Kind::Spawner
                | Kind::TrialSpawner
                | Kind::Vault
                | Kind::Beacon
                | Kind::EndGateway
                | Kind::Conduit
                | Kind::EnchantingTable
                | Kind::PotentSulfur
        )
    }

    const ALL: [Kind; 26] = [
        Kind::Sign,
        Kind::HangingSign,
        Kind::Chest,
        Kind::TrappedChest,
        Kind::EnderChest,
        Kind::ShulkerBox,
        Kind::Bell,
        Kind::Banner,
        Kind::Skull,
        Kind::DecoratedPot,
        Kind::Campfire,
        Kind::Shelf,
        Kind::Brushable,
        Kind::Spawner,
        Kind::TrialSpawner,
        Kind::Vault,
        Kind::Beacon,
        Kind::EndPortal,
        Kind::EndGateway,
        Kind::Conduit,
        Kind::EnchantingTable,
        Kind::Lectern,
        Kind::CopperGolemStatue,
        Kind::Piston,
        Kind::TestInstance,
        Kind::PotentSulfur,
    ];
}

/// Dye colours in registry order.
pub const DYES: [&str; 16] = [
    "white",
    "orange",
    "magenta",
    "light_blue",
    "yellow",
    "lime",
    "pink",
    "gray",
    "light_gray",
    "cyan",
    "purple",
    "blue",
    "brown",
    "green",
    "red",
    "black",
];

pub fn dye_index(name: &str) -> Option<u8> {
    DYES.iter().position(|d| *d == name).map(|i| i as u8)
}

/// Heads and skulls (`items.md` § 1.4.9), in `sub` order.
pub const SKULLS: [&str; 7] = [
    "skeleton_skull",
    "wither_skeleton_skull",
    "zombie_head",
    "creeper_head",
    "dragon_head",
    "piglin_head",
    "player_head",
];

/// Carrier block: type, variant (`sub`: dye, oxidation, head kind…), on a wall.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Carrier {
    pub kind: Kind,
    pub sub: u8,
    pub wall: bool,
}

/// Copper chests and statues keep their entity when the block changes within the family
/// (oxidation, wax): their contents and animation survive.
fn keeps_entity_across_blocks(c: Carrier) -> bool {
    (c.kind == Kind::Chest && c.sub > 0) || c.kind == Kind::CopperGolemStatue
}

/// Oxidation of a copper block name (wax ignored): 0 to 3.
fn oxidation(name: &str) -> u8 {
    if name.contains("exposed") {
        1
    } else if name.contains("weathered") {
        2
    } else if name.contains("oxidized") {
        3
    } else {
        0
    }
}

/// Drawn block entity type carried by a block (name without namespace).
pub fn carrier(name: &str) -> Option<Carrier> {
    let c = |kind, sub, wall| Some(Carrier { kind, sub, wall });
    let wall = name.contains("wall_");
    match name {
        "chest" => return c(Kind::Chest, 0, false),
        "trapped_chest" => return c(Kind::TrappedChest, 0, false),
        "ender_chest" => return c(Kind::EnderChest, 0, false),
        "shulker_box" => return c(Kind::ShulkerBox, 16, false),
        "bell" => return c(Kind::Bell, 0, false),
        "decorated_pot" => return c(Kind::DecoratedPot, 0, false),
        "campfire" | "soul_campfire" => return c(Kind::Campfire, 0, false),
        "suspicious_sand" | "suspicious_gravel" => return c(Kind::Brushable, 0, false),
        "spawner" => return c(Kind::Spawner, 0, false),
        "trial_spawner" => return c(Kind::TrialSpawner, 0, false),
        "vault" => return c(Kind::Vault, 0, false),
        "beacon" => return c(Kind::Beacon, 0, false),
        "end_portal" => return c(Kind::EndPortal, 0, false),
        "end_gateway" => return c(Kind::EndGateway, 0, false),
        "conduit" => return c(Kind::Conduit, 0, false),
        "enchanting_table" => return c(Kind::EnchantingTable, 0, false),
        "lectern" => return c(Kind::Lectern, 0, false),
        "moving_piston" => return c(Kind::Piston, 0, false),
        "test_instance_block" => return c(Kind::TestInstance, 0, false),
        "potent_sulfur" => return c(Kind::PotentSulfur, 0, false),
        _ => {}
    }
    if name.ends_with("copper_chest") {
        return c(Kind::Chest, 1 + oxidation(name), false);
    }
    if name.ends_with("copper_golem_statue") {
        return c(Kind::CopperGolemStatue, oxidation(name), false);
    }
    if let Some(color) = name.strip_suffix("_shulker_box") {
        return dye_index(color).and_then(|d| c(Kind::ShulkerBox, d, false));
    }
    if name.ends_with("_banner") {
        let color = name.trim_end_matches("_banner").trim_end_matches("_wall");
        return dye_index(color).and_then(|d| c(Kind::Banner, d, wall));
    }
    if name.ends_with("_hanging_sign") {
        return c(Kind::HangingSign, 0, wall);
    }
    if name.ends_with("_sign") {
        return c(Kind::Sign, 0, wall);
    }
    if name.ends_with("_shelf") {
        return c(Kind::Shelf, 0, false);
    }
    let skull = name.replace("_wall_", "_");
    if let Some(i) = SKULLS.iter().position(|s| *s == skull) {
        return c(Kind::Skull, i as u8, wall);
    }
    None
}

/// `trial_spawner_state` of a trial spawner, in the block's value order.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum TrialState {
    #[default]
    Inactive,
    WaitingForPlayers,
    Active,
    WaitingForRewardEjection,
    EjectingReward,
    Cooldown,
}

impl TrialState {
    /// Unknown value: inactive (no particle, no spin).
    fn from_name(v: &str) -> Self {
        match v {
            "waiting_for_players" => TrialState::WaitingForPlayers,
            "active" => TrialState::Active,
            "waiting_for_reward_ejection" => TrialState::WaitingForRewardEjection,
            "ejecting_reward" => TrialState::EjectingReward,
            "cooldown" => TrialState::Cooldown,
            _ => TrialState::Inactive,
        }
    }
}

/// State properties used by rendering and by the client tick, read once on each state change.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Props {
    /// 3D direction (0 down, 1 up, 2 north, 3 south, 4 west, 5 east), 255 for none.
    pub facing: u8,
    /// Rotation on the ground (0–15).
    pub rotation: u8,
    /// Chest: 0 single, 1 left, 2 right.
    pub chest: u8,
    pub powered: bool,
    pub has_book: bool,
    /// Statue: 0 standing, 1 running, 2 sitting, 3 star.
    pub pose: u8,
    /// Trial spawner: spin speed of the mob (200 while waiting for players, 1000 when active,
    /// 0 = spin frozen in every other state).
    pub trial_spin: f64,
    pub trial_state: TrialState,
    /// Ominous trial spawner and vault.
    pub ominous: bool,
    pub dusted: u8,
    /// Bell: 0 floor, 1 ceiling, 2 wall, 3 between two walls.
    pub attachment: u8,
    /// Campfire: lit, signal smoke (`signal_fire`).
    pub lit: bool,
    pub signal_fire: bool,
    /// Potent sulfur: gas (wet or dormant), geyser eruption (erupting or continuous), or nothing.
    pub sulfur: SulfurActivity,
}

/// What a potent sulfur block does on the client tick, after its `potent_sulfur_state`.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum SulfurActivity {
    /// Dry: nothing.
    #[default]
    Idle,
    /// Wet or dormant: a noxious gas cloud every 20 game ticks.
    Gas,
    /// Erupting: geyser plume, with the eruption's active sound.
    Erupting,
    /// Continuous eruption: geyser plume, with the continuous eruption's active sound.
    Continuous,
}

impl SulfurActivity {
    fn of(state: &str) -> Self {
        match state {
            "wet" | "dormant" => SulfurActivity::Gas,
            "erupting" => SulfurActivity::Erupting,
            "continuous" => SulfurActivity::Continuous,
            _ => SulfurActivity::Idle,
        }
    }

    /// Active sound replayed every 40 ticks of an eruption.
    fn eruption_sound(self) -> Option<&'static str> {
        match self {
            SulfurActivity::Erupting => Some("minecraft:block.potent_sulfur.geyser_eruption_active"),
            SulfurActivity::Continuous => Some("minecraft:block.potent_sulfur.geyser_continuous_eruption_active"),
            _ => None,
        }
    }
}

pub fn dir_index(name: &str) -> u8 {
    match name {
        "down" => 0,
        "up" => 1,
        "north" => 2,
        "south" => 3,
        "west" => 4,
        "east" => 5,
        _ => 255,
    }
}

impl Props {
    pub(crate) fn read(data: &VersionData, state: u32) -> Self {
        let mut p = Props { facing: 255, ..Default::default() };
        for (n, v) in data.state_properties(state) {
            match n {
                "facing" => p.facing = dir_index(v),
                "rotation" => p.rotation = v.parse().unwrap_or(0),
                "type" => {
                    p.chest = match v {
                        "left" => 1,
                        "right" => 2,
                        _ => 0,
                    }
                }
                "powered" => p.powered = v == "true",
                "has_book" => p.has_book = v == "true",
                "copper_golem_pose" => {
                    p.pose = match v {
                        "running" => 1,
                        "sitting" => 2,
                        "star" => 3,
                        _ => 0,
                    }
                }
                "trial_spawner_state" => {
                    p.trial_state = TrialState::from_name(v);
                    p.trial_spin = match p.trial_state {
                        TrialState::WaitingForPlayers => 200.0,
                        TrialState::Active => 1000.0,
                        _ => 0.0,
                    }
                }
                "lit" => p.lit = v == "true",
                "signal_fire" => p.signal_fire = v == "true",
                "potent_sulfur_state" => p.sulfur = SulfurActivity::of(v),
                "ominous" => p.ominous = v == "true",
                "dusted" => p.dusted = v.parse().unwrap_or(0),
                "attachment" => {
                    p.attachment = match v {
                        "ceiling" => 1,
                        "single_wall" => 2,
                        "double_wall" => 3,
                        _ => 0,
                    }
                }
                _ => {}
            }
        }
        p
    }
}

/// Face of a sign.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SignFace {
    /// 4 text components (`None`: empty line).
    pub messages: [Option<Nbt>; 4],
    pub filtered: [Option<Nbt>; 4],
    pub color: u8,
    pub glowing: bool,
}

/// Player head profile: UUID, name, `textures` property (base64), and the skin texture its patch
/// imposes (`texture` field, resource id with its namespace).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Profile {
    pub uuid: Option<u128>,
    pub name: Option<String>,
    pub textures: Option<String>,
    pub patch_texture: Option<String>,
}

impl Profile {
    /// Id that the default skin is drawn from: its own, otherwise that of an offline player of that
    /// name, otherwise the null one.
    pub fn id(&self) -> u128 {
        self.uuid.or_else(|| self.name.as_deref().map(rc_client::offline_uuid)).unwrap_or(0)
    }

    /// What the head's skin is asked by, keyed like the item heads (`item_special::head_data`):
    /// a texture imposed by the patch replaces any skin of the profile (`asset:<id>`), otherwise
    /// the `textures` property, fingerprinted: two heads of one player may carry two skins. `None`: the
    /// default skin.
    pub fn skin_request(&self) -> Option<(u128, String)> {
        if let Some(id) = &self.patch_texture {
            let spec = format!("asset:{id}");
            return Some((rc_text::head_hash(&spec), spec));
        }
        let textures = self.textures.as_ref()?;
        Some((rc_text::head_hash(textures), textures.clone()))
    }
}

/// Identity of a player head's skin: the patch's texture, otherwise a fingerprint of the profile's
/// `textures` property (high bit set, so as not to collide with a player UUID), otherwise its UUID.
pub fn head_key(p: &Profile) -> Option<u128> {
    match p.skin_request() {
        Some((key, _)) => Some(key),
        None => p.uuid,
    }
}

/// Data read from the NBT, per type (§ 1.3); default values if absent.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Data {
    #[default]
    None,
    Sign(Box<[SignFace; 2]>),
    /// Layers: (pattern asset, dye).
    Banner(Vec<(String, u8)>),
    Skull(Option<Box<Profile>>),
    /// Back, left, right, front faces: item (registry id) or nothing.
    Pot([Option<i32>; 4]),
    /// Slots (campfire 4, shelf 3); bottom alignment (shelf).
    Items(Vec<Option<Box<ItemStack>>>, bool),
    /// Brushable block: item and side hit.
    Brushable(Option<Box<ItemStack>>, Option<u8>),
    /// Spawner: id of the display entity, player range, delay, minimum delay (restored by
    /// block event 1).
    Spawner(Option<String>, i32, i32, i32),
    /// Trial spawner: entity, next spawn (game time).
    Trial(Option<String>, i64),
    /// Vault: displayed item.
    Vault(Option<Box<ItemStack>>),
    /// Gateway: age.
    Gateway(i64),
    /// Moving piston: moved state, direction, progress, extending, source.
    Piston {
        state: u32,
        facing: u8,
        progress: f32,
        extending: bool,
        source: bool,
    },
    /// Conduit: creature it attacks.
    Conduit(Option<u128>),
    /// Test instance: data read (state beam according to the tests registry).
    TestInstance(Box<crate::tech_blocks::TestInstance>),
}

/// Local animated state (§ 1.4, 1.5).
#[derive(Clone, Debug, Default)]
pub struct Anim {
    /// Current and previous opening (lids, Shulker, slow rotation).
    pub open: f32,
    pub open_o: f32,
    /// Opening target (chests, Shulker).
    pub target: bool,
    /// Shulker box told to open and not fully open yet: its next step pushes what the lid sweeps.
    pub opening: bool,
    /// Tick counter (bell, animated heads, conduit, table).
    pub ticks: i32,
    /// Swinging bell, direction hit.
    pub shaking: bool,
    pub dir: u8,
    /// Pot: start of the wobble (game time), and whether it took what was held out to it.
    pub wobble: Option<(i64, bool)>,
    /// Gateway: age and cooldown.
    pub age: i64,
    pub cooldown: i32,
    /// Rotations (spawner, vault, conduit): current and previous.
    pub spin: f64,
    pub spin_o: f64,
    /// Conduit: active, hunting, and the frame blocks found by the last check (offsets from it).
    pub active: bool,
    pub hunting: bool,
    pub conduit_frame: Vec<[i8; 3]>,
    /// Table book: (rot, rot_o, t_rot, flip, flip_o, flip_t, flip_a).
    pub book: [f32; 7],
    pub seed: u64,
    /// Beacon: beam sections (RGB colour, height), sections in progress, last y
    /// swept, levels.
    pub beam: Vec<([u8; 3], i32)>,
    pub checking: Vec<([u8; 3], i32)>,
    pub last_y: i32,
    pub levels: i32,
    /// Vault: connected players (UUID) and range of the connection particles.
    pub vault_players: Vec<u128>,
    pub vault_range: f64,
    /// Potent sulfur: game time from which the geyser's eruption rhythm counts: the last block
    /// event received on it (sent when it starts erupting), else its copy's first tick here.
    pub eruption_start: Option<i64>,
}

/// Particle emitted by a block entity's tick: kind, position, velocity.
pub type Emit = (crate::particles::Kind, [f64; 3], [f64; 3]);

/// Local sound (blocks category) requested by a block entity tick: event, position,
/// volume, pitch.
pub type BeSound = (&'static str, [f64; 3], f32, f32);

pub struct BlockEntity {
    pub kind: Kind,
    pub sub: u8,
    pub wall: bool,
    pub state: u32,
    pub props: Props,
    pub data: Data,
    /// Data version number (text formatting kept as long as it does not change).
    pub rev: u32,
    pub anim: Anim,
    /// Serial number given when the entity enters the world (0 outside it): the ticker lists
    /// tell a replaced entity from the one they listed at the same position.
    pub ticket: u32,
}

/// Body of a living entity: feet, eye height, width, height.
#[derive(Clone, Copy, Debug)]
pub struct LivingBody {
    pub pos: [f64; 3],
    pub eye: f64,
    pub width: f64,
    pub height: f64,
}

/// What the client tick reads from the world.
pub struct TickWorld<'a> {
    pub state: &'a dyn Fn(i32, i32, i32) -> u32,
    /// Surface height (`WORLD_SURFACE`: first air block above the highest non-air one).
    pub surface: &'a dyn Fn(i32, i32) -> i32,
    /// Players (non-spectators): feet positions.
    pub players: &'a [[f64; 3]],
    /// Identified players (UUID, feet position), for the vault's connection particles.
    pub named: &'a [(u128, [f64; 3])],
    /// Living entity of a UUID, if the client knows it (conduit target).
    pub living: &'a dyn Fn(u128) -> Option<LivingBody>,
    pub game_time: i64,
    pub min_y: i32,
}

/// Tables per state / per block for the tick (beacon, conduit).
struct Tables {
    /// Carrier per block.
    carriers: Vec<Option<Carrier>>,
    /// Block entity type per network id.
    types: Vec<Option<Kind>>,
    /// Beam dye per block (stained glass and panes, beacon = white).
    beam_color: Vec<Option<u8>>,
    bedrock: u16,
    /// Beacon base block, conduit effect block (tags received).
    beacon_base: Vec<bool>,
    conduit_frame: Vec<bool>,
    /// Noxious gas outlet above potent sulfur.
    gas: crate::particles::GasTables,
    /// Note block (block events: note particle).
    note_block: Option<u16>,
    /// Water fluid per fluid id (conduit frame).
    water_fluid: Vec<bool>,
}

/// Optimisation switches, read once at startup: `RUSTCRAFT_OPT_<name>=0` restores the old path.
#[derive(Clone, Copy, Debug)]
struct Switches {
    /// `BLOCK_ENTITY_PROPS`: the tick reads the block-state facts kept in `BlockEntity::props`
    /// instead of re-reading the state from the world.
    props_in_tick: bool,
    /// `BLOCK_ENTITY_TICKER_LIST`: the tick skips the columns without a ticking entity, and moving
    /// pistons step from their own list, in creation order.
    ticker_list: bool,
    /// `BLOCK_ENTITY_TICKER_ORDER=1` (off by default: one lookup more per entity, 2.7 times slower
    /// on 512 chests): with the list above, every ticking entity steps from a list in the order it
    /// entered the world, like the game's.
    ticker_order: bool,
    /// `BLOCK_ENTITY_CHANGE_EARLY_EXIT`: a block change builds nothing it does not keep.
    change_early_exit: bool,
    /// `CONDUIT_WATER_TABLE`: water test of the conduit frame by table, not by fluid name.
    conduit_water_table: bool,
}

impl Switches {
    fn from_env() -> Self {
        Switches {
            props_in_tick: rc_data::env_str!("RUSTCRAFT_OPT_BLOCK_ENTITY_PROPS") != Some("0"),
            ticker_list: rc_data::env_str!("RUSTCRAFT_OPT_BLOCK_ENTITY_TICKER_LIST") != Some("0"),
            ticker_order: rc_data::env_str!("RUSTCRAFT_OPT_BLOCK_ENTITY_TICKER_ORDER") == Some("1"),
            change_early_exit: rc_data::env_str!("RUSTCRAFT_OPT_BLOCK_ENTITY_CHANGE_EARLY_EXIT") != Some("0"),
            conduit_water_table: rc_data::env_str!("RUSTCRAFT_OPT_CONDUIT_WATER_TABLE") != Some("0"),
        }
    }
}

/// A listed entity: position and ticket.
type Listed = ([i32; 3], u32);

/// Block entities in the order they entered the world, like the game's ticker list: moving
/// pistons (their pushes keep the creation order), and every ticking entity under
/// `BLOCK_ENTITY_TICKER_ORDER`. An entry whose entity was removed or replaced (other ticket at its
/// position) is dropped at the next walk, so a removal costs nothing.
#[derive(Default)]
struct TickerLists {
    /// Entities with a client tick, moving pistons apart.
    tickers: Vec<Listed>,
    /// Moving pistons.
    movers: Vec<Listed>,
    last_ticket: u32,
    /// Lengths after the last walk (bound of the dead entries piled up while the tick is frozen).
    live: usize,
}

impl TickerLists {
    /// Ticket of an entity of `kind` entering the world at `pos`; listed according to `switches`.
    fn enlist(&mut self, pos: [i32; 3], kind: Kind, switches: Switches) -> u32 {
        self.last_ticket = self.last_ticket.wrapping_add(1);
        if switches.ticker_list {
            if kind == Kind::Piston {
                self.movers.push((pos, self.last_ticket));
            } else if switches.ticker_order && kind.ticks_on_client() {
                self.tickers.push((pos, self.last_ticket));
            }
        }
        self.last_ticket
    }
}

/// The entity listed as `(pos, ticket)`, if it is still in the world.
fn listed_entity(
    chunks: &mut HashMap<(i32, i32), HashMap<[i32; 3], BlockEntity>>,
    (pos, ticket): Listed,
) -> Option<&mut BlockEntity> {
    chunks.get_mut(&(pos[0] >> 4, pos[2] >> 4))?.get_mut(&pos).filter(|e| e.ticket == ticket)
}

pub struct BlockEntities {
    /// Per column: absolute position → block entity.
    pub chunks: HashMap<(i32, i32), HashMap<[i32; 3], BlockEntity>>,
    tables: Tables,
    data: std::sync::Arc<VersionData>,
    /// Names of the received registries: the components of the items shown refer to them.
    pub received: crate::creative::Received,
    /// List version (additions, removals, state changes).
    pub version: u64,
    /// Player heads whose skin must be requested: (identity, `textures` property).
    pub heads: Vec<(u128, String)>,
    /// Tests registry (red or orange beam of a failing instance).
    pub tests: crate::tech_blocks::TestDefs,
    /// Piston-moving blocks counted at the last tick (plus those created since): without them,
    /// physics looks for no piston shape.
    pub moving: usize,
    /// Ambient sounds requested by the last tick (trial spawner, vault, geyser).
    pub sounds: Vec<BeSound>,
    /// Geyser eruptions requested by the last tick (erupting potent sulfur).
    pub geysers: Vec<GeyserSpout>,
    /// Columns of the erupting geysers at the last tick, which lift what stands in them.
    pub launches: Vec<GeyserLaunch>,
    lists: TickerLists,
    /// Columns holding at least one ticking entity (moving pistons apart), and the `version` they
    /// were gathered at: every addition or removal of an entity moves the version.
    ticking_columns: Vec<(i32, i32)>,
    ticking_columns_version: Option<u64>,
    lids: lids::Lids,
    switches: Switches,
}

/// What the tick of a moving block asks of the application.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PistonTick {
    /// Entities to push: block before the step and new progress.
    Push([i32; 3], rc_physics::piston::Moving, f32),
    /// End (5 ticks after arrival): moved block placed if the cell is still moving.
    Finish([i32; 3], u32),
}

fn get<'a>(n: &'a Nbt, k: &str) -> Option<&'a Nbt> {
    n.get(k)
}

fn as_bool(n: Option<&Nbt>) -> bool {
    n.and_then(Nbt::as_i64).is_some_and(|v| v != 0)
}

pub(crate) fn uuid_of(n: &Nbt) -> Option<u128> {
    match n {
        Nbt::IntArray(a) if a.len() == 4 => Some(a.iter().fold(0u128, |acc, &w| (acc << 32) | u128::from(w as u32))),
        Nbt::String(s) => u128::from_str_radix(&s.replace('-', ""), 16).ok(),
        _ => None,
    }
}

/// `profile` of a player head: a name alone, or a compound (name, id, properties, and the skin
/// patch's `texture`, written with its namespace as the network writes it).
fn skull_profile(p: &Nbt) -> Profile {
    if let Nbt::String(name) = p {
        return Profile { name: Some(name.clone()), ..Profile::default() };
    }
    let textures = match get(p, "properties") {
        Some(Nbt::List(props)) => props
            .iter()
            .find(|q| get(q, "name").and_then(Nbt::as_str) == Some("textures"))
            .and_then(|q| get(q, "value")?.as_str())
            .map(str::to_owned),
        _ => None,
    };
    let with_namespace = |id: &str| if id.contains(':') { id.to_owned() } else { format!("minecraft:{id}") };
    Profile {
        uuid: get(p, "id").and_then(uuid_of),
        name: get(p, "name").and_then(Nbt::as_str).map(str::to_owned),
        textures,
        patch_texture: get(p, "texture").and_then(Nbt::as_str).map(with_namespace),
    }
}

impl BlockEntities {
    pub fn new(data: std::sync::Arc<VersionData>) -> Self {
        let carriers =
            data.blocks.iter().map(|b| carrier(b.name.strip_prefix("minecraft:").unwrap_or(&b.name))).collect();
        let types = data
            .registry("minecraft:block_entity_type")
            .map(|r| r.entries.iter().map(|n| Kind::ALL.into_iter().find(|k| k.registry_name() == n)).collect())
            .unwrap_or_default();
        let beam_color = data
            .blocks
            .iter()
            .map(|b| {
                let n = b.name.strip_prefix("minecraft:").unwrap_or(&b.name);
                if n == "beacon" {
                    return Some(0);
                }
                let color = n.strip_suffix("_stained_glass").or_else(|| n.strip_suffix("_stained_glass_pane"))?;
                dye_index(color)
            })
            .collect();
        let bedrock = data.blocks.iter().position(|b| b.name == "minecraft:bedrock").unwrap_or(0) as u16;
        BlockEntities {
            chunks: HashMap::new(),
            tables: Tables {
                carriers,
                types,
                beam_color,
                bedrock,
                beacon_base: Vec::new(),
                conduit_frame: Vec::new(),
                gas: crate::particles::GasTables::new(&data),
                note_block: data.blocks.iter().position(|b| b.name == "minecraft:note_block").map(|i| i as u16),
                water_fluid: data.fluids.iter().map(|f| f.contains("water")).collect(),
            },
            data,
            received: Default::default(),
            version: 0,
            heads: Vec::new(),
            tests: Default::default(),
            moving: 0,
            sounds: Vec::new(),
            geysers: Vec::new(),
            launches: Vec::new(),
            lists: TickerLists::default(),
            ticking_columns: Vec::new(),
            ticking_columns_version: None,
            lids: Default::default(),
            switches: Switches::from_env(),
        }
    }

    /// Moving block created by the replay of a piston (`moving_piston` block already placed):
    /// progress 0, end counter at zero.
    pub fn set_mover(&mut self, pos: [i32; 3], m: rc_sim::MovingBlock) {
        let Some(e) = self.get_mut(pos) else { return };
        if e.kind != Kind::Piston {
            return;
        }
        e.data = Data::Piston { state: m.moved, facing: m.dir, progress: 0.0, extending: m.extending, source: m.source };
        e.rev = e.rev.wrapping_add(1);
        e.anim.open = 0.0;
        e.anim.open_o = 0.0;
        e.anim.ticks = 0;
        self.moving += 1;
        self.version += 1;
    }

    /// Moving block at `pos` (current progress).
    pub fn mover(&self, pos: [i32; 3]) -> Option<rc_physics::piston::Moving> {
        let e = self.get(pos)?;
        match e.data {
            Data::Piston { state, facing, extending, source, .. } => Some(rc_physics::piston::Moving {
                moved: state,
                dir: facing,
                extending,
                source,
                progress: e.anim.open,
            }),
            _ => None,
        }
    }

    /// `test_instance` registry received (configuration).
    pub fn set_test_defs(&mut self, defs: crate::tech_blocks::TestDefs) {
        self.tests = defs;
    }

    /// Colour of the state beam of a test instance.
    pub fn test_beam(&self, e: &BlockEntity) -> Option<[u8; 3]> {
        match &e.data {
            Data::TestInstance(t) => t.beam(&self.tests),
            _ => None,
        }
    }

    /// Block tags received (beacon base, conduit frame).
    pub fn set_block_tags(&mut self, tags: &[(String, Vec<i32>)]) {
        let n = self.data.blocks.len();
        for (name, v) in [
            ("minecraft:beacon_base_blocks", &mut self.tables.beacon_base),
            ("minecraft:conduit_effect_block", &mut self.tables.conduit_frame),
        ] {
            *v = vec![false; n];
            if let Some((_, ids)) = tags.iter().find(|(t, _)| t == name) {
                for &i in ids {
                    if let Some(b) = usize::try_from(i).ok().and_then(|i| v.get_mut(i)) {
                        *b = true;
                    }
                }
            }
        }
    }

    pub fn clear(&mut self) {
        self.chunks.clear();
        self.lists.tickers.clear();
        self.lists.movers.clear();
        self.clear_lids();
        self.version += 1;
    }

    pub fn len(&self) -> usize {
        self.chunks.values().map(HashMap::len).sum()
    }

    fn carrier_of(&self, state: u32) -> Option<Carrier> {
        let block = self.data.states.get(state as usize)?.block;
        self.tables.carriers.get(usize::from(block)).copied().flatten()
    }

    fn create(&self, state: u32, c: Carrier) -> BlockEntity {
        let mut anim = Anim::default();
        if c.kind == Kind::EnchantingTable {
            anim.seed = u64::from(state) ^ 0x5DEE_CE66;
        }
        if c.kind == Kind::Beacon {
            anim.last_y = i32::MIN;
        }
        BlockEntity {
            kind: c.kind,
            sub: c.sub,
            wall: c.wall,
            state,
            props: Props::read(&self.data, state),
            data: Data::None,
            rev: 0,
            anim,
            ticket: 0,
        }
    }

    /// New entity entering the world at `pos`: its ticket, and its place in the ticker lists.
    fn enter_world(&mut self, pos: [i32; 3], e: &mut BlockEntity) {
        e.ticket = self.lists.enlist(pos, e.kind, self.switches);
    }

    /// Puts a new entity at `pos` (the one there, if any, leaves the world). The caller moves
    /// `version`.
    fn place(&mut self, pos: [i32; 3], mut e: BlockEntity) {
        self.enter_world(pos, &mut e);
        self.chunks.entry((pos[0] >> 4, pos[2] >> 4)).or_default().insert(pos, e);
    }

    /// Chunk packet (§ 1.1): the column's block entities replaced; `state` = block state
    /// at a position (column already in place).
    pub fn load_chunk(
        &mut self,
        cx: i32,
        cz: i32,
        list: &[rc_packets::chunk::BlockEntity],
        state: impl Fn(i32, i32, i32) -> u32,
    ) {
        let mut map = HashMap::with_capacity(list.len());
        for be in list {
            let pos = [cx * 16 + i32::from(be.x), i32::from(be.y), cz * 16 + i32::from(be.z)];
            let s = state(pos[0], pos[1], pos[2]);
            let Some(c) = self.carrier_of(s) else { continue };
            let mut e = self.create(s, c);
            self.enter_world(pos, &mut e);
            let typed = usize::try_from(be.kind).ok().and_then(|k| self.tables.types.get(k)).copied().flatten();
            if typed == Some(c.kind)
                && let Some(n) = &be.data
            {
                self.load(&mut e, n);
                self.note_head(&e.data);
            }
            map.insert(pos, e);
        }
        if map.is_empty() {
            self.chunks.remove(&(cx, cz));
        } else {
            self.chunks.insert((cx, cz), map);
        }
        self.version += 1;
        self.drop_dead_listings_if_piled_up();
    }

    /// While the tick is frozen, nothing walks the ticker lists: the entries of the reloaded
    /// columns pile up. Past twice the live count (plus a margin), the dead ones are dropped.
    fn drop_dead_listings_if_piled_up(&mut self) {
        let lists = &mut self.lists;
        if lists.tickers.len() + lists.movers.len() <= 2 * lists.live + 1024 {
            return;
        }
        let chunks = &mut self.chunks;
        lists.tickers.retain(|&l| listed_entity(chunks, l).is_some());
        lists.movers.retain(|&l| listed_entity(chunks, l).is_some());
        lists.live = lists.tickers.len() + lists.movers.len();
    }

    pub fn forget_chunk(&mut self, cx: i32, cz: i32) {
        if self.chunks.remove(&(cx, cz)).is_some() {
            self.version += 1;
        }
    }

    /// Block change (§ 1.1): removal if the block changes (except copper, which keeps its own),
    /// new state transmitted, or empty block entity created.
    pub fn on_block_change(&mut self, pos: [i32; 3], old: u32, new: u32) {
        if old == new {
            return;
        }
        if self.switches.change_early_exit {
            self.on_block_change_lazy(pos, old, new);
        } else {
            self.on_block_change_eager(pos, old, new);
        }
    }

    /// Block change that builds only what it keeps: most changed blocks carry no entity (redstone
    /// wire, pistons, crops), so the carrier is looked up first and nothing is created for them.
    fn on_block_change_lazy(&mut self, pos: [i32; 3], old: u32, new: u32) {
        let key = (pos[0] >> 4, pos[2] >> 4);
        let block_changes = self.block_of(old) != self.block_of(new);
        let Some(c) = self.carrier_of(new) else {
            // No entity on the new block: the old one leaves with its block.
            if block_changes && let Some(map) = self.chunks.get_mut(&key) {
                if map.remove(&pos).is_some() {
                    self.version += 1;
                }
                if map.is_empty() {
                    self.chunks.remove(&key);
                }
            }
            return;
        };
        let existing = self.get(pos).map(|e| e.kind);
        let kept = existing == Some(c.kind) && (!block_changes || keeps_entity_across_blocks(c));
        if existing.is_some() && block_changes && !kept {
            // Removal then creation: two list changes, as on the eager path.
            self.version += 1;
        }
        if kept {
            let props = Props::read(&self.data, new);
            if let Some(e) = self.get_mut(pos) {
                e.state = new;
                e.sub = c.sub;
                e.wall = c.wall;
                e.props = props;
            }
        } else {
            self.place(pos, self.create(new, c));
        }
        self.version += 1;
    }

    /// Old path (`RUSTCRAFT_OPT_BLOCK_ENTITY_CHANGE_EARLY_EXIT=0`): the replacement entity and its
    /// properties are built before knowing whether they are used, the column entry is created
    /// then removed again for a block without an entity.
    fn on_block_change_eager(&mut self, pos: [i32; 3], old: u32, new: u32) {
        let key = (pos[0] >> 4, pos[2] >> 4);
        let old_block = self.block_of(old);
        let new_block = self.block_of(new);
        let carrier = self.carrier_of(new);
        let props = Props::read(&self.data, new);
        let fresh = carrier.map(|c| {
            let mut e = self.create(new, c);
            e.props = props;
            e
        });
        let map = self.chunks.entry(key).or_default();
        if old_block != new_block
            && let Some(e) = map.get(&pos)
        {
            let same_family = carrier.is_some_and(|c| keeps_entity_across_blocks(c) && c.kind == e.kind);
            if !same_family {
                map.remove(&pos);
                self.version += 1;
            }
        }
        if let (Some(c), Some(mut fresh)) = (carrier, fresh) {
            match map.get_mut(&pos) {
                Some(e) if e.kind == c.kind => {
                    e.state = new;
                    e.sub = c.sub;
                    e.wall = c.wall;
                    e.props = props;
                }
                _ => {
                    fresh.ticket = self.lists.enlist(pos, fresh.kind, self.switches);
                    map.insert(pos, fresh);
                }
            }
            self.version += 1;
        } else if map.is_empty() {
            self.chunks.remove(&key);
        }
    }

    fn block_of(&self, state: u32) -> Option<u16> {
        self.data.states.get(state as usize).map(|s| s.block)
    }

    pub fn get(&self, pos: [i32; 3]) -> Option<&BlockEntity> {
        self.chunks.get(&(pos[0] >> 4, pos[2] >> 4))?.get(&pos)
    }

    /// Text of a sign face replaced locally (editor, `special-screens.md` § 5).
    pub fn set_sign_text(&mut self, pos: [i32; 3], front: bool, lines: &[String; 4]) {
        let Some(e) = self.get_mut(pos) else { return };
        let Data::Sign(faces) = &mut e.data else { return };
        let f = &mut faces[usize::from(!front)];
        for (i, l) in lines.iter().enumerate() {
            f.messages[i] = Some(Nbt::String(l.clone()));
            f.filtered[i] = Some(Nbt::String(l.clone()));
        }
        e.rev = e.rev.wrapping_add(1);
    }

    fn get_mut(&mut self, pos: [i32; 3]) -> Option<&mut BlockEntity> {
        self.chunks.get_mut(&(pos[0] >> 4, pos[2] >> 4))?.get_mut(&pos)
    }

    /// `block_entity_data` (§ 1.2): applied only to an existing block entity of the same type.
    pub fn on_data(&mut self, pos: [i32; 3], kind: i32, nbt: Option<&Nbt>) {
        let typed = usize::try_from(kind).ok().and_then(|k| self.tables.types.get(k)).copied().flatten();
        let Some(typed) = typed else { return };
        let empty = Nbt::Compound(Vec::new());
        let n = nbt.unwrap_or(&empty);
        // Data read before the mutable borrow.
        let Some(e) = self.get(pos) else { return };
        if e.kind != typed {
            return;
        }
        let data = self.parse(e.kind, n);
        self.note_head(&data);
        if let Some(e) = self.get_mut(pos) {
            e.data = data;
            e.rev = e.rev.wrapping_add(1);
            if e.kind == Kind::Vault {
                (e.anim.vault_players, e.anim.vault_range) = vault_shared(n);
            }
            if e.kind == Kind::EndGateway
                && let Data::Gateway(age) = e.data
            {
                e.anim.age = age;
            }
        }
    }

    /// Data a block just placed takes from its item at once.
    pub fn fill_placed(&mut self, pos: [i32; 3], data: Data) {
        self.note_head(&data);
        if let Some(e) = self.get_mut(pos) {
            e.data = data;
            e.rev = e.rev.wrapping_add(1);
        }
    }

    /// Player head with a skin in the profile or imposed by its patch: request to make.
    fn note_head(&mut self, data: &Data) {
        if let Data::Skull(Some(p)) = data
            && let Some(request) = p.skin_request()
        {
            self.heads.push(request);
        }
    }

    fn load(&self, e: &mut BlockEntity, n: &Nbt) {
        e.data = self.parse(e.kind, n);
        e.rev = e.rev.wrapping_add(1);
        if e.kind == Kind::Vault {
            (e.anim.vault_players, e.anim.vault_range) = vault_shared(n);
        }
        if let Data::Gateway(age) = e.data {
            e.anim.age = age;
        }
        if let Data::Piston { progress, .. } = e.data {
            (e.anim.open, e.anim.open_o) = (progress, progress);
        }
    }

    /// `block_event` (§ 1.4).
    pub fn on_event(&mut self, pos: [i32; 3], b0: u8, b1: u8, game_time: i64) {
        if b0 == 1 && b1 == 1 && self.get(pos).is_some_and(|e| e.kind == Kind::ShulkerBox) {
            self.follow_lid(pos);
        }
        let Some(e) = self.get_mut(pos) else { return };
        // Any event on potent sulfur, whatever its bytes (the server sends 0/0 when an eruption
        // starts), restarts the eruption rhythm: first geyser and active sound on this tick.
        if e.kind == Kind::PotentSulfur {
            e.anim.eruption_start = Some(game_time);
            return;
        }
        if b0 != 1 {
            return;
        }
        match e.kind {
            Kind::Chest | Kind::TrappedChest | Kind::EnderChest => e.anim.target = b1 > 0,
            // Only the first opener opens it and the last one closes it: another count changes
            // nothing (a box already open when this client got its chunk stays closed here). Told
            // to open again while open (two openers, one leaves), it makes one more opening step.
            Kind::ShulkerBox if b1 <= 1 => (e.anim.target, e.anim.opening) = (b1 == 1, b1 == 1),
            Kind::Bell => {
                e.anim.ticks = 0;
                e.anim.shaking = true;
                e.anim.dir = b1;
            }
            Kind::DecoratedPot if b1 <= 1 => e.anim.wobble = Some((game_time, b1 == 0)),
            Kind::EndGateway => e.anim.cooldown = 40,
            // Mob spawned by the server: the client restarts from the minimum delay.
            Kind::Spawner => {
                if let Data::Spawner(_, _, delay, min) = &mut e.data {
                    *delay = *min;
                }
            }
            _ => {}
        }
    }

    /// Block event on a note block (client state at the position): note particle above the
    /// block, tint = note / 24, for tunable instruments only. The sound comes from the server:
    /// the client plays none itself.
    pub fn note_particle(&self, state: u32, pos: [i32; 3]) -> Option<Emit> {
        if Some(self.data.states.get(state as usize)?.block) != self.tables.note_block {
            return None;
        }
        let (mut tunable, mut note) = (false, 0);
        for (k, v) in self.data.state_properties(state) {
            match k {
                "instrument" => {
                    tunable = !matches!(
                        v,
                        "zombie" | "skeleton" | "creeper" | "dragon" | "wither_skeleton" | "piglin" | "custom_head"
                    )
                }
                "note" => note = v.parse::<i32>().unwrap_or(0),
                _ => {}
            }
        }
        let at = [f64::from(pos[0]) + 0.5, f64::from(pos[1]) + 1.2, f64::from(pos[2]) + 0.5];
        tunable.then_some((crate::particles::Kind::Note, at, [f64::from(note) / 24.0, 0.0, 0.0]))
    }

    fn stack(&self, n: &Nbt) -> Option<Box<ItemStack>> {
        let (id, count, components) = match n {
            Nbt::String(s) => (s.as_str(), 1, None),
            _ => (
                get(n, "id")?.as_str()?,
                get(n, "count").and_then(Nbt::as_i64).unwrap_or(1) as i32,
                get(n, "components"),
            ),
        };
        if matches!(id, "air" | "minecraft:air") {
            return None;
        }
        let names = crate::hotbars::Names::of(&self.data, &self.received, crate::item_ids::indexed_name_lookups());
        crate::hotbars::shown_stack(id, count, components, &names).map(Box::new)
    }

    /// NBT → kept data (§ 1.3), field by field, default values if absent.
    fn parse(&self, kind: Kind, n: &Nbt) -> Data {
        match kind {
            Kind::Sign | Kind::HangingSign => {
                let face = |k: &str| {
                    let mut f = SignFace::default();
                    let Some(t) = get(n, k) else { return f };
                    let lines = |k: &str| {
                        let mut out: [Option<Nbt>; 4] = Default::default();
                        if let Some(Nbt::List(l)) = get(t, k) {
                            for (i, m) in l.iter().take(4).enumerate() {
                                out[i] = Some(m.clone());
                            }
                        }
                        out
                    };
                    f.messages = lines("messages");
                    f.filtered = if get(t, "filtered_messages").is_some() {
                        lines("filtered_messages")
                    } else {
                        f.messages.clone()
                    };
                    f.color = get(t, "color").and_then(Nbt::as_str).and_then(dye_index).unwrap_or(15);
                    f.glowing = as_bool(get(t, "has_glowing_text"));
                    f
                };
                Data::Sign(Box::new([face("front_text"), face("back_text")]))
            }
            Kind::Banner => {
                let mut out = Vec::new();
                if let Some(Nbt::List(l)) = get(n, "patterns") {
                    for p in l {
                        let color = get(p, "color").and_then(Nbt::as_str).and_then(dye_index).unwrap_or(0);
                        let asset = match get(p, "pattern") {
                            Some(Nbt::String(s)) => Some(s.clone()),
                            Some(def) => get(def, "asset_id").and_then(Nbt::as_str).map(str::to_owned),
                            None => None,
                        };
                        if let Some(a) = asset {
                            let path = a.split_once(':').map_or(a.as_str(), |(_, p)| p);
                            out.push((format!("entity/banner/{path}"), color));
                        }
                    }
                }
                Data::Banner(out)
            }
            Kind::Skull => Data::Skull(get(n, "profile").map(|p| Box::new(skull_profile(p)))),
            Kind::DecoratedPot => {
                let mut faces = [None; 4];
                if let Some(s) = get(n, "sherds") {
                    match s {
                        Nbt::List(l) => {
                            for (i, it) in l.iter().take(4).enumerate() {
                                faces[i] = self.stack(it).map(|s| s.item);
                            }
                        }
                        _ => {
                            for (i, k) in ["back", "left", "right", "front"].into_iter().enumerate() {
                                faces[i] = get(s, k).and_then(|it| self.stack(it)).map(|s| s.item);
                            }
                        }
                    }
                }
                Data::Pot(faces)
            }
            Kind::Campfire | Kind::Shelf => {
                let size = if kind == Kind::Campfire { 4 } else { 3 };
                let mut slots = vec![None; size];
                if let Some(Nbt::List(l)) = get(n, "Items") {
                    for it in l {
                        let slot = get(it, "Slot").and_then(Nbt::as_i64).unwrap_or(-1);
                        if let Some(s) = usize::try_from(slot).ok().and_then(|i| slots.get_mut(i)) {
                            *s = self.stack(it);
                        }
                    }
                }
                Data::Items(slots, as_bool(get(n, "align_items_to_bottom")))
            }
            Kind::Brushable => Data::Brushable(
                get(n, "item").and_then(|i| self.stack(i)),
                get(n, "hit_direction").and_then(Nbt::as_i64).map(|d| d.clamp(0, 5) as u8),
            ),
            Kind::Spawner => {
                let id = get(n, "SpawnData")
                    .and_then(|d| get(d, "entity"))
                    .and_then(|e| get(e, "id"))
                    .and_then(Nbt::as_str)
                    .map(str::to_owned);
                let range = get(n, "RequiredPlayerRange").and_then(Nbt::as_i64).unwrap_or(16) as i32;
                let delay = get(n, "Delay").and_then(Nbt::as_i64).unwrap_or(20) as i32;
                let min = get(n, "MinSpawnDelay").and_then(Nbt::as_i64).unwrap_or(200) as i32;
                Data::Spawner(id, range, delay, min)
            }
            Kind::TrialSpawner => {
                let id = get(n, "spawn_data")
                    .and_then(|d| get(d, "entity"))
                    .and_then(|e| get(e, "id"))
                    .and_then(Nbt::as_str)
                    .map(str::to_owned);
                Data::Trial(id, get(n, "next_mob_spawns_at").and_then(Nbt::as_i64).unwrap_or(0))
            }
            Kind::Vault => {
                Data::Vault(get(n, "shared_data").and_then(|d| get(d, "display_item")).and_then(|i| self.stack(i)))
            }
            Kind::Conduit => Data::Conduit(get(n, "Target").and_then(uuid_of)),
            Kind::EndGateway => Data::Gateway(get(n, "Age").and_then(Nbt::as_i64).unwrap_or(0)),
            Kind::TestInstance => Data::TestInstance(Box::new(crate::tech_blocks::TestInstance::from_nbt(n))),
            Kind::Piston => {
                let state = get(n, "blockState").map_or(0, |b| self.state_of(b));
                Data::Piston {
                    state,
                    facing: get(n, "facing").and_then(Nbt::as_i64).unwrap_or(0).clamp(0, 5) as u8,
                    progress: match get(n, "progress") {
                        Some(Nbt::Float(f)) => *f,
                        _ => 0.0,
                    },
                    extending: as_bool(get(n, "extending")),
                    source: as_bool(get(n, "source")),
                }
            }
            _ => Data::None,
        }
    }

    /// Block state of a `{Name, Properties}` compound.
    fn state_of(&self, n: &Nbt) -> u32 {
        let Some(name) = get(n, "Name").and_then(Nbt::as_str) else { return 0 };
        let name = if name.contains(':') { name.to_owned() } else { format!("minecraft:{name}") };
        let Some(b) = self.data.blocks.iter().find(|b| b.name == name) else { return 0 };
        let props: Vec<(&str, &str)> = match get(n, "Properties") {
            Some(Nbt::Compound(f)) => f.iter().filter_map(|(k, v)| Some((k.as_str(), v.as_str()?))).collect(),
            _ => Vec::new(),
        };
        if props.is_empty() {
            return b.default_state;
        }
        (b.first_state..b.first_state + b.state_count)
            .find(|&s| {
                self.data
                    .state_properties(s)
                    .all(|(k, v)| props.iter().find(|(pk, _)| *pk == k).is_none_or(|(_, pv)| *pv == v))
            })
            .unwrap_or(b.default_state)
    }

    /// Client tick (§ 1.5); `out` receives the particles emitted by the blocks. Moving
    /// blocks are only counted: they advance in `tick_pistons`, after the local
    /// player's tick (the game ticks entities before block entities).
    pub fn tick(&mut self, w: &TickWorld<'_>, out: &mut Vec<Emit>) {
        if self.switches.ticker_list && !self.switches.ticker_order {
            self.refresh_ticking_columns();
        }
        let inputs = TickInputs {
            w,
            tables: &self.tables,
            data: &self.data,
            props_in_tick: self.switches.props_in_tick,
            conduit_water_table: self.switches.conduit_water_table,
        };
        let (sounds, geysers) = (&mut self.sounds, (&mut self.geysers, &mut self.launches));
        let mut asks = Asks { sounds, geysers: geysers.0, launches: geysers.1, out };
        if !self.switches.ticker_list {
            // Old path: every entity walked, moving blocks counted on the way.
            let mut moving = 0;
            for map in self.chunks.values_mut() {
                for (pos, e) in map.iter_mut() {
                    if e.kind == Kind::Piston {
                        moving += 1;
                    } else {
                        tick_entity(e, *pos, &inputs, &mut asks);
                    }
                }
            }
            self.moving = moving;
            return;
        }
        let chunks = &mut self.chunks;
        let lists = &mut self.lists;
        if self.switches.ticker_order {
            lists.tickers.retain(|&listed| {
                let Some(e) = listed_entity(chunks, listed) else { return false };
                tick_entity(e, listed.0, &inputs, &mut asks);
                true
            });
        } else {
            // Signs, banners, pots… have no tick: their columns are not walked at all.
            for key in &self.ticking_columns {
                let Some(map) = chunks.get_mut(key) else { continue };
                for (pos, e) in map.iter_mut().filter(|(_, e)| e.kind.ticks_on_client()) {
                    tick_entity(e, *pos, &inputs, &mut asks);
                }
            }
        }
        lists.movers.retain(|&listed| listed_entity(chunks, listed).is_some());
        lists.live = lists.tickers.len() + lists.movers.len();
        self.moving = lists.movers.len();
    }

    /// Gathers again the columns holding a ticking entity if an entity came or went since.
    fn refresh_ticking_columns(&mut self) {
        if self.ticking_columns_version == Some(self.version) {
            return;
        }
        let ticking = |map: &HashMap<[i32; 3], BlockEntity>| map.values().any(|e| e.kind.ticks_on_client());
        self.ticking_columns.clear();
        self.ticking_columns.extend(self.chunks.iter().filter(|(_, map)| ticking(map)).map(|(key, _)| *key));
        self.ticking_columns_version = Some(self.version);
    }

    /// Step of the moving blocks; `out` receives their pushes and their ends. Nothing to walk
    /// without a moving block.
    pub fn tick_pistons(&mut self, out: &mut Vec<PistonTick>) {
        if self.moving == 0 {
            return;
        }
        if !self.switches.ticker_list {
            for map in self.chunks.values_mut() {
                for (pos, e) in map.iter_mut().filter(|(_, e)| e.kind == Kind::Piston) {
                    piston_tick(e, *pos, out);
                }
            }
            return;
        }
        let chunks = &mut self.chunks;
        self.lists.movers.retain(|&listed| {
            let Some(e) = listed_entity(chunks, listed) else { return false };
            piston_tick(e, listed.0, out);
            true
        });
    }
}

/// What the tick of one entity reads, besides the entity.
struct TickInputs<'a, 'w> {
    w: &'a TickWorld<'w>,
    tables: &'a Tables,
    data: &'a VersionData,
    props_in_tick: bool,
    conduit_water_table: bool,
}

/// What the tick of one entity asks of the application.
struct Asks<'a> {
    sounds: &'a mut Vec<BeSound>,
    geysers: &'a mut Vec<GeyserSpout>,
    launches: &'a mut Vec<GeyserLaunch>,
    out: &'a mut Vec<Emit>,
}

/// Client tick of one block entity (moving pistons apart, see `tick_pistons`).
fn tick_entity(e: &mut BlockEntity, pos: [i32; 3], inputs: &TickInputs<'_, '_>, asks: &mut Asks<'_>) {
    let w = inputs.w;
    if e.anim.seed == 0 {
        // Per-block visual randomness: two neighbouring spawners or vaults never
        // draw their particles and sounds on the same tick.
        e.anim.seed = pos_seed(pos);
    }
    if e.kind == Kind::Spawner {
        spawner_tick(e, pos, w, asks.out);
        return;
    }
    tick_one(e, pos, inputs);
    if e.kind == Kind::PotentSulfur {
        // Without a block event yet, the game counts the eruption rhythm from when its copy
        // joined the client world; the first tick here stands for that moment.
        e.anim.eruption_start.get_or_insert(w.game_time);
        sulfur_geyser(e, pos, w, inputs.tables, asks);
    }
    if e.kind == Kind::Conduit {
        conduit_particles(e, pos, w, asks.out);
    }
    let reads_state = matches!(e.kind, Kind::Vault | Kind::TrialSpawner | Kind::Campfire)
        || (e.kind == Kind::PotentSulfur && w.game_time % 20 == 0);
    if !reads_state {
        return;
    }
    // The entity's properties follow every state change (`on_block_change`): reading them avoids
    // decoding the world state again on every tick.
    let props = if inputs.props_in_tick { e.props } else { props_reread_from_world(e.kind, pos, w, inputs.data) };
    match e.kind {
        Kind::Vault | Kind::TrialSpawner => {
            emit_particles(e, &props, pos, w, asks.out);
            ambient_sound(e, pos, asks.sounds);
        }
        Kind::Campfire => campfire_particles(e, &props, pos, asks.out),
        _ => sulfur_gas(&props, pos, w, inputs.tables, asks.out),
    }
}

/// Old path (`RUSTCRAFT_OPT_BLOCK_ENTITY_PROPS=0`): the facts the tick readers need, re-read from
/// the world state on every tick the way they were before (properties collected or scanned,
/// looked up by name).
fn props_reread_from_world(kind: Kind, pos: [i32; 3], w: &TickWorld<'_>, data: &VersionData) -> Props {
    let state = (w.state)(pos[0], pos[1], pos[2]);
    let mut p = Props { facing: 255, ..Default::default() };
    match kind {
        Kind::Vault | Kind::TrialSpawner => {
            let props: Vec<(&str, &str)> = data.state_properties(state).collect();
            let prop = |k: &str| props.iter().find(|p| p.0 == k).map(|p| p.1);
            p.ominous = prop("ominous") == Some("true");
            p.facing = prop("facing").map_or(255, dir_index);
            p.trial_state = prop("trial_spawner_state").map_or(TrialState::Inactive, TrialState::from_name);
        }
        Kind::Campfire => {
            let prop = |k: &str| data.state_properties(state).find(|p| p.0 == k).map(|p| p.1);
            p.lit = prop("lit") == Some("true");
            if p.lit {
                p.signal_fire = prop("signal_fire") == Some("true");
                p.facing = prop("facing").map_or(255, dir_index);
            }
        }
        _ => {
            let activity = data.state_properties(state).find(|(k, _)| *k == "potent_sulfur_state");
            p.sulfur = activity.map_or(SulfurActivity::Idle, |(_, v)| SulfurActivity::of(v));
        }
    }
    p
}

/// Client tick of a moving block: step of 0.5 (entities pushed before the step), then
/// 5 ticks of waiting once arrived before placing the block itself (the server, master of the
/// final block, has usually sent it before).
fn piston_tick(e: &mut BlockEntity, pos: [i32; 3], out: &mut Vec<PistonTick>) {
    let Data::Piston { state, facing, extending, source, .. } = e.data else { return };
    let a = &mut e.anim;
    a.open_o = a.open;
    if a.open_o >= 1.0 {
        if a.ticks < 5 {
            a.ticks += 1;
        } else {
            out.push(PistonTick::Finish(pos, state));
        }
    } else {
        let next = a.open + 0.5;
        let m = rc_physics::piston::Moving { moved: state, dir: facing, extending, source, progress: a.open };
        out.push(PistonTick::Push(pos, m, next));
        a.open = next.min(1.0);
    }
}

fn wrap_pi(mut a: f32) -> f32 {
    use std::f32::consts::PI;
    while a >= PI {
        a -= 2.0 * PI;
    }
    while a < -PI {
        a += 2.0 * PI;
    }
    a
}

fn next_int(seed: &mut u64, bound: u32) -> i32 {
    *seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
    ((*seed >> 33) % u64::from(bound)) as i32
}

fn tick_one(e: &mut BlockEntity, pos: [i32; 3], inputs: &TickInputs<'_, '_>) {
    let (w, t, data) = (inputs.w, inputs.tables, inputs.data);
    let a = &mut e.anim;
    let center = [f64::from(pos[0]) + 0.5, f64::from(pos[1]) + 0.5, f64::from(pos[2]) + 0.5];
    let nearest = |r: f64| {
        w.players
            .iter()
            .map(|p| (p, (0..3).map(|i| (p[i] - center[i]).powi(2)).sum::<f64>()))
            .filter(|(_, d)| *d <= r * r)
            .min_by(|x, y| x.1.total_cmp(&y.1))
            .map(|(p, _)| *p)
    };
    match e.kind {
        Kind::Chest | Kind::TrappedChest | Kind::EnderChest => {
            a.open_o = a.open;
            if !a.target && a.open > 0.0 {
                a.open = (a.open - 0.1).max(0.0);
            } else if a.target && a.open < 1.0 {
                a.open = (a.open + 0.1).min(1.0);
            }
        }
        Kind::ShulkerBox => {
            a.open_o = a.open;
            if a.target {
                a.open = (a.open + 0.1).min(1.0);
            } else {
                a.open = (a.open - 0.1).max(0.0);
            }
        }
        Kind::Bell => {
            if a.shaking {
                a.ticks += 1;
                if a.ticks >= 50 {
                    a.shaking = false;
                    a.ticks = 0;
                }
            }
        }
        Kind::Skull => {
            if e.props.powered {
                a.ticks += 1;
            }
        }
        Kind::EndGateway => {
            a.age += 1;
            if a.cooldown > 0 {
                a.cooldown -= 1;
            }
        }
        Kind::EnchantingTable => {
            let b = &mut a.book;
            a.open_o = a.open;
            b[1] = b[0];
            if let Some(p) = nearest(3.0) {
                let (xd, zd) = (p[0] - center[0], p[2] - center[2]);
                b[2] = zd.atan2(xd) as f32;
                a.open += 0.1;
                if a.open < 0.5 || next_int(&mut a.seed, 40) == 0 {
                    let old = b[5];
                    loop {
                        b[5] += (next_int(&mut a.seed, 4) - next_int(&mut a.seed, 4)) as f32;
                        if b[5] != old {
                            break;
                        }
                    }
                }
            } else {
                b[2] += 0.02;
                a.open -= 0.1;
            }
            b[0] = wrap_pi(b[0]);
            b[2] = wrap_pi(b[2]);
            let dir = wrap_pi(b[2] - b[0]);
            b[0] += dir * 0.4;
            a.open = a.open.clamp(0.0, 1.0);
            a.ticks += 1;
            b[4] = b[3];
            let diff = ((b[5] - b[3]) * 0.4).clamp(-0.2, 0.2);
            b[6] += (diff - b[6]) * 0.9;
            b[3] += b[6];
        }
        // Spin only while waiting for players (200) or active (1000); frozen otherwise.
        Kind::TrialSpawner if e.props.trial_spin > 0.0 => {
            let next = match e.data {
                Data::Trial(_, n) => n,
                _ => 0,
            };
            a.spin_o = a.spin;
            a.spin = (a.spin + e.props.trial_spin / ((next - w.game_time).max(0) as f64 + 200.0)) % 360.0;
        }
        Kind::Vault => {
            a.spin_o = a.spin;
            a.spin = (a.spin + 10.0) % 360.0;
            if a.spin > 180.0 {
                a.spin -= 360.0;
                a.spin_o -= 360.0;
            }
        }
        Kind::Conduit => {
            a.ticks += 1;
            if w.game_time % 40 == 0 {
                conduit_shape(pos, w, t, data, inputs.conduit_water_table, &mut a.conduit_frame);
                a.active = a.conduit_frame.len() >= 16;
                a.hunting = a.conduit_frame.len() >= 42;
            }
            if a.active {
                a.spin += 1.0;
            }
        }
        Kind::Beacon => beacon_tick(a, pos, w, t, data),
        _ => {}
    }
}

/// Non-zero seed derived from the position (splitmix-style mixing).
fn pos_seed(p: [i32; 3]) -> u64 {
    let mut z = (p[0] as u32 as u64) ^ ((p[1] as u32 as u64) << 21) ^ ((p[2] as u32 as u64) << 42);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    (z ^ (z >> 31)) | 1
}

fn next_f(seed: &mut u64) -> f64 {
    f64::from(next_int(seed, 1 << 24)) / f64::from(1 << 24)
}

/// Client tick of a mob spawner: with no player (non-spectator) strictly closer than the range,
/// the spin freezes; with a player and a display mob, smoke and flame at the same point of the
/// block, delay decremented, spin 1000 / (delay + 200); near but with no mob, nothing moves. On the
/// client the spawner minecart has neither spawner data nor a display mob: as in the game, it emits
/// no smoke or flame (nothing to do for it).
fn spawner_tick(e: &mut BlockEntity, pos: [i32; 3], w: &TickWorld<'_>, out: &mut Vec<Emit>) {
    use crate::particles::Kind as P;
    let Data::Spawner(id, range, delay, _) = &mut e.data else { return };
    let a = &mut e.anim;
    let c = [f64::from(pos[0]) + 0.5, f64::from(pos[1]) + 0.5, f64::from(pos[2]) + 0.5];
    let r2 = f64::from(*range) * f64::from(*range);
    let near = *range < 0 || w.players.iter().any(|p| (0..3).map(|i| (p[i] - c[i]).powi(2)).sum::<f64>() < r2);
    if !near {
        a.spin_o = a.spin;
    } else if id.is_some() {
        let p = [f64::from(pos[0]), f64::from(pos[1]), f64::from(pos[2])];
        let at = [p[0] + next_f(&mut a.seed), p[1] + next_f(&mut a.seed), p[2] + next_f(&mut a.seed)];
        out.push((P::Smoke, at, [0.0; 3]));
        out.push((P::Flame, at, [0.0; 3]));
        if *delay > 0 {
            *delay -= 1;
        }
        a.spin_o = a.spin;
        a.spin = (a.spin + 1000.0 / (f64::from(*delay) + 200.0)) % 360.0;
    }
}

/// Local ambient sound: 2% per tick, volume 0.75-1, pitch 0.5-1.5, at the block centre.
/// Vault: only with a displayed item; trial spawner: only while waiting for players or active,
/// ominous variant according to the block state.
fn ambient_sound(e: &mut BlockEntity, pos: [i32; 3], sounds: &mut Vec<BeSound>) {
    let name = match e.kind {
        Kind::Vault if matches!(e.data, Data::Vault(Some(_))) => "minecraft:block.vault.ambient",
        Kind::TrialSpawner if e.props.trial_spin > 0.0 => {
            if e.props.ominous {
                "minecraft:block.trial_spawner.ambient_ominous"
            } else {
                "minecraft:block.trial_spawner.ambient"
            }
        }
        _ => return,
    };
    let seed = &mut e.anim.seed;
    if next_f(seed) as f32 <= 0.02 {
        let volume = next_f(seed) as f32 * 0.25 + 0.75;
        let pitch = next_f(seed) as f32 + 0.5;
        let c = [f64::from(pos[0]) + 0.5, f64::from(pos[1]) + 0.5, f64::from(pos[2]) + 0.5];
        sounds.push((name, c, volume, pitch));
    }
}

/// Particles emitted by the client tick of the vault and the trial spawner (block state
/// `props`: `ominous`, `facing`, `trial_spawner_state`).
fn emit_particles(e: &mut BlockEntity, props: &Props, pos: [i32; 3], w: &TickWorld<'_>, out: &mut Vec<Emit>) {
    use crate::particles::Kind as P;
    let ominous = props.ominous;
    let p = [f64::from(pos[0]), f64::from(pos[1]), f64::from(pos[2])];
    let seed = &mut e.anim.seed;
    let none = [0.0; 3];
    match e.kind {
        Kind::Vault => {
            if w.game_time % 20 == 0 && !e.anim.vault_players.is_empty() {
                // Facing: 2 north, 3 south, 4 west, 5 east (`dir_index`).
                let (dx, dz) = match props.facing {
                    2 => (0.0, -0.5),
                    3 => (0.0, 0.5),
                    4 => (-0.5, 0.0),
                    5 => (0.5, 0.0),
                    _ => (0.0, 0.0),
                };
                let keyhole = [p[0] + 0.5 + dx, p[1] + 1.75, p[2] + 0.5 + dz];
                for id in &e.anim.vault_players {
                    let Some((_, pp)) = w.named.iter().find(|(u, _)| u == id) else { continue };
                    let b = [pp[0].floor() - p[0], pp[1].floor() - p[1], pp[2].floor() - p[2]];
                    if b.iter().map(|v| v * v).sum::<f64>() > e.anim.vault_range * e.anim.vault_range {
                        continue;
                    }
                    let to = [pp[0] - keyhole[0], pp[1] + 0.9 - keyhole[1], pp[2] - keyhole[2]];
                    for _ in 0..2 + next_int(seed, 4) {
                        let v = to.map(|c| c + (next_f(seed) - 0.5));
                        out.push((P::VaultConnection, keyhole, v));
                    }
                }
            }
            if next_f(seed) <= 0.5 {
                let at = [
                    p[0] + 0.1 + next_f(seed) * 0.8,
                    p[1] + 0.25 + next_f(seed) * 0.5,
                    p[2] + 0.1 + next_f(seed) * 0.8,
                ];
                out.push((P::Smoke, at, none));
                if matches!(e.data, Data::Vault(Some(_))) {
                    out.push((if ominous { P::SoulFireFlame } else { P::SmallFlame }, at, none));
                }
            }
        }
        Kind::TrialSpawner => {
            let c = [p[0] + 0.5, p[1] + 0.5, p[2] + 0.5];
            let around = |s: &mut u64, k: f64| c.map(|v| v + (next_f(s) - 0.5) * k);
            match props.trial_state {
                TrialState::WaitingForPlayers | TrialState::WaitingForRewardEjection | TrialState::EjectingReward => {
                    if next_int(seed, 2) == 0 {
                        out.push((if ominous { P::SoulFireFlame } else { P::SmallFlame }, around(seed, 0.9), none));
                    }
                }
                TrialState::Active => {
                    let at = around(seed, 1.0);
                    out.push((P::Smoke, at, none));
                    out.push((if ominous { P::SoulFireFlame } else { P::Flame }, at, none));
                }
                TrialState::Cooldown => {
                    let at = around(seed, 0.9);
                    if next_int(seed, 3) == 0 {
                        out.push((P::Smoke, at, none));
                    }
                    if w.game_time % 20 == 0 {
                        let top = [c[0], c[1] + 0.5, c[2]];
                        for _ in 0..20 + next_int(seed, 4) {
                            out.push((P::Smoke, top, none));
                        }
                    }
                }
                _ => {}
            }
        }
        _ => {}
    }
}

/// Connected players and range of a vault (`shared_data`).
fn vault_shared(n: &Nbt) -> (Vec<u128>, f64) {
    let shared = get(n, "shared_data");
    let players = shared
        .and_then(|d| get(d, "connected_players"))
        .and_then(|l| match l {
            Nbt::List(items) => Some(
                items
                    .iter()
                    .filter_map(|i| match i {
                        Nbt::IntArray(a) if a.len() == 4 => {
                            Some(a.iter().fold(0u128, |acc, &x| (acc << 32) | u128::from(x as u32)))
                        }
                        _ => None,
                    })
                    .collect(),
            ),
            _ => None,
        })
        .unwrap_or_default();
    let range = match shared.and_then(|d| get(d, "connected_particles_range")) {
        Some(Nbt::Double(v)) => *v,
        _ => 4.5,
    };
    (players, range)
}

/// Particles of a conduit, every tick: each frame block found by the last check, 16 or not, sends
/// one towards the top of the conduit one tick in 50; its known target draws one at its eyes.
fn conduit_particles(e: &mut BlockEntity, pos: [i32; 3], w: &TickWorld<'_>, out: &mut Vec<Emit>) {
    use crate::particles::Kind as P;
    let target = if let Data::Conduit(target) = e.data { target } else { None };
    let Anim { conduit_frame, seed, ticks, .. } = &mut e.anim;
    let wave = f64::from(((*ticks + 35) as f32 * 0.1).sin() / 2.0 + 0.5);
    let end = [f64::from(pos[0]) + 0.5, f64::from(pos[1]) + 1.5 + (wave * wave + wave) * 0.3, f64::from(pos[2]) + 0.5];
    for block in conduit_frame.iter() {
        if next_int(seed, 50) == 0 {
            let d = block.map(f64::from);
            let vel = [next_f(seed) - 0.5 + d[0], next_f(seed) - 2.0 + d[1], next_f(seed) - 0.5 + d[2]];
            out.push((P::Nautilus, end, vel));
        }
    }
    if let Some(b) = target.and_then(w.living) {
        let spread = 3.0 + b.width;
        let vel = [(next_f(seed) - 0.5) * spread, next_f(seed) * b.height - 1.0, (next_f(seed) - 0.5) * spread];
        out.push((P::Nautilus, [b.pos[0], b.pos[1] + b.eye, b.pos[2]], vel));
    }
}

/// Conduit frame (§ 4.12): 27 water cells then effect blocks at the distance-2 crosses, gathered in
/// `frame` (offsets; none without all the water).
fn conduit_shape(
    pos: [i32; 3],
    w: &TickWorld<'_>,
    t: &Tables,
    data: &VersionData,
    water_table: bool,
    frame: &mut Vec<[i8; 3]>,
) {
    frame.clear();
    let water = |s: u32| {
        let fluid = data.states.get(s as usize).map(|i| usize::from(i.fluid));
        if water_table {
            fluid.and_then(|f| t.water_fluid.get(f)).copied().unwrap_or(false)
        } else {
            fluid.and_then(|f| data.fluids.get(f)).is_some_and(|f| f.contains("water"))
        }
    };
    for ox in -1..=1 {
        for oy in -1..=1 {
            for oz in -1..=1 {
                if !water((w.state)(pos[0] + ox, pos[1] + oy, pos[2] + oz)) {
                    return;
                }
            }
        }
    }
    for ox in -2i32..=2 {
        for oy in -2i32..=2 {
            for oz in -2i32..=2 {
                let (ax, ay, az) = (ox.abs(), oy.abs(), oz.abs());
                if (ax > 1 || ay > 1 || az > 1)
                    && ((ox == 0 && (ay == 2 || az == 2))
                        || (oy == 0 && (ax == 2 || az == 2))
                        || (oz == 0 && (ax == 2 || ay == 2)))
                {
                    let s = (w.state)(pos[0] + ox, pos[1] + oy, pos[2] + oz);
                    let b = data.states.get(s as usize).map_or(0, |i| usize::from(i.block));
                    if t.conduit_frame.get(b).copied().unwrap_or(false) {
                        frame.push([ox as i8, oy as i8, oz as i8]);
                    }
                }
            }
        }
    }
}

/// Beacon beam (§ 4.9): sweep of 10 blocks per tick, levels every 80 ticks.
fn beacon_tick(a: &mut Anim, pos: [i32; 3], w: &TickWorld<'_>, t: &Tables, data: &VersionData) {
    let surface = (w.surface)(pos[0], pos[2]);
    let mut y = if a.last_y < pos[1] {
        a.checking.clear();
        a.last_y = pos[1] - 1;
        pos[1]
    } else {
        a.last_y + 1
    };
    let mut i = 0;
    while i < 10 && y <= surface {
        let s = (w.state)(pos[0], y, pos[2]);
        let info = data.states.get(s as usize);
        let block = info.map_or(0, |i| i.block);
        match t.beam_color.get(usize::from(block)).copied().flatten() {
            Some(d) => {
                let c = dye_rgb(d);
                if a.checking.len() <= 1 {
                    a.checking.push((c, 1));
                } else if let Some(last) = a.checking.last_mut() {
                    if last.0 == c {
                        last.1 += 1;
                    } else {
                        let avg = [0, 1, 2].map(|k| ((u16::from(last.0[k]) + u16::from(c[k])) / 2) as u8);
                        a.checking.push((avg, 1));
                    }
                }
            }
            None => {
                let opaque = info.is_some_and(|i| i.light_dampening >= 15) && block != t.bedrock;
                match a.checking.last_mut() {
                    Some(last) if !opaque => last.1 += 1,
                    _ => {
                        a.checking.clear();
                        a.last_y = surface;
                        break;
                    }
                }
            }
        }
        y += 1;
        a.last_y += 1;
        i += 1;
    }
    if w.game_time % 80 == 0 && !a.beam.is_empty() {
        a.levels = beacon_levels(pos, w, t, data);
    }
    if a.last_y >= surface {
        a.last_y = w.min_y - 1;
        // Swapped, not taken: the next sweep fills the room of the beam it replaces.
        std::mem::swap(&mut a.beam, &mut a.checking);
        a.checking.clear();
    }
}

fn beacon_levels(pos: [i32; 3], w: &TickWorld<'_>, t: &Tables, data: &VersionData) -> i32 {
    let mut levels = 0;
    for step in 1..=4 {
        let y = pos[1] - step;
        if y < w.min_y {
            break;
        }
        let ok = (pos[0] - step..=pos[0] + step).all(|x| {
            (pos[2] - step..=pos[2] + step).all(|z| {
                let s = (w.state)(x, y, z);
                let b = data.states.get(s as usize).map_or(0, |i| usize::from(i.block));
                t.beacon_base.get(b).copied().unwrap_or(false)
            })
        });
        if !ok {
            break;
        }
        levels = step;
    }
    levels
}

/// Diffusion colour of a dye (`items.md` § 1.4).
pub fn dye_rgb(d: u8) -> [u8; 3] {
    const C: [u32; 16] = [
        0xF9FFFE, 0xF9801D, 0xC74EBD, 0x3AB3DA, 0xFED83D, 0x80C71F, 0xF38BAA, 0x474F52, 0x9D9D97, 0x169C9C, 0x8932B8,
        0x3C44AA, 0x835432, 0x5E7C16, 0xB02E26, 0x1D1D21,
    ];
    let c = C[usize::from(d & 15)];
    [(c >> 16) as u8, (c >> 8) as u8, c as u8]
}

/// Client tick of wet or dormant potent sulfur (every 20 game ticks): cloud of
/// noxious gas at the centre of the water outlet above, if there is one.
fn sulfur_gas(props: &Props, pos: [i32; 3], w: &TickWorld<'_>, t: &Tables, out: &mut Vec<Emit>) {
    if props.sulfur != SulfurActivity::Gas || w.game_time % 20 != 0 {
        return;
    }
    if let Some(s) = t.gas.source(w.state, pos) {
        out.push((crate::particles::Kind::NoxiousGasCloud, s.map(|v| f64::from(v) + 0.5), [0.0; 3]));
    }
}

/// Geyser eruption asked by an erupting potent sulfur: base of the outlet (centre in x and z,
/// bottom in y) and the water blocks between it and the sulfur.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GeyserSpout {
    pub at: [f64; 3],
    pub water_blocks: u32,
}

/// Client tick of erupting potent sulfur (every tick), counted from `eruption_start` (last block
/// event on it, else its copy's first tick): a geyser eruption at the water outlet every 20 ticks,
/// its active sound every 40, and on every tick the column that lifts what stands in it; no
/// outlet, nothing.
fn sulfur_geyser(e: &BlockEntity, pos: [i32; 3], w: &TickWorld<'_>, t: &Tables, asks: &mut Asks<'_>) {
    let Some(sound) = e.props.sulfur.eruption_sound() else { return };
    let Some(outlet) = t.gas.source(w.state, pos) else { return };
    let water = outlet[1] - pos[1] - 1;
    let since = w.game_time - e.anim.eruption_start.unwrap_or(w.game_time);
    if since % 20 == 0 {
        let at = [f64::from(outlet[0]) + 0.5, f64::from(outlet[1]), f64::from(outlet[2]) + 0.5];
        asks.geysers.push(GeyserSpout { at, water_blocks: water.max(0) as u32 });
    }
    if since % 40 == 0 {
        asks.sounds.push((sound, outlet.map(|v| f64::from(v) + 0.5), 1.0, 1.0));
    }
    asks.launches.push(GeyserLaunch::new(pos, water, t.gas.free_height(w.state, pos, 6 * water)));
}

/// Client tick of a lit campfire: 11% chance per tick of 2 or 3 smoke columns
/// (signal smoke on a hay bale), and 4 smokes above each cooking food item
/// (20% per cell and per tick), at 0.3125 from the centre towards its corner.
fn campfire_particles(e: &mut BlockEntity, props: &Props, pos: [i32; 3], out: &mut Vec<Emit>) {
    use crate::particles::Kind as P;
    if !props.lit {
        return;
    }
    let seed = &mut e.anim.seed;
    let p = [f64::from(pos[0]), f64::from(pos[1]), f64::from(pos[2])];
    if next_f(seed) < 0.11 {
        let smoke = if props.signal_fire { P::CampfireSignalSmoke } else { P::CampfireCosySmoke };
        for _ in 0..next_int(seed, 2) + 2 {
            let side = |s: &mut u64| next_f(s) / 3.0 * if next_int(s, 2) == 0 { 1.0 } else { -1.0 };
            let x = p[0] + 0.5 + side(seed);
            let y = p[1] + next_f(seed) + next_f(seed);
            let z = p[2] + 0.5 + side(seed);
            out.push((smoke, [x, y, z], [0.0, 0.07, 0.0]));
        }
    }
    // 2D rotation: south 0, west 1, north 2, east 3; step (x, z) and clockwise.
    const STEP: [[f64; 2]; 4] = [[0.0, 1.0], [-1.0, 0.0], [0.0, -1.0], [1.0, 0.0]];
    // `dir_index` facing: 4 west, 2 north, 5 east, anything else south.
    let rot = match props.facing {
        4 => 1,
        2 => 2,
        5 => 3,
        _ => 0,
    };
    let Data::Items(slots, _) = &e.data else { return };
    for (slot, item) in slots.iter().enumerate() {
        if item.is_none() || next_f(seed) >= 0.2 {
            continue;
        }
        let d = (slot + rot) % 4;
        let (dir, cw) = (STEP[d], STEP[(d + 1) % 4]);
        let k = f64::from(0.3125f32);
        let x = p[0] + 0.5 - dir[0] * k + cw[0] * k;
        let z = p[2] + 0.5 - dir[1] * k + cw[1] * k;
        for _ in 0..4 {
            out.push((P::Smoke, [x, p[1] + 0.5, z], [0.0, 5.0e-4, 0.0]));
        }
    }
}

/// A plain item shown on a block.
#[cfg(test)]
fn shown_item() -> Box<ItemStack> {
    Box::new(ItemStack { item: 1, count: 1, added: Vec::new(), removed: Vec::new() })
}

#[cfg(test)]
mod switch_equivalence_tests;

#[cfg(test)]
mod geyser_conduit_tests;

#[cfg(test)]
mod tests {
    use super::*;

    /// Column sent again over the one still held (respawn in the same world): the same list, neither
    /// doubled nor left with a block entity that is no longer sent.
    #[test]
    fn a_column_loaded_again_has_the_list_it_is_sent() {
        let d = std::sync::Arc::new(rc_data::load_cached(rc_data::game::VERSION).expect("game data in cache"));
        let chest = d.blocks.iter().find(|b| b.name == "minecraft:chest").expect("chest").default_state;
        let sent = |x: u8| rc_packets::chunk::BlockEntity { x, z: 3, y: 64, kind: 0, data: None };
        let mut bes = BlockEntities::new(d);
        let held = |bes: &BlockEntities| {
            let mut all: Vec<_> = bes.chunks.values().flat_map(|c| c.keys().copied()).collect();
            all.sort_unstable();
            all
        };
        bes.load_chunk(1, 0, &[sent(2), sent(5)], |_, _, _| chest);
        assert_eq!(held(&bes), [[18, 64, 3], [21, 64, 3]]);
        bes.load_chunk(1, 0, &[sent(2), sent(5)], |_, _, _| chest);
        assert_eq!(held(&bes), [[18, 64, 3], [21, 64, 3]]);
        bes.load_chunk(1, 0, &[sent(5)], |_, _, _| chest);
        assert_eq!(held(&bes), [[21, 64, 3]]);
    }

    /// Wet potent sulfur (26.3 data): gas cloud at the centre of the first cell out
    /// of the water, every 20 ticks; dry: nothing.
    #[test]
    fn potent_sulfur_emits_gas_cloud() {
        let d = std::sync::Arc::new(rc_data::load_cached(rc_data::game::VERSION).expect("game data in cache"));
        assert_eq!(carrier("potent_sulfur").map(|c| c.kind), Some(Kind::PotentSulfur));
        let block = |n: &str| d.blocks.iter().find(|b| b.name == n).expect(n).clone();
        let sulfur = block("minecraft:potent_sulfur");
        let water = block("minecraft:water").default_state;
        let with = |v: &str| {
            (sulfur.first_state..sulfur.first_state + sulfur.state_count)
                .find(|&s| d.state_properties(s).any(|p| p == ("potent_sulfur_state", v)))
                .expect(v)
        };
        let mut bes = BlockEntities::new(d.clone());
        let run = |bes: &mut BlockEntities, s: u32, game_time: i64| {
            let state = move |x: i32, y: i32, z: i32| match (x, y, z) {
                (5, 0, 5) => s,
                (5, 1..=2, 5) => water,
                _ => 0,
            };
            let e = bes.create(s, carrier("potent_sulfur").unwrap());
            bes.clear();
            bes.place([5, 0, 5], e);
            let w = TickWorld {
                state: &state,
                surface: &|_, _| 0,
                players: &[],
                named: &[],
                living: &|_| None,
                game_time,
                min_y: -64,
            };
            let mut out = Vec::new();
            bes.tick(&w, &mut out);
            out
        };
        let out = run(&mut bes, with("wet"), 40);
        assert_eq!(out, [(crate::particles::Kind::NoxiousGasCloud, [5.5, 3.5, 5.5], [0.0; 3])]);
        assert!(run(&mut bes, with("dormant"), 20).len() == 1);
        assert!(run(&mut bes, with("wet"), 41).is_empty());
        assert!(run(&mut bes, with("dry"), 40).is_empty());
    }

    /// Beacon under a red stained glass, sky above: every completed sweep publishes the same beam
    /// (white from the beacon, then red over two blocks), and the sweep buffer keeps its room
    /// across sweeps instead of starting empty each time.
    #[test]
    fn beacon_sweeps_keep_their_buffer_room() {
        let Some(d) = rc_testdata::version_data() else { return };
        let d = std::sync::Arc::new(d);
        let first = |n: &str| d.blocks.iter().find(|b| b.name == n).expect(n).default_state;
        let (beacon, glass) = (first("minecraft:beacon"), first("minecraft:red_stained_glass"));
        let mut bes = BlockEntities::new(d.clone());
        bes.place([5, 0, 5], bes.create(beacon, carrier("beacon").unwrap()));
        let state = move |x: i32, y: i32, z: i32| match (x, y, z) {
            (5, 0, 5) => beacon,
            (5, 1, 5) => glass,
            _ => 0,
        };
        let mut beams = Vec::new();
        for game_time in 1..=3 {
            let w = TickWorld {
                state: &state,
                surface: &|_, _| 2,
                players: &[],
                named: &[],
                living: &|_| None,
                game_time,
                min_y: -64,
            };
            bes.tick(&w, &mut Vec::new());
            let a = &bes.get([5, 0, 5]).expect("beacon").anim;
            assert!(a.checking.is_empty(), "tick {game_time}: sweep left half done");
            if game_time > 1 {
                assert!(a.checking.capacity() >= 2, "tick {game_time}: sweep room lost");
            }
            beams.push(a.beam.clone());
        }
        let white = dye_rgb(0);
        let red = dye_rgb(14);
        assert_eq!(beams, vec![vec![(white, 1), (red, 2)]; 3]);
    }

    /// Erupting potent sulfur under two water blocks (26.3 data): every tick, counted from the
    /// copy's first tick or from the last block event on it, a geyser eruption at the outlet every
    /// 20 ticks (water blocks 2) and its active sound every 40 (continuous eruption: its own
    /// sound); wet sulfur, no eruption.
    #[test]
    fn erupting_potent_sulfur_spouts_a_geyser() {
        let d = std::sync::Arc::new(rc_data::load_cached(rc_data::game::VERSION).expect("game data in cache"));
        let block = |n: &str| d.blocks.iter().find(|b| b.name == n).expect(n).clone();
        let sulfur = block("minecraft:potent_sulfur");
        let water = block("minecraft:water").default_state;
        let with = |v: &str| {
            (sulfur.first_state..sulfur.first_state + sulfur.state_count)
                .find(|&s| d.state_properties(s).any(|p| p == ("potent_sulfur_state", v)))
                .expect(v)
        };
        let mut bes = BlockEntities::new(d.clone());
        // Ticks the same copy from `first` to `last`, the server's block event 0/0 received at the
        // start of tick `event_at`: (eruptions, sounds) of each tick.
        let mut run = |s: u32, first: i64, last: i64, event_at: Option<i64>| {
            let state = move |x: i32, y: i32, z: i32| match (x, y, z) {
                (5, 0, 5) => s,
                (5, 1..=2, 5) => water,
                _ => 0,
            };
            let e = bes.create(s, carrier("potent_sulfur").unwrap());
            bes.clear();
            bes.place([5, 0, 5], e);
            let mut ticks = Vec::new();
            for game_time in first..=last {
                if event_at == Some(game_time) {
                    bes.on_event([5, 0, 5], 0, 0, game_time);
                }
                let surface = |_, _| 0;
                let w = TickWorld {
                    state: &state,
                    surface: &surface,
                    players: &[],
                    named: &[],
                    living: &|_| None,
                    game_time,
                    min_y: -64,
                };
                bes.tick(&w, &mut Vec::new());
                ticks.push((std::mem::take(&mut bes.geysers), std::mem::take(&mut bes.sounds)));
            }
            ticks
        };
        let outlet = GeyserSpout { at: [5.5, 3.0, 5.5], water_blocks: 2 };
        let active = "minecraft:block.potent_sulfur.geyser_eruption_active";
        // Geyser every 20 ticks and sound every 40, counted from tick `start` of the run.
        let check_rhythm = |ticks: &[(Vec<GeyserSpout>, Vec<BeSound>)], start: usize| {
            for (n, (eruptions, sounds)) in ticks.iter().enumerate().skip(start) {
                let since = n - start;
                let expected_eruptions = if since.is_multiple_of(20) { vec![outlet] } else { vec![] };
                assert_eq!(*eruptions, expected_eruptions, "tick {n}");
                let expected_sounds = if since.is_multiple_of(40) { vec![(active, [5.5, 3.5, 5.5], 1.0, 1.0)] } else { vec![] };
                assert_eq!(*sounds, expected_sounds, "tick {n}");
            }
        };
        check_rhythm(&run(with("erupting"), 7, 7 + 80, None), 0);
        // A copy ticked since 7 receives the eruption's block event at 20: the rhythm restarts
        // there (geyser and sound at once), not 13 ticks into its old cycle.
        check_rhythm(&run(with("erupting"), 7, 7 + 100, Some(20)), 13);
        let continuous = run(with("continuous"), 3, 3, None);
        assert_eq!(continuous[0].1[0].0, "minecraft:block.potent_sulfur.geyser_continuous_eruption_active");
        assert!(run(with("wet"), 0, 40, None).iter().all(|(eruptions, _)| eruptions.is_empty()));
    }

    /// A placed player head whose profile imposes a skin texture (its patch) shows that texture,
    /// under the identity the same head has as an item (`asset:<id>`, `item_special::head_data`),
    /// whatever skin the profile has; without a patch, its `textures` property as before.
    #[test]
    fn placed_head_takes_the_texture_its_profile_imposes() {
        let compound =
            |fields: Vec<(&str, Nbt)>| Nbt::Compound(fields.into_iter().map(|(k, v)| (k.to_owned(), v)).collect());
        let textures = || {
            let name = ("name", Nbt::String("textures".into()));
            let value = ("value", Nbt::String("e30=".into()));
            Nbt::List(vec![compound(vec![name, value])])
        };
        let patched = skull_profile(&compound(vec![
            ("id", Nbt::IntArray(vec![0, 0, 0, 7])),
            ("properties", textures()),
            ("texture", Nbt::String("entity/player/wide/alex".into())),
        ]));
        let spec = "asset:minecraft:entity/player/wide/alex".to_owned();
        let item_key = rc_text::head_hash(&spec);
        assert_eq!(patched.skin_request(), Some((item_key, spec)));
        assert_eq!(head_key(&patched), Some(item_key));
        let plain = skull_profile(&compound(vec![("id", Nbt::IntArray(vec![0, 0, 0, 7])), ("properties", textures())]));
        let plain_key = rc_text::head_hash("e30=");
        assert_eq!(plain.skin_request(), Some((plain_key, "e30=".to_owned())));
        assert_eq!(head_key(&plain), Some(plain_key));
        let name_only = skull_profile(&Nbt::String("Steve".into()));
        assert_eq!((name_only.skin_request(), head_key(&name_only)), (None, None));
        assert_eq!(name_only.id(), rc_client::offline_uuid("Steve"));
    }

    #[test]
    fn carriers_by_name() {
        assert_eq!(carrier("oak_wall_sign").map(|c| (c.kind, c.wall)), Some((Kind::Sign, true)));
        assert_eq!(carrier("oak_wall_hanging_sign").map(|c| (c.kind, c.wall)), Some((Kind::HangingSign, true)));
        assert_eq!(carrier("red_wall_banner").map(|c| (c.kind, c.sub, c.wall)), Some((Kind::Banner, 14, true)));
        assert_eq!(carrier("light_gray_banner").map(|c| (c.kind, c.sub)), Some((Kind::Banner, 8)));
        assert_eq!(carrier("piglin_wall_head").map(|c| (c.kind, c.sub, c.wall)), Some((Kind::Skull, 5, true)));
        assert_eq!(carrier("waxed_weathered_copper_chest").map(|c| (c.kind, c.sub)), Some((Kind::Chest, 3)));
        assert_eq!(carrier("lime_shulker_box").map(|c| c.sub), Some(5));
        assert_eq!(carrier("stone"), None);
        assert_eq!(carrier("oak_shelf").map(|c| c.kind), Some(Kind::Shelf));
    }

    /// State `name` with the properties `props` (the others arbitrary).
    fn state(d: &VersionData, name: &str, props: &[(&str, &str)]) -> u32 {
        let b = d.blocks.iter().find(|b| b.name == name).unwrap_or_else(|| panic!("block {name}"));
        (b.first_state..b.first_state + b.state_count)
            .find(|&s| props.iter().all(|p| d.state_properties(s).any(|q| q == *p)))
            .unwrap_or_else(|| panic!("state {name} {props:?}"))
    }

    /// G5-F14: extend event of a piston facing east in front of stone, replayed by the
    /// client: the stone and the head become moving blocks at progress 0, which
    /// arrive in 2 ticks, then wait 5 ticks before placing their block.
    #[test]
    fn piston_event_replays_and_ticks() {
        let data = std::sync::Arc::new(rc_testdata::version_data().expect("version data missing (extraction)"));
        let replay = rc_sim::PistonReplay::new(data.clone());
        let mut bes = BlockEntities::new(data.clone());
        let air = state(&data, "minecraft:air", &[]);
        let stone = state(&data, "minecraft:stone", &[]);
        let piston = state(&data, "minecraft:piston", &[("facing", "east"), ("extended", "false")]);
        let mut world: HashMap<[i32; 3], u32> = HashMap::new();
        world.insert([0, 64, 0], piston);
        world.insert([1, 64, 0], stone);
        struct W<'a>(&'a HashMap<[i32; 3], u32>, u32, &'a BlockEntities);
        impl rc_sim::PistonWorld for W<'_> {
            fn state(&self, p: [i32; 3]) -> u32 {
                self.0.get(&p).copied().unwrap_or(self.1)
            }
            fn min_y(&self) -> i32 {
                -64
            }
            fn max_y(&self) -> i32 {
                319
            }
            fn in_border(&self, _p: [i32; 3]) -> bool {
                true
            }
        }
        impl rc_sim::ReplayWorld for W<'_> {
            fn mover(&self, p: [i32; 3]) -> Option<rc_sim::MovingBlock> {
                let m = self.2.mover(p)?;
                Some(rc_sim::MovingBlock { moved: m.moved, dir: m.dir, extending: m.extending, source: m.source })
            }
        }
        let ops = replay.replay(&W(&world, air, &bes), [0, 64, 0], 0, 5);
        for op in ops {
            match op {
                rc_sim::ReplayOp::Set(p, s) => {
                    let old = world.get(&p).copied().unwrap_or(air);
                    bes.on_block_change(p, old, s);
                    world.insert(p, s);
                }
                rc_sim::ReplayOp::Mover(p, m) => bes.set_mover(p, m),
                rc_sim::ReplayOp::Destroyed(..) => panic!("nothing crushed"),
            }
        }
        let stone_m = bes.mover([2, 64, 0]).expect("moving stone");
        assert_eq!((stone_m.moved, stone_m.dir, stone_m.extending, stone_m.source, stone_m.progress), (stone, 5, true, false, 0.0));
        let head_m = bes.mover([1, 64, 0]).expect("moving head");
        let head = state(&data, "minecraft:piston_head", &[("facing", "east"), ("type", "normal"), ("short", "false")]);
        assert_eq!((head_m.moved, head_m.extending, head_m.source), (head, true, true));
        assert_eq!(world[&[0, 64, 0]], state(&data, "minecraft:piston", &[("facing", "east"), ("extended", "true")]));
        let w = TickWorld {
            state: &|_, _, _| 0,
            surface: &|_, _| 0,
            players: &[],
            named: &[],
            living: &|_| None,
            game_time: 0,
            min_y: -64,
        };
        let mut pistons = Vec::new();
        let mut out = Vec::new();
        bes.tick(&w, &mut out);
        bes.tick_pistons(&mut pistons);
        assert_eq!(bes.mover([2, 64, 0]).map(|m| m.progress), Some(0.5));
        assert!(pistons.contains(&PistonTick::Push([2, 64, 0], stone_m, 0.5)));
        bes.tick(&w, &mut out);
        bes.tick_pistons(&mut pistons);
        assert_eq!(bes.mover([2, 64, 0]).map(|m| m.progress), Some(1.0));
        for _ in 0..5 {
            pistons.clear();
            bes.tick(&w, &mut out);
            bes.tick_pistons(&mut pistons);
            assert!(pistons.is_empty(), "{pistons:?}");
        }
        bes.tick(&w, &mut out);
        bes.tick_pistons(&mut pistons);
        assert!(pistons.contains(&PistonTick::Finish([2, 64, 0], stone)), "{pistons:?}");
        assert!(pistons.contains(&PistonTick::Finish([1, 64, 0], head)), "{pistons:?}");
    }

    fn version() -> std::sync::Arc<VersionData> {
        std::sync::Arc::new(rc_testdata::version_data().expect("version data missing (extraction)"))
    }

    /// A single block entity `name` at (5, 64, 5), state `s`, data `data`.
    fn lone(bes: &mut BlockEntities, s: u32, name: &str, data: Data) {
        let mut e = bes.create(s, carrier(name).unwrap());
        e.data = data;
        bes.clear();
        bes.place([5, 64, 5], e);
    }

    fn tick_at(bes: &mut BlockEntities, s: u32, players: &[[f64; 3]], game_time: i64) -> Vec<Emit> {
        let state = move |_: i32, _: i32, _: i32| s;
        let w = TickWorld {
            state: &state,
            surface: &|_, _| 0,
            players,
            named: &[],
            living: &|_| None,
            game_time,
            min_y: -64,
        };
        let mut out = Vec::new();
        bes.tick(&w, &mut out);
        out
    }

    /// G5-F16a: note block. Note particle above the block (tint note/24) for a tunable
    /// instrument; nothing for a mob head or for any other block.
    #[test]
    fn note_block_event_spawns_note_particle() {
        let d = version();
        let bes = BlockEntities::new(d.clone());
        let harp = state(&d, "minecraft:note_block", &[("instrument", "harp"), ("note", "12")]);
        let zombie = state(&d, "minecraft:note_block", &[("instrument", "zombie"), ("note", "3")]);
        let stone = state(&d, "minecraft:stone", &[]);
        assert_eq!(
            bes.note_particle(harp, [1, 0, 3]),
            Some((crate::particles::Kind::Note, [1.5, 1.2, 3.5], [0.5, 0.0, 0.0]))
        );
        assert_eq!(bes.note_particle(zombie, [1, 2, 3]), None);
        assert_eq!(bes.note_particle(stone, [1, 2, 3]), None);
    }

    /// G5-F16a: spawner. Player in range and a display mob: smoke and flame at the same point of
    /// the block, delay decremented, spin 1000/(delay+200). Player at exactly the range: frozen.
    /// Near but with no mob: nothing moves. Event 1: minimum delay.
    #[test]
    fn spawner_smoke_flame_and_spin() {
        use crate::particles::Kind as P;
        let d = version();
        let mut bes = BlockEntities::new(d.clone());
        let s = state(&d, "minecraft:spawner", &[]);
        lone(&mut bes, s, "spawner", Data::Spawner(Some("minecraft:pig".into()), 16, 20, 200));
        let out = tick_at(&mut bes, s, &[[5.5, 64.5, 10.5]], 0);
        assert_eq!(out.len(), 2, "{out:?}");
        let (k0, p0, v0) = out[0];
        assert_eq!((k0, out[1].0, out[1].1, v0, out[1].2), (P::Smoke, P::Flame, p0, [0.0; 3], [0.0; 3]));
        assert!((0..3).all(|i| p0[i] >= [5.0, 64.0, 5.0][i] && p0[i] < [6.0, 65.0, 6.0][i]), "{p0:?}");
        let e = bes.get([5, 64, 5]).unwrap();
        assert!(matches!(e.data, Data::Spawner(_, _, 19, _)));
        assert_eq!((e.anim.spin_o, e.anim.spin), (0.0, 1000.0 / 219.0));
        // Exactly 16 blocks from the centre: out of range (strict comparison).
        assert!(tick_at(&mut bes, s, &[[5.5, 64.5, 21.5]], 1).is_empty());
        let e = bes.get([5, 64, 5]).unwrap();
        assert_eq!(e.anim.spin_o, e.anim.spin);
        bes.on_event([5, 64, 5], 1, 0, 2);
        assert!(matches!(bes.get([5, 64, 5]).unwrap().data, Data::Spawner(_, _, 200, _)));
        // No mob: no particle and no spin update, even with a player nearby.
        lone(&mut bes, s, "spawner", Data::Spawner(None, 16, 20, 200));
        bes.chunks.get_mut(&(0, 0)).unwrap().get_mut(&[5, 64, 5]).unwrap().anim.spin = 5.0;
        assert!(tick_at(&mut bes, s, &[[5.5, 64.5, 6.5]], 3).is_empty());
        let e = bes.get([5, 64, 5]).unwrap();
        assert_eq!((e.anim.spin_o, e.anim.spin), (0.0, 5.0));
    }

    /// G5-F16a: trial spawner. Spin 200 while waiting for players, 1000 when active, frozen
    /// (spin and spin_o unchanged) in the other states.
    #[test]
    fn trial_spawner_spin_by_state() {
        let d = version();
        let mut bes = BlockEntities::new(d.clone());
        let spin_after = |bes: &mut BlockEntities, st: &str| {
            let s = state(&d, "minecraft:trial_spawner", &[("trial_spawner_state", st), ("ominous", "false")]);
            lone(bes, s, "trial_spawner", Data::Trial(Some("minecraft:zombie".into()), 100));
            bes.chunks.get_mut(&(0, 0)).unwrap().get_mut(&[5, 64, 5]).unwrap().anim.spin = 7.0;
            tick_at(bes, s, &[], 50);
            let a = &bes.get([5, 64, 5]).unwrap().anim;
            (a.spin_o, a.spin)
        };
        assert_eq!(spin_after(&mut bes, "waiting_for_players"), (7.0, 7.0 + 200.0 / 250.0));
        assert_eq!(spin_after(&mut bes, "active"), (7.0, 7.0 + 1000.0 / 250.0));
        for st in ["inactive", "cooldown", "ejecting_reward", "waiting_for_reward_ejection"] {
            assert_eq!(spin_after(&mut bes, st), (0.0, 7.0), "{st}");
        }
    }

    /// G5-F16a: ambient sounds, 2% per tick (volume 0.75-1, pitch 0.5-1.5, block centre):
    /// vault with a displayed item, trial spawner waiting or active (ominous variant); none
    /// without an item or on cooldown.
    #[test]
    fn trial_spawner_and_vault_ambient_sounds() {
        let d = version();
        let mut bes = BlockEntities::new(d.clone());
        let run = |bes: &mut BlockEntities, s: u32, name: &str, data: Data| {
            lone(bes, s, name, data);
            let mut all = Vec::new();
            for t in 0..10_000 {
                tick_at(bes, s, &[], t);
                all.append(&mut bes.sounds);
            }
            all
        };
        let vault = state(&d, "minecraft:vault", &[("ominous", "false")]);
        let item = Data::Vault(Some(shown_item()));
        let got = run(&mut bes, vault, "vault", item);
        assert!((120..=280).contains(&got.len()), "{}", got.len());
        for &(n, p, v, h) in &got {
            assert_eq!((n, p), ("minecraft:block.vault.ambient", [5.5, 64.5, 5.5]));
            assert!((0.75..=1.0).contains(&v) && (0.5..=1.5).contains(&h), "{v} {h}");
        }
        assert!(run(&mut bes, vault, "vault", Data::Vault(None)).is_empty());
        let omi = state(&d, "minecraft:trial_spawner", &[("trial_spawner_state", "waiting_for_players"), ("ominous", "true")]);
        let got = run(&mut bes, omi, "trial_spawner", Data::Trial(None, 0));
        assert!((120..=280).contains(&got.len()), "{}", got.len());
        assert!(got.iter().all(|s| s.0 == "minecraft:block.trial_spawner.ambient_ominous"));
        let act = state(&d, "minecraft:trial_spawner", &[("trial_spawner_state", "active"), ("ominous", "false")]);
        let got = run(&mut bes, act, "trial_spawner", Data::Trial(None, 0));
        assert!(!got.is_empty() && got.iter().all(|s| s.0 == "minecraft:block.trial_spawner.ambient"));
        let cool = state(&d, "minecraft:trial_spawner", &[("trial_spawner_state", "cooldown")]);
        assert!(run(&mut bes, cool, "trial_spawner", Data::Trial(None, 0)).is_empty());
    }

    #[test]
    fn uuid_from_ints() {
        let n = Nbt::IntArray(vec![1, 2, 3, -1]);
        assert_eq!(uuid_of(&n), Some((1u128 << 96) | (2u128 << 64) | (3u128 << 32) | 0xffff_ffff));
    }
}
