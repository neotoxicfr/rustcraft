//! Player projectiles (mission S8, `docs/specs/server-projectiles.md`): arrows (bow,
//! crossbow, spectral, effect), trident, snowballs, eggs, Ender pearls, thrown and
//! lingering potions (effect cloud), experience bottles, rockets (elytra included),
//! fireballs (dispenser; blaze and ghast F12, thrown by `mobs/fireballs.rs`), fishing bobber. Simulated like the official 26.3 server:
//! same order of operations per tick, same constants, same network tracking.
//!
//! Mobs shoot through this same engine: skeleton arrows (`mobs/arrows.rs`), crossbow bolts
//! (`mobs/illagers/crossbow.rs`), fireballs (`mobs/fireballs.rs`).

mod chorus;
pub(crate) mod cloud;
pub(crate) mod dispense;
pub(crate) mod ench;
pub(crate) mod fishing;
pub(crate) mod hits;
pub(crate) mod other_players; // local network: projectiles of other players, hits on them
pub(crate) mod paths;
pub(crate) mod physics;
mod progress;
mod save;
pub(crate) mod weapons;

#[cfg(test)]
mod bench_projectile_tick; // switches of `paths`: stuck arrows, target search, clips, hits, tick copy
#[cfg(test)]
mod impact_tests;
#[cfg(test)]
mod paths_equivalence_tests;
#[cfg(test)]
mod progress_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod weapon_tests;

use paths::{ProjectilePaths, Sabotage};

use rc_client::{EntityEvent, Event};
use rc_packets::entity::{AddEntity, Delta, Meta, Move, PositionPath, PositionSync};

use crate::mobs::jrand::JRand;
use crate::mobs::mob::Ent;
use crate::mobs::mth::pack_degrees;
use crate::lan::Audience;
use crate::mobs::track::{Observers, lp_quantize};
use crate::player::Stack;
use crate::server::Server;

/// Kind of projectile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PKind {
    Arrow,
    SpectralArrow,
    Trident,
    Snowball,
    /// A snowball that hurts.
    IceBall,
    Egg,
    EnderPearl,
    SplashPotion,
    LingeringPotion,
    XpBottle,
    Firework,
    SmallFireball,
    /// F12: ghast large fireball.
    LargeFireball,
    /// F14: wind charge of the player and the breeze.
    WindCharge,
    BreezeWindCharge,
    /// F15: dragon fireball.
    DragonFireball,
    /// F15: shulker bullet.
    ShulkerBullet,
    /// F16: wither skull (`mobs/wither/skull.rs`).
    WitherSkull,
    /// G5-F10: thrown Eye of Ender (not a game projectile: no owner or collision;
    /// `eye_of_ender.rs`).
    EyeOfEnder,
    /// Spit of a llama.
    LlamaSpit,
}

impl PKind {
    pub const ALL: [PKind; 20] = [
        PKind::Arrow,
        PKind::SpectralArrow,
        PKind::Trident,
        PKind::Snowball,
        PKind::IceBall,
        PKind::Egg,
        PKind::EnderPearl,
        PKind::SplashPotion,
        PKind::LingeringPotion,
        PKind::XpBottle,
        PKind::Firework,
        PKind::SmallFireball,
        PKind::LargeFireball,
        PKind::WindCharge,
        PKind::BreezeWindCharge,
        PKind::DragonFireball,
        PKind::ShulkerBullet,
        PKind::WitherSkull,
        PKind::EyeOfEnder,
        PKind::LlamaSpit,
    ];

    pub fn name(self) -> &'static str {
        match self {
            PKind::Arrow => "minecraft:arrow",
            PKind::SpectralArrow => "minecraft:spectral_arrow",
            PKind::Trident => "minecraft:trident",
            PKind::Snowball => "minecraft:snowball",
            PKind::IceBall => "minecraft:ice_ball",
            PKind::Egg => "minecraft:egg",
            PKind::EnderPearl => "minecraft:ender_pearl",
            PKind::SplashPotion => "minecraft:splash_potion",
            PKind::LingeringPotion => "minecraft:lingering_potion",
            PKind::XpBottle => "minecraft:experience_bottle",
            PKind::Firework => "minecraft:firework_rocket",
            PKind::SmallFireball => "minecraft:small_fireball",
            PKind::LargeFireball => "minecraft:fireball",
            PKind::WindCharge => "minecraft:wind_charge",
            PKind::BreezeWindCharge => "minecraft:breeze_wind_charge",
            PKind::DragonFireball => "minecraft:dragon_fireball",
            PKind::ShulkerBullet => "minecraft:shulker_bullet",
            PKind::WitherSkull => "minecraft:wither_skull",
            PKind::EyeOfEnder => "minecraft:eye_of_ender",
            PKind::LlamaSpit => "minecraft:llama_spit",
        }
    }

    pub fn from_name(n: &str) -> Option<PKind> {
        PKind::ALL.into_iter().find(|k| k.name() == n)
    }

    /// Arrow or trident.
    pub fn arrow_like(self) -> bool {
        matches!(self, PKind::Arrow | PKind::SpectralArrow | PKind::Trident)
    }

    /// Tag `minecraft:impact_projectiles` (frozen, compared with the jar by a test): only these
    /// kinds can break a block on impact (decorated pot, chorus flower, speleothem).
    pub fn impact(self) -> bool {
        matches!(
            self,
            PKind::Arrow
                | PKind::SpectralArrow
                | PKind::Firework
                | PKind::Snowball
                | PKind::IceBall
                | PKind::LargeFireball
                | PKind::SmallFireball
                | PKind::Egg
                | PKind::Trident
                | PKind::DragonFireball
                | PKind::WitherSkull
                | PKind::WindCharge
                | PKind::BreezeWindCharge
        )
    }

    /// Thrown item.
    pub fn throwable(self) -> bool {
        matches!(
            self,
            PKind::Snowball
                | PKind::IceBall
                | PKind::Egg
                | PKind::EnderPearl
                | PKind::SplashPotion
                | PKind::LingeringPotion
                | PKind::XpBottle
        )
    }

    /// Width and height of the box.
    pub fn size(self) -> (f64, f64) {
        match self {
            PKind::Arrow | PKind::SpectralArrow | PKind::Trident => (0.5, 0.5),
            PKind::SmallFireball | PKind::ShulkerBullet | PKind::WitherSkull => (0.3125, 0.3125),
            PKind::DragonFireball => (1.0, 1.0),
            PKind::LargeFireball => (1.0, 1.0),
            PKind::WindCharge | PKind::BreezeWindCharge => (0.3125, 0.3125),
            _ => (0.25, 0.25),
        }
    }

    /// Default gravity.
    pub fn gravity(self) -> f64 {
        match self {
            PKind::Arrow | PKind::SpectralArrow | PKind::Trident => 0.05,
            PKind::SplashPotion | PKind::LingeringPotion => 0.05,
            PKind::XpBottle => 0.07,
            PKind::LlamaSpit => 0.06,
            PKind::Firework
            | PKind::SmallFireball
            | PKind::LargeFireball
            | PKind::DragonFireball
            | PKind::WitherSkull => 0.0,
            PKind::WindCharge | PKind::BreezeWindCharge => 0.0,
            PKind::ShulkerBullet => 0.04,
            _ => 0.03,
        }
    }

    /// Sound category: hostile (5) for the shulker bullet, neutral (6) for the others.
    pub fn sound_source(self) -> i32 {
        if self == PKind::ShulkerBullet { 5 } else { 6 }
    }

    /// Fireball (small, large, dragon's, wither skull,
    /// wind charge).
    pub fn hurting(self) -> bool {
        matches!(self, PKind::SmallFireball | PKind::LargeFireball | PKind::DragonFireball | PKind::WitherSkull)
            || self.wind()
    }

    /// F14: wind charge (no fire, no item, inertia 1, box lowered by 0.15).
    pub fn wind(self) -> bool {
        matches!(self, PKind::WindCharge | PKind::BreezeWindCharge)
    }

    /// Network tracking interval.
    pub fn interval(self) -> i32 {
        match self {
            k if k.arrow_like() => 20,
            // F15: default interval of entities.
            PKind::ShulkerBullet => 3,
            PKind::EyeOfEnder => 4,
            _ => 10,
        }
    }

    /// Tracking range (in chunks): 4, 8 for the shulker bullet (F15).
    pub fn range(self) -> i32 {
        if self == PKind::ShulkerBullet { 8 } else { 4 }
    }

    /// Projectile that carries an item (data 8, saved `Item`).
    pub fn carries_item(self) -> bool {
        !matches!(self, PKind::DragonFireball | PKind::ShulkerBullet | PKind::WitherSkull | PKind::LlamaSpit)
    }

    /// Whether its changes of velocity go out on their own; the llama spit only sends one that
    /// something else gave it (`needs_sync`).
    fn sends_velocity(self) -> bool {
        self != PKind::LlamaSpit
    }

    /// Default item carried (the default item / the default pickup item).
    pub fn default_item(self) -> &'static str {
        match self {
            PKind::Arrow => "minecraft:arrow",
            PKind::SpectralArrow => "minecraft:spectral_arrow",
            PKind::Trident => "minecraft:trident",
            PKind::Snowball => "minecraft:snowball",
            PKind::IceBall => "minecraft:ice_ball",
            PKind::Egg => "minecraft:egg",
            PKind::EnderPearl => "minecraft:ender_pearl",
            PKind::SplashPotion => "minecraft:splash_potion",
            PKind::LingeringPotion => "minecraft:lingering_potion",
            PKind::XpBottle => "minecraft:experience_bottle",
            PKind::Firework => "minecraft:firework_rocket",
            // Skull (F16): no item (never saved nor sent).
            PKind::SmallFireball | PKind::LargeFireball | PKind::WitherSkull => "minecraft:fire_charge",
            PKind::WindCharge | PKind::BreezeWindCharge => "minecraft:wind_charge",
            // F15: no item (no data, no save).
            PKind::DragonFireball | PKind::ShulkerBullet | PKind::LlamaSpit => "minecraft:air",
            PKind::EyeOfEnder => "minecraft:ender_eye",
        }
    }
}

