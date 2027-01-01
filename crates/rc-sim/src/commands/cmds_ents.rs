//! Commands on entities: `summon`, `effect`, `enchant`, `damage`, `rotate`, `ride`,
//! `attribute`, `execute on` links; dispatch of the remaining commands.

use rc_client::{EntityEvent, Event};
use rc_proto::nbt::Nbt;
use rc_text::Component;

use super::cmds_basic::{Touched, Track};
use super::cmds_s9b::Slot;
use super::ents::E;
use super::src::{Fail, Src};
use super::text::{self, jf, lit};
use super::{Parsed, R, Seg, args};
use crate::effects::Inst;
use crate::mobs::mob::{Ent, Mob};
use crate::mobs::spawn::LoadedFacing;
use crate::mobs::species::Kind;
use crate::server::Server;
use crate::tr;

/// What `/enchant` met in the hand of one living entity.
enum EnchantHand {
    Done,
    Empty,
    /// The stack it cannot go on.
    Incompatible(crate::player::Stack),
}

/// Instant effects (duration in raw ticks).
fn instant(id: &str) -> bool {
    crate::effects::def(id).is_some_and(|d| d.instant)
}

impl Server {
    /// Commands not handled by `dispatch`.
    pub(crate) fn dispatch_more(&mut self, s: &Src, p: &Parsed, seg: &Seg, _path: &str) -> R {
        if let Some(r) = self.dispatch_s9(s, p, seg) {
            return r; // S9: commands added or rewritten
        }
        let head = seg.path.first().map(String::as_str).unwrap_or("");
        match head {
            "summon" => {
                let ty = args::id(&p.arg(seg, "entity").unwrap_or_default());
                let pos = p.arg(seg, "pos").map_or(s.pos, |t| args::vec3(self, s, &t));
                let nbt = match p.arg(seg, "nbt") {
                    Some(t) => Some(super::snbt::parse(&t).map_err(|_| Fail(tr!("argument.nbt.expected.compound")))?),
                    None => None,
                };
                let e = self.summon_entity(s, &ty, pos, nbt)?;
                self.ok_with(s, |sv| tr!("commands.summon.success", sv.ent_display(e)));
                Ok(1)
            }
            "effect" => self.cmd_effect(s, p, seg),
            "enchant" => self.cmd_enchant(s, p, seg),
            "damage" => self.cmd_damage(s, p, seg),
            "rotate" => {
                let e = self.arg_entity(s, &p.arg(seg, "target").unwrap_or_default(), false)?;
                if let Some(r) = p.arg(seg, "rotation") {
                    // W11: rotation resolved against the source, rotation only (no teleport).
                    self.command_rotate(e, args::rotation(s, &r), args::rotation_relative(&r));
                } else if let Some(fe) = p.arg(seg, "facingEntity") {
                    let f = self.arg_entity(s, &fe, false)?;
                    let eyes = p.arg(seg, "facingAnchor").as_deref() == Some("eyes");
                    let mut t = self.e_pos(f);
                    if eyes {
                        t[1] += self.ent_eye_height(f);
                    }
                    self.command_look_at(e, s.eyes, t, Some((f, eyes)));
                } else {
                    let t = args::vec3(self, s, &p.arg(seg, "facingLocation").unwrap_or_default());
                    self.command_look_at(e, s.eyes, t, None);
                }
                self.ok_with(s, |sv| tr!("commands.rotate.success", sv.ent_display(e)));
                Ok(1)
            }
            "scoreboard" => self.cmd_scoreboard(s, p, seg),
            "team" => self.cmd_team(s, p, seg),
            "trigger" => self.cmd_trigger(s, p, seg),
            "data" => self.cmd_data(s, p, seg),
            "setblock" => self.cmd_setblock(s, p, seg),
            "fill" => self.cmd_fill(s, p, seg),
            "clone" => self.cmd_clone(s, p, seg),
            "forceload" => self.cmd_forceload(s, p, seg),
            "worldborder" => self.cmd_worldborder(s, p, seg),
            "tick" => self.cmd_tick(s, p, seg),
            "debug" => self.cmd_debug(s, p, seg),
            "jfr" => self.cmd_jfr(s, p, seg),
            "locate" => self.cmd_locate(s, p, seg),
            "recipe" => self.cmd_recipe(s, p, seg),
            "bossbar" => self.cmd_bossbar(s, p, seg),
            "swing" => {
                let targets = match p.arg(seg, "targets") {
                    Some(t) => self.arg_entities(s, &t, false)?,
                    None => vec![self.source_entity(s)?],
                };
                // W11: only living entities swing the arm; animation type and
                // duration given (default: "whack", 6 ticks); game messages.
                let hand = i32::from(seg.path.iter().any(|x| x == "offhand"));
                let kind = match p.arg(seg, "animation").as_deref() {
                    Some("none") => 0,
                    Some("stab") => 2,
                    _ => 1,
                };
                let duration = p.arg(seg, "duration").map_or(6, |d| super::cmds_basic::time_ticks(&d));
                let mut t: Track<Touched> = Default::default();
                for e in &targets {
                    if !self.ent_is_living(*e) {
                        continue;
                    }
                    // Refused while a swing keeps the arm busy (a player, a mob); the command
                    // counts it either way.
                    let id = self.ent_id(*e);
                    if let Some(i) = self.mob_index(id) {
                        let mut m = self.mobs.list.take(i).expect("mob");
                        self.mob_swing_arm(&mut m, hand, [kind, duration]);
                        self.mobs.list.put(i, m);
                    } else if self.on_player(*e, |sv| sv.swing_arm(hand, [kind, duration], true)).is_none() {
                        let _ = self.send(Event::Entity(EntityEvent::Swing { id, hand, kind, duration }));
                    }
                    t.track(self.touched(*e), 1);
                }
                self.track_feedback(
                    s,
                    &t,
                    true,
                    Some(Fail(tr!("commands.swing.failed.notliving"))),
                    |sv, n| tr!("commands.swing.success.single", sv.touched_name(n)),
                    |c| tr!("commands.swing.success.multiple", c),
                )
            }
            _ => Err(Fail(tr!("command.failed"))),
        }
    }

    /// Creation of an entity: simulated living species,
    /// other frozen types (NBT only, visible).
    pub fn summon_entity(&mut self, s: &Src, ty: &str, pos: [f64; 3], mut nbt: Option<Nbt>) -> Result<E, Fail> {
        if pos[0].abs() >= 30_000_000.0 || pos[2].abs() >= 30_000_000.0 || pos[1].abs() >= 20_000_000.0 {
            return Err(Fail(tr!("commands.summon.invalidPosition")));
        }
        let finalize = nbt.is_none();
        if let Some(kind) = Kind::from_name(ty) {
            if kind.info().not_in_peaceful && self.level.difficulty_id() == 0 {
                return Err(Fail(tr!("commands.summon.failed.peaceful")));
            }
            if let Some(n) = &mut nbt {
                self.join_teams_of_compound(n);
            }
            self.summon_uuids_free(ty, nbt.as_ref())?;
            let mut riders = Vec::new();
            let mut m = match &nbt {
                Some(n) => self.loaded_mob(kind, ty, pos, n, LoadedFacing::Read, &mut riders),
                None => self.new_mob_facing_south(kind, pos),
            };
            if finalize {
                // F11: reread of the `{id}` compound done by the game before finalization.
                crate::mobs::wild::summon_loaded(&mut m);
                let mut g = crate::mobs::spawn::Group::default();
                self.finalize_spawn(&mut m, crate::mobs::spawn::Reason::SpawnEgg, &mut g);
            }
            let id = m.id;
            // The vehicle enters the world first, then its passengers, like the game's.
            self.add_mob(m);
            for rider in riders {
                self.add_mob(rider);
            }
            self.rides_settle(Some(pos)); // then those that are not mobs
            let _ = s;
            return Ok(E::Mob(id));
        }
        if ty == "minecraft:player" {
            return Err(Fail(tr!("commands.summon.failed")));
        }
        if let Some(n) = &mut nbt {
            self.join_teams_of_compound(n);
        }
        self.summon_uuids_free(ty, nbt.as_ref())?;
        // A real lightning bolt, which reads what every entity does from the compound.
        if ty == crate::mobs::mounts::trap::LIGHTNING_BOLT {
            return Ok(E::Other(self.summon_lightning(pos, nbt.as_ref())));
        }
        // The vehicle enters the world first, then its passengers.
        if let Some(placed) = self.place_simulated(ty, pos, nbt.as_ref()) {
            self.rides_settle(Some(pos));
            return placed;
        }
        let id = self.place_kept(ty, pos, nbt.unwrap_or(Nbt::Compound(Vec::new())), None);
        self.rides_settle(Some(pos));
        Ok(E::Other(id))
    }

