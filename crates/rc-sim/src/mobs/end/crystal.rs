//! End crystals: fire maintained under the crystal during a fight, destruction at the
//! slightest hit (except from the dragon, or invulnerable ones outside a creative player) with a
//! power-6 explosion (unless destroyed by an explosion), fight notified; synchronized beam and
//! base; placing by the item (obsidian or bedrock, free space) which attempts the dragon
//! respawn. Nothing moves it but what pushes it (piston, opening shulker or shulker box): it stays
//! where it was put, and the push itself sends nothing (the client replays it).

use rc_client::{EntityEvent, Event};
use rc_proto::nbt::Nbt;
use rc_proto_v777::entity::{AddEntity, Meta};

use super::super::mob::Ent;
use rc_physics::Aabb;
use crate::nbtio::{self, int};
use crate::server::Server;

#[derive(Debug, Clone)]
pub struct Crystal {
    pub id: i32,
    pub uuid: u128,
    pub pos: [f64; 3],
    /// Velocity (`Motion`): given by a wind burst or a slime block, kept and saved, never applied
    /// by its own tick.
    pub vel: [f64; 3],
    /// Resting on something: only a push downward puts it there.
    pub on_ground: bool,
    /// Piston pushes of the tick (their cap).
    pub piston: rc_physics::piston::PistonDeltas,
    /// Slowdown of the cobweb or powder snow it stands in, for the next push.
    stuck: [f64; 3],
    /// Network tracking: position and velocity last sent, which are also those a new observer is
    /// given.
    pub(crate) track: super::super::track::Tracker,
    pub yaw: f32,
    /// Beam target (`beam_target`).
    pub beam: Option<[i32; 3]>,
    pub show_bottom: bool,
    /// Permanent invulnerability (`Invulnerable`, respawn crystals).
    pub invulnerable: bool,
    pub time: i32,
    pub removed: bool,
    pub seen: bool,
    meta_dirty: bool,
    nbt: Nbt,
    /// Rank in the entity walk (`walk::next_rank`), stamped when it enters the list.
    pub(crate) rank: u64,
}

impl Crystal {
    pub fn new(id: i32, uuid: u128, pos: [f64; 3], yaw: f32) -> Crystal {
        Crystal {
            id,
            uuid,
            pos,
            vel: [0.0; 3],
            on_ground: false,
            piston: rc_physics::piston::PistonDeltas::default(),
            stuck: [0.0; 3],
            track: super::super::track::Tracker::default(),
            yaw,
            beam: None,
            show_bottom: true,
            invulnerable: false,
            time: 0,
            removed: false,
            seen: false,
            meta_dirty: false,
            nbt: Nbt::Compound(Vec::new()),
            rank: crate::walk::next_rank(),
        }
    }

    pub fn load(id: i32, e: &Nbt) -> Crystal {
        let pos = nbtio::f64s::<3>(e.get("Pos")).unwrap_or_default();
        let [yaw, _] = nbtio::f32s::<2>(e.get("Rotation")).unwrap_or_default();
        let mut c = Crystal::new(id, nbtio::uuid(e.get("UUID")).unwrap_or(0), pos, yaw);
        // Each component beyond 10 in absolute value is read as 0, like any entity.
        c.vel = nbtio::motion(e.get("Motion")).unwrap_or_default();
        c.beam = match e.get("beam_target") {
            Some(Nbt::IntArray(a)) if a.len() == 3 => Some([a[0], a[1], a[2]]),
            _ => None,
        };
        c.show_bottom = int(e, "ShowBottom").is_none_or(|v| v != 0);
        c.invulnerable = int(e, "Invulnerable").is_some_and(|v| v != 0);
        c.on_ground = int(e, "OnGround").is_some_and(|v| v != 0);
        c.nbt = e.clone();
        c
    }