/// Damage of an ice ball flying at `vel`: its speed × 1.3, rounded up.
pub(crate) fn ice_ball_damage(vel: [f64; 3]) -> f32 {
    let speed = (vel[0] * vel[0] + vel[1] * vel[1] + vel[2] * vel[2]).sqrt() as f32;
    (speed * 1.3).ceil()
}

/// Pickup of an arrow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pickup {
    Disallowed = 0,
    Allowed = 1,
    CreativeOnly = 2,
}

/// Network tracking of a projectile (reduced: position, rotation, velocity, data).
#[derive(Debug, Clone, Default)]
pub struct PTrack {
    /// Clients holding it.
    pub(crate) observers: Observers,
    base: [f64; 3],
    last_yaw: i8,
    last_pitch: i8,
    last_vel: [f64; 3],
    tick: i32,
    teleport_delay: i32,
    was_on_ground: bool,
}

impl PTrack {
    /// It has just got off its vehicle: its next send is a full one.
    pub(crate) fn got_off(&mut self) {
        self.teleport_delay = 400;
    }
}

/// Live projectile.
#[derive(Debug, Clone)]
pub struct Proj {
    pub id: i32,
    pub uuid: u128,
    pub kind: PKind,
    pub pos: [f64; 3],
    /// Position at the start of the tick (`xo`, `yo`, `zo`).
    pub old_pos: [f64; 3],
    pub vel: [f64; 3],
    pub yaw: f32,
    pub pitch: f32,
    /// Owner (UUID): the player or a mob.
    pub owner: Option<u128>,
    pub left_owner: bool,
    pub has_been_shot: bool,
    /// Tick counter of the entity (incremented before each tick).
    pub tick_count: i32,
    pub rng: JRand,
    pub removed: bool,
    pub fire: i32,
    pub in_water: bool,
    pub first_tick: bool,
    /// Rank in the entity walk (`walk::next_rank`), stamped when it enters the list.
    pub rank: u64,
    pub on_ground: bool,
    pub horizontal_collision: bool,
    /// Piston pushes of the current game tick (cap of 0.51 per axis).
    pub piston_deltas: rc_physics::piston::PistonDeltas,
    /// Air, invulnerability, name, tags, silence, no gravity… (`common_fields.rs`).
    pub common: crate::drops::Common,
    pub(crate) kept: crate::common_fields::Kept,
    /// Immediate send at the next tracking.
    pub needs_sync: bool,
    /// Marked hurt (explosion): velocity sent as is after the next tracking.
    pub sync_velocity: bool,
    /// Slowdown of its next movement with collisions, in a cobweb or powder snow (zero: free).
    pub stuck: [f64; 3],
    // --- Arrows and trident. ---
    pub in_ground: bool,
    pub in_ground_time: i32,
    pub life: i32,
    pub shake: i32,
    pub damage: f64,
    pub crit: bool,
    pub pierce: u8,
    pub pickup: Pickup,
    /// Stack picked up (arrow), thrown (item), or rocket item.
    pub item: Stack,
    pub weapon: Option<Stack>,
    pub hit_sound: &'static str,
    pub last_state: Option<u32>,
    pub pierced: Vec<i32>,
    /// Victims killed by this piercing arrow (`killed_by_arrow`): created at the first hit
    /// dealt with a piercing level, emptied (not deleted) when the arrow sticks.
    pub pierce_killed: Option<Vec<Killed>>,
    pub no_physics: bool,
    pub dealt_damage: bool,
    pub loyalty: u8,
    pub return_ticks: i32,
    pub spectral_duration: i32,
    pub last_deflected_by: Option<Ent>,
    // --- Rockets. ---
    pub fw_life: i32,
    pub fw_lifetime: i32,
    pub attached: Option<Ent>,
    pub at_angle: bool,
    // --- Fireball. ---
    pub accel: f64,
    /// F12: explosion power of the large fireball (`ExplosionPower`).
    pub power: i32,
    /// F15: shulker bullet (target, current flight segment).
    pub bullet: Option<Box<crate::mobs::end::bullet::BulletState>>,
    /// F16: blue wither skull (`dangerous`, data 8).
    pub dangerous: bool,
    /// G5-F10: Eye of Ender (aimed point, never saved; survival at the end of the flight).
    pub eye_target: Option<[f64; 3]>,
    pub eye_survive: bool,
    /// L9-TICK: ender pearl, ticks before renewing its ticket (not saved: 0 on load, so a
    /// read pearl renews it at its first tick).
    pub ticket_timer: i64,
    /// Entity data (index, value, modified).
    meta: Vec<(u8, Meta, bool)>,
    pub track: PTrack,
    /// Set in its slot while its tick works on a copy.
    pub(crate) own_tick: crate::common_fields::OwnTick,
}

/// The source of a damage as a command names it: the author, the entity that touched, the place.
pub type CommandSource = (Option<i32>, Option<i32>, Option<[f64; 3]>);