    /// Entity of a simulated family other than the mobs (ground item, crystal, cloud, minecart,
    /// primed TNT, falling block, orb, projectile) created at `pos` from its compound, its
    /// passengers to be made real by the next `rides_settle`; `None` for any other type.
    pub(crate) fn place_simulated(&mut self, ty: &str, pos: [f64; 3], nbt: Option<&Nbt>) -> Option<Result<E, Fail>> {
        let placed = self.place_of_simulated_family(ty, pos, nbt)?;
        if let (Ok(e), Some(n)) = (&placed, nbt)
            && self.cart_of(*e).is_none()
        {
            self.passengers_to_read(self.ent_id(*e), crate::nbtio::list(n.get("Passengers")));
        }
        Some(placed)
    }

    fn place_of_simulated_family(&mut self, ty: &str, pos: [f64; 3], nbt: Option<&Nbt>) -> Option<Result<E, Fail>> {
        // F15: crystal, cloud, dragon fireball, shulker bullet simulated.
        if let Some(id) = self.end_summon(ty, pos, nbt) {
            return Some(Ok(E::Other(id)));
        }
        // G5-F06: minecarts simulated.
        if let Some(id) = self.cart_summon(ty, pos, nbt) {
            return Some(Ok(E::Other(id)));
        }
        // Item on the ground: simulated (pickup, merging, damage) like a dropped one, read as at
        // load time. Without a stack it is removed as soon as it is read and the add fails
        // (duplicate id message, like the game).
        if ty == "minecraft:item" {
            let id = nbt.and_then(|n| self.load_item(pos, n));
            return Some(id.map(E::Item).ok_or_else(|| Fail(tr!("commands.summon.failed.uuid"))));
        }
        // Primed TNT, falling block, orb, projectiles: simulated, movement NBT included
        // (`Motion`, fuse, state, value…), as the game reads them at summon time.
        if let Some(id) = self.summon_sim_entity(ty, pos, nbt) {
            return Some(Ok(E::Other(id)));
        }
        if ty == "minecraft:experience_orb" {
            return Some(Ok(E::Orb(self.summon_orb(pos, nbt))));
        }
        if crate::projectiles::PKind::from_name(ty).is_some() {
            let mut full = nbt.cloned().unwrap_or(Nbt::Compound(Vec::new()));
            crate::nbtio::set(&mut full, "id", Nbt::String(ty.to_owned()));
            crate::nbtio::set(&mut full, "Pos", Nbt::List(pos.iter().map(|&x| Nbt::Double(x)).collect()));
            if let Some(p) = self.proj_from_nbt(&full) {
                let id = p.id;
                self.proj_add(p);
                return Some(Ok(E::Other(id)));
            }
        }
        None
    }

    /// Entity of a type that is not simulated, created at `pos`: its compound `n` kept, its spawn
    /// announced to the clients, its passengers to be made real by the next `rides_settle`.
    /// `vehicle_chunk`: read as the passenger of an entity of that chunk, where it is filed when its
    /// own chunk was not read yet, and announced to those who hold its chunk alone.
    pub(crate) fn place_kept(&mut self, ty: &str, pos: [f64; 3], mut n: Nbt, vehicle_chunk: Option<(i32, i32)>) -> i32 {
        #[cfg(test)]
        crate::compare_probe::next_seed();
        self.next_entity += 1;
        let id = self.next_entity;
        let uuid = (self.life.rng.next_long() as u128) << 64 | self.life.rng.next_long() as u64 as u128;
        let passengers = crate::mobs::mounts::riding::take_passengers(&mut n);
        // The game reads the compound before placing the entity: a text display resolves its
        // text from the position written in the compound (origin if none).
        let load_pos = crate::nbtio::f64s::<3>(n.get("Pos")).unwrap_or_default();
        crate::nbtio::set(&mut n, "id", Nbt::String(ty.to_owned()));
        self.new_frame_sound(&n); // likewise: not where the frame is summoned
        crate::nbtio::set(&mut n, "Pos", Nbt::List(pos.iter().map(|&x| Nbt::Double(x)).collect()));
        if n.get("UUID").is_none() {
            crate::nbtio::set(&mut n, "UUID", crate::nbtio::uuid_nbt(uuid));
        }
        // Display, interaction, marker: the compound the game writes for the entity it reads.
        self.normalize_kept_on_read(&mut n);
        // Attached to the block it is summoned in, not to the one of its data.
        self.put_kept_at(&mut n, pos);
        // Armor stand, mannequin: the living entity the game builds, saved with all its fields.
        if let Some(k @ (crate::decoration::DKind::Stand | crate::decoration::DKind::Mannequin)) =
            crate::decoration::DKind::from_name(ty)
        {
            n = crate::decoration::summoned(k, pos, crate::nbtio::uuid(n.get("UUID")).unwrap_or(uuid), &n);
        }
        let own = crate::decoration::chunk_of(crate::nbtio::f64s::<3>(n.get("Pos")).unwrap_or(pos));
        let chunk = vehicle_chunk.filter(|_| !self.entities.contains_key(&own)).unwrap_or(own);
        self.entities.entry(chunk).or_default().push((id, n));
        self.life.drop_chunks.insert(chunk);
        self.display_resolve_text(id, load_pos, None); // G5-F05
        // Spawn and metadata; paintings, frames, supports, cushions simulated.
        let n = self.entities.get(&chunk).and_then(|l| l.iter().find(|e| e.0 == id)).map(|e| e.1.clone());
        let n = n.unwrap_or(Nbt::Compound(Vec::new()));
        if vehicle_chunk.is_none() {
            self.deco_announce(id, &n);
        } else {
            let holders = self.holders_of_chunk(chunk);
            if !holders.is_empty() {
                self.deco_announce_to(holders, id, &n, false);
            }
        }
        self.deco_register(id, &n);
        self.drop_interpolation_start(id);
        self.passengers_to_read(id, &passengers);
        id
    }

    /// The game adds a summoned entity only when neither it nor any passenger of its compound
    /// carries the UUID of an entity already in the world (`commands.summon.failed.uuid`); before
    /// that check, a second entity kept the same UUID under another network identifier.
    fn summon_uuids_free(&self, ty: &str, nbt: Option<&Nbt>) -> Result<(), Fail> {
        match nbt {
            Some(n) if !self.uuids_free(ty, n) => Err(Fail(tr!("commands.summon.failed.uuid"))),
            _ => Ok(()),
        }
    }

    /// No entity of the world has the UUID the compound of an entity of type `ty`, or one of its
    /// passengers, brings. The passengers of a type that carries nobody never enter the world.
    pub(crate) fn uuids_free(&self, ty: &str, entity: &Nbt) -> bool {
        let type_of = |p: &Nbt| p.get("id").and_then(Nbt::as_str).unwrap_or_default().to_owned();
        crate::nbtio::uuid(entity.get("UUID")).is_none_or(|u| self.ent_by_uuid(u).is_none())
            && (crate::rides::carries_nobody(ty)
                || crate::nbtio::list(entity.get("Passengers")).iter().all(|p| self.uuids_free(&type_of(p), p)))
    }