    pub fn save(&self) -> Nbt {
        let mut e = self.nbt.clone();
        let dbl = |v: [f64; 3]| Nbt::List(v.iter().map(|&x| Nbt::Double(x)).collect());
        nbtio::set(&mut e, "id", Nbt::String("minecraft:end_crystal".into()));
        nbtio::set(&mut e, "Pos", dbl(self.pos));
        nbtio::set(&mut e, "Motion", dbl(self.vel));
        nbtio::set(&mut e, "Rotation", Nbt::List(vec![Nbt::Float(self.yaw), Nbt::Float(0.0)]));
        nbtio::set(&mut e, "UUID", nbtio::uuid_nbt(self.uuid));
        nbtio::set(&mut e, "Invulnerable", Nbt::Byte(i8::from(self.invulnerable)));
        // As loaded until a push changes it: the compound read keeps its own field.
        if self.on_ground != int(&e, "OnGround").is_some_and(|v| v != 0) {
            nbtio::set(&mut e, "OnGround", Nbt::Byte(i8::from(self.on_ground)));
        }
        match self.beam {
            Some(b) => nbtio::set(&mut e, "beam_target", Nbt::IntArray(b.to_vec())),
            None => nbtio::remove(&mut e, "beam_target"),
        }
        nbtio::set(&mut e, "ShowBottom", Nbt::Byte(i8::from(self.show_bottom)));
        e
    }

    /// Everything `save` reads besides the compound kept from the load (which never changes
    /// after it). Floats are kept by their bits so that -0.0 against 0.0 or a NaN payload count
    /// as a change, exactly like the saved doubles.
    pub(crate) fn saved_fields(&self) -> SavedFields {
        SavedFields {
            id: self.id,
            uuid: self.uuid,
            pos: self.pos.map(f64::to_bits),
            vel: self.vel.map(f64::to_bits),
            yaw: self.yaw.to_bits(),
            invulnerable: self.invulnerable,
            on_ground: self.on_ground,
            beam: self.beam,
            show_bottom: self.show_bottom,
        }
    }

    /// 2 × 2 box.
    pub fn bbox(&self) -> rc_physics::Aabb {
        let p = self.pos;
        rc_physics::Aabb { min: [p[0] - 1.0, p[1], p[2] - 1.0], max: [p[0] + 1.0, p[1] + 2.0, p[2] + 1.0] }
    }

    pub fn block_pos(&self) -> [i32; 3] {
        super::super::mth::block_of(self.pos)
    }

    pub fn set_beam(&mut self, b: Option<[i32; 3]>) {
        if self.beam != b {
            self.beam = b;
            self.meta_dirty = true;
        }
    }
}

/// The fields a crystal's saved compound is built from (see `Crystal::saved_fields`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SavedFields {
    id: i32,
    uuid: u128,
    pos: [u64; 3],
    vel: [u64; 3],
    yaw: u32,
    invulnerable: bool,
    on_ground: bool,
    beam: Option<[i32; 3]>,
    show_bottom: bool,
}

/// Compounds of the living crystals, in list order, every one rebuilt.
pub(crate) fn rebuild_snapshots(crystals: &[Crystal]) -> Vec<(i32, Nbt)> {
    crystals.iter().filter(|c| !c.removed).map(|c| (c.id, c.save())).collect()
}

/// Same list as `rebuild_snapshots`, but an entry is rebuilt only when its crystal's saved
/// fields differ from those it was built from (`fields`, kept side by side with `snapshots`).
/// An unchanged End reuses every compound: no allocation, about ten comparisons per crystal.
/// Returns how many entries were rebuilt.
pub(crate) fn refresh_snapshots(
    crystals: &[Crystal],
    snapshots: &mut Vec<(i32, Nbt)>,
    fields: &mut Vec<SavedFields>,
) -> usize {
    let (mut kept, mut rebuilt) = (0, 0);
    for c in crystals.iter().filter(|c| !c.removed) {
        let now = c.saved_fields();
        if fields.get(kept) != Some(&now) {
            rebuilt += 1;
            let entry = (c.id, c.save());
            if kept < snapshots.len() {
                snapshots[kept] = entry;
                fields[kept] = now;
            } else {
                snapshots.push(entry);
                fields.push(now);
            }
        }
        kept += 1;
    }
    snapshots.truncate(kept);
    fields.truncate(kept);
    rebuilt
}

/// `RUSTCRAFT_OPT_CRYSTAL_SNAPSHOT_REUSE=0`: the crystal compounds are rebuilt every tick.
pub(crate) fn snapshot_reuse_enabled() -> bool {
    rc_data::opt_switch!("RUSTCRAFT_OPT_CRYSTAL_SNAPSHOT_REUSE")
}

