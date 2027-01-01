//! Effects of an enchantment on the world around the entity it acts on: blocks replaced or changed
//! (`replace_block`, `replace_disk`, `set_block_properties`), particles (`spawn_particles`), entity
//! summoned (`summon_entity`: Channeling's bolt), function run (`run_function`); and the moments
//! when a weapon acts through what it threw (`projectile_spawned`) or on the block it hits
//! (`hit_block`).

use rc_client::Event;
use rc_packets::entity::LevelParticles;
use serde_json::Value;

use super::{Hit, Role, Side, enchanted, sample};
use crate::commands::args;
use crate::commands::ents::E;
use crate::mobs::mob::Ent;
use crate::mobs::recent::vibration::Src;
use crate::mobs::species::Kind;
use crate::player::Stack;
use crate::progress::pred::{Ctx, Who};
use crate::projectiles::physics::BlockHit;
use crate::projectiles::ench::level_value;
use crate::projectiles::{PKind, Proj};
use crate::randsrc::Rand;
use crate::server::Server;

/// Horizontal and vertical bounds within which an entity may be summoned.
const SPAWNABLE: (i32, i32) = (30_000_000, 20_000_000);

/// A function asked for by an enchantment, run once the entity it acts on is back in its list (a
/// mob is held outside of it during its tick or a hit, where no command could find it).
#[derive(Debug, Clone)]
pub(crate) struct FunctionCall {
    function: String,
    /// Network identifier of the entity executing it.
    entity: i32,
    pos: [f64; 3],
    /// Pitch, then yaw.
    rot: [f32; 2],
}

fn offset_of(e: &Value) -> [i32; 3] {
    std::array::from_fn(|i| e["offset"].get(i).and_then(Value::as_i64).unwrap_or(0) as i32)
}

fn cell_of(at: [f64; 3]) -> [i32; 3] {
    at.map(|v| v.floor() as i32)
}

impl Server {
    /// `f` with the random source of the side `target` (the player's for what has none held here).
    fn with_side_random<T>(
        &mut self,
        hit: &mut Hit<'_>,
        target: Role,
        f: impl FnOnce(&Server, &mut dyn Rand) -> T,
    ) -> T {
        match hit.split(target).0 {
            Some(Side::Mob(m)) => f(self, &mut m.rng),
            Some(Side::Cart(c)) => f(self, &mut c.rng),
            Some(Side::Proj(p)) => f(self, &mut p.rng),
            _ => {
                let mut own = self.life.rng;
                let value = f(self, &mut own);
                self.life.rng = own;
                value
            }
        }
    }

    /// The names a set of the registry `reg` lists: one identifier, a `#tag`, or a list.
    pub(crate) fn listed_names(&self, reg: &str, set: &Value) -> Vec<String> {
        match set {
            Value::String(s) => match s.strip_prefix('#') {
                Some(tag) => self.tagged_names(reg, &args::id(tag)),
                None => vec![args::id(s)],
            },
            Value::Array(a) => a.iter().filter_map(|x| x.as_str().map(args::id)).collect(),
            _ => Vec::new(),
        }
    }

    fn tagged_names(&self, reg: &str, tag: &str) -> Vec<String> {
        let ids = self.regs.tags.iter().find(|(r, _)| r == reg).and_then(|(_, tags)| tags.iter().find(|(n, _)| n == tag));
        let entries: &[String] = match self.data.registry(reg) {
            Some(r) => &r.entries,
            None => self.regs.entries(reg),
        };
        ids.map_or_else(Vec::new, |(_, ids)| ids.iter().filter_map(|&i| entries.get(i as usize).cloned()).collect())
    }

