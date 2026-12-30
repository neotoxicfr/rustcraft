//! Effect cloud of lingering potions: wait, radius that shrinks
//! each tick and at each victim, effects applied every 5 ticks (instant ones at
//! half power), reapplication delay per victim.

use std::sync::Arc;

use rc_client::{EntityEvent, Event};
use rc_proto::nbt::Nbt;
use rc_proto_v777::entity::{AddEntity, Meta, Particle};

use crate::common_fields::Kept;
use crate::drops::Common;
use crate::effects::Inst;
use crate::mobs::mob::Ent;
use crate::mobs::track::Observers;
use crate::player::Stack;
use crate::progress::pred::Who;
use crate::server::Server;

#[cfg(test)]
#[path = "cloud_tests.rs"]
mod tests;

#[derive(Debug, Clone)]
pub struct Cloud {
    pub id: i32,
    pub uuid: u128,
    pub pos: [f64; 3],
    pub owner: Option<u128>,
    pub radius: f32,
    pub radius_on_use: f32,
    pub radius_per_tick: f32,
    pub duration: i32,
    pub duration_on_use: i32,
    pub wait_time: i32,
    pub reapplication: i32,
    pub age: i32,
    /// Stack the effects come from (`potion_contents`). Like `duration_scale`, set before the
    /// cloud's first tick and never after: its effects are decoded once.
    pub potion: Option<Stack>,
    pub duration_scale: f32,
    /// The effects of `potion` at `duration_scale`, decoded by the first pass that needs them.
    decoded: Option<Arc<[Inst]>>,
    /// F15: own particle (`custom_particle`: kind, power), dragon's breath.
    pub custom_particle: Option<(String, f32)>,
    /// Victims (network identifier) and tick when they become susceptible again.
    pub victims: Vec<(i32, i32)>,
    pub waiting: bool,
    pub removed: bool,
    /// Clients holding it.
    pub(crate) observers: Observers,
    /// Rank in the entity walk (`walk::next_rank`), stamped when it enters the list.
    pub rank: u64,
    sent_radius: f32,
    sent_waiting: bool,
    /// Position and rotation its clients know: only a command changes them, and they go out with
    /// the next change of its data.
    sent_place: ([f64; 3], [f32; 2]),
    /// Velocity (explosion pushes; a cloud never moves), saved, and the last one sent.
    pub vel: [f64; 3],
    pub sent_vel: [f64; 3],
    /// Common fields, kept as read: a cloud never falls, burns nor turns by itself.
    pub rot: [f32; 2],
    fall: f64,
    fire: i32,
    pub(crate) on_ground: bool,
    common: Common,
    pub(crate) kept: Kept,
}

impl Cloud {
    pub fn new(id: i32, pos: [f64; 3]) -> Cloud {
        let mut rng = crate::mobs::jrand::JRand::from_time(i64::from(id) ^ 0x4145);
        let uuid = (rng.next_long() as u128) << 64 | rng.next_long() as u64 as u128;
        Cloud {
            id,
            uuid,
            pos,
            owner: None,
            radius: 3.0,
            radius_on_use: 0.0,
            radius_per_tick: 0.0,
            duration: -1,
            duration_on_use: 0,
            wait_time: 20,
            reapplication: 20,
            age: 0,
            potion: None,
            duration_scale: 1.0,
            decoded: None,
            custom_particle: None,
            victims: Vec::new(),
            waiting: false,
            removed: false,
            observers: Observers::default(),
            rank: 0,
            sent_radius: 3.0,
            sent_waiting: false,
            sent_place: (pos, [0.0; 2]),
            vel: [0.0; 3],
            sent_vel: [0.0; 3],
            rot: [0.0; 2],
            fall: 0.0,
            fire: 0,
            on_ground: false,
            common: Common::default(),
            kept: Kept::default(),
        }
    }

    pub(crate) fn set_radius(&mut self, r: f32) {
        self.radius = r.clamp(0.0, 32.0);
    }

    fn effects(&mut self) -> Arc<[Inst]> {
        let decode = || self.potion.as_ref().map(|s| crate::potions::stack_effects(s, self.duration_scale));
        Arc::clone(self.decoded.get_or_insert_with(|| decode().unwrap_or_default().into()))
    }