/// `RUSTCRAFT_OPT_CRYSTAL_TRACKING_SKIP_EMPTY=0`: the crystal tracking runs its whole pass
/// even without any crystal.
fn tracking_skip_empty_enabled() -> bool {
    rc_data::opt_switch!("RUSTCRAFT_OPT_CRYSTAL_TRACKING_SKIP_EMPTY")
}

impl Server {
    /// Crystal of slot `i`, at its rank in the entity walk: the blocks it stands in, then fire
    /// under the crystal during a fight (air cell).
    pub(crate) fn crystal_visit(&mut self, i: usize) {
        let Some(c) = self.mobs.end.crystals.get(i).filter(|c| !c.removed) else { return };
        // A crystal outside a "ticking entities" chunk waits (age included).
        let (ticking, mut rank) = (self.entity_ticks_at(c.pos), c.rank);
        let meet = self.meet(&mut rank, ticking, crate::walk::Fam::Crystal);
        let c = &mut self.mobs.end.crystals[i];
        c.rank = rank;
        if meet != crate::walk::Meet::Tick {
            return;
        }
        c.time += 1;
        let (id, pos) = (c.id, c.pos);
        self.crystal_block_effects(id, pos);
        if self.mobs.end.fight.is_none() || self.mobs.end.crystals.get(i).is_none_or(|c| c.removed) {
            return;
        }
        // Its chunk is loaded (ticking test above).
        let p = super::super::mth::block_of(pos);
        if self.is_air(p) {
            let f = self.fire_state_for(p);
            self.set_block(p, f, crate::blocks::flag::ALL);
        }
    }

    /// The living crystals touching `area`, by identifier.
    pub(crate) fn crystals_touching(&self, area: &Aabb) -> Vec<i32> {
        self.mobs.end.crystals.iter().filter(|c| !c.removed && c.bbox().intersects(area)).map(|c| c.id).collect()
    }

    /// Living crystal `id`.
    pub(crate) fn crystal(&self, id: i32) -> Option<&Crystal> {
        self.mobs.end.crystals.iter().find(|c| c.id == id && !c.removed)
    }

    fn crystal_mut(&mut self, id: i32) -> Option<&mut Crystal> {
        self.mobs.end.crystals.iter_mut().find(|c| c.id == id && !c.removed)
    }

    /// Slime block in motion: the velocity is kept, nothing ever applies it nor sends it.
    pub(crate) fn crystal_launch(&mut self, id: i32, axis: usize, v: f64) {
        if let Some(c) = self.crystal_mut(id) {
            c.vel[axis] = v;
        }
    }

    /// Piston push of crystal `id`: its own cap of the tick, its collisions, then the blocks the
    /// push crossed, even when the cap brings it to zero.
    pub(crate) fn crystal_piston_move(&mut self, id: i32, d: [f64; 3]) {
        let time = self.time;
        let Some(c) = self.crystal_mut(id) else { return };
        let (from, d) = (c.pos, c.piston.limit(time, d));
        if d != [0.0; 3] {
            self.crystal_move(id, d, true);
        }
        self.crystal_block_effects(id, from);
    }

    /// A movement of crystal `id` by `d` with its collisions, no step up. A slowdown (cobweb,
    /// powder snow) is used up: it does not reduce a piston's push, and clears the velocity.
    pub(crate) fn crystal_move(&mut self, id: i32, d: [f64; 3], piston: bool) {
        let Some(c) = self.crystal(id) else { return };
        let (pos, bbox, on_ground, stuck) = (c.pos, c.bbox(), c.on_ground, c.stuck);
        let length = |v: [f64; 3]| v.iter().map(|x| x * x).sum::<f64>();
        let caught = length(stuck) > 1.0e-7;
        let d = if caught && !piston { std::array::from_fn(|i| d[i] * stuck[i]) } else { d };
        let world = self.world_for_room(Self::room_for_object(id, pos));
        let moved = rc_physics::collide::resolve(&world, &bbox, d, on_ground, 0.0);
        let Some(c) = self.crystal_mut(id) else { return };
        if caught {
            (c.stuck, c.vel) = ([0.0; 3], [0.0; 3]);
        }
        if length(moved) > 1.0e-7 || length(d) - length(moved) < 1.0e-7 {
            c.pos = std::array::from_fn(|i| pos[i] + moved[i]);
        }
        c.on_ground = d[1] < 0.0 && moved[1] != d[1];
        for i in 0..3 {
            if (moved[i] - d[i]).abs() >= f64::from(1.0e-5f32) {
                c.vel[i] = 0.0;
            }
        }
    }