/// State of the open world's projectiles (exchanged with the dimension, like mobs).
#[derive(Debug, Default)]
pub struct Projs {
    pub list: Vec<Proj>,
    /// Slot of the projectile whose own tick is running, or ran last.
    own_tick_slot: usize,
    pub clouds: Vec<cloud::Cloud>,
    /// Fishing bobbers of this world's players, at most one per player (not saved). A slot is
    /// empty while its bobber ticks and once it is gone, until the end of the entity walk.
    pub hooks: Vec<Option<fishing::Hook>>,
    /// Entity chunks whose projectiles were read.
    pub adopted: hashbrown::HashSet<(i32, i32)>,
    /// During the damage dealt directly by a thrown potion: true if it hurts those
    /// sensitive to water (the enderman only takes those, then teleports).
    pub direct_potion: Option<bool>,
    /// L9-TICK: tickets of the players' ender pearls in this dimension, and the game time of
    /// their last purge (a world parked or unparked during a tick is not purged twice).
    pub tickets: Vec<PearlTicket>,
    pub purged: Option<i64>,
    /// During the damage dealt by a projectile: that projectile, the direct entity the
    /// `player_hurt_entity` and kill criteria describe (copied only while one of them is open).
    pub direct_hit: Option<Box<Proj>>,
    /// During the damage dealt through an entity (projectile, blast, fangs, cloud, falling block):
    /// that entity, which the clients are told of.
    pub hitting: Option<i32>,
    /// During `/damage`: what it names.
    pub command_source: Option<CommandSource>,
    /// Entity about to explode that is not a projectile: taken by the explosion as `hitting`.
    pub blast_id_next: Option<i32>,
    /// L10-COMBAT: entity about to explode that is not a projectile (crystal, primed TNT, TNT
    /// minecart), with its compound: taken by the explosion as the direct entity of its damage.
    pub blast_next: Option<(i32, rc_proto::nbt::Nbt)>,
    /// That entity during its explosion (out of its list: found by identifier through it).
    pub blast_ent: Option<(i32, rc_proto::nbt::Nbt)>,
    /// Entity about to explode that is still on its scoreboard team by then (TNT minecart, fireball,
    /// wither skull, crystals of the dragon ritual; an End crystal set off and a primed TNT leave the
    /// world first, and their team with it): taken by the explosion.
    pub blast_by_next: Option<u128>,
    /// That entity, or the exploding mob, during its explosion: it spares the members of its team
    /// without friendly fire.
    pub blast_by: Option<u128>,
    /// Displayed name of the entity about to explode with nobody behind it: taken by the explosion.
    pub blast_name_next: Option<rc_text::Component>,
    /// What is about to explode is silent: so is its explosion (a mob says it by itself).
    pub blast_silent_next: bool,
    /// Particle of the next wind burst when the effect that causes it names its own, or none.
    pub burst_particle_next: Option<Option<String>>,
    /// That name during its explosion, for the deaths it causes; `None`: somebody is behind it, or
    /// no entity explodes (bed, respawn anchor).
    pub blast_name: Option<rc_text::Component>,
    /// Local network: a hit on another player while it is resolved on that player's side
    /// (`other_players.rs`).
    pub other_player_hit: Option<Box<other_players::OtherPlayerHit>>,
}

/// An Ender pearl of `owner` flies among these projectiles.
#[cfg(test)]
pub(crate) fn holds_player_pearl(p: &Projs, owner: u128) -> bool {
    p.list.iter().any(|q| !q.removed && q.kind == PKind::EnderPearl && q.owner == Some(owner))
}

/// Ticket of a player's ender pearl, radius 2: level 31 at its chunk, so "ticking entities"
/// there (entities, random ticks), "ticking blocks" one chunk around (scheduled ticks, block
/// events, block entities) and full chunks two around. It expires 40 ticks after its last
/// renewal (the pearl renews it every 40 ticks and on entering a chunk; the old chunk keeps its
/// own until it expires), and counts from the tick after its creation: the game applies new
/// tickets between two ticks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PearlTicket {
    pub chunk: (i32, i32),
    /// Purges left: counted down once per tick, removed below 0.
    pub left: i32,
    /// Applied (from the tick after the one that created it).
    pub live: bool,
}

/// Level of a pearl ticket at its own chunk (full level 33 − radius 2).
pub(crate) const PEARL_TICKET_LEVEL: i32 = 31;
/// Lifetime of a pearl ticket after its last renewal.
const PEARL_TICKET_TIMEOUT: i32 = 40;

impl Projs {
    /// The pearl's ticket at `chunk`: a new one, or the one already there renewed (same type
    /// and level: its countdown starts again).
    pub(crate) fn pearl_ticket(&mut self, chunk: (i32, i32), live: bool) {
        match self.tickets.iter_mut().find(|t| t.chunk == chunk) {
            Some(t) => t.left = PEARL_TICKET_TIMEOUT,
            None => self.tickets.push(PearlTicket { chunk, left: PEARL_TICKET_TIMEOUT, live }),
        }
    }

    /// Between two ticks: the tickets created during the previous one apply.
    pub(crate) fn pearl_tickets_apply(&mut self) {
        for t in &mut self.tickets {
            t.live = true;
        }
    }

    /// Purge of the chunk source (once per ticking tick, `now`: game time): one tick less, except
    /// where generation still works around the ticket's chunk (`busy`), expired ones removed.
    pub(crate) fn pearl_tickets_purge(&mut self, now: i64, busy: impl Fn((i32, i32)) -> bool) {
        if self.purged.replace(now) == Some(now) {
            return;
        }
        self.tickets.retain_mut(|t| {
            if busy(t.chunk) {
                return true;
            }
            t.left -= 1;
            t.left >= 0
        });
    }

    /// A pearl's ticket keeps chunk `c` loaded (two chunks around it), one placed this very tick
    /// (not applied yet) included.
    pub(crate) fn pearl_keeps_loaded(&self, c: (i32, i32)) -> bool {
        self.tickets.iter().any(|t| (c.0 - t.chunk.0).abs() <= 2 && (c.1 - t.chunk.1).abs() <= 2)
    }

    /// Lowest level of the applied pearl tickets at chunk `c` (`i32::MAX` without any).
    pub(crate) fn pearl_ticket_level(&self, c: (i32, i32)) -> i32 {
        let mut lvl = i32::MAX;
        for t in self.tickets.iter().filter(|t| t.live) {
            let d = (c.0 - t.chunk.0).abs().max((c.1 - t.chunk.1).abs());
            lvl = lvl.min(PEARL_TICKET_LEVEL.saturating_add(d));
        }
        lvl
    }
}

/// State tied to the player (does not change with the dimension).
#[derive(Debug, Default)]
pub struct PlayerProj {
    /// Movement known to the client and received during this tick.
    pub known_move: [f64; 3],
    pub moved_this_tick: bool,
    /// Items on cooldown: group → (start, end) in player ticks.
    pub cooldowns: Vec<(String, i32, i32)>,
    pub ticks: i32,
    /// Crossbow: loading sounds already played (start, middle).
    pub xbow_sounds: (bool, bool),
    /// The client reported its player bumping horizontally into an obstacle with its last
    /// accepted movement: it ends a spin attack that hits nobody.
    pub horizontal_collision: bool,
    /// Spin attack (impulse): remaining ticks, damage, stack and the slot it was released from.
    pub spin: i32,
    pub spin_damage: f32,
    pub spin_item: Option<Stack>,
    pub spin_slot: usize,
    /// Last value sent of the player's data 8 (live flags).
    pub flags_sent: i8,
    /// Pearls read from the player's file, to put back into play as soon as the world is ready.
    pub pending_pearls: Vec<rc_proto::nbt::Nbt>,
    pub pearls_read: bool,
    /// Gliding (elytra) and flight ticks.
    pub fall_flying: bool,
    pub fall_fly_ticks: i32,
    /// Horizontal axes (x, z) a wall already stopped at the last gliding tick: the client only
    /// tells the loss of speed later, and the same wall does not hurt twice.
    pub glide_blocked: [bool; 2],
    /// Arrows stuck in the player (data 12) and delay before losing one.
    pub arrow_count: i32,
    pub arrow_remove: i32,
}

pub(crate) const DEG: f64 = (180.0f32 / std::f32::consts::PI) as f64;

/// Per-tick position trace (parity tests): active if `RUSTCRAFT_S8_TRACE` is set.
pub static TRACE: std::sync::Mutex<Vec<TraceRow>> = std::sync::Mutex::new(Vec::new());