    /// Box (width 2 × radius, height 0.5).
    pub fn bbox(&self) -> rc_physics::Aabb {
        let r = f64::from(self.radius);
        rc_physics::Aabb {
            min: [self.pos[0] - r, self.pos[1], self.pos[2] - r],
            max: [self.pos[0] + r, self.pos[1] + 0.5, self.pos[2] + r],
        }
    }

    /// Particle colour (opaque).
    fn color(&self) -> u32 {
        let c = self.potion.as_ref().map_or(-13083194, super::hits::potion_color);
        (c as u32) | 0xFF00_0000
    }

    /// The cloud's compound (`cooldown`: its portal delay, kept by the server).
    pub fn to_nbt(&self, cooldown: i32) -> Nbt {
        let mut f: Vec<(String, Nbt)> = vec![("id".into(), Nbt::String("minecraft:area_effect_cloud".into()))];
        let part = crate::drops::Part {
            pos: self.pos,
            vel: self.vel,
            rot: self.rot,
            fall: self.fall,
            fire: self.fire,
            on_ground: self.on_ground,
            common: self.common,
            cooldown,
            uuid: self.uuid,
        };
        crate::drops::write_common(&mut f, part, &self.kept);
        f.extend([
            ("Age".into(), Nbt::Int(self.age)),
            ("Duration".into(), Nbt::Int(self.duration)),
            ("WaitTime".into(), Nbt::Int(self.wait_time)),
            ("ReapplicationDelay".into(), Nbt::Int(self.reapplication)),
            ("DurationOnUse".into(), Nbt::Int(self.duration_on_use)),
            ("RadiusOnUse".into(), Nbt::Float(self.radius_on_use)),
            ("RadiusPerTick".into(), Nbt::Float(self.radius_per_tick)),
            ("Radius".into(), Nbt::Float(self.radius)),
        ]);
        if let Some(o) = self.owner {
            f.push(("Owner".into(), super::save::uuid_nbt(o)));
        }
        if let Some(c) = self.potion.as_ref().and_then(|s| crate::items::component(s, "minecraft:potion_contents")) {
            f.push(("potion_contents".into(), c.clone()));
        }
        if self.duration_scale != 1.0 {
            f.push(("potion_duration_scale".into(), Nbt::Float(self.duration_scale)));
        }
        if let Some((ty, power)) = &self.custom_particle {
            // Power omitted when it is 1 (the format's default value).
            let mut p = vec![("type".into(), Nbt::String(ty.clone()))];
            if *power != 1.0 {
                p.push(("power".into(), Nbt::Float(*power)));
            }
            f.push(("custom_particle".into(), Nbt::Compound(p)));
        }
        Nbt::Compound(f)
    }

    pub fn from_nbt(id: i32, e: &Nbt) -> Cloud {
        let mut c = Cloud::new(id, crate::nbtio::entity_pos(e));
        c.vel = crate::nbtio::motion(e.get("Motion")).unwrap_or_default();
        c.sent_vel = c.vel;
        c.rot = crate::nbtio::entity_rot(e);
        (c.fire, c.on_ground, c.fall, c.common) = crate::drops::read_common(e);
        c.kept = Kept::read(e);
        let i = |k: &str, d: i32| crate::nbtio::int(e, k).map_or(d, |v| v as i32);
        let f = |k: &str, d: f32| crate::nbtio::float(e, k).unwrap_or(d);
        c.age = i("Age", 0);
        c.duration = i("Duration", -1);
        c.wait_time = i("WaitTime", 20);
        c.reapplication = i("ReapplicationDelay", 20);
        c.duration_on_use = i("DurationOnUse", 0);
        c.radius_on_use = f("RadiusOnUse", 0.0);
        c.radius_per_tick = f("RadiusPerTick", 0.0);
        c.set_radius(f("Radius", 3.0));
        c.sent_radius = c.radius;
        c.owner = super::save::uuid_of(e.get("Owner"));
        if let Some(u) = super::save::uuid_of(e.get("UUID")) {
            c.uuid = u;
        }
        if let Some(p) = e.get("potion_contents") {
            let mut s = Stack { id: "minecraft:potion".into(), count: 1, components: None };
            crate::items::set_component(&mut s, "minecraft:potion_contents", p.clone());
            c.potion = Some(s);
        }
        c.duration_scale = f("potion_duration_scale", 1.0);
        c.custom_particle = e.get("custom_particle").and_then(|p| {
            let ty = match p {
                Nbt::String(s) => s.clone(),
                _ => p.get("type").and_then(Nbt::as_str)?.to_owned(),
            };
            Some((ty, crate::nbtio::float(p, "power").unwrap_or(1.0)))
        });
        c
    }
}