    /// The blocks crystal `id` rests on and those between `from` and where it is: redstone ore and
    /// sculk sensors under it, plates, tripwires, cobwebs and powder snow, a cactus (which hurts
    /// it, so it explodes). Fire and lava do nothing to it. Not reproduced: what only changes the
    /// velocity it never uses (honey, bubble columns).
    fn crystal_block_effects(&mut self, id: i32, from: [f64; 3]) {
        use crate::mobs::recent::vibration::Src;
        let Some(c) = self.crystal(id) else { return };
        let (pos, on_ground, bbox) = (c.pos, c.on_ground, c.bbox());
        if on_ground {
            let support = rc_physics::support_of(&self.world(), &bbox, pos).unwrap_or_else(|| super::super::mth::block_of(pos));
            let under = [support[0], (pos[1] - f64::from(0.2f32)).floor() as i32, support[2]];
            self.object_step_on((under, self.st(under)), pos, || Src::Other);
        }
        let (half, height) = (1.0, 2.0);
        self.contact_triggers(from, pos, half, height, on_ground, Src::Other);
        let cells = self.contact_cells(from, pos, half, height, false);
        let (cactus, powder_snow) = (self.bs.t.id.cactus, self.bs.t.id.powder_snow);
        let (mut hurt, mut stuck) = (false, None);
        for &(p, ..) in &cells {
            let state = self.get(p);
            let block = self.view().block(state);
            if block == cactus {
                hurt = true;
            } else if self.contact_kind(state) == crate::contact::WEB {
                stuck = Some([0.25, f64::from(0.05f32), 0.25]);
            } else if block == powder_snow {
                stuck = Some([f64::from(0.9f32), 1.5, f64::from(0.9f32)]);
            }
        }
        self.contact.cells = cells;
        if let Some(k) = stuck
            && let Some(c) = self.crystal_mut(id)
        {
            c.stuck = k;
        }
        if hurt {
            self.crystal_hurt(id, "minecraft:cactus", None, false);
        }
    }

    /// Knockback alone of a burst (wind) on the crystals, × `mult`: kept in their velocity (a
    /// burst never moves a crystal, but it saves and sends it).
    pub(crate) fn crystals_blast_push(&mut self, center: [f64; 3], radius: f32, mult: f64) {
        let double = f64::from(radius * 2.0);
        for i in 0..self.mobs.end.crystals.len() {
            let c = &self.mobs.end.crystals[i];
            if c.removed {
                continue;
            }
            let dist = super::super::mth::dist2(c.pos, center).sqrt() / double;
            if dist > 1.0 {
                continue;
            }
            let eye = c.pos[1] + f64::from(2.0f32 * 0.85);
            let dir = super::super::mth::normalize([c.pos[0] - center[0], eye - center[1], c.pos[2] - center[2]]);
            let kp = (1.0 - dist) * f64::from(self.seen_percent(center, &c.bbox())) * mult;
            let c = &mut self.mobs.end.crystals[i];
            c.vel = [c.vel[0] + dir[0] * kp, c.vel[1] + dir[1] * kp, c.vel[2] + dir[2] * kp];
            c.track.needs_sync = true;
        }
    }

    /// New crystal.
    pub(crate) fn spawn_crystal(&mut self, pos: [f64; 3], yaw: f32, show_bottom: bool) -> i32 {
        self.next_entity += 1;
        let id = self.next_entity;
        let uuid = self.end_uuid();
        let mut c = Crystal::new(id, uuid, pos, yaw);
        c.show_bottom = show_bottom;
        self.mobs.end.crystals.push(c);
        id
    }