    /// A mob read from the compound of a summon or of a spawner, at `pos`. Its passengers that are
    /// mobs are read the same way, placed at `pos` too and put on it (the game loads every passenger
    /// with the summon's position, then forces it to ride, without the mount event); they are pushed
    /// to `riders` in the game's order (a passenger, then its own passengers). In peaceful, those it
    /// does not allow stay out with everything they carry. The other passengers are made real once
    /// the mob is in the world (`rides_settle`).
    pub(crate) fn loaded_mob(
        &mut self,
        kind: Kind,
        ty: &str,
        pos: [f64; 3],
        n: &Nbt,
        facing: LoadedFacing,
        riders: &mut Vec<Mob>,
    ) -> Mob {
        let mut m = self.new_mob_facing_south(kind, pos);
        let mut full = n.clone();
        let passengers = crate::mobs::mounts::riding::take_passengers(&mut full);
        crate::nbtio::set(&mut full, "id", Nbt::String(ty.to_owned()));
        crate::nbtio::set(&mut full, "Pos", Nbt::List(pos.iter().map(|&x| Nbt::Double(x)).collect()));
        self.load_mob(&mut m, &full);
        self.load_portal_cooldown(m.id, &full);
        m.set_pos(pos);
        m.old = m.pos();
        if facing == LoadedFacing::Drawn {
            m.yaw = self.mobs.rng.next_float() * 360.0;
            (m.pitch, m.pitch_o) = (0.0, 0.0);
        }
        m.sync_data();
        let peaceful = self.level.difficulty_id() == 0;
        for p in passengers {
            let passenger_type = p.get("id").and_then(Nbt::as_str).unwrap_or_default().to_owned();
            let Some(passenger_kind) = Kind::from_name(&passenger_type) else {
                self.keep_passenger(&mut m, p);
                continue;
            };
            if peaceful && passenger_kind.info().not_in_peaceful {
                continue;
            }
            let mut its_riders = Vec::new();
            let mut rider = self.loaded_mob(passenger_kind, &passenger_type, pos, &p, facing, &mut its_riders);
            crate::mobs::end::shulker::asked_to_ride(&mut rider);
            rider.mount.vehicle = Some(m.id);
            crate::mobs::mounts::riding::mob_faces_like_mount(&mut rider, &m);
            let first = m.mount.passengers.is_empty();
            m.mount.passengers.push(crate::mobs::mob::Passenger::Mob(rider.id));
            crate::mobs::recent::happy_ghast::on_passenger_added(self, &mut m, first);
            if passenger_kind.non_controlling_rider() {
                m.mount.passive_riders.push(rider.id);
            }
            riders.push(rider);
            riders.append(&mut its_riders);
        }
        m
    }

    /// `execute on attacker|target|owner`.
    pub fn relation_attacker(&self, e: E) -> Option<E> {
        match e {
            E::Mob(i) => self.mobs.mob_ref_any(i).and_then(|m| m.last_hurt_by_mob.map(|x| x.0)).map(to_e),
            // A player's last attacker may be another player (a hit, `damage … by` a player).
            E::Player => {
                let m = &self.mobs;
                let player = m.player_hurt_by_player.filter(|_| !m.player_attacker_died);
                self.remembered_attacker(m.player_hurt_by, player, m.player_ticks)
            }
            E::OtherPlayer(id) => {
                let c = self.other_player(id)?;
                let player = c.player_hurt_by_player.filter(|_| !c.player_attacker_died);
                self.remembered_attacker(c.player_hurt_by, player, c.player_ticks)
            }
            // G5-F05: interaction entity: the player of its last recorded hit.
            E::Other(i) => self.interaction_relation(i, "attack"),
            _ => None,
        }
    }

    pub fn relation_target(&self, e: E) -> Option<E> {
        match e {
            E::Mob(i) => self.mobs.mob_ref_any(i).and_then(|m| m.target).map(to_e),
            // G5-F05: interaction entity: the player of its last recorded use.
            E::Other(i) => self.interaction_relation(i, "interaction"),
            _ => None,
        }
    }

    fn interaction_relation(&self, id: i32, key: &str) -> Option<E> {
        let e = self.entities.values().flatten().find(|e| e.0 == id)?;
        self.interaction_player(&e.1, key)
    }

    pub fn relation_owner(&self, e: E) -> Option<E> {
        match e {
            E::Mob(i) => self.mobs.mob_ref_any(i).and_then(|m| m.owner).and_then(|u| self.ent_by_uuid(u)),
            _ => None,
        }
    }

    /// Adding an effect: the player's (S7, `effects.rs`), a simulated mob's (F01 + S7,
    /// `mobs/effects.rs`); another living entity (armor stand, mannequin) keeps its effects in its
    /// compound, where its damage, its breath and its save read them and its tick counts them down.
    /// `by`: the entity running the command, the source a player's criteria see.
    pub(crate) fn give_effect(&mut self, e: E, inst: Inst, by: Option<E>) -> bool {
        if let E::OtherPlayer(_) = e {
            let here = self.uuid;
            return self
                .on_player(e, |sv| {
                    // On their side, they are the installed player.
                    let by = match by {
                        Some(E::Player) => sv.player_with_uuid(here),
                        b if b == Some(e) => Some(E::Player),
                        b => b,
                    };
                    sv.give_effect(E::Player, inst, by)
                })
                .unwrap_or(false);
        }
        if e == E::Player {
            return self.add_effect_from(inst, by.map(crate::progress::pred::Who::E));
        }
        if let E::Mob(i) = e {
            let Some(k) = self.mob_index(i) else { return false };
            let Some(mut m) = self.mobs.list.take(k) else { return false };
            let r = self.add_mob_effect(&mut m, inst);
            self.mobs.list.put(k, m);
            return r;
        }
        let id = self.ent_id(e);
        let Some(n) = self.other_mut(id) else { return false };
        let mut effects = crate::effects::saved(n);
        let shown = crate::mobs::effects::add(&mut effects, inst);
        // Saved even when nothing shows: a longer, weaker one waits behind the current one.
        crate::effects::save(&effects, n);
        let Some(shown) = shown else { return false };
        if let Some(event) = self.effect_event(id, &shown, false) {
            let _ = self.send(event);
        }
        true
    }

    pub(crate) fn take_effect(&mut self, e: E, which: Option<&str>) -> bool {
        if let E::OtherPlayer(_) = e {
            return self.on_player(e, |sv| sv.take_effect(E::Player, which)).unwrap_or(false);
        }
        if e == E::Player {
            return match which {
                Some(w) => self.remove_effect(w),
                None => self.clear_effects(),
            };
        }
        if let E::Mob(i) = e {
            let Some(k) = self.mob_index(i) else { return false };
            let Some(mut m) = self.mobs.list.take(k) else { return false };
            let r = match which {
                Some(w) => self.remove_mob_effect(&mut m, w),
                None => self.clear_mob_effects(&mut m),
            };
            self.mobs.list.put(k, m);
            return r;
        }
        let id = self.ent_id(e);
        let effects = self.other(id).map(crate::effects::saved).unwrap_or_default();
        let (gone, kept): (Vec<Inst>, Vec<Inst>) =
            effects.into_iter().partition(|x| which.is_none_or(|w| x.id == w));
        if gone.is_empty() {
            return false;
        }
        if let Some(n) = self.other_mut(id) {
            crate::effects::save(&kept, n);
        }
        for g in &gone {
            if let Some(event) = self.effect_removal_event(id, &g.id) {
                let _ = self.send(event);
            }
        }
        true
    }

    fn cmd_effect(&mut self, s: &Src, p: &Parsed, seg: &Seg) -> R {
        let w: Vec<&str> = seg.path.iter().map(String::as_str).collect();
        let targets = match p.arg(seg, "targets") {
            Some(t) => self.arg_entities(s, &t, false)?,
            None => vec![self.source_entity(s)?],
        };
        let mut t: Track<Touched> = Track::default();
        if w.get(1) == Some(&"clear") {
            match p.arg(seg, "effect") {
                None => {
                    for e in targets {
                        if self.ent_is_living(e) {
                            let r = self.take_effect(e, None);
                            t.track(self.touched(e), i32::from(r));
                        }
                    }
                    self.track_feedback(
                        s,
                        &t,
                        false,
                        Some(Fail(tr!("commands.effect.clear.everything.failed"))),
                        |sv, n| tr!("commands.effect.clear.everything.success.single", sv.touched_name(n)),
                        |c| tr!("commands.effect.clear.everything.success.multiple", c),
                    )
                }
                Some(ef) => {
                    let effects = self.effects_named(&ef)?;
                    for e in targets {
                        let living = self.ent_is_living(e);
                        let taken = effects.iter().filter(|id| living && self.take_effect(e, Some(id))).count();
                        t.track(self.touched(e), taken as i32);
                    }
                    if t.total == 0 {
                        return Err(Fail(match t.pick(true) {
                            (Some(only), _) => {
                                tr!("commands.effect.clear.specific.failed.single", self.touched_name(only))
                            }
                            (None, n) => tr!("commands.effect.clear.specific.failed.multiple", n),
                        }));
                    }
                    let taken = t.total;
                    self.track_feedback(
                        s,
                        &t,
                        false,
                        None,
                        |sv, n| tr!("commands.effect.clear.specific.success.single", taken, sv.touched_name(n)),
                        |c| tr!("commands.effect.clear.specific.success.multiple", taken, c),
                    )
                }
            }
        } else {
            let effects = self.effects_named(&p.arg(seg, "effect").unwrap_or_default())?;
            let infinite = w.contains(&"infinite");
            let secs: Option<i32> =
                if infinite { Some(-1) } else { p.arg(seg, "seconds").and_then(|v| v.parse().ok()) };
            let duration = |id: &str| match secs {
                Some(v) if instant(id) => v,
                Some(-1) => -1,
                Some(v) => v * 20,
                None if instant(id) => 1,
                None => 600,
            };
            let amplifier: i32 = p.arg(seg, "amplifier").and_then(|v| v.parse().ok()).unwrap_or(0);
            let hide = p.arg(seg, "hideParticles").as_deref() == Some("true");
            for e in targets {
                let mut added = 0;
                if self.ent_is_living(e) {
                    for id in &effects {
                        // The game ties the icon to the particles: hidden particles hide the icon too.
                        let inst = Inst { visible: !hide, icon: !hide, ..Inst::new(id, duration(id), amplifier) };
                        added += i32::from(self.give_effect(e, inst, s.entity));
                    }
                }
                t.track(self.touched(e), added);
            }
            if t.total == 0 {
                return Err(Fail(match t.pick(true) {
                    (Some(only), _) => {
                        tr!("commands.effect.give.failed.single", effects.len(), self.touched_name(only))
                    }
                    (None, n) => tr!("commands.effect.give.failed.multiple", effects.len(), n),
                }));
            }
            let added = t.total;
            self.track_feedback(
                s,
                &t,
                false,
                None,
                |sv, n| tr!("commands.effect.give.success.single", added, sv.touched_name(n)),
                |c| tr!("commands.effect.give.success.multiple", added, c),
            )
        }
    }