    /// `trigger_game_event` of an effect that changed the block at `p`.
    fn fx_block_event(&mut self, hit: &Hit<'_>, e: &Value, target: Role, p: [i32; 3]) {
        let Some(event) = e["trigger_game_event"].as_str() else { return };
        let source = hit.side(target).map(|s| match s {
            Side::Player => Src::Living(Ent::Player),
            Side::Mob(m) => Src::Living(Ent::Mob(m.id)),
            Side::Proj(p) => Src::Projectile(self.proj_owner(p)),
            _ => Src::Other,
        });
        self.game_event_src(&args::id(event), p.map(|v| f64::from(v) + 0.5), source, None);
    }

    /// The block at `p` replaced by the effect's `block_state` where its `predicate` holds.
    fn fx_replace_at(&mut self, hit: &mut Hit<'_>, e: &Value, target: Role, p: [i32; 3]) {
        if e.get("predicate").is_some_and(|c| !self.eval_block_predicate(c, p)) {
            return;
        }
        let state = self.with_side_random(hit, target, |s, r| s.eval_state_provider(&e["block_state"], p, r));
        // A provider without a state for this place leaves the block it finds.
        if state.is_some_and(|state| self.set_update(p, state)) {
            self.fx_block_event(hit, e, target, p);
        }
    }

    pub(super) fn fx_replace_block(&mut self, hit: &mut Hit<'_>, e: &Value, target: Role, at: [f64; 3]) {
        let (c, off) = (cell_of(at), offset_of(e));
        self.fx_replace_at(hit, e, target, std::array::from_fn(|i| c[i] + off[i]));
    }

    /// `replace_disk`: the cells whose centre is within `radius` of the entity, on the layer of the
    /// centre (a height of 0 or less adds the layers below). A mob needs the rule `mob_griefing`.
    pub(super) fn fx_replace_disk(&mut self, hit: &mut Hit<'_>, e: &Value, lvl: i32, target: Role, at: [f64; 3]) {
        let by_mob = matches!(hit.side(target), Some(Side::Mob(_) | Side::Other(E::Mob(_), _)));
        if by_mob && !self.rule("minecraft:mob_griefing", true) {
            return;
        }
        let (c, off) = (cell_of(at), offset_of(e));
        let c: [i32; 3] = std::array::from_fn(|i| c[i] + off[i]);
        let dist = level_value(&e["radius"], lvl) as i32;
        let layers = (level_value(&e["height"], lvl) as i32 - 1).min(0);
        for z in c[2] - dist..=c[2] + dist {
            for y in c[1] + layers..=c[1] {
                for x in c[0] - dist..=c[0] + dist {
                    let (dx, dz) = (f64::from(x) + 0.5 - at[0], f64::from(z) + 0.5 - at[2]);
                    if dx * dx + dz * dz < f64::from(dist * dist) {
                        self.fx_replace_at(hit, e, target, [x, y, z]);
                    }
                }
            }
        }
    }

    /// `set_block_properties`: the block's own properties changed, those it lacks or whose value it
    /// refuses left as they are.
    pub(super) fn fx_block_properties(&mut self, hit: &mut Hit<'_>, e: &Value, target: Role, at: [f64; 3]) {
        let (c, off) = (cell_of(at), offset_of(e));
        let p: [i32; 3] = std::array::from_fn(|i| c[i] + off[i]);
        let old = self.get(p);
        let mut state = old;
        for (name, value) in e["properties"].as_object().into_iter().flatten() {
            let Some(value) = value.as_str() else { continue };
            state = self.state_with_property(state, name, value);
        }
        if state != old && self.set_update(p, state) {
            self.fx_block_event(hit, e, target, p);
        }
    }

    pub(super) fn fx_run_function(&mut self, hit: &Hit<'_>, e: &Value, target: Role, at: [f64; 3]) {
        let Some(function) = e["function"].as_str().map(args::id) else { return };
        let (entity, rot) = match hit.side(target) {
            Some(Side::Player) => (self.player_id, [self.pitch, self.yaw]),
            Some(Side::Mob(m)) => (m.id, [m.pitch, m.yaw]),
            Some(Side::Cart(c)) => (c.id, [c.pitch, c.yaw]),
            Some(Side::Proj(p)) => (p.id, [p.pitch, p.yaw]),
            Some(Side::Other(e, _)) => {
                let [yaw, pitch] = self.ent_rot(*e);
                (self.ent_id(*e), [pitch, yaw])
            }
            _ => return,
        };
        self.mobs.enchantment_calls.push(FunctionCall { function, entity, pos: at, rot });
    }