    /// Damage to a crystal; true if it lands.
    pub(crate) fn crystal_hurt(&mut self, id: i32, ty: &str, by: Option<Ent>, creative: bool) -> bool {
        let Some(i) = self.mobs.end.crystals.iter().position(|c| c.id == id && !c.removed) else { return false };
        let c = &self.mobs.end.crystals[i];
        // Invulnerable (except creative player or damage that bypasses),
        // fire-immune.
        let bypass = self.dmg_tag(ty, "minecraft:bypasses_invulnerability");
        if c.invulnerable && !bypass && !creative {
            return false;
        }
        if self.dmg_tag(ty, "minecraft:is_fire") {
            return false;
        }
        if let Some(Ent::Mob(mid)) = by
            && self.mob_ref(mid).is_some_and(|o| o.kind == super::super::species::Kind::EnderDragon)
        {
            return false;
        }
        let pos = c.pos;
        self.mobs.end.crystals[i].removed = true;
        if !self.dmg_tag(ty, "minecraft:is_explosion") {
            let ety = if by.is_some() { "minecraft:player_explosion" } else { "minecraft:explosion" };
            self.game_event_src("minecraft:explode", pos, Some(crate::mobs::recent::vibration::Src::Other), None);
            // Exploding entity type for the explosion criteria (`fall_after_explosion`), and the
            // crystal as the explosion's direct entity.
            self.prog.expl_cause_next = Some("minecraft:end_crystal");
            self.blast_direct_next(by, id, |s| s.mobs.end.crystals[i].save());
            self.explode_with(None, by, None, pos, 6.0, false, ety, super::super::explode::Blast::Block);
            self.prog.expl_cause_next = None;
        }
        self.fight_crystal_destroyed(id, by);
        true
    }

    /// Player hit on a crystal; true if the id is a crystal.
    pub(crate) fn crystal_attacked(&mut self, id: i32) -> bool {
        let Some(c) = self.mobs.end.crystals.iter().find(|c| c.id == id && !c.removed) else { return false };
        if self.game_mode == 3 || self.life.vit.dead {
            return true;
        }
        let (b, pos) = (c.bbox(), c.pos);
        let eye = [self.pos[0], self.player_eye_y(), self.pos[2]];
        let cl: [f64; 3] = std::array::from_fn(|k| eye[k].clamp(b.min[k], b.max[k]));
        if super::super::mth::dist2(eye, cl) >= 36.0 {
            return true;
        }
        self.mobs.attack_ticker = 0;
        let creative = self.game_mode == 1;
        // Damage source of the weapon (its type, the mace's smash).
        let weapon = self.player_weapon();
        let smash = weapon.as_ref().is_some_and(|w| w.id == crate::mace::MACE)
            && crate::mace::can_smash(self.life.vit.fall, self.proj_player.fall_flying);
        let ty = self.weapon_damage_type(weapon.as_ref(), smash, "minecraft:player_attack");
        if self.crystal_hurt(id, &ty, Some(Ent::Player), creative) {
            // Non-living target hit: the player forgets their last victim; the weapon's after-hit
            // effects still run (Wind Burst).
            self.set_last_hurt_mob(Some(Ent::Player), None);
            self.player_weapon_post_attack(crate::commands::ents::E::Other(id), pos, &ty, weapon.as_ref());
        }
        true
    }

    /// "End crystal" item used on a block; true if placed.
    pub(crate) fn crystal_item_use(&mut self, clicked: [i32; 3]) -> bool {
        let name = self.state_name(self.st(clicked));
        if name != "minecraft:obsidian" && name != "minecraft:bedrock" {
            return false;
        }
        let above = [clicked[0], clicked[1] + 1, clicked[2]];
        if !self.is_air(above) {
            return false;
        }
        let (x, y, z) = (f64::from(above[0]), f64::from(above[1]), f64::from(above[2]));
        let area = rc_physics::Aabb { min: [x, y, z], max: [x + 1.0, y + 2.0, z + 1.0] };
        let busy = self.mobs.list.iter().any(|o| !o.removed && o.touches(&area))
            || (self.game_mode != 3 && !self.life.vit.dead && self.player_aabb().intersects(&area))
            || self.mobs.end.crystals.iter().any(|c| !c.removed && c.bbox().intersects(&area))
            || self.life.drops.iter().any(|d| {
                let b = rc_physics::Aabb {
                    min: [d.pos[0] - 0.125, d.pos[1], d.pos[2] - 0.125],
                    max: [d.pos[0] + 0.125, d.pos[1] + 0.25, d.pos[2] + 0.125],
                };
                b.intersects(&area)
            });
        if busy {
            return false;
        }
        self.spawn_crystal([x + 0.5, y, z + 0.5], 0.0, false);
        self.fight_try_respawn();
        true
    }