/// Trace line: UUID, type, tick, position, velocity.
pub type TraceRow = (u128, &'static str, i32, [f64; 3], [f64; 3]);

fn tracing() -> bool {
    rc_data::env_flag!("RUSTCRAFT_S8_TRACE")
}

fn trace(p: &Proj) {
    if tracing()
        && let Ok(mut t) = TRACE.lock()
    {
        t.push((p.uuid, p.kind.name(), p.tick_count, p.pos, p.vel));
    }
}

/// Rotation interpolation of a projectile. The turns are taken off one at a time, as in the game
/// (same rounding); an angle so large that a turn no longer changes it (a saved or summoned
/// rotation of the order of 1e10) stops there, where the game's loop never ends.
pub(crate) fn lerp_rotation(old: f32, new: f32) -> f32 {
    let mut o = old;
    while new - o < -180.0 && o - 360.0 != o {
        o -= 360.0;
    }
    while new - o >= 180.0 && o + 360.0 != o {
        o += 360.0;
    }
    o + 0.2 * (new - o)
}

fn unpack(b: i8) -> f32 {
    f32::from(b) * 360.0 / 256.0
}

fn enc(v: f64) -> i64 {
    rc_packets::entity::delta_unit(v)
}

impl Proj {
    /// New projectile at `pos` (own random draw, UUID v4 drawn from that draw like mobs).
    pub fn new(kind: PKind, id: i32, pos: [f64; 3], item: Stack) -> Proj {
        let mut rng = JRand::from_time(i64::from(id) ^ 0x5338);
        let uuid = (rng.next_long() as u128) << 64 | rng.next_long() as u64 as u128;
        let uuid = (uuid & !(0xF000u128 << 64) | (0x4000u128 << 64)) & !(0xC000_0000_0000_0000u128)
            | 0x8000_0000_0000_0000u128;
        let mut p = Proj {
            id,
            uuid,
            kind,
            pos,
            old_pos: pos,
            vel: [0.0; 3],
            yaw: 0.0,
            pitch: 0.0,
            owner: None,
            left_owner: false,
            has_been_shot: false,
            tick_count: 0,
            rng,
            removed: false,
            fire: 0,
            in_water: false,
            first_tick: true,
            rank: 0,
            on_ground: false,
            horizontal_collision: false,
            piston_deltas: Default::default(),
            common: Default::default(),
            kept: Default::default(),
            needs_sync: false,
            sync_velocity: false,
            stuck: [0.0; 3],
            in_ground: false,
            in_ground_time: 0,
            life: 0,
            shake: 0,
            damage: 2.0,
            crit: false,
            pierce: 0,
            pickup: Pickup::Disallowed,
            item,
            weapon: None,
            hit_sound: if kind == PKind::Trident {
                "minecraft:item.trident.hit_ground"
            } else {
                "minecraft:entity.arrow.hit"
            },
            last_state: None,
            pierced: Vec::new(),
            pierce_killed: None,
            no_physics: false,
            dealt_damage: false,
            loyalty: 0,
            return_ticks: 0,
            spectral_duration: 200,
            last_deflected_by: None,
            fw_life: 0,
            fw_lifetime: 0,
            attached: None,
            at_angle: false,
            accel: 0.1,
            power: 1,
            bullet: None,
            dangerous: false,
            eye_target: None,
            eye_survive: false,
            ticket_timer: 0,
            meta: Vec::new(),
            track: PTrack::default(),
            own_tick: Default::default(),
        };
        p.define_meta();
        p
    }

    /// Entity without physics at this instant: a trident coming back, a shulker bullet always.
    pub fn without_physics(&self) -> bool {
        self.no_physics || self.kind == PKind::ShulkerBullet
    }

    /// Collision box (feet at bottom center).
    pub fn bbox(&self) -> rc_physics::Aabb {
        let (w, h) = self.kind.size();
        let r = w / 2.0;
        // F14: wind charge box lowered by 0.15.
        let dy = if self.kind.wind() { -f64::from(0.15f32) } else { 0.0 };
        rc_physics::Aabb {
            min: [self.pos[0] - r, self.pos[1] + dy, self.pos[2] - r],
            max: [self.pos[0] + r, self.pos[1] + dy + h, self.pos[2] + r],
        }
    }

    pub fn block_pos(&self) -> [i32; 3] {
        self.pos.map(|v| v.floor() as i32)
    }

    fn define(&mut self, i: u8, v: Meta) {
        self.meta.push((i, v, false));
    }

    /// Default values of the data.
    fn define_meta(&mut self) {
        // Entity: flags (0); the rest is only sent if it changes.
        self.define(0, Meta::Byte(0));
        match self.kind {
            PKind::Arrow | PKind::SpectralArrow | PKind::Trident => {
                self.define(8, Meta::Byte(0));
                self.define(9, Meta::Byte(0));
                self.define(10, Meta::Bool(false));
                match self.kind {
                    PKind::Arrow => self.define(11, Meta::Int(-1)),
                    PKind::Trident => {
                        self.define(11, Meta::Byte(0));
                        self.define(12, Meta::Bool(false));
                    }
                    _ => {}
                }
            }
            PKind::Firework => {
                self.define(8, Meta::Item(None));
                self.define(9, Meta::OptionalInt(None));
                self.define(10, Meta::Bool(false));
            }
            PKind::SmallFireball | PKind::LargeFireball => self.define(8, Meta::Item(None)),
            // F14: the wind charge has no item data.
            PKind::WindCharge | PKind::BreezeWindCharge => {}
            // F15: no data of its own.
            PKind::DragonFireball | PKind::ShulkerBullet | PKind::LlamaSpit => {}
            PKind::WitherSkull => self.define(8, Meta::Bool(false)),
            _ => self.define(8, Meta::Item(None)),
        }
    }

    /// Changes a data (marked if it differs).
    pub fn set_meta(&mut self, i: u8, v: Meta) {
        if let Some(s) = self.meta.iter_mut().find(|s| s.0 == i) {
            if s.1 != v {
                s.1 = v;
                s.2 = true;
            }
        } else {
            self.meta.push((i, v, true));
        }
    }

    /// Data `i` as the clients know it or will, and whether it is still to be sent.
    #[cfg(test)]
    pub(crate) fn shown(&self, i: u8) -> Option<(Meta, bool)> {
        self.meta.iter().find(|s| s.0 == i).map(|s| (s.1.clone(), s.2))
    }

    fn take_dirty(&mut self) -> Vec<(u8, Meta)> {
        let mut out = Vec::new();
        for s in &mut self.meta {
            if s.2 {
                s.2 = false;
                out.push((s.0, s.1.clone()));
            }
        }
        out
    }

    /// Forgets the changes nobody receives (projectile out of tracking): the marks are cleared without
    /// copying the values (`RUSTCRAFT_OPT_UNSENT_CHANGES_UNCOPIED=0`: copied into a list that is
    /// dropped, old path).
    fn discard_changes(&mut self) {
        if crate::mobs::mob::unsent_changes_uncopied() {
            self.meta.iter_mut().for_each(|s| s.2 = false);
        } else {
            self.take_dirty();
        }
    }

    /// Arrow flags (8): critical (1), no physics (2).
    pub fn sync_arrow_flags(&mut self) {
        if !self.kind.arrow_like() {
            return;
        }
        let f = i8::from(self.crit) | (i8::from(self.no_physics) << 1);
        self.set_meta(8, Meta::Byte(f));
        self.set_meta(9, Meta::Byte(self.pierce as i8));
        self.set_meta(10, Meta::Bool(self.in_ground));
    }

    /// A push (blast, stab) added to the velocity and told at the next tracking. Nothing pushes a
    /// wind charge, nor an arrow stuck in a block.
    pub(crate) fn push(&mut self, by: [f64; 3]) {
        if self.kind.wind() || self.in_ground {
            return;
        }
        self.vel = std::array::from_fn(|k| self.vel[k] + by[k]);
        self.needs_sync = true;
    }

    /// On fire for the game's rules: a wither skull and a shulker bullet never are, even while
    /// their fire counter runs.
    pub fn on_fire(&self) -> bool {
        self.fire > 0 && !matches!(self.kind, PKind::WitherSkull | PKind::ShulkerBullet)
    }

    /// Shared flags (0): on fire, glowing.
    pub fn sync_fire_flag(&mut self) {
        self.set_meta(0, Meta::Byte(self.kept.shared_flags(self.fire)));
    }

    /// The kept fields read from a compound: their entity data, a value back to its default
    /// included.
    fn set_kept(&mut self, kept: crate::common_fields::Kept) {
        for (i, v) in kept.data_changes(&self.kept) {
            self.set_meta(i, v);
        }
        self.kept = kept;
        self.sync_fire_flag();
    }

    /// Moves the fields that hold heap data out, leaving empty ones (no allocation either way).
    fn take_heavy_fields(&mut self) -> HeavyFields {
        let empty_stack = Stack { id: String::new(), count: 0, components: None };
        HeavyFields {
            item: std::mem::replace(&mut self.item, empty_stack),
            weapon: self.weapon.take(),
            meta: std::mem::take(&mut self.meta),
            bullet: self.bullet.take(),
            pierced: std::mem::take(&mut self.pierced),
            pierce_killed: self.pierce_killed.take(),
        }
    }

    fn put_heavy_fields(&mut self, h: HeavyFields) {
        self.item = h.item;
        self.weapon = h.weapon;
        self.meta = h.meta;
        self.bullet = h.bullet;
        self.pierced = h.pierced;
        self.pierce_killed = h.pierce_killed;
    }
}

/// The fields of a projectile that hold heap data: stacks, entity data, pierced lists, bullet
/// state. Without them, a copy of the projectile allocates nothing (its kept common fields, which
/// the slot goes on showing to commands, hold heap data only when one is set).
struct HeavyFields {
    item: Stack,
    weapon: Option<Stack>,
    meta: Vec<(u8, Meta, bool)>,
    bullet: Option<Box<crate::mobs::end::bullet::BulletState>>,
    pierced: Vec<i32>,
    pierce_killed: Option<Vec<Killed>>,
}

/// A victim of a piercing arrow kept for `killed_by_arrow`: a mob, or a player by its entity id
/// (a guest killed on its own side included; the installed player changes while the arrow flies).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Killed {
    Mob(i32),
    Player(i32),
}