impl Server {
    /// A cloud read from its compound (`/summon`, a chunk), added to the world.
    pub(crate) fn cloud_load(&mut self, n: &Nbt) -> i32 {
        let id = self.proj_new_id();
        self.load_portal_cooldown(id, n);
        let c = Cloud::from_nbt(id, n);
        self.cloud_add(c);
        id
    }

    /// The cloud of slot `i` read back from the compound of a `/data` change: its victims and what
    /// its clients know stay, the values that changed are sent.
    pub(crate) fn cloud_modified(&mut self, i: usize, n: &Nbt) {
        let was = &self.proj.clouds[i];
        let id = was.id;
        self.load_portal_cooldown(id, n);
        let was = &self.proj.clouds[i];
        let c = Cloud {
            uuid: was.uuid,
            victims: was.victims.clone(),
            waiting: was.waiting,
            observers: was.observers,
            rank: was.rank,
            sent_waiting: was.sent_waiting,
            sent_vel: was.sent_vel,
            ..Cloud::from_nbt(id, n)
        };
        let mut values = c.kept.data_changes(&was.kept);
        if c.kept.shared_flags(0) != was.kept.shared_flags(0) {
            values.insert(0, (0, Meta::Byte(c.kept.shared_flags(0))));
        }
        if c.radius != was.sent_radius {
            values.push((8, Meta::Float(c.radius)));
        }
        let particle = self.cloud_particle(&c);
        if particle != self.cloud_particle(was) {
            values.push((10, Meta::Particle(particle)));
        }
        let (place, on_ground, moved) = ((c.pos, c.rot), c.on_ground, (c.pos, c.rot) != was.sent_place);
        self.proj.clouds[i] = Cloud { sent_place: place, ..c };
        self.to_audience(crate::lan::Audience::of(self.proj.clouds[i].observers), || {
            if moved {
                self.announce_still_move(id, place.0, [0.0; 3], place.1, on_ground);
            }
            if !values.is_empty() {
                let _ = self.send(Event::Entity(EntityEvent::Data { id, values }));
            }
        });
    }

    pub(crate) fn cloud_add(&mut self, mut c: Cloud) {
        c.rank = crate::walk::next_rank();
        (c.sent_radius, c.sent_waiting, c.sent_vel) = (c.radius, c.waiting, c.vel);
        c.sent_place = (c.pos, c.rot);
        self.cloud_show(&mut c);
        self.proj.clouds.push(c);
    }

    /// The clients that now see cloud `c` are given it, those that no longer do lose it.
    pub(crate) fn cloud_show(&self, c: &mut Cloud) {
        let at = (!c.removed).then(|| self.shown_with_riders(c.id, c.pos, 10));
        c.observers = self.update_shown(c.observers, c.id, at, |s| s.cloud_pair(c));
    }

    fn cloud_pair(&self, c: &Cloud) {
        let add = AddEntity {
            id: c.id,
            uuid: c.uuid,
            kind: self.entity_kind_id("minecraft:area_effect_cloud"),
            pos: c.pos,
            velocity: crate::mobs::track::lp_quantize(c.vel),
            pitch: c.rot[1],
            yaw: c.rot[0],
            head_yaw: 0.0,
            data: 0,
        };
        let _ = self.send(Event::Entity(EntityEvent::Add(Box::new(add))));
        let particle = self.cloud_particle(c);
        // Particle alone (serializer 16), not a list.
        let mut values = c.kept.announced_data(c.kept.shared_flags(0));
        values.extend([(8, Meta::Float(c.radius)), (9, Meta::Bool(c.waiting)), (10, Meta::Particle(particle))]);
        let _ = self.send(Event::Entity(EntityEvent::Data { id: c.id, values }));
    }