    /// The effects an `effect` argument names: one, or those of a tag in its order.
    fn effects_named(&self, text: &str) -> Result<Vec<String>, Fail> {
        let Some(tag) = text.strip_prefix('#') else { return Ok(vec![args::id(text)]) };
        let members = self.cmd.data.tag_members("minecraft:mob_effect", &args::id(tag)).to_vec();
        if members.is_empty() { Err(Fail(tr!("commands.effect.no_effects"))) } else { Ok(members) }
    }

    fn cmd_enchant(&mut self, s: &Src, p: &Parsed, seg: &Seg) -> R {
        let targets = self.arg_entities(s, &p.arg(seg, "targets").unwrap_or_default(), false)?;
        let ench = args::id(&p.arg(seg, "enchantment").unwrap_or_default());
        let level: i32 = p.arg(seg, "level").and_then(|v| v.parse().ok()).unwrap_or(1);
        let defs = crate::enchanting::of(&self.life.pack);
        let Some(def) = defs.get(&ench) else {
            return Err(Fail(tr!("argument.resource.not_found", ench, "minecraft:enchantment")));
        };
        let max = def.max_level;
        if level > max {
            return Err(Fail(tr!("commands.enchant.failed.level", level, max)));
        }
        let single = targets.len() == 1;
        let mut t: Track<Touched> = Track::default();
        for e in &targets {
            // Item in the main hand of any living entity (player, mob, armor stand, mannequin);
            // a living entity whose hand is not modelled reads as empty-handed.
            if !self.ent_is_living(*e) {
                if single {
                    return Err(Fail(tr!("commands.enchant.failed.entity", plain(&self.ent_display(*e)))));
                }
                continue;
            }
            // Another player's hand is enchanted with that player installed.
            let done = match e {
                E::OtherPlayer(_) => self.on_player(*e, |sv| {
                    let done = sv.enchant_hand(E::Player, &ench, level);
                    sv.broadcast_menus();
                    done
                }),
                _ => Some(self.enchant_hand(*e, &ench, level)),
            };
            match done {
                Some(EnchantHand::Done) => t.track(self.touched(*e), 1),
                Some(EnchantHand::Incompatible(item)) if single => {
                    return Err(Fail(tr!("commands.enchant.failed.incompatible", plain(&self.stack_name(&item)))));
                }
                Some(EnchantHand::Empty) | None if single => {
                    let name = if *e == E::Player { self.player_display_name() } else { self.ent_display(*e) };
                    return Err(Fail(tr!("commands.enchant.failed.itemless", plain(&name))));
                }
                _ => {}
            }
        }
        self.broadcast_menus();
        self.track_feedback(
            s,
            &t,
            false,
            Some(Fail(tr!("commands.enchant.failed"))),
            |sv, n| tr!("commands.enchant.success.single", enchantment_name(&ench, level, max), sv.touched_name(n)),
            |c| tr!("commands.enchant.success.multiple", enchantment_name(&ench, level, max), c),
        )
    }

    /// `/enchant` on the main hand of a living entity `e` (an installed player, a mob, an armor
    /// stand, a mannequin; one whose hand is not modelled reads as empty-handed). The stack
    /// changes in place, like the game: no equip sound, no game event.
    fn enchant_hand(&mut self, e: E, ench: &str, level: i32) -> EnchantHand {
        let slot = self.entity_slot_range(e, "weapon.mainhand").first().copied();
        let Some((slot, mut st)) = slot.and_then(|sl| Some((sl, self.slot_get(sl)?))) else {
            return EnchantHand::Empty;
        };
        let defs = crate::enchanting::of(&self.life.pack);
        let items = &self.life.items;
        // The possible-enchantment test (supported items) and compatibility with each enchantment present.
        let have = crate::enchanting::enchants_of(items, &st);
        let fits = defs.get(ench).is_some_and(|def| defs.supports(items, def, &st.id))
            && have.iter().all(|(h, _)| defs.compatible(h, ench));
        if !fits {
            return EnchantHand::Incompatible(st);
        }
        crate::enchanting::upgrade(items, &mut st, ench, level);
        match slot {
            Slot::Player(i) | Slot::PlayerEquipment(i) => self.slots[i] = Some(st),
            Slot::Mob(id, k) => {
                if let Some(m) = self.mobs.get_mut(id) {
                    m.equipment[k] = Some(st);
                    m.needs_sync = true;
                }
            }
            // An armor stand's or a mannequin's compound.
            Slot::Nbt(e, k, sub) => self.write_entity_compound_slot(e, k, sub, Some(&st)),
            _ => {}
        }
        EnchantHand::Done
    }

    fn cmd_damage(&mut self, s: &Src, p: &Parsed, seg: &Seg) -> R {
        let e = self.arg_entity(s, &p.arg(seg, "target").unwrap_or_default(), false)?;
        let amount: f32 = p.arg(seg, "amount").and_then(|v| v.parse().ok()).unwrap_or(0.0);
        let ty = p.arg(seg, "damageType").map_or_else(|| "minecraft:generic".to_owned(), |t| args::id(&t));
        // Source: `at <position>` alone, `by <entity>` (direct and author), `from <author>`.
        let at = p.arg(seg, "location").map(|t| args::vec3(self, s, &t));
        let direct = match p.arg(seg, "entity") {
            Some(t) => Some(self.arg_entity(s, &t, false)?),
            None => None,
        };
        let causing = match p.arg(seg, "cause") {
            Some(t) => Some(self.arg_entity(s, &t, false)?),
            None => direct,
        };
        // What the clients are told of the source is what the command names, whatever the type.
        let id = |x: Option<E>| x.map(|x| self.ent_id(x));
        self.proj.command_source = Some((id(causing), id(direct), at));
        let ok = self.damage_with_source(e, &ty, amount, direct, causing, at);
        self.proj.command_source = None;
        if !ok {
            return Err(Fail(tr!("commands.damage.invulnerable")));
        }
        self.ok_with(s, |sv| tr!("commands.damage.success", jf(amount), sv.ent_display(e)));
        Ok(1)
    }