impl Server {
    /// New network identifier.
    pub(crate) fn proj_new_id(&mut self) -> i32 {
        self.next_entity += 1;
        self.next_entity
    }

    /// Resolved owner (player or living mob).
    pub(crate) fn proj_owner(&self, p: &Proj) -> Option<Ent> {
        self.living_owner(p.owner)
    }

    /// The installed player or the mob of this world whose UUID an entity keeps as its owner
    /// (projectile, primed TNT, thrown item); one that has left the world no longer answers.
    pub(crate) fn living_owner(&self, owner: Option<u128>) -> Option<Ent> {
        let u = owner?;
        if u == self.uuid {
            return Some(Ent::Player);
        }
        let living = |m: &crate::mobs::mob::Mob| !m.removed;
        let in_list = if ProjectilePaths::current().owner_index {
            // Same first mob as the walk, found from the UUID index (a miss still walks the list).
            self.mobs.find_uuid_where(u, living)
        } else {
            self.mobs.list.iter().find(|m| m.uuid == u && living(m))
        };
        in_list
            .map(|m| Ent::Mob(m.id))
            // Shooter taken out of the list during its own tick.
            .or_else(|| self.mobs.ticking.iter().rev().find(|t| t.0 == u).map(|t| Ent::Mob(t.1)))
    }

    /// Whether projectile `p` may act on the block at `at` for its owner, like the game: a player
    /// owner (host or guest, whatever world it stands in) where that player may, inside the world
    /// border; an owner that no longer resolves (gone, dead) everywhere; a mob owner only with
    /// `mob_griefing`.
    pub(crate) fn proj_may_interact(&self, p: &Proj, at: [i32; 3]) -> bool {
        let Some(uuid) = p.owner else { return true };
        if self.player_with_uuid(uuid).is_some() {
            return self.may_interact(at);
        }
        self.proj_owner(p).is_none() || self.rule("minecraft:mob_griefing", true)
    }

    /// Network identifier of a living entity.
    pub(crate) fn ent_net_id(&self, e: Ent) -> i32 {
        match e {
            Ent::Player => self.player_id,
            Ent::Mob(id) => id,
        }
    }

    /// Addition to the world: the players who see it are paired at once.
    pub(crate) fn proj_add(&mut self, mut p: Proj) {
        p.sync_arrow_flags();
        // Rank in the entity walk: a projectile launched during a walk (mob, ominous spawner,
        // command block minecart) is past its start and makes its first tick on the next one.
        p.rank = crate::walk::next_rank();
        self.proj_update_observers(&mut p);
        self.proj.list.push(p);
    }

    /// Pairs or unpairs it with each player by that player's own range and chunks.
    fn proj_update_observers(&self, p: &mut Proj) {
        let at = (!p.removed).then(|| self.shown_with_riders(p.id, p.pos, p.kind.range()));
        p.track.observers = self.update_observers(p.track.observers, at, |to, pair, shared| {
            self.to_audience(to, || {
                if pair {
                    self.proj_pair(p, shared);
                } else {
                    let _ = self.send(Event::Entity(EntityEvent::Remove(vec![p.id])));
                }
            });
        });
    }

    /// Pairing data (`AddEntity` + non-default data). The first player given it starts its shared
    /// tracking state; a later one (`shared`) is given that state as it stands, and what the others
    /// are still to be sent stays to be sent.
    fn proj_pair(&self, p: &mut Proj, shared: bool) {
        if !shared {
            let t = &mut p.track;
            t.base = p.pos;
            t.last_yaw = pack_degrees(p.yaw);
            t.last_pitch = pack_degrees(p.pitch);
            t.last_vel = p.vel;
            t.was_on_ground = p.on_ground;
        }
        let t = &p.track;
        let owner = self.proj_owner(p);
        let data = match (p.kind, owner) {
            (_, Some(o)) => self.ent_net_id(o),
            _ => 0,
        };
        let add = AddEntity {
            id: p.id,
            uuid: p.uuid,
            kind: self.entity_kind_id(p.kind.name()),
            pos: t.base,
            velocity: lp_quantize(t.last_vel),
            pitch: unpack(t.last_pitch),
            yaw: unpack(t.last_yaw),
            head_yaw: 0.0,
            data,
        };
        let _ = self.send(Event::Entity(EntityEvent::Add(Box::new(add))));
        // Data: all those that differ from the type's default value.
        let mut values = Vec::new();
        for (i, v, _) in &p.meta {
            let default = match (p.kind, *i) {
                (_, 0) => Meta::Byte(0),
                (_, 2) => Meta::Text(None),
                (_, 3..=5) => Meta::Bool(false),
                (_, 7) => Meta::Int(0),
                (k, 8) if k.arrow_like() => Meta::Byte(0),
                (k, 9) if k.arrow_like() => Meta::Byte(0),
                (k, 10) if k.arrow_like() => Meta::Bool(false),
                (PKind::Arrow, 11) => Meta::Int(-1),
                (PKind::Trident, 11) => Meta::Byte(0),
                (PKind::Trident, 12) => Meta::Bool(false),
                (PKind::Firework, 9) => Meta::OptionalInt(None),
                (PKind::Firework, 10) => Meta::Bool(false),
                _ => Meta::Item(None),
            };
            // The carried item always goes out: the client only knows the default item.
            let item_slot = *i == 8 && !p.kind.arrow_like();
            if *v != default || item_slot {
                values.push((*i, v.clone()));
            }
        }
        if !shared {
            for s in &mut p.meta {
                s.2 = false;
            }
        }
        if !values.is_empty() {
            let _ = self.send(Event::Entity(EntityEvent::Data { id: p.id, values }));
        }
    }

    /// End of tick; one born during it is shown first.
    pub(crate) fn proj_send_changes(&self, p: &mut Proj) {
        if p.track.tick == 0 {
            self.proj_update_observers(p);
        }
        if !p.track.observers.any() {
            p.discard_changes();
            p.track.tick += 1;
            p.sync_velocity = false;
            return;
        }
        self.to_audience(Audience::of(p.track.observers), || self.proj_send_to_observers(p));
    }