    fn cloud_particle(&self, c: &Cloud) -> Particle {
        let name = c.custom_particle.as_ref().map_or("minecraft:entity_effect", |p| p.0.as_str());
        let kind = self
            .data
            .registry("minecraft:particle_type")
            .and_then(|r| r.entries.iter().position(|e| e == name))
            .unwrap_or(0) as i32;
        match &c.custom_particle {
            // F15: dragon's breath (power).
            Some((_, power)) => Particle {
                kind,
                color: 0,
                state: 0,
                item: None,
                scale: *power,
                color2: 0,
                vib: None,
                trail: None,
            },
            None => Particle {
                kind,
                color: c.color(),
                state: 0,
                item: None,
                scale: 1.0,
                color2: 0,
                vib: None,
                trail: None,
            },
        }
    }

    /// F15: cloud removed (`discard`, flame of the sitting dragon).
    pub(crate) fn cloud_discard(&mut self, id: i32) {
        if let Some(c) = self.proj.clouds.iter_mut().find(|c| c.id == id) {
            c.removed = true;
        }
    }

    /// The clouds as their own walk (tests).
    #[cfg(test)]
    pub(crate) fn clouds_tick(&mut self) {
        self.walk_alone(crate::walk::bit(crate::walk::Fam::Cloud), |_| {}, Self::clouds_post);
    }

    /// Cloud of slot `i`, at its rank in the entity walk (born during a walk, from a creeper, a
    /// dragon's flame or fireball, a lingering potion, a command block minecart: its age only
    /// advances on the next one), then its modified data. The list is taken out during its
    /// tick (newcomers appended after).
    pub(crate) fn cloud_visit(&mut self, i: usize) {
        let mut clouds = std::mem::take(&mut self.proj.clouds);
        if let Some(c) = clouds.get_mut(i).filter(|c| !c.removed) {
            // Local network: the cloud of another player of this world works with them
            // installed, its owner being "the player" (author of its harm).
            match self.other_owner_seat_here(c.owner) {
                Some(seat) => {
                    let walk_player = self.installed_seat();
                    self.switch_installed_player(seat);
                    self.cloud_step(c);
                    self.switch_installed_player(walk_player);
                }
                None => self.cloud_step(c),
            }
        }
        clouds.append(&mut self.proj.clouds);
        self.proj.clouds = clouds;
    }

    fn cloud_step(&mut self, c: &mut Cloud) {
        // Outside a "ticking entities" chunk (G3-F13): it waits.
        let ticking = self.entity_ticks_at(c.pos);
        if self.meet(&mut c.rank, ticking, crate::walk::Fam::Cloud) != crate::walk::Meet::Tick {
            return;
        }
        c.common.count_down();
        c.age += 1;
        self.cloud_tick(c);
        if c.removed {
            return;
        }
        let mut values = Vec::new();
        if c.radius != c.sent_radius {
            c.sent_radius = c.radius;
            values.push((8, Meta::Float(c.radius)));
        }
        if c.waiting != c.sent_waiting {
            c.sent_waiting = c.waiting;
            values.push((9, Meta::Bool(c.waiting)));
        }
        if !values.is_empty() {
            let moved = std::mem::replace(&mut c.sent_place, (c.pos, c.rot)) != (c.pos, c.rot);
            self.to_audience(crate::lan::Audience::of(c.observers), || {
                if moved {
                    self.announce_still_move(c.id, c.pos, [0.0; 3], c.rot, c.on_ground);
                }
                let _ = self.send(Event::Entity(EntityEvent::Data { id: c.id, values }));
            });
        }
    }

    /// Removed clouds, after the entity walk.
    pub(crate) fn clouds_post(&mut self) {
        if !self.proj.clouds.iter().any(|c| c.removed) {
            return;
        }
        let gone: Vec<Cloud> = self.proj.clouds.extract_if(.., |c| c.removed).collect();
        for c in &gone {
            self.entity_scores_removed(c.uuid);
        }
        self.tell_gone(&gone.iter().map(|c| (c.id, c.observers)).collect::<Vec<_>>());
    }