    /// Whether the installed player's client is shown crystal `c` (range 16 chunks).
    fn crystal_visible(&self, c: &Crystal) -> bool {
        let range = (16.0f64 * 16.0).min(f64::from(self.view) * 16.0);
        let chunk = ((c.pos[0].floor() as i32) >> 4, (c.pos[2].floor() as i32) >> 4);
        let (dx, dz) = (self.pos[0] - c.pos[0], self.pos[2] - c.pos[2]);
        !c.removed && dx * dx + dz * dz <= range * range && self.sent.contains(&chunk)
    }

    /// Pairing: add, then the data that differ from the defaults.
    fn crystal_pair(&self, c: &mut Crystal) {
        c.seen = true;
        c.meta_dirty = false;
        // Where and how fast it was when last sent: pushed since without a word, a newcomer is
        // shown its old place, as in the game.
        let (pos, velocity) = c.track.announce_state(c.pos, c.vel);
        let add = AddEntity {
            id: c.id,
            uuid: c.uuid,
            kind: self.entity_kind_id("minecraft:end_crystal"),
            pos,
            velocity,
            pitch: 0.0,
            yaw: c.yaw,
            head_yaw: 0.0,
            data: 0,
        };
        let _ = self.send(Event::Entity(EntityEvent::Add(Box::new(add))));
        let mut values = Vec::new();
        if c.beam.is_some() {
            values.push((8, Meta::BlockPos(c.beam)));
        }
        if !c.show_bottom {
            values.push((9, Meta::Bool(false)));
        }
        if !values.is_empty() {
            let _ = self.send(Event::Entity(EntityEvent::Data { id: c.id, values }));
        }
    }

    /// Pairs crystal `id` with the installed player if they now see it, ahead of the end-of-tick
    /// pass (a camera change: the game runs a moved player's entity tracking right away).
    pub(crate) fn pair_crystal_with_installed_player(&mut self, id: i32) {
        let mut list = std::mem::take(&mut self.mobs.end.crystals);
        if let Some(c) = list.iter_mut().find(|c| c.id == id && !c.seen)
            && self.crystal_visible(c)
        {
            self.crystal_pair(c);
        }
        self.mobs.end.crystals = list;
    }

    /// What changed on a crystal, sent to those who hold it: a velocity it was given, or its beam
    /// or base, either one with its position if a push moved it since the last send. Held by nobody,
    /// it is noted as sent all the same: that is what a newcomer is shown.
    fn crystal_send_changes(&self, c: &mut Crystal) {
        let (pushed, meta) = (c.track.needs_sync, std::mem::take(&mut c.meta_dirty));
        if c.removed || !(pushed || meta) {
            c.track.needs_sync = false;
            c.track.skip_tick();
            return;
        }
        // A slime block's launch is no send of its own: the velocity known to the clients stays.
        let vel = if pushed { c.vel } else { c.track.announce_state(c.pos, c.vel).1 };
        if !c.seen {
            c.track.sent_to_nobody(c.pos, vel);
            return;
        }
        c.track.needs_sync = true;
        self.track_object(&mut c.track, c.id, c.pos, vel, c.on_ground, i32::MAX);
        if meta {
            let values = vec![(8, Meta::BlockPos(c.beam)), (9, Meta::Bool(c.show_bottom))];
            let _ = self.send(Event::Entity(EntityEvent::Data { id: c.id, values }));
        }
    }

    /// Network tracking of a crystal (range 16 chunks): nothing at fixed intervals; its position
    /// leaves only with a velocity to send (burst) or a changed beam or base.
    pub(crate) fn track_crystals(&mut self) {
        // Most worlds have no crystal: skip the list shuffling.
        if self.mobs.end.crystals.is_empty() && tracking_skip_empty_enabled() {
            return;
        }
        let mut list = std::mem::take(&mut self.mobs.end.crystals);
        for c in &mut list {
            c.track.begin(c.pos, c.vel, c.on_ground);
            let visible = self.crystal_visible(c);
            if visible && !c.seen {
                self.crystal_pair(c);
            } else if !visible && c.seen {
                c.seen = false;
                let _ = self.send(Event::Entity(EntityEvent::Remove(vec![c.id])));
            }
            self.crystal_send_changes(c);
        }
        list.retain(|c| !c.removed || c.seen);
        // Removed ones still seen leave on the next pass (already marked invisible).
        list.retain(|c| !c.removed);
        list.append(&mut self.mobs.end.crystals);
        self.mobs.end.crystals = list;
    }
}