    /// What changed since the last send, to the players being sent to (those holding it).
    fn proj_send_to_observers(&self, p: &mut Proj) {
        let dirty = p.meta.iter().any(|s| s.2);
        let interval = p.kind.interval();
        if p.needs_sync || p.track.tick % interval == 0 || dirty {
            let yaw = pack_degrees(p.yaw);
            let pitch = pack_degrees(p.pitch);
            let rot = (i32::from(yaw) - i32::from(p.track.last_yaw)).abs() >= 1
                || (i32::from(pitch) - i32::from(p.track.last_pitch)).abs() >= 1;
            // Seated on something: its clients place it, only its rotation is sent, and the first
            // send after it gets off is a full one.
            let riding = self.rides.carried(p.id);
            if riding {
                (p.track.base, p.track.last_vel, p.track.teleport_delay) = (p.pos, p.vel, 400);
            }
            p.track.teleport_delay += 1;
            let d = [p.pos[0] - p.track.base[0], p.pos[1] - p.track.base[1], p.pos[2] - p.track.base[2]];
            let changed = d[0] * d[0] + d[1] * d[1] + d[2] * d[2] >= f64::from(7.629_394_5e-6f32);
            let arrow = p.kind.arrow_like();
            let (send_pos, send_rot) = if riding {
                (false, rot)
            } else if arrow {
                (true, true)
            } else {
                (changed || p.track.tick % 60 == 0, rot)
            };
            let full = !riding && (p.track.teleport_delay > 400 || p.track.was_on_ground != p.on_ground);
            let sync = |s: &Server, p: &Proj| {
                let ps = PositionSync {
                    id: p.id,
                    path: PositionPath::straight(p.pos),
                    yaw: p.yaw,
                    pitch: p.pitch,
                    head_yaw: 0.0,
                    on_ground: p.on_ground,
                };
                let _ = s.send(Event::Entity(EntityEvent::Sync(ps)));
            };
            // Velocity before the movement packet (game order).
            let v = p.vel;
            if (p.needs_sync || p.kind.sends_velocity()) && crate::mobs::track::velocity_changed(p.track.last_vel, v) {
                p.track.last_vel = v;
                let _ = self.send(Event::Entity(EntityEvent::Motion { id: p.id, velocity: lp_quantize(v) }));
                if p.kind.hurting() {
                    let power = rc_client::misc::Misc::ProjectilePower { id: p.id, power: p.accel };
                    let _ = self.send(Event::Misc(power));
                }
            }
            let (mut sent_pos, mut sent_rot) = (false, false);
            if full {
                p.track.was_on_ground = p.on_ground;
                p.track.teleport_delay = 0;
                sync(self, p);
                (sent_pos, sent_rot) = (true, true);
            } else if send_pos {
                let e = [
                    enc(p.pos[0]) - enc(p.track.base[0]),
                    enc(p.pos[1]) - enc(p.track.base[1]),
                    enc(p.pos[2]) - enc(p.track.base[2]),
                ];
                if e.iter().any(|v| !(-32768..=32767).contains(v)) {
                    sync(self, p);
                    sent_rot = true;
                } else {
                    let mv = Move {
                        id: p.id,
                        on_ground: p.on_ground,
                        delta: Some(Delta::Linear([e[0] as i16, e[1] as i16, e[2] as i16])),
                        rot: send_rot.then(|| (unpack(yaw), unpack(pitch))),
                    };
                    let _ = self.send(Event::Entity(EntityEvent::Move(mv)));
                    sent_rot = send_rot;
                }
                sent_pos = true;
            } else if send_rot {
                let mv =
                    Move { id: p.id, on_ground: p.on_ground, delta: None, rot: Some((unpack(yaw), unpack(pitch))) };
                let _ = self.send(Event::Entity(EntityEvent::Move(mv)));
                sent_rot = true;
            }
            let values = p.take_dirty();
            if !values.is_empty() {
                let _ = self.send(Event::Entity(EntityEvent::Data { id: p.id, values }));
            }
            if sent_pos {
                p.track.base = p.pos;
            }
            if sent_rot {
                p.track.last_yaw = yaw;
                p.track.last_pitch = pitch;
            }
            p.needs_sync = false;
        }
        p.track.tick += 1;
        // Marked hurt: its velocity as is, after the tracking.
        if std::mem::take(&mut p.sync_velocity) {
            let _ = self.send(Event::Entity(EntityEvent::Motion { id: p.id, velocity: lp_quantize(p.vel) }));
        }
    }

    /// The open world's projectiles, clouds and bobber as their own walk (tests), with the
    /// player's parts around them: pickup and tracking.
    #[cfg(test)]
    pub(crate) fn projectiles_tick(&mut self) {
        crate::server::phase("projectiles");
        use crate::walk::{Fam, bit};
        self.proj_restore_pearls();
        // Frozen (`tick freeze`): projectiles, clouds and floats wait.
        let runs = self.cmd.ticking.runs();
        let mask = if runs { bit(Fam::Proj) | bit(Fam::Cloud) | bit(Fam::Hook) } else { 0 };
        self.walk_alone(mask, move |s| s.proj_pre(runs), |s| {
            s.proj_post(true);
            s.proj_track();
        });
    }

    /// Before the entity walk: who sees each projectile (what it changes goes after the walk,
    /// `proj_track`), then the chunks ahead
    /// of the players' flying pearls. The player's own projectile state (cooldowns, stuck arrows,
    /// gliding, item in use) ticks after the walk (`proj_post`).
    pub(crate) fn proj_pre(&mut self, runs: bool) {
        self.proj_show();
        if runs {
            self.load_pearl_chunks(); // G3-F13: a pearl beyond the loaded chunks keeps flying
        }
    }

    /// Before the walk: who sees each projectile.
    pub(crate) fn proj_show(&mut self) {
        let mut list = std::mem::take(&mut self.proj.list);
        for p in &mut list {
            self.proj_update_observers(p);
        }
        self.proj.list = list;
    }

    /// Network tracking once the world has ticked, like the official server.
    pub(crate) fn proj_track(&mut self) {
        let mut list = std::mem::take(&mut self.proj.list);
        for p in list.iter_mut().filter(|p| !p.removed) {
            self.proj_send_changes(p);
        }
        let added = std::mem::take(&mut self.proj.list);
        list.extend(added);
        self.proj.list = list;
    }

    /// After the entity walk: removed clouds, the player's own part (item cooldowns, use, stuck
    /// arrows, gliding: its tick comes after the world, so what the walk sets this tick counts
    /// down from the next one), its pickups and spin attack, removed projectiles. `with_player`
    /// false: a world the installed player is absent from, without its parts.
    pub(crate) fn proj_post(&mut self, with_player: bool) {
        self.clouds_post();
        if with_player {
            self.proj_player_tick();
            self.proj_player_touch();
            self.spin_attack_tick();
        }
        self.proj_retain();
    }

    /// Emptied bobber slots leave the list (after the walk, which reads the slots by index).
    pub(crate) fn hooks_retain(&mut self) {
        self.proj.hooks.retain(Option::is_some);
    }