    /// The server-side damage computation of an entity with a full source: direct entity, author, position.
    fn damage_with_source(
        &mut self,
        e: E,
        ty: &str,
        amount: f32,
        direct: Option<E>,
        causing: Option<E>,
        at: Option<[f64; 3]>,
    ) -> bool {
        // Another player as the author of a hit on an entity: the hit runs with that player
        // installed (the author `Ent::Player` names it), as when it hits in play. The target is
        // read in the command's world, so only while that player stands in it.
        if let Some(author @ E::OtherPlayer(id)) = causing
            && !e.is_player()
            && self.other_player(id).is_some_and(|c| self.stands_here(&c.client_world))
        {
            let direct = direct.map(|x| self.seen_from_player(x, author));
            let hit = |sv: &mut Server| sv.damage_with_source(e, ty, amount, direct, Some(E::Player), at);
            return self.on_player(author, hit).unwrap_or(false);
        }
        // Position of the source: given, otherwise that of the direct entity.
        let src = at.or_else(|| direct.map(|d| self.e_pos(d)));
        // A projectile pushes along its flight, wherever it is (but a potion and a rocket).
        let flight = direct.and_then(|d| if let E::Other(i) = d { self.projectile_push(i) } else { None });
        let by = match causing {
            Some(E::Player) => Some(Ent::Player),
            Some(E::Mob(i)) => Some(Ent::Mob(i)),
            _ => None,
        };
        // Neither a player nor a mob behind it: the thing named in the command, itself its author.
        let thing = causing.or(direct).filter(|c| matches!(c, E::Item(_) | E::Orb(_) | E::Other(_)));
        let thing = thing.filter(|_| matches!(e, E::Player | E::Mob(_))).map(|c| self.thing_of_command(c));
        let take = |s: &mut Self, i: i32| {
            let k = s.mobs.index_of(i)?;
            s.mobs.list.take(k).map(|m| (k, m))
        };
        match e {
            E::OtherPlayer(_) => {
                let (direct, causing) = (direct.map(|x| self.seen_from_player(x, e)), causing.map(|x| self.seen_from_player(x, e)));
                self.on_player(e, |sv| sv.damage_with_source(E::Player, ty, amount, direct, causing, at)).unwrap_or(false)
            }
            E::Player => {
                let dir = crate::mobs::combat::hurt_knockback_dir(flight, src, self.pos);
                // The attacking mob lives in the command's world: taken out of its list there.
                if let Some(Ent::Mob(i)) = by
                    && let Some((k, m)) = take(self, i)
                {
                    let r = self.hurt_player_from_command(|sv| sv.player_hurt_by_mob(&m, ty, amount, Some(dir)));
                    self.mobs.list.put(k, m);
                    return r;
                }
                // A player author (this player itself or another one): named and remembered.
                let author = causing.and_then(|c| self.player_author(c));
                self.with_thing_named(thing, |s| {
                    s.hurt_player_from_command(|sv| sv.command_hurt_by(ty, amount, author.as_ref(), dir))
                })
            }
            E::Mob(i) => {
                let Some((k, mut m)) = take(self, i) else { return false };
                self.mobs.rec.direct_source = by.map(|_| direct == causing);
                let r = self.with_thing_named(thing, |s| s.mob_hurt_dir(&mut m, ty, amount, by, src, flight));
                self.mobs.rec.direct_source = None;
                self.mobs.list.put(k, m);
                r
            }
            E::Item(i) => self.item_hurt(i, ty, amount, by),
            E::Orb(i) => self.orb_hurt(i, ty, amount, by),
            E::Other(i) => self.other_entity_hurt(i, ty, amount, by, src),
        }
    }

    /// The hit of `damage` on entity `id` that is neither a player, a mob, an item nor an orb:
    /// each family as the game takes it; the others (displays, markers, projectiles, primed
    /// TNT...) never take damage.
    pub(crate) fn other_entity_hurt(&mut self, id: i32, ty: &str, amount: f32, by: Option<Ent>, src: Option<[f64; 3]>) -> bool {
        // G5-F06: minecart (and boat).
        if self.cart_ref(id).is_some() {
            let Some((k, mut c)) = self.cart_take(id) else { return false };
            let r = self.cart_hurt(&mut c, ty, amount, by);
            self.cart_put(k, c);
            return r;
        }
        if let Some(landed) = self.deco_hurt(id, ty, amount, by, src) {
            return landed;
        }
        // The shulker bullet takes any hit: destroyed with its sound and particles.
        if self.bullet_destroy(id) {
            return true;
        }
        // F15: End crystal.
        self.crystal_hurt(id, ty, by)
    }

    /// `damage` on the installed player without a mob author: with a player author, refused like a
    /// hit from that player (`pvp`, team), otherwise hurt with that player named as its attacker
    /// (death message, last attacker, kill credit); then the default knockback from `dir`.
    fn command_hurt_by(
        &mut self,
        ty: &str,
        amount: f32,
        author: Option<&crate::mobs::explode::PlayerAuthor>,
        dir: (f64, f64),
    ) -> bool {
        if let Some(a) = author {
            return self.player_hurt_by_author(a, ty, amount, Some(dir));
        }
        self.player_hurt_kb(ty, amount, Some(dir))
    }

    /// `tick query|rate|freeze|unfreeze|step|sprint`.
    fn cmd_tick(&mut self, s: &Src, p: &Parsed, seg: &Seg) -> R {
        let w: Vec<&str> = seg.path.iter().map(String::as_str).collect();
        let ms = |n: u64| text::fixed(f64::from(n as f32 / 1_000_000.0), 1);
        match w.get(1).copied() {
            Some("query") => {
                let t = &self.cmd.ticking;
                let (rate, busy, target) = (text::fixed(f64::from(t.rate()), 1), t.average_tick_nanos(), t.nanos_per_tick());
                let (p50, p95, p99, n) = t.percentiles();
                // The query keeps its status for the source (the same status is relayed by the
                // commands that change it).
                if t.sprinting() {
                    self.ok_quiet(s, tr!("commands.tick.status.sprinting"));
                    self.ok_with(s, |_| tr!("commands.tick.query.rate.sprinting", rate.clone(), ms(busy)));
                } else {
                    let status = if t.frozen() {
                        "commands.tick.status.frozen"
                    } else if target < busy {
                        "commands.tick.status.lagging"
                    } else {
                        "commands.tick.status.running"
                    };
                    self.ok_quiet(s, tr!(status));
                    self.ok_with(s, |_| tr!("commands.tick.query.rate.running", rate.clone(), ms(busy), ms(target)));
                }
                self.ok_with(s, |_| tr!("commands.tick.query.percentiles", ms(p50), ms(p95), ms(p99), n as i32));
                Ok(self.cmd.ticking.rate() as i32)
            }
            Some("rate") => {
                let r: f32 = p.arg(seg, "rate").and_then(|v| v.parse().ok()).unwrap_or(20.0);
                self.cmd.ticking.set_rate(r);
                self.on_tick_rate_changed();
                self.send_ticking_state();
                self.ok_with(s, |_| tr!("commands.tick.rate.success", text::fixed(f64::from(r), 1)));
                Ok(r as i32)
            }
            Some(f @ ("freeze" | "unfreeze")) => {
                let freeze = f == "freeze";
                if freeze {
                    if let Some(rep) = self.cmd.ticking.stop_sprinting() {
                        self.sprint_finished(&rep, Some(s));
                    }
                    if self.cmd.ticking.stop_stepping() {
                        self.send_ticking_step();
                    }
                }
                self.cmd.ticking.set_frozen(freeze);
                self.send_ticking_state();
                let key = if freeze { "commands.tick.status.frozen" } else { "commands.tick.status.running" };
                self.ok_with(s, |_| tr!(key));
                Ok(i32::from(freeze))
            }
            Some("step") => {
                if w.get(2) == Some(&"stop") {
                    if !self.cmd.ticking.stop_stepping() {
                        return Err(Fail(tr!("commands.tick.step.stop.fail")));
                    }
                    self.send_ticking_step();
                    self.ok_with(s, |_| tr!("commands.tick.step.stop.success"));
                    return Ok(1);
                }
                let n = p.arg(seg, "time").map_or(1, |t| super::cmds_basic::time_ticks(&t));
                if !self.cmd.ticking.step_if_frozen(n) {
                    return Err(Fail(tr!("commands.tick.step.fail")));
                }
                self.send_ticking_step();
                self.ok_with(s, |_| tr!("commands.tick.step.success", n));
                Ok(1)
            }
            Some("sprint") => {
                if w.get(2) == Some(&"stop") {
                    let Some(rep) = self.cmd.ticking.stop_sprinting() else {
                        return Err(Fail(tr!("commands.tick.sprint.stop.fail")));
                    };
                    self.sprint_finished(&rep, Some(s));
                    self.ok_with(s, |_| tr!("commands.tick.sprint.stop.success"));
                    return Ok(1);
                }
                let n = p.arg(seg, "time").map_or(1, |t| super::cmds_basic::time_ticks(&t));
                let interrupted = self.cmd.ticking.request_sprint(n.max(0) as u64);
                self.send_ticking_state();
                if interrupted {
                    self.ok_with(s, |_| tr!("commands.tick.sprint.stop.success"));
                }
                self.ok_with(s, |_| tr!("commands.tick.status.sprinting"));
                Ok(1)
            }
            _ => Err(Fail(tr!("command.unknown.command"))),
        }
    }