    /// The functions the enchantments asked for since the last call, each executed by its entity
    /// where the effect took place, silently, with the rights of a function.
    pub(crate) fn run_enchantment_functions(&mut self) {
        if self.mobs.enchantment_calls.is_empty() {
            return;
        }
        for call in std::mem::take(&mut self.mobs.enchantment_calls) {
            let entity = if call.entity == self.player_id {
                E::Player
            } else if self.seat_holding_player(call.entity).is_some() {
                E::OtherPlayer(call.entity)
            } else if self.mob_ref(call.entity).is_some() {
                E::Mob(call.entity)
            } else {
                E::Other(call.entity)
            };
            let mut source = self.server_source();
            source.entity = Some(entity);
            source.pos = call.pos;
            source.rot = call.rot;
            source.dim = self.dim.name.clone();
            source.level = 2;
            source.silent = true;
            source.name = self.ent_score_name(entity);
            source.display = self.ent_display(entity);
            // A missing function only leaves a line in the game's log.
            let _ = self.run_functions(&source, &call.function, false);
        }
    }

    /// `spawn_particles`: one particle at the entity's position or in its box, its speed taken from
    /// the entity's own movement and from drawn values.
    pub(super) fn fx_particles(&mut self, hit: &mut Hit<'_>, e: &Value, target: Role, at: [f64; 3]) {
        let Some(name) = e["particle"]["type"].as_str().map(args::id) else { return };
        let Ok(particle) = self.particle_options(&name, &crate::recipes::json_to_nbt(&e["particle"])) else { return };
        let (movement, width, height) = match hit.side(target) {
            Some(Side::Mob(m)) => (self.w_velocity(Who::Mob(m)), m.width(), m.height()),
            Some(Side::Proj(p)) => (p.vel, p.kind.size().0 as f32, p.kind.size().1 as f32),
            Some(s @ (Side::Player | Side::Cart(_) | Side::Other(..))) => {
                let entity = match s {
                    Side::Cart(c) => E::Other(c.id),
                    Side::Other(e, _) => *e,
                    _ => E::Player,
                };
                let [width, height, _] = self.ent_dims(entity);
                (self.w_velocity(s.who()), width, height)
            }
            _ => return,
        };
        let number = |v: &Value, default: f32| v.as_f64().map_or(default, |n| n as f32);
        let drawn = |v: &Value, r: &mut dyn Rand| if v.is_null() { 0.0 } else { sample(v, r) };
        let coordinate = |source: &Value, own: f64, center: f64, span: f32, r: &mut dyn Rand| {
            let in_box = source["type"].as_str().is_some_and(|t| t.trim_start_matches("minecraft:") == "in_bounding_box");
            let base = if in_box {
                center + (r.next_double() - 0.5) * f64::from(span * number(&source["scale"], 1.0))
            } else {
                own
            };
            base + f64::from(number(&source["offset"], 0.0))
        };
        let speed_along = |source: &Value, movement: f64, r: &mut dyn Rand| {
            movement * f64::from(number(&source["movement_scale"], 0.0)) + f64::from(drawn(&source["base"], r))
        };
        let (pos, delta, speed) = self.with_side_random(hit, target, |_, r| {
            let (across, up) = (&e["horizontal_position"], &e["vertical_position"]);
            let pos = [
                coordinate(across, at[0], at[0], width, r),
                coordinate(up, at[1], at[1] + f64::from(height / 2.0), height, r),
                coordinate(across, at[2], at[2], width, r),
            ];
            let (across, up) = (&e["horizontal_velocity"], &e["vertical_velocity"]);
            let delta = [
                speed_along(across, movement[0], r) as f32,
                speed_along(up, movement[1], r) as f32,
                speed_along(across, movement[2], r) as f32,
            ];
            (pos, delta, drawn(&e["speed"], r))
        });
        let _ = self.send(Event::Particles(Box::new(LevelParticles {
            particle,
            force: false,
            always_visible: false,
            pos,
            delta,
            speed: [speed; 3],
            count: 0,
            mode: 0,
        })));
    }