    /// Chunks around the flying pearls of players (host or guest) within the radius of the
    /// pearl's ticket (2), read from disk or put into generation ahead of the pearl, so that it
    /// finds its next chunk ready instead of stopping at each one (a projectile whose chunk is
    /// not ready does not tick). Its own chunk is read now if missing; the rest goes to the read
    /// thread when it runs (`RUSTCRAFT_OPT_ASYNC_LOAD`), otherwise is read now like the view.
    /// What the ticket simulates (entities of its chunk, blocks one chunk around, 40 ticks after
    /// its last renewal) is `Projs::tickets`, read by the chunk tests.
    pub(crate) fn load_pearl_chunks(&mut self) {
        let centre = |p: &Proj| ((p.pos[0].floor() as i32) >> 4, (p.pos[2].floor() as i32) >> 4);
        // Every chunk of every pearl's ring (its own included) already there: nothing to load,
        // and no list built (a pearl flies over loaded chunks most ticks).
        let missing = |(cx, cz): (i32, i32)| {
            (-2..=2).any(|dx| (-2..=2).any(|dz| !self.chunks.contains_key(&(cx + dx, cz + dz))))
        };
        if !self.proj.list.iter().any(|p| !p.removed && self.player_pearl(p) && missing(centre(p))) {
            return;
        }
        let centres: Vec<(i32, i32)> = self
            .proj
            .list
            .iter()
            .filter(|p| !p.removed && self.player_pearl(p))
            .map(centre)
            .collect();
        if centres.is_empty() {
            return;
        }
        let own: Vec<(i32, i32)> = centres.iter().copied().filter(|c| !self.chunks.contains_key(c)).collect();
        if !own.is_empty() {
            self.ensure_loaded(&own);
        }
        let mut ring: Vec<(i32, i32)> = Vec::new();
        for &(cx, cz) in &centres {
            for c in (-2..=2).flat_map(|dx| (-2..=2).map(move |dz| (cx + dx, cz + dz))) {
                if !self.chunks.contains_key(&c) && !ring.contains(&c) {
                    ring.push(c);
                }
            }
        }
        let ring = self.chunks_to_read(&ring);
        if ring.is_empty() {
            return;
        }
        // Another world than the host's reads now: the read thread serves one dimension at a
        // time (the host's).
        let host_world = self.dims.home.is_none() && self.works_in_host_world();
        match &mut self.loader {
            Some(l) if crate::loader::async_on() && host_world => l.want(&self.dim, &ring),
            _ => self.ensure_loaded(&ring),
        }
    }

    /// Ender pearl thrown by a player (host or guest): it carries the pearl's ticket.
    fn player_pearl(&self, p: &Proj) -> bool {
        let Some(o) = p.owner.filter(|_| p.kind == PKind::EnderPearl) else { return false };
        o == self.uuid
            || self.lan.as_ref().is_some_and(|l| l.guests.iter().any(|g| g.ctx.as_ref().is_some_and(|c| c.uuid == o)))
    }

    /// End of a living pearl's tick: its timer counts down, and at 0 or on entering another
    /// chunk, a pearl of a connected player (dead or alive) renews its ticket where it is now;
    /// the timer restarts at 39 (the ticket's 40 ticks minus this one).
    fn pearl_ticket_tick(&mut self, p: &mut Proj, before: (i32, i32)) {
        p.ticket_timer -= 1;
        let now = ((p.pos[0].floor() as i32) >> 4, (p.pos[2].floor() as i32) >> 4);
        if (p.ticket_timer <= 0 || before != now) && self.player_pearl(p) {
            self.proj.pearl_ticket(now, false);
            if before != now {
                self.generation_follows_tickets();
            }
            p.ticket_timer = i64::from(PEARL_TICKET_TIMEOUT) - 1;
        }
    }

    /// Projectile of slot `i`, at its rank in the entity walk. The list stays in place: during
    /// a projectile's tick, the others stay findable by identifier (bullets hit by an arrow or
    /// by the explosion of a fireball). Projectiles added during the walk (crossbow rockets…) go
    /// at the end and wait for the next one.
    pub(crate) fn proj_visit(&mut self, i: usize) {
        let Some(slot) = self.proj.list.get(i).filter(|p| !p.removed) else { return };
        // G3-F13: outside a "ticking entities" chunk (or one not loaded), it waits; a player's
        // pearl ticks in the chunks of its own ticket (L9-TICK).
        let (ticking, mut rank) = (self.entity_ticks_at(slot.pos), slot.rank);
        let meet = self.meet(&mut rank, ticking, crate::walk::Fam::Proj);
        self.proj.list[i].rank = rank;
        if meet != crate::walk::Meet::Tick {
            return;
        }
        self.proj.list[i].common.count_down();
        // Local network: the projectile of another player of this world ticks with them
        // installed, its owner being "the player" (credits, the pearl's teleport, the boost).
        match self.other_owner_seat_here(self.proj.list[i].owner) {
            Some(seat) => {
                let walk_player = self.installed_seat();
                self.switch_installed_player(seat);
                self.proj_tick_in_slot(i);
                self.switch_installed_player(walk_player);
            }
            None => self.proj_tick_in_slot(i),
        }
    }

    /// The tick of the projectile of slot `i`, met by the entity walk.
    fn proj_tick_in_slot(&mut self, i: usize) {
        let paths = ProjectilePaths::current();
        let mut p = self.take_for_tick(i, paths);
        let id = p.id;
        p.tick_count += 1;
        p.old_pos = p.pos;
        let before = ((p.pos[0].floor() as i32) >> 4, (p.pos[2].floor() as i32) >> 4);
        self.proj_tick(&mut p);
        trace(&p);
        // List replaced during the tick (dimension change): the slot, parked with its world, still
        // gets the result of the tick, as the game's projectile keeps it.
        let Some(slot) = self.proj.list.get(i).filter(|s| s.id == id) else {
            if paths.sabotage != Sabotage::SlotNotWrittenBackAfterListChange {
                self.write_back_after_list_change(p);
            }
            return;
        };
        // Destroyed by another during its own tick (explosion it caused).
        p.removed |= slot.removed;
        self.proj_take_commanded(&mut p);
        // L9-TICK: a pearl still alive after its tick renews its ticket.
        if p.kind == PKind::EnderPearl && !p.removed {
            self.pearl_ticket_tick(&mut p, before);
        }
        self.proj.list[i] = p;
    }

    /// `act` on the projectile of slot `i` taken out of its slot like for its tick (a piston that
    /// pushes it), then written back, keeping a removal made meanwhile by another.
    pub(crate) fn with_projectile_out_of_slot(&mut self, i: usize, act: impl FnOnce(&mut Server, &mut Proj)) {
        let mut p = self.take_for_tick(i, ProjectilePaths::current());
        let id = p.id;
        act(self, &mut p);
        self.proj_take_commanded(&mut p);
        match self.proj.list.get(i).filter(|s| s.id == id) {
            Some(slot) => {
                p.removed |= slot.removed;
                self.proj.list[i] = p;
            }
            None => self.write_back_after_list_change(p),
        }
    }

    /// The projectile of slot `i`, out of its slot for its tick. With its heavy fields taken, the
    /// slot keeps a light copy (no stack, no data) that the others read during the tick
    /// (identifier, position, kind, removed flag, tags and name), as they read the full copy
    /// before.
    fn take_for_tick(&mut self, i: usize, paths: ProjectilePaths) -> Proj {
        use crate::common_fields::OwnTick;
        self.proj.own_tick_slot = i;
        let slot = &mut self.proj.list[i];
        if !paths.take_heavy_fields {
            let p = slot.clone();
            slot.own_tick = OwnTick::DURING;
            return p;
        }
        let heavy = slot.take_heavy_fields();
        // The slot holds no heap data any more: this copy allocates nothing.
        let mut p = slot.clone();
        slot.own_tick = OwnTick::DURING;
        p.put_heavy_fields(heavy);
        p
    }

    /// Slot of `p` while its own tick works on the copy `p`.
    fn proj_own_slot(&mut self, p: &Proj) -> Option<&mut Proj> {
        let i = self.proj.own_tick_slot;
        self.proj.list.get_mut(i).filter(|s| s.id == p.id && s.own_tick.is_on())
    }

    /// Part `f` of the tick of `p` that may earn an advancement, whose reward function runs at once:
    /// its commands find `p` as it is now (position, stack), and what they change of it stays.
    pub(crate) fn proj_shown_to_commands<T>(&mut self, p: &mut Proj, f: impl FnOnce(&mut Server, &mut Proj) -> T) -> T {
        // Without a function, nothing runs a command there.
        if self.cmd.functions.is_empty() {
            return f(self, p);
        }
        self.proj_take_commanded(p);
        if let Some(slot) = self.proj_own_slot(p) {
            let own_tick = std::mem::take(&mut slot.own_tick);
            let removed = slot.removed || p.removed;
            *slot = Proj { own_tick, removed, ..p.clone() };
        }
        let r = f(self, p);
        self.proj_take_commanded(p);
        r
    }