    /// State of the cadence (rate, freeze) to the client.
    pub(crate) fn send_ticking_state(&self) {
        let t = &self.cmd.ticking;
        let _ = self.send(Event::TickingState { rate: t.rate(), frozen: t.frozen() });
    }

    /// Remaining steps to the client.
    pub(crate) fn send_ticking_step(&self) {
        let _ = self.send(Event::TickingStep(self.cmd.ticking.step()));
    }

    /// End of a sprint: report to the one who stopped it (`by`; at its term, the source "Server") and
    /// to the operators (grey italic), previous freeze restored and announced.
    pub(crate) fn sprint_finished(&mut self, rep: &crate::tickrate::SprintReport, by: Option<&Src>) {
        let msg = tr!("commands.tick.sprint.report", rep.ticks_per_second, rep.ms_per_tick.clone());
        match by {
            Some(by) => self.ok(by, msg),
            None => {
                let src = self.server_reply_source();
                self.ok(&src, msg);
            }
        }
        self.on_tick_rate_changed();
        self.send_ticking_state();
    }
}

fn to_e(e: Ent) -> E {
    match e {
        Ent::Player => E::Player,
        Ent::Mob(i) => E::Mob(i),
    }
}

/// Full name of an enchantment: level in Roman numerals
/// if the maximum level exceeds 1; curses in red, otherwise grey.
pub fn enchantment_name(id: &str, level: i32, max: i32) -> Component {
    let mut c = Component::text("");
    c.extra.push(tr!(&format!("enchantment.{}", id.replace(':', "."))));
    if level != 1 || max != 1 {
        c.extra.push(lit(" "));
        c.extra.push(tr!(&format!("enchantment.level.{level}")));
    }
    let curse = id.ends_with("_curse");
    c.style.color = Some(if curse { 0xFF5555 } else { 0xAAAAAA });
    c
}

/// English of the server (read from the jar once per process, at the world's opening): the
/// language a server alone flattens its texts in.
pub(crate) static SERVER_LANG: std::sync::OnceLock<&'static rc_text::Lang> = std::sync::OnceLock::new();

thread_local! {
    /// The client's active language on this integrated server's thread (one server per thread):
    /// like the game's integrated server, which shares its client's table, the texts are then
    /// flattened in it (names matched by `name=`, error parameters, test failures).
    static CLIENT_LANG: std::cell::RefCell<Option<std::sync::Arc<rc_text::Lang>>> =
        const { std::cell::RefCell::new(None) };
}

/// The client's table this thread's server flattens its texts in (`None`: its own English).
pub(crate) fn set_client_language(lang: Option<std::sync::Arc<rc_text::Lang>>) {
    CLIENT_LANG.with(|l| *l.borrow_mut() = lang);
}

/// `f` run with the server's language: its client's table when it has one, otherwise `english`.
pub(crate) fn in_server_language<T>(english: &rc_text::Lang, f: impl FnOnce(&rc_text::Lang) -> T) -> T {
    CLIENT_LANG.with(|client| match client.borrow().as_deref() {
        Some(lang) => f(lang),
        None => f(english),
    })
}

/// Command error quoted in the message of another one (a text component's selector), in the
/// server's language.
pub(crate) fn error_text(key: &str, args: &[String]) -> String {
    plain(&Component::translate(key, args.iter().map(|a| rc_text::Arg::Text(a.clone())).collect()))
}

/// Plain text of a component in the server's language (error parameters passed as a string by
/// the game).
pub fn plain(c: &Component) -> String {
    let fallback = rc_text::Lang::default();
    in_server_language(SERVER_LANG.get().copied().unwrap_or(&fallback), |lang| rc_text::plain_string(c, lang))
}

// ---------------------------------------------------------------------------------------------
// `/debug start|stop|function` and `/jfr` (visible profiling, `integrated-server.md`).

/// Tick profiler of `/debug start`: requested (starts at the beginning of the next tick, like the
/// game), then running since (instant, tick number).
#[derive(Clone, Copy)]
enum TickProfiler {
    Off,
    Pending,
    Running(std::time::Instant, u64),
}

/// Trace of `/debug function`: file text, indent of the last line, expected result
/// on the current line.
struct Tracer {
    out: String,
    last_indent: usize,
    waiting: bool,
}

thread_local! {
    // One integrated server per thread: state specific to each server thread (parallel tests).
    static TICK_PROFILER: std::cell::Cell<TickProfiler> = const { std::cell::Cell::new(TickProfiler::Off) };
    static TRACE: std::cell::RefCell<Option<Tracer>> = const { std::cell::RefCell::new(None) };
}

impl Tracer {
    fn indent(&mut self, depth: usize) {
        for _ in 0..depth + 1 {
            self.out.push_str("    ");
        }
    }

    fn new_line(&mut self) {
        if self.waiting {
            self.out.push('\n');
            self.waiting = false;
        }
    }
}

/// A trace of `/debug function` is in progress.
pub(crate) fn tracing() -> bool {
    TRACE.with(|t| t.borrow().is_some())
}

/// Tests: the text `/debug function` writes for what `f` runs (a trace installed around it).
#[cfg(test)]
pub(crate) fn trace_of(f: impl FnOnce()) -> String {
    TRACE.with(|t| *t.borrow_mut() = Some(Tracer { out: String::new(), last_indent: 0, waiting: false }));
    f();
    TRACE.with(|t| t.borrow_mut().take()).map(|t| t.out).unwrap_or_default()
}

fn with_trace(f: impl FnOnce(&mut Tracer)) -> bool {
    TRACE.with(|t| match t.borrow_mut().as_mut() {
        Some(tr) => {
            f(tr);
            true
        }
        None => false,
    })
}

/// Call of a traced function (`[F] id size=n`).
pub(crate) fn trace_call(depth: usize, id: &str, size: usize) {
    with_trace(|t| {
        t.new_line();
        t.indent(depth);
        t.last_indent = depth;
        t.out.push_str(&format!("[F] {id} size={size}\n"));
    });
}

/// Start of a traced command (`[C] command`, expected result on the same line).
pub(crate) fn trace_command(depth: usize, command: &str) {
    with_trace(|t| {
        t.new_line();
        t.indent(depth);
        t.last_indent = depth;
        t.out.push_str("[C] ");
        t.out.push_str(command);
        t.waiting = true;
    });
}

/// Result of a successful command (` -> v`, or `[R = v] command` on a separate line).
pub(crate) fn trace_return(depth: usize, command: &str, result: i32) {
    with_trace(|t| {
        if t.waiting {
            t.out.push_str(&format!(" -> {result}\n"));
            t.waiting = false;
        } else {
            t.indent(depth);
            t.last_indent = depth;
            t.out.push_str(&format!("[R = {result}] {command}\n"));
        }
    });
}

/// Message sent to the source of a traced command (success or direct failure): the trace
/// replaces the output, line `[M] text`. True if the message was taken by the trace.
pub(crate) fn trace_message(msg: &Component) -> bool {
    if TRACE.with(|t| t.borrow().is_none()) {
        return false;
    }
    let text = plain(msg);
    with_trace(|t| {
        t.new_line();
        let d = t.last_indent + 1;
        t.indent(d);
        t.out.push_str("[M] ");
        t.out.push_str(&text);
        t.out.push('\n');
    })
}

/// Command exception: `[E] text` WITHOUT a line end (like the game: the next line sticks to
/// it) and indentation of the rest raised by one level. Also written in forked mode.
pub(crate) fn trace_error(msg: &Component) {
    let text = plain(msg);
    with_trace(|t| {
        t.new_line();
        let d = t.last_indent + 1;
        t.indent(d);
        t.last_indent = d;
        t.out.push_str("[E] ");
        t.out.push_str(&text);
    });
}

/// Start of a server tick: a requested profiling starts here.
pub(crate) fn debug_profiler_tick_start(tick: u64) {
    TICK_PROFILER.with(|p| {
        if matches!(p.get(), TickProfiler::Pending) {
            p.set(TickProfiler::Running(std::time::Instant::now(), tick));
        }
    });
}