    fn cloud_tick(&mut self, c: &mut Cloud) {
        // The game's tick counter: age before this tick + 1 (incremented before the tick).
        let t = c.age;
        if c.duration != -1 && t - c.wait_time >= c.duration {
            c.removed = true;
            return;
        }
        let should_wait = t < c.wait_time;
        c.waiting = should_wait;
        if should_wait {
            return;
        }
        // The reach test below reads this radius, not the one `set_radius` bounds to 32: a cloud
        // growing past 32 reaches a little farther than its radius, like the game.
        let mut radius = c.radius;
        if c.radius_per_tick != 0.0 {
            radius += c.radius_per_tick;
            if radius < 0.5 {
                c.removed = true;
                return;
            }
            c.set_radius(radius);
        }
        if t % 5 != 0 {
            return;
        }
        c.victims.retain(|v| t < v.1);
        let effects = c.effects();
        if effects.is_empty() {
            c.victims.clear();
            return;
        }
        let by = self.cloud_owner(c);
        // The living entities in its box, then the other players of the local network.
        let mut victims: Vec<(CloudVictim, [f64; 3])> =
            self.living_in(&c.bbox()).into_iter().map(|(e, pos)| (CloudVictim::Living(e), pos)).collect();
        let others = self.other_players_in(&c.bbox());
        victims.extend(others.into_iter().map(|(id, pos, _)| (CloudVictim::OtherPlayer(id), pos)));
        for (victim, pos) in victims {
            let nid = match victim {
                CloudVictim::Living(e) => self.ent_net_id(e),
                CloudVictim::OtherPlayer(id) => id,
            };
            if c.victims.iter().any(|v| v.0 == nid) {
                continue;
            }
            let affected = match victim {
                CloudVictim::Living(Ent::Player) | CloudVictim::OtherPlayer(_) => true,
                CloudVictim::Living(Ent::Mob(id)) => self
                    .mob_ref(id)
                    .is_some_and(|m| effects.iter().any(|x| crate::mobs::effects::can_affect(m.kind, &x.id))),
            };
            if !affected {
                continue;
            }
            let (xd, zd) = (pos[0] - c.pos[0], pos[2] - c.pos[2]);
            if xd * xd + zd * zd > f64::from(radius * radius) {
                continue;
            }
            c.victims.push((nid, t + c.reapplication));
            match victim {
                CloudVictim::Living(e) => self.cloud_effects_on(e, &effects, by, c),
                CloudVictim::OtherPlayer(id) => {
                    // On their side, the owner the author.
                    let author = self.author_of(c.owner);
                    let hit = self.on_other_player(id, author, |sv| {
                        let by = sv.cloud_owner(c);
                        sv.cloud_effects_on(Ent::Player, &effects, by, c);
                    });
                    if let Some((_, report)) = hit {
                        self.credit_author(&report);
                    }
                }
            }
            if c.radius_on_use != 0.0 {
                radius += c.radius_on_use;
                if radius < 0.5 {
                    c.removed = true;
                    return;
                }
                c.set_radius(radius);
            }
            if c.duration_on_use != 0 && c.duration != -1 {
                c.duration += c.duration_on_use;
                if c.duration <= 0 {
                    c.removed = true;
                    return;
                }
            }
        }
    }

    /// The cloud's owner as a living entity: the installed player or a mob of the list.
    fn cloud_owner(&self, c: &Cloud) -> Option<Ent> {
        let u = c.owner?;
        if u == self.uuid { Some(Ent::Player) } else { self.mobs.get_uuid(u).map(|m| Ent::Mob(m.id)) }
    }

    /// The effects of cloud `c` on one living entity (`by`: its owner).
    fn cloud_effects_on(&mut self, e: Ent, effects: &[Inst], by: Option<Ent>, c: &Cloud) {
        let outer = self.proj.hitting.replace(c.id);
        for eff in effects {
            if crate::lootfn::instantaneous(&eff.id) {
                // Indirect magic (source: the cloud, author: its owner): knockback from
                // the cloud for any victim; difficulty and named author for the player.
                let thing = self.thing_named(e, by, crate::commands::loose_ents::Loose::Cloud(c)).map(crate::vitals::Thing::Nobodys);
                self.with_thing_named(thing, |s| s.instant_on(e, &eff.id, eff.amp, 0.5, Some(by), Some(c.pos)));
            } else {
                self.give_ent_effect(e, eff.clone(), 1.0, Some(Who::Cloud(c)));
            }
        }
        self.proj.hitting = outer;
    }
}

/// A victim of a cloud: a living entity, or another player of the local network.
#[derive(Clone, Copy)]
enum CloudVictim {
    Living(Ent),
    OtherPlayer(i32),
}