    /// What commands changed of `p` in its slot since its tick began goes on with `p`.
    fn proj_take_commanded(&mut self, p: &mut Proj) {
        if let Some(c) = self.proj_own_slot(p).and_then(|s| s.own_tick.take()) {
            self.proj_commanded(p, c);
        }
    }

    fn proj_commanded(&mut self, p: &mut Proj, mut c: crate::common_fields::Commanded) {
        if let Some(kept) = c.kept.take() {
            p.set_kept(kept);
        }
        if let Some(at) = c.place {
            (p.pos, p.old_pos, p.vel, p.on_ground) = (at.pos, at.pos, at.vel, at.on_ground);
            [p.yaw, p.pitch] = at.rot;
        }
        if let Some(item) = c.item.take() {
            let (item, shown) = self.proj_item_shown(p.kind, item);
            p.put_item(item, shown);
        }
        if !c.data.is_empty() {
            let n = c.over(self.proj_to_nbt(p));
            if let Some(read) = self.proj_reread(p, &n) {
                *p = read;
            }
        }
    }

    /// After a dimension change during its tick, the slot of `p` (parked with its world, or still
    /// in the active list) gets the whole result of the tick, as on an ordinary tick. Two fields
    /// stay the slot's: its tracking, which the dimension change cleared (otherwise the arrow
    /// would never be paired again), and a removal made by another during the tick.
    fn write_back_after_list_change(&mut self, mut p: Proj) {
        let parked = self.dims.parked.iter_mut().flat_map(|w| w.proj.list.iter_mut());
        let changes = self.proj.list.iter_mut().chain(parked).find(|s| s.id == p.id).and_then(|s| s.own_tick.take());
        if let Some(c) = changes {
            self.proj_commanded(&mut p, c);
        }
        let parked = self.dims.parked.iter_mut().flat_map(|w| w.proj.list.iter_mut());
        if let Some(slot) = self.proj.list.iter_mut().chain(parked).find(|s| s.id == p.id) {
            std::mem::swap(&mut p.track, &mut slot.track);
            p.removed |= slot.removed;
            *slot = p;
        }
    }

    /// Removed projectiles: taken off the list, forgotten by the client that saw them.
    pub(crate) fn proj_retain(&mut self) {
        let mut list = std::mem::take(&mut self.proj.list);
        let mut gone = Vec::new();
        for p in list.iter_mut() {
            if p.removed {
                gone.push((p.id, p.track.observers));
            }
        }
        if self.cmd.scores.has_entries() {
            for p in list.iter().filter(|p| p.removed) {
                self.entity_scores_removed(p.uuid);
            }
        }
        list.retain(|p| !p.removed);
        let added = std::mem::take(&mut self.proj.list);
        list.extend(added);
        self.proj.list = list;
        self.tell_gone(&gone);
    }

    /// Player state tied to projectiles: cooldowns, stuck arrows, gliding, use.
    pub(crate) fn proj_player_tick(&mut self) {
        let pp = &mut self.proj_player;
        pp.ticks += 1;
        let now = pp.ticks;
        // Expired cooldown: removed, and its end announced to the player (duration 0) to clear the veil.
        // The test first: no allocation at the ordinary tick.
        if pp.cooldowns.iter().any(|c| c.2 <= now) {
            let mut ended = Vec::new();
            pp.cooldowns.retain(|c| {
                let keep = c.2 > now;
                if !keep {
                    ended.push(c.0.clone());
                }
                keep
            });
            for group in ended {
                let _ = self.send(rc_client::Event::Cooldown { group, ticks: 0 });
            }
        }
        let pp = &mut self.proj_player;
        if pp.arrow_count > 0 {
            if pp.arrow_remove <= 0 {
                pp.arrow_remove = 20 * (30 - pp.arrow_count);
            }
            pp.arrow_remove -= 1;
            if pp.arrow_remove <= 0 {
                pp.arrow_count -= 1;
                let c = pp.arrow_count;
                let _ = self
                    .send(Event::Entity(EntityEvent::Data { id: self.player_id, values: vec![(12, Meta::Int(c))] }));
            }
        }
        if self.life.vit.dead {
            self.proj_player.arrow_count = 0;
            self.proj_player.fall_flying = false;
        }
        self.fall_flying_tick();
        self.proj_use_tick();
    }

    /// Movement the server knows of the player until its client's next tick without one: its own,
    /// or that of the vehicle it steers.
    pub(crate) fn note_known_movement(&mut self, delta: [f64; 3]) {
        self.proj_player.known_move = delta;
        self.proj_player.moved_this_tick = true;
    }

    /// Movement received from the client on foot. Riding, the packet only turns the player: what
    /// its vehicle's packet told stays known.
    pub(crate) fn proj_known_move(&mut self, before: [f64; 3]) {
        if self.player_riding_any() {
            return;
        }
        self.note_known_movement([self.pos[0] - before[0], self.pos[1] - before[1], self.pos[2] - before[2]]);
        if self.on_ground {
            self.proj_player.fall_flying = false;
        }
    }

    /// End of the client's tick: with no movement received, known movement zero.
    pub(crate) fn proj_tick_end(&mut self) {
        if !self.proj_player.moved_this_tick {
            self.proj_player.known_move = [0.0; 3];
        }
        self.proj_player.moved_this_tick = false;
    }

    /// A projectile of `kind` hitting in a test, nobody behind it.
    #[cfg(test)]
    pub(crate) fn test_proj(&mut self, kind: PKind) -> Proj {
        let item = Stack { id: kind.default_item().into(), count: 1, components: None };
        Proj::new(kind, self.proj_new_id(), self.pos, item)
    }

    /// One tick of a projectile according to its kind.
    fn proj_tick(&mut self, p: &mut Proj) {
        match p.kind {
            k if k.arrow_like() => self.arrow_tick(p),
            PKind::Firework => self.firework_tick(p),
            k if k.hurting() => self.fireball_tick(p),
            PKind::ShulkerBullet => self.shulker_bullet_tick(p), // F15
            PKind::EnderPearl => self.pearl_tick(p),
            PKind::EyeOfEnder => self.eye_tick(p), // G5-F10
            PKind::LlamaSpit => self.llama_spit_tick(p),
            _ => self.throwable_tick(p),
        }
    }

    /// The player touches the stuck arrows (the pickup area of the items).
    pub(crate) fn proj_player_touch(&mut self) {
        if self.life.vit.dead || self.game_mode == 3 || self.player_is_hidden() {
            return;
        }
        let reach = self.player_pickup_area();
        let mut list = std::mem::take(&mut self.proj.list);
        let mut changed = false;
        for p in list.iter_mut().filter(|p| !p.removed && p.kind.arrow_like()) {
            if !p.bbox().intersects(&reach) || !(p.in_ground || p.no_physics) || p.shake > 0 {
                continue;
            }
            // Trident: only its owner (or no owner).
            if p.kind == PKind::Trident && p.owner.is_some_and(|u| u != self.uuid) {
                continue;
            }
            let creative = self.game_mode == 1;
            let ok = match p.pickup {
                Pickup::Disallowed => false,
                Pickup::Allowed => self.proj_give(p.item.clone()),
                Pickup::CreativeOnly => creative,
            } || (p.kind == PKind::Trident
                && p.no_physics
                && p.owner == Some(self.uuid)
                && self.proj_give(p.item.clone()));
            if ok {
                let _ = self.send(Event::Misc(rc_client::misc::Misc::Take {
                    item: p.id,
                    collector: self.player_id,
                    amount: 1,
                }));
                p.removed = true;
                changed = true;
            }
        }
        list.extend(std::mem::take(&mut self.proj.list));
        self.proj.list = list;
        if changed {
            self.broadcast_menus();
        }
    }

    /// Adding an item to the inventory of a whole stack; true if everything fit.
    pub(crate) fn proj_give(&mut self, s: Stack) -> bool {
        let creative = self.game_mode == 1;
        let held = self.held as usize;
        self.pickup_into_inventory(s, creative, held).is_none()
    }
}