    /// `summon_entity`: an entity of one of the listed types, drawn on the world's random, put where
    /// the effect takes place; a lightning bolt is the owner's when it is a player.
    pub(super) fn fx_summon(&mut self, hit: &Hit<'_>, e: &Value, owner: Role, target: Role, at: [f64; 3]) {
        let cell = cell_of(at);
        let inside = |v: i32| (-SPAWNABLE.0..SPAWNABLE.0).contains(&v);
        if !inside(cell[0]) || !inside(cell[2]) || !(-SPAWNABLE.1..SPAWNABLE.1).contains(&cell[1]) {
            return;
        }
        let types = self.listed_names("minecraft:entity_type", &e["entity"]);
        if types.is_empty() {
            return;
        }
        let ty = &types[self.mobs.rng.next_int_bound(types.len() as i32) as usize];
        let summoned = if ty == crate::mobs::mounts::trap::LIGHTNING_BOLT {
            let cause = match hit.side(owner) {
                Some(Side::Player) => Some(self.player_id),
                Some(Side::Other(E::OtherPlayer(id), _)) => Some(*id),
                _ => None,
            };
            E::Other(self.spawn_lightning_by(at, cause))
        } else if let Some(kind) = Kind::from_name(ty) {
            let Some(id) = self.spawn_triggered(kind, cell, at) else { return };
            E::Mob(id)
        } else {
            let source = self.server_source();
            let Ok(summoned) = self.summon_entity(&source, ty, at, None) else { return };
            summoned
        };
        if e["join_team"].as_bool() == Some(true) {
            let team = match hit.side(target) {
                Some(Side::Player) => self.ent_team(E::Player),
                Some(Side::Mob(m)) => self.cmd.scores.team_of_uuid(m.uuid),
                Some(Side::Proj(p)) => self.cmd.scores.team_of_uuid(p.uuid),
                Some(Side::Cart(c)) => self.ent_team(E::Other(c.id)),
                Some(Side::Other(e, _)) => self.ent_team(*e),
                _ => None,
            };
            if let Some(team) = team.map(|t| t.name.clone()) {
                let holder = self.ent_score_name(summoned);
                self.cmd.scores.join_team(&holder, &team);
            }
        }
    }

    /// A mob of `kind` spawned by an effect in the cell `cell` (yaw drawn on the world's random,
    /// finalised there, its ambient sound heard), then moved to `at`.
    fn spawn_triggered(&mut self, kind: Kind, cell: [i32; 3], at: [f64; 3]) -> Option<i32> {
        if kind.info().not_in_peaceful && self.level.difficulty_id() == 0 {
            return None;
        }
        let yaw = crate::mobs::mth::wrap(self.mobs.rng.next_float() * 360.0);
        let mut m = self.new_mob(kind, [f64::from(cell[0]) + 0.5, f64::from(cell[1]), f64::from(cell[2]) + 0.5], yaw);
        m.head_yaw = m.yaw;
        m.body_yaw = m.yaw;
        let mut group = crate::mobs::spawn::Group::default();
        self.finalize_spawn(&mut m, crate::mobs::spawn::Reason::Triggered, &mut group);
        if let Some(sound) = self.ambient_sound(&mut m) {
            let (volume, pitch) = (m.sound_volume(), Server::voice_pitch(&mut m));
            self.mob_sound(&m, &sound, volume, pitch);
        }
        m.set_pos(at);
        m.old = at;
        let id = m.id;
        self.add_mob(m);
        Some(id)
    }