/// Timestamp of the game's file names (`yyyy-MM-dd_HH.mm.ss`, local time).
fn file_stamp() -> String {
    let (y, mo, d, h, mi, s) = crate::storage::local_datetime(crate::progress::now_ms());
    format!("{y:04}-{mo:02}-{d:02}_{h:02}.{mi:02}.{s:02}")
}

impl Server {
    /// The game's folder (folder of the integrated server): parent of `saves`.
    fn game_dir(&self) -> std::path::PathBuf {
        self.world.parent().and_then(|p| p.parent()).map_or_else(|| ".".into(), std::path::Path::to_path_buf)
    }

    pub(crate) fn cmd_debug(&mut self, s: &Src, p: &Parsed, seg: &Seg) -> R {
        match seg.path.get(1).map(String::as_str) {
            Some("start") => {
                if !matches!(TICK_PROFILER.with(std::cell::Cell::get), TickProfiler::Off) {
                    return Err(Fail(tr!("commands.debug.alreadyRunning")));
                }
                TICK_PROFILER.with(|t| t.set(TickProfiler::Pending));
                self.ok_with(s, |_| tr!("commands.debug.started"));
                Ok(0)
            }
            Some("stop") => {
                let state = TICK_PROFILER.with(std::cell::Cell::get);
                // Stop before the first tick: empty results (0 s, 0 tick, NaN per second) and,
                // as in game 26.3, the deferred start is NOT cancelled: profiling
                // still starts on the next tick (a new `start` answers "already started").
                let (secs, ticks) = match state {
                    TickProfiler::Off => return Err(Fail(tr!("commands.debug.notRunning"))),
                    TickProfiler::Pending => (0.0, 0),
                    TickProfiler::Running(t0, k0) => {
                        TICK_PROFILER.with(|t| t.set(TickProfiler::Off));
                        (t0.elapsed().as_secs_f64(), self.tick.saturating_sub(k0) as i32)
                    }
                };
                let tps = f64::from(ticks) / secs;
                self.ok_with(s, |_| tr!("commands.debug.stopped", text::f2(secs), ticks, text::f2(tps)));
                Ok(if tps.is_nan() { 0 } else { tps as i32 })
            }
            Some("function") => self.cmd_debug_function(s, p, seg),
            _ => Err(Fail(tr!("command.unknown.command"))),
        }
    }

    fn cmd_debug_function(&mut self, s: &Src, p: &Parsed, seg: &Seg) -> R {
        // Tracing cannot hand a result back to a function (`return run`): refused first.
        if self.cmd.flow.ret_mode {
            return Err(Fail(tr!("commands.debug.function.noReturnRun")));
        }
        if TRACE.with(|t| t.borrow().is_some()) {
            return Err(Fail(tr!("commands.debug.function.noRecursion")));
        }
        // A tag that holds no function traces nothing and answers with zero functions, like the game.
        let name = p.arg(seg, "name").unwrap_or_default();
        let ids: Vec<String> = self.function_ids(&name)?.as_slice().to_vec();
        let file = format!("debug-trace-{}.txt", file_stamp());
        let dir = self.game_dir().join("debug");
        // The game opens the trace file before it queues any function: when that fails, it says
        // so, runs nothing, then still answers with zero functions (not a failure).
        let Ok(mut out) = std::fs::create_dir_all(&dir).and_then(|()| std::fs::File::create(dir.join(&file))) else {
            self.fail(s, tr!("commands.debug.function.traceFailed"));
            self.ok(s, tr!("commands.debug.function.success.multiple", 0, 0, file));
            return Ok(0);
        };
        TRACE.with(|t| *t.borrow_mut() = Some(Tracer { out: String::new(), last_indent: 0, waiting: false }));
        let mut total = 0usize;
        let mut functions = 0usize;
        let mut single = String::new();
        for id in &ids {
            let Some(f) = self.cmd.functions.get(id) else { continue };
            total += f.line_texts().filter(|l| !l.trim().is_empty() && !l.trim().starts_with('#')).count();
            functions += 1;
            single.clone_from(id);
            with_trace(|t| {
                t.new_line();
                t.out.push_str(id);
                t.out.push('\n');
            });
            let mut fs = s.clone();
            fs.silent = false;
            let _ = self.run_functions(&fs, id, false);
        }
        let trace = TRACE.with(|t| t.borrow_mut().take()).map(|t| t.out).unwrap_or_default();
        // A write error once the file is open goes unnoticed, like the game's print writer.
        let _ = std::io::Write::write_all(&mut out, trace.as_bytes());
        let msg = if functions == 1 {
            tr!("commands.debug.function.success.single", total, lit(single), file)
        } else {
            tr!("commands.debug.function.success.multiple", total, functions, file)
        };
        self.ok(s, msg);
        Ok(total as i32)
    }

    /// `/jfr`: the Java virtual machine's recorder does not exist here; the game's replies
    /// when it does not start (`start`) and when no recording is in progress (`stop`).
    pub(crate) fn cmd_jfr(&mut self, _s: &Src, _p: &Parsed, seg: &Seg) -> R {
        match seg.path.get(1).map(String::as_str) {
            Some("start") => Err(Fail(tr!("commands.jfr.start.failed"))),
            Some("stop") => Err(Fail(tr!("commands.jfr.dump.failed", "Not currently profiling"))),
            _ => Err(Fail(tr!("command.unknown.command"))),
        }
    }
}

#[cfg(test)]
mod debug_tests {
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;

    use crate::server::Server;