    /// The player who shot `p`, as the owner of its weapon (a mob changes nothing to what the weapon
    /// does to a block or to the projectile).
    fn throwing_player(&self, p: &Proj) -> Option<Side<'static>> {
        if self.proj_owner(p) == Some(Ent::Player) {
            return Some(Side::Player);
        }
        let other = self.other_players().find(|c| Some(c.uuid) == p.owner)?;
        Some(Side::Other(E::OtherPlayer(other.player_id), other.pos))
    }

    /// Effects `component` of every enchantment of `weapon` (whatever its slots) on the side
    /// `victim` of `hit`, at `at`, `block` being the block struck.
    fn weapon_effects(
        &mut self,
        hit: &mut Hit<'_>,
        weapon: &Stack,
        component: &str,
        owner: Role,
        at: [f64; 3],
        block: Option<u32>,
    ) {
        if !enchanted(&self.life.items, weapon) {
            return;
        }
        for (lvl, def) in self.ench_defs(weapon) {
            let Some(Value::Array(list)) = def["effects"].get(component) else { continue };
            for x in list {
                if let Some(r) = x.get("requirements") {
                    let mut world = self.mobs.rng;
                    let ctx = Ctx { this: Some(hit.victim.who()), origin: Some(at), block, ..Ctx::default() };
                    let holds = self.ench_req(r, &ctx, lvl, &mut world);
                    self.mobs.rng = world;
                    if !holds {
                        continue;
                    }
                }
                self.entity_effect(hit, &x["effect"], lvl, owner, 0, Role::Victim, at);
            }
        }
    }

    /// `projectile_spawned` effects of the weapon `weapon` on the projectile `p` it just shot
    /// (Flame).
    pub(crate) fn projectile_spawned_effects(&mut self, p: &mut Proj, weapon: &Stack) {
        let (attacker, at) = (self.throwing_player(p), p.pos);
        let mut hit = Hit { ty: "", victim: Side::Proj(p), attacker, proj: None, direct: false };
        self.weapon_effects(&mut hit, weapon, "minecraft:projectile_spawned", Role::Attacker, at, None);
    }

    /// `hit_block` effects of the weapon of an arrow or a trident on the block it hits (Channeling on
    /// a lightning rod), at the point struck brought back inside the block.
    pub(crate) fn projectile_weapon_hits_block(&mut self, p: &mut Proj, b: BlockHit) {
        let weapon = if p.kind == PKind::Trident { Some(p.item.clone()) } else { p.weapon.clone() };
        let Some(weapon) = weapon.filter(|w| enchanted(&self.life.items, w)) else { return };
        let (low, high) = (f64::from(1.0e-5f32), 1.0 - f64::from(1.0e-5f32));
        let at = std::array::from_fn(|i| b.loc[i].clamp(f64::from(b.pos[i]) + low, f64::from(b.pos[i]) + high));
        let state = self.get(b.pos);
        let attacker = self.throwing_player(p);
        let mut hit = Hit { ty: "", victim: Side::Proj(p), attacker, proj: None, direct: false };
        self.weapon_effects(&mut hit, &weapon, "minecraft:hit_block", Role::Attacker, at, Some(state));
    }

    /// `hit_block` effects of the item in the player's main hand on the block of state `state` it
    /// starts to break at `p`.
    pub(crate) fn player_weapon_hits_block(&mut self, p: [i32; 3], state: u32) {
        let Some(weapon) = self.slots[36 + self.held as usize].clone() else { return };
        let at = p.map(|v| f64::from(v) + 0.5);
        let mut hit = Hit { ty: "", victim: Side::Player, attacker: None, proj: None, direct: false };
        self.weapon_effects(&mut hit, &weapon, "minecraft:hit_block", Role::Victim, at, Some(state));
    }
}