    /// Test world laid out like the game (`<game>/saves/w`) with a function `t:f`; client
    /// session kept to read the messages.
    fn open(tag: &str) -> Option<(Server, rc_client::Session, std::path::PathBuf)> {
        let (Some(world), Some(data)) = (crate::tests::test_world(), rc_testdata::version_data()) else {
            eprintln!("test world or data missing: test skipped");
            return None;
        };
        let copy = crate::tests::fresh_copy(&world, tag);
        let game = copy.with_extension("game");
        let _ = std::fs::remove_dir_all(&game);
        let dir = game.join("saves").join("w");
        std::fs::create_dir_all(dir.parent().unwrap()).unwrap();
        std::fs::rename(&copy, &dir).unwrap();
        let pack = dir.join("datapacks").join("t");
        std::fs::create_dir_all(pack.join("data/t/function")).unwrap();
        std::fs::write(pack.join("pack.mcmeta"), r#"{"pack":{"pack_format":129,"description":"t"}}"#).unwrap();
        std::fs::write(
            pack.join("data/t/function/f.mcfunction"),
            "# comment\nscoreboard objectives add dbg dummy\nscoreboard players set #a dbg 7\nkill @e[tag=nobody]\nexecute as @e[type=player] run kill @e[tag=nobody]\n",
        )
        .unwrap();
        crate::tests::solo_slot();
        let uuid = rc_client::offline_uuid("S2V5");
        let (session, peer) = rc_client::memory::session(Arc::new(data.clone()), uuid).expect("session");
        let opts = crate::Options {
            world: dir.clone(),
            name: "S2V5".into(),
            uuid,
            info: rc_packets::play::ClientInformation { view_distance: 2, ..Default::default() },
            sim_distance: 12,
            packs: Default::default(),
        };
        let s = match Server::open(opts, uuid, Arc::new(data), peer, Arc::new(AtomicBool::new(false))) {
            Ok(s) => s,
            Err((_, e)) => panic!("ouverture : {e}"),
        };
        Some((s, session, game))
    }

    fn run(s: &mut Server, c: &str) -> (bool, i32) {
        let mut src = s.player_source();
        src.level = 4;
        s.perform(src, c)
    }

    /// Chat messages received since the last read (key and arguments as text).
    fn chats(session: &rc_client::Session) -> Vec<String> {
        let mut out = Vec::new();
        while let Ok(e) = session.events.try_recv() {
            if let rc_client::Event::Chat { component, .. } = e {
                out.push(format!("{component:?}"));
            }
        }
        out
    }

    fn tick(s: &mut Server) {
        super::debug_profiler_tick_start(s.tick);
        s.game_tick();
        s.tick += 1;
    }

    /// `/debug start|stop` and `/jfr`: game messages (before: "unknown command").
    #[test]
    fn debug_start_stop_and_jfr() {
        let Some((mut s, session, game)) = open("s2v5-debug") else { return };
        s.loaded = true;
        chats(&session);
        assert!(!run(&mut s, "debug stop").0);
        assert!(chats(&session).iter().any(|c| c.contains("commands.debug.notRunning")));
        assert!(run(&mut s, "debug start").0);
        assert!(chats(&session).iter().any(|c| c.contains("commands.debug.started")));
        assert!(!run(&mut s, "debug start").0);
        assert!(chats(&session).iter().any(|c| c.contains("commands.debug.alreadyRunning")));
        // Stop before the first tick: empty results, like the game (0.00 s, 0 tick, NaN).
        assert_eq!(run(&mut s, "debug stop"), (true, 0));
        let c = chats(&session);
        let stop = c.iter().find(|c| c.contains("commands.debug.stopped")).expect("stop");
        assert!(stop.contains("Text(\"0.00\"), Text(\"0\"), Text(\"NaN\")"), "{stop}");
        // Quirk of 26.3: the deferred start is not cancelled by the stop, a new `start`
        // is refused and profiling starts anyway on the first tick.
        assert!(!run(&mut s, "debug start").0);
        assert!(chats(&session).iter().any(|c| c.contains("commands.debug.alreadyRunning")));
        // Six ticks: profiling starts at the beginning of the first (the game's deferred start).
        for _ in 0..6 {
            tick(&mut s);
        }
        assert!(run(&mut s, "debug stop").0);
        let c = chats(&session);
        let stop = c.iter().find(|c| c.contains("commands.debug.stopped")).expect("stop 2");
        assert!(stop.contains("Text(\"6\")"), "{stop}");
        assert!(!run(&mut s, "jfr start").0);
        assert!(chats(&session).iter().any(|c| c.contains("commands.jfr.start.failed")));
        assert!(!run(&mut s, "jfr stop").0);
        let c = chats(&session);
        assert!(
            c.iter().any(|c| c.contains("commands.jfr.dump.failed") && c.contains("Not currently profiling")),
            "{c:?}"
        );
        drop(s);
        let _ = std::fs::remove_dir_all(game);
    }

    /// `/debug function`: trace file in `<game>/debug`, game message.
    #[test]
    fn debug_function_trace() {
        let Some((mut s, session, game)) = open("s2v5-trace") else { return };
        s.loaded = true;
        chats(&session);
        assert_eq!(run(&mut s, "debug function t:f"), (true, 4));
        let c = chats(&session);
        let msg = c.iter().find(|c| c.contains("commands.debug.function.success.single")).expect("message");
        assert!(msg.contains("t:f") && msg.contains("debug-trace-"), "{msg}");
        let files: Vec<_> = std::fs::read_dir(game.join("debug")).unwrap().flatten().map(|e| e.path()).collect();
        assert_eq!(files.len(), 1);
        let text = std::fs::read_to_string(&files[0]).unwrap();
        let mut lines = text.lines();
        assert_eq!(lines.next(), Some("t:f"));
        assert_eq!(lines.next(), Some("    [F] t:f size=4"));
        assert_eq!(lines.next(), Some("        [C] scoreboard objectives add dbg dummy"));
        assert_eq!(lines.next(), Some("            [M] Created new objective [dbg]"));
        // Result = number of objectives of the scoreboard (the test world already has some).
        let r = lines.next().unwrap_or_default();
        assert!(r.starts_with("        [R = ") && r.ends_with("] scoreboard objectives add dbg dummy"), "{r}");
        assert!(text.contains("[C] kill @e[tag=nobody]"), "{text}");
        // An exception writes `[E]` then `[M]` (same line); in forked mode, `[E]` alone.
        assert_eq!(text.matches("[E] No entity was found").count(), 2, "{text}");
        assert_eq!(text.matches("[M] No entity was found").count(), 1, "{text}");
        drop(s);
        let _ = std::fs::remove_dir_all(game);
    }
}

/// `/summon` with a UUID already in the world, `/debug function` whose trace file cannot be
/// opened. Fresh flat world: the 26.3 data cache and the client jar are required (absent: FAILURE).
#[cfg(test)]
mod summon_and_trace_tests {
    use std::sync::Arc;

    use crate::blocks::probe::Probe;
    use crate::newworld::{NewWorld, Preset, create_world};

    const PACK_META: &str = r#"{"pack":{"description":"trace","min_format":129,"max_format":129}}"#;

    /// Flat world opened from `<game>/saves/world` (the trace goes to `<game>/debug`), with the
    /// function `t:f` that sets `#ran` on the objective `t`. Returns the game folder too.
    fn open(tag: &str) -> (Probe, std::path::PathBuf) {
        let data = Arc::new(rc_testdata::version_data().expect("summon and trace tests: game data cache missing"));
        assert!(crate::registries::client_jar(&data).is_some(), "summon and trace tests: client jar missing");
        let game =
            rc_testdata::scratch(std::env::temp_dir().join(format!("rc-summon-trace-{tag}-{}", std::process::id())));
        let world = game.join("saves").join("world");
        let mut w = NewWorld::new(tag);
        w.seed = 1;
        w.preset = Preset::Flat;
        w.allow_commands = true;
        create_world(&world, &data, &w).expect("world creation");
        let pack = world.join("datapacks").join("t");
        let function = pack.join("data").join("t").join("function").join("f.mcfunction");
        std::fs::create_dir_all(function.parent().expect("function folder")).expect("pack folders");
        std::fs::write(pack.join("pack.mcmeta"), PACK_META).expect("pack meta");
        std::fs::write(&function, "scoreboard players set #ran t 1\n").expect("function");
        let mut p = Probe::open(&world, data);
        p.s.loaded = true;
        p.s.teleport = None;
        let src = p.s.server_source();
        assert!(p.s.perform(src, "scoreboard objectives add t dummy").0, "objective");
        let _ = p.take_events();
        (p, game)
    }

    /// The command run by an operator: (success, value, what it sent).
    fn operator(p: &mut Probe, text: &str) -> (bool, i32, String) {
        let _ = p.take_events();
        let mut src = p.s.player_source();
        src.level = 4;
        let (ok, value) = p.s.perform(src, text);
        let sent: Vec<String> = p.take_events().iter().map(|e| format!("{e:?}")).collect();
        (ok, value, sent.join("\n"))
    }

    /// A UUID already in the world is refused, whether the summoned entity or one of the
    /// passengers of its compound carries it, kept compound or mob alike. Before: a second marker
    /// was added with the same UUID under another network identifier.
    #[test]
    fn summon_refuses_a_uuid_already_in_the_world() {
        let (mut p, _game) = open("uuid");
        let marker = "summon minecraft:marker 0 -60 0 {UUID:[I;1,2,3,4]}";
        let (ok, _, sent) = operator(&mut p, marker);
        assert!(ok, "first marker: {sent}");
        for again in [
            marker,
            "summon minecraft:pig 0 -60 0 {UUID:[I;1,2,3,4]}",
            "summon minecraft:pig 0 -60 0 {Passengers:[{id:\"minecraft:marker\",UUID:[I;1,2,3,4]}]}",
        ] {
            let (ok, _, sent) = operator(&mut p, again);
            assert!(!ok, "{again}: accepted");
            assert!(sent.contains("commands.summon.failed.uuid"), "{again}: {sent}");
        }
        let (ok, _, sent) = operator(&mut p, "summon minecraft:marker 0 -60 0 {UUID:[I;1,2,3,5]}");
        assert!(ok, "another UUID: {sent}");
    }

    /// The game opens the trace file before it queues the functions: a file standing where the
    /// `debug` folder goes makes it say so, run nothing and answer with zero functions (a
    /// success). Before: the function ran and the answer named it. Once the way is clear, the same
    /// command traces and runs it.
    #[test]
    fn a_trace_file_that_cannot_be_opened_runs_nothing() {
        let (mut p, game) = open("blocked");
        std::fs::write(game.join("debug"), "in the way").expect("file in the way");
        let (ok, value, sent) = operator(&mut p, "debug function t:f");
        assert!(ok, "{sent}");
        assert_eq!(value, 0);
        assert!(sent.contains("commands.debug.function.traceFailed"), "{sent}");
        assert!(sent.contains("commands.debug.function.success.multiple"), "{sent}");
        assert_eq!(p.s.cmd.scores.get("#ran", "t"), None, "the function ran");
        std::fs::remove_file(game.join("debug")).expect("file removed");
        let (ok, _, sent) = operator(&mut p, "debug function t:f");
        assert!(ok && sent.contains("commands.debug.function.success.single"), "{sent}");
        assert_eq!(p.s.cmd.scores.get("#ran", "t"), Some(1), "the function did not run");
    }
}
