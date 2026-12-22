//! Entities the commands reach by identifier (`E::Other`) though they keep no compound of their
//! own: falling blocks, primed TNT, projectiles, fishing bobbers, effect clouds, lightning bolts,
//! llama spits, evoker fangs and ominous item spawners. Each family lives in its own list with its
//! own fields; a command reads and changes them through one view of what every entity has.

use rc_client::{EntityEvent, Event};
use rc_proto::nbt::Nbt;
use rc_proto_v777::entity::{Meta, TeleportEntity};

use super::entity_worlds::WorldEntityLists;
use crate::blocks::entities::SimEntity;
use crate::common_fields::{Kept, OwnTick, Place};
use crate::drops::Part;
use crate::mobs::illagers::spells::Fangs;
use crate::mobs::mounts::llama::Spit;
use crate::mobs::mounts::trap::{Bolt, LIGHTNING_BOLT};
use crate::mobs::recent::vibration::Src;
use crate::mobs::trial::OminousItem;
use crate::nbtio;
use crate::projectiles::Proj;
use crate::projectiles::cloud::Cloud;
use crate::projectiles::fishing::Hook;
use crate::server::Server;

const FISHING_BOBBER: &str = "minecraft:fishing_bobber";

/// One of these entities, in the list of its family.
#[derive(Clone, Copy)]
pub(crate) enum Loose<'a> {
    Sim(&'a SimEntity),
    Proj(&'a Proj),
    Hook(&'a Hook),
    Cloud(&'a Cloud),
    Bolt(&'a Bolt),
    Spit(&'a Spit),
    Fang(&'a Fangs),
    Ominous(&'a OminousItem),
}

impl<'a> Loose<'a> {
    pub(crate) fn id(self) -> i32 {
        match self {
            Loose::Sim(e) => e.id,
            Loose::Proj(p) => p.id,
            Loose::Hook(h) => h.p.id,
            Loose::Cloud(c) => c.id,
            Loose::Bolt(b) => b.id,
            Loose::Spit(s) => s.id,
            Loose::Fang(f) => f.id,
            Loose::Ominous(o) => o.id,
        }
    }

    /// Still in the world: one killed during the entity walk keeps its slot until the walk ends.
    fn lives(self) -> bool {
        match self {
            Loose::Sim(e) => !e.removed,
            Loose::Proj(p) => !p.removed,
            Loose::Hook(h) => !h.p.removed,
            Loose::Cloud(c) => !c.removed,
            Loose::Bolt(b) => b.lives(),
            Loose::Spit(s) => !s.removed,
            Loose::Fang(f) => !f.removed,
            Loose::Ominous(o) => !o.removed,
        }
    }

    pub(crate) fn uuid(self) -> u128 {
        match self {
            Loose::Sim(e) => e.uuid,
            Loose::Proj(p) => p.uuid,
            Loose::Hook(h) => h.p.uuid,
            Loose::Cloud(c) => c.uuid,
            Loose::Bolt(b) => b.uuid,
            Loose::Spit(s) => s.uuid(),
            Loose::Fang(f) => f.uuid,
            Loose::Ominous(o) => o.uuid,
        }
    }

    pub(crate) fn type_name(self) -> &'static str {
        match self {
            Loose::Sim(e) => e.type_name(),
            Loose::Proj(p) => p.kind.name(),
            Loose::Hook(_) => FISHING_BOBBER,
            Loose::Cloud(_) => "minecraft:area_effect_cloud",
            Loose::Bolt(_) => LIGHTNING_BOLT,
            Loose::Spit(_) => "minecraft:llama_spit",
            Loose::Fang(_) => "minecraft:evoker_fangs",
            Loose::Ominous(_) => "minecraft:ominous_item_spawner",
        }
    }

    pub(crate) fn pos(self) -> [f64; 3] {
        match self {
            Loose::Sim(e) => e.pos,
            Loose::Proj(p) => p.pos,
            Loose::Hook(h) => h.p.pos,
            Loose::Cloud(c) => c.pos,
            Loose::Bolt(b) => b.pos,
            Loose::Spit(s) => s.pos,
            Loose::Fang(f) => f.pos,
            Loose::Ominous(o) => o.pos,
        }
    }

    /// Yaw, pitch.
    pub(crate) fn rot(self) -> [f32; 2] {
        match self {
            Loose::Sim(e) => e.rot,
            Loose::Proj(p) => [p.yaw, p.pitch],
            Loose::Hook(h) => [h.p.yaw, h.p.pitch],
            Loose::Cloud(c) => c.rot,
            Loose::Bolt(b) => b.rot,
            Loose::Spit(s) => [s.yaw, s.pitch],
            Loose::Fang(f) => [f.yaw, 0.0],
            Loose::Ominous(_) => [0.0; 2],
        }
    }

    pub(crate) fn kept(self) -> &'a Kept {
        match self {
            Loose::Sim(e) => &e.kept,
            Loose::Proj(p) => &p.kept,
            Loose::Hook(h) => &h.p.kept,
            Loose::Cloud(c) => &c.kept,
            Loose::Bolt(b) => &b.kept,
            Loose::Spit(s) => &s.kept,
            Loose::Fang(f) => &f.kept,
            Loose::Ominous(o) => &o.kept,
        }
    }

    /// The box, where it is not the one of the entity type (a cloud's follows its radius).
    pub(crate) fn own_box(self) -> Option<rc_physics::Aabb> {
        match self {
            Loose::Cloud(c) => Some(c.bbox()),
            Loose::Proj(p) => Some(p.bbox()),
            _ => None,
        }
    }
}

impl<'a> WorldEntityLists<'a> {
    /// The living entities of these families, in the order their families are listed.
    pub(crate) fn loose(&self) -> impl Iterator<Item = Loose<'a>> + use<'a> {
        let (projs, mobs) = (self.projs, self.mobs);
        let sims = self.sims.iter().map(Loose::Sim);
        sims.chain(projs.list.iter().map(Loose::Proj))
            .chain(projs.hooks.iter().flatten().map(Loose::Hook))
            .chain(projs.clouds.iter().map(Loose::Cloud))
            .chain(mobs.mounts.bolts.iter().map(Loose::Bolt))
            .chain(mobs.mounts.spits.iter().map(Loose::Spit))
            .chain(mobs.ill.fangs.iter().map(Loose::Fang))
            .chain(mobs.spawners.blocks.items.iter().map(Loose::Ominous))
            .filter(|l| l.lives())
    }

    pub(crate) fn loose_of(&self, id: i32) -> Option<Loose<'a>> {
        self.loose().find(|l| l.id() == id)
    }
}

/// Velocity a command's teleport leaves for the clients: kept on the relative axes only.
pub(crate) fn kept_axes(vel: [f64; 3], rel: [bool; 3]) -> [f64; 3] {
    std::array::from_fn(|k| if rel[k] { vel[k] } else { 0.0 })
}

/// What a command changes in one of these entities (absent where the family has no such field).
struct LooseMut<'a> {
    pos: &'a mut [f64; 3],
    /// Position of the previous tick.
    old_pos: Option<&'a mut [f64; 3]>,
    vel: Option<&'a mut [f64; 3]>,
    yaw: Option<&'a mut f32>,
    pitch: Option<&'a mut f32>,
    on_ground: Option<&'a mut bool>,
    kept: &'a mut Kept,
    /// Its own network tracking sends the move; otherwise the command does.
    tracked: bool,
    own_tick: Option<&'a mut OwnTick>,
}

impl LooseMut<'_> {
    /// It was moved, turned or stopped: noted if its own tick is running.
    fn note_place(&mut self) {
        let Some(own_tick) = &mut self.own_tick else { return };
        let place = Place {
            pos: *self.pos,
            vel: self.vel.as_deref().copied().unwrap_or_default(),
            rot: [self.yaw.as_deref().copied().unwrap_or(0.0), self.pitch.as_deref().copied().unwrap_or(0.0)],
            on_ground: self.on_ground.as_deref().is_some_and(|g| *g),
        };
        own_tick.note(|c| c.moved(place));
    }
}

impl Server {
    pub(crate) fn loose_ent(&self, id: i32) -> Option<Loose<'_>> {
        self.entity_lists().loose_of(id)
    }

    fn loose_mut(&mut self, id: i32) -> Option<LooseMut<'_>> {
        fn proj(p: &mut Proj) -> LooseMut<'_> {
            LooseMut {
                pos: &mut p.pos,
                old_pos: Some(&mut p.old_pos),
                vel: Some(&mut p.vel),
                yaw: Some(&mut p.yaw),
                pitch: Some(&mut p.pitch),
                on_ground: Some(&mut p.on_ground),
                kept: &mut p.kept,
                tracked: true,
                own_tick: Some(&mut p.own_tick),
            }
        }
        if let Some(e) = self.bs.entities.list.iter_mut().find(|e| e.id == id && !e.removed) {
            let [yaw, pitch] = &mut e.rot;
            return Some(LooseMut {
                pos: &mut e.pos,
                old_pos: Some(&mut e.old),
                vel: Some(&mut e.vel),
                yaw: Some(yaw),
                pitch: Some(pitch),
                on_ground: Some(&mut e.on_ground),
                kept: &mut e.kept,
                tracked: true,
                own_tick: Some(&mut e.own_tick),
            });
        }
        let projs = &mut *self.proj;
        if let Some(p) = projs.list.iter_mut().find(|p| p.id == id && !p.removed) {
            return Some(proj(p));
        }
        if let Some(h) = projs.hooks.iter_mut().flatten().find(|h| h.p.id == id) {
            return Some(proj(&mut h.p));
        }
        if let Some(c) = projs.clouds.iter_mut().find(|c| c.id == id && !c.removed) {
            let [yaw, pitch] = &mut c.rot;
            return Some(LooseMut {
                pos: &mut c.pos,
                old_pos: None,
                vel: Some(&mut c.vel),
                yaw: Some(yaw),
                pitch: Some(pitch),
                on_ground: Some(&mut c.on_ground),
                kept: &mut c.kept,
                tracked: true,
                own_tick: None,
            });
        }
        let mobs = &mut *self.mobs;
        if let Some(b) = mobs.mounts.bolts.iter_mut().find(|b| b.id == id && b.lives()) {
            let [yaw, pitch] = &mut b.rot;
            return Some(LooseMut {
                pos: &mut b.pos,
                old_pos: None,
                vel: None,
                yaw: Some(yaw),
                pitch: Some(pitch),
                on_ground: None,
                kept: &mut b.kept,
                tracked: false,
                own_tick: None,
            });
        }
        if let Some(s) = mobs.mounts.spits.iter_mut().find(|s| s.id == id && !s.removed) {
            return Some(LooseMut {
                pos: &mut s.pos,
                old_pos: None,
                vel: Some(&mut s.vel),
                yaw: Some(&mut s.yaw),
                pitch: Some(&mut s.pitch),
                on_ground: None,
                kept: &mut s.kept,
                tracked: false,
                own_tick: None,
            });
        }
        if let Some(f) = mobs.ill.fangs.iter_mut().find(|f| f.id == id && !f.removed) {
            return Some(LooseMut {
                pos: &mut f.pos,
                old_pos: None,
                vel: None,
                yaw: Some(&mut f.yaw),
                pitch: None,
                on_ground: None,
                kept: &mut f.kept,
                tracked: false,
                own_tick: None,
            });
        }
        let o = mobs.spawners.blocks.items.iter_mut().find(|o| o.id == id && !o.removed)?;
        Some(LooseMut {
            pos: &mut o.pos,
            old_pos: None,
            vel: None,
            yaw: None,
            pitch: None,
            on_ground: None,
            kept: &mut o.kept,
            tracked: false,
            own_tick: None,
        })
    }

    /// The compound the game writes for `l`.
    pub(crate) fn loose_nbt(&self, l: Loose<'_>) -> Nbt {
        let cooldown = self.portal_cooldown(l.id());
        let still = |vel: [f64; 3]| {
            let mut f = vec![("id".to_owned(), Nbt::String(l.type_name().into()))];
            let part = Part {
                pos: l.pos(),
                vel,
                rot: l.rot(),
                fall: 0.0,
                fire: 0,
                on_ground: false,
                common: Default::default(),
                cooldown,
                uuid: l.uuid(),
            };
            crate::drops::write_common(&mut f, part, l.kept());
            f
        };
        let owner = |f: &mut Vec<(String, Nbt)>| {
            if let Some(u) = self.loose_owner(l) {
                f.push(("Owner".into(), nbtio::uuid_nbt(u)));
            }
        };
        let mut f = match l {
            Loose::Sim(e) => return self.sim_entity_nbt(e),
            Loose::Proj(p) => return self.proj_to_nbt(p),
            Loose::Cloud(c) => return c.to_nbt(cooldown),
            // A bobber writes nothing of its own.
            Loose::Hook(h) => self.proj_common_nbt(&h.p, FISHING_BOBBER),
            Loose::Bolt(_) => still([0.0; 3]),
            Loose::Spit(s) => still(s.vel),
            Loose::Fang(_) | Loose::Ominous(_) => still([0.0; 3]),
        };
        match l {
            Loose::Spit(s) => {
                owner(&mut f);
                if s.left_owner {
                    f.push(("LeftOwner".into(), Nbt::Byte(1)));
                }
                f.push(("HasBeenShot".into(), Nbt::Byte(1)));
            }
            Loose::Fang(x) => {
                f.push(("Warmup".into(), Nbt::Int(x.warmup)));
                owner(&mut f);
            }
            Loose::Ominous(o) => {
                f.push(("item".into(), o.item.to_nbt(None)));
                f.push(("spawn_item_after_ticks".into(), Nbt::Long(o.after)));
            }
            _ => {}
        }
        Nbt::Compound(f)
    }

    /// Who threw, primed or summoned `l`, by UUID (`execute on origin`).
    pub(crate) fn loose_owner(&self, l: Loose<'_>) -> Option<u128> {
        let mob = |id: i32| self.mobs.mob_ref_any(id).map(|m| m.uuid);
        match l {
            Loose::Sim(e) => e.owner,
            Loose::Proj(p) => p.owner,
            Loose::Hook(h) => h.p.owner,
            Loose::Cloud(c) => c.owner,
            Loose::Spit(s) => mob(s.owner),
            Loose::Fang(f) => f.owner,
            Loose::Bolt(_) | Loose::Ominous(_) => None,
        }
    }

    /// `/data` on the entity `id` of one of these families: read back from `n`, the identifier and
    /// the UUID kept, and what changed sent. False when none has that identifier.
    pub(crate) fn loose_modified(&mut self, id: i32, n: &Nbt) -> bool {
        if let Some(i) = self.bs.entities.list.iter().position(|e| e.id == id && !e.removed) {
            self.sim_entity_modified(i, n);
            return true;
        }
        if let Some(i) = self.proj.list.iter().position(|p| p.id == id && !p.removed) {
            self.proj_modified(i, n);
            return true;
        }
        if let Some(i) = self.proj.clouds.iter().position(|c| c.id == id && !c.removed) {
            self.cloud_modified(i, n);
            return true;
        }
        if self.loose_ent(id).is_none() {
            return false;
        }
        self.load_portal_cooldown(id, n);
        let Some(e) = self.loose_mut(id) else { return false };
        let kept = Kept::read(n);
        let mut values = kept.data_changes(e.kept);
        if kept.shared_flags(0) != e.kept.shared_flags(0) {
            values.insert(0, (0, Meta::Byte(kept.shared_flags(0))));
        }
        *e.kept = kept;
        let pos = nbtio::entity_pos(n);
        let [yaw, pitch] = nbtio::entity_rot(n);
        let mut moved = std::mem::replace(e.pos, pos) != pos;
        if let Some(old) = e.old_pos {
            *old = pos;
        }
        if let Some(y) = e.yaw {
            moved |= std::mem::replace(y, yaw) != yaw;
        }
        if let Some(p) = e.pitch {
            moved |= std::mem::replace(p, pitch) != pitch;
        }
        if let Some(v) = e.vel {
            *v = nbtio::motion(n.get("Motion")).unwrap_or_default();
        }
        if let Some(g) = e.on_ground {
            *g = nbtio::int(n, "OnGround").is_some_and(|v| v != 0);
        }
        let tracked = e.tracked;
        if let Some(f) = self.mobs.ill.fangs.iter_mut().find(|f| f.id == id) {
            f.warmup = nbtio::int(n, "Warmup").unwrap_or(0) as i32;
            f.owner = nbtio::uuid(n.get("Owner"));
        }
        if let Some(k) = self.mobs.spawners.blocks.items.iter().position(|o| o.id == id) {
            let o = &mut self.mobs.spawners.blocks.items[k];
            o.after = nbtio::int(n, "spawn_item_after_ticks").unwrap_or(0);
            if let Some(item) = n.get("item").and_then(crate::player::Stack::from_nbt)
                && item != o.item
            {
                o.item = item;
                let net = self.net(Some(&self.mobs.spawners.blocks.items[k].item));
                values.push((8, Meta::Item(net)));
            }
        }
        if moved && !tracked {
            self.announce_still_move(id, pos, [0.0; 3], [yaw, pitch], false);
        }
        if !values.is_empty() {
            let _ = self.send(Event::Entity(EntityEvent::Data { id, values }));
        }
        true
    }

    /// Replaces the tags of the entity `id` of one of these families; false when there is none.
    pub(crate) fn loose_set_tags(&mut self, id: i32, tags: &[String]) -> bool {
        let Some(e) = self.loose_mut(id) else { return false };
        e.kept.set_tags(tags);
        if let Some(own_tick) = e.own_tick {
            own_tick.note(|c| c.tagged(e.kept));
        }
        true
    }

    /// Moves (and turns) the entity `id` of one of these families; false when there is none.
    /// `command`: relative axes of a command's teleport. The game sends that one at once for the
    /// types the client simulates too (TNT, falling blocks, projectiles, bobbers, spits) and for
    /// those without regular updates (clouds, lightning bolts); evoker fangs and ominous item
    /// spawners follow within three ticks, here at once whatever moved them.
    pub(crate) fn loose_teleport(
        &mut self,
        id: i32,
        pos: [f64; 3],
        rot: Option<[f32; 2]>,
        command: Option<[bool; 3]>,
    ) -> bool {
        let Some(mut e) = self.loose_mut(id) else { return false };
        *e.pos = pos;
        if let Some(old) = &mut e.old_pos {
            **old = pos;
        }
        if let Some([yaw, pitch]) = rot {
            if let Some(y) = &mut e.yaw {
                **y = yaw;
            }
            if let Some(p) = &mut e.pitch {
                **p = pitch;
            }
        }
        if let (Some(v), Some(rel)) = (&mut e.vel, command) {
            **v = kept_axes(**v, rel);
        }
        e.note_place();
        let Some(l) = self.loose_ent(id) else { return true };
        let (vel, on_ground, announced) = match l {
            Loose::Sim(e) => (e.vel, e.on_ground, true),
            Loose::Proj(p) => (p.vel, p.on_ground, p.track.seen),
            Loose::Hook(h) => (h.p.vel, h.p.on_ground, h.p.track.seen),
            Loose::Cloud(c) => (c.vel, c.on_ground, c.seen),
            Loose::Spit(s) => (s.vel, false, true),
            Loose::Fang(f) => ([0.0; 3], false, f.seen),
            Loose::Bolt(_) | Loose::Ominous(_) => ([0.0; 3], false, true),
        };
        let without_tracking = matches!(l, Loose::Spit(_) | Loose::Fang(_) | Loose::Ominous(_));
        if announced && (command.is_some() || without_tracking) {
            self.announce_still_move(id, pos, vel, rot.unwrap_or_else(|| l.rot()), on_ground);
        }
        true
    }

    /// After a command teleport: speed kept on the relative horizontal axes only (`rel`), on the
    /// ground. False when no entity of these families has that identifier.
    pub(crate) fn loose_after_teleport(&mut self, id: i32, rel: [bool; 3]) -> bool {
        let Some(mut e) = self.loose_mut(id) else { return false };
        if let Some(v) = &mut e.vel {
            for k in 0..3 {
                if k == 1 || !rel[k] {
                    v[k] = 0.0;
                }
            }
        }
        if let Some(g) = &mut e.on_ground {
            **g = true;
        }
        e.note_place();
        true
    }

    /// `kill` of the entity `id` of one of these families: it leaves the world, then its game event.
    /// False when there is none.
    pub(crate) fn loose_kill(&mut self, id: i32) -> bool {
        let Some(pos) = self.loose_discard(id) else { return false };
        self.game_event_src("minecraft:entity_die", pos, Some(Src::Other), None);
        true
    }

    /// The entity `id` of one of these families leaves the world at once, or with the walk's
    /// removals during the entity walk (the lists keep their slots). Returns where it was.
    pub(crate) fn loose_discard(&mut self, id: i32) -> Option<[f64; 3]> {
        let l = self.loose_ent(id)?;
        let pos = l.pos();
        let leave: fn(&mut Server) = match l {
            Loose::Sim(_) => Self::sim_post,
            Loose::Proj(_) => Self::proj_retain,
            Loose::Hook(_) => |_| {},
            Loose::Cloud(_) => Self::clouds_post,
            Loose::Bolt(_) => Self::bolts_post,
            Loose::Spit(_) => Self::spits_post,
            Loose::Fang(_) => Self::fangs_post,
            Loose::Ominous(_) => Self::ominous_items_post,
        };
        self.bs.entities.list.iter_mut().filter(|e| e.id == id).for_each(|e| e.removed = true);
        self.proj.list.iter_mut().filter(|p| p.id == id).for_each(|p| p.removed = true);
        self.proj.clouds.iter_mut().filter(|c| c.id == id).for_each(|c| c.removed = true);
        self.mobs.mounts.bolts.iter_mut().filter(|b| b.id == id).for_each(|b| b.removed = true);
        self.mobs.mounts.spits.iter_mut().filter(|s| s.id == id).for_each(|s| s.removed = true);
        self.mobs.ill.fangs.iter_mut().filter(|f| f.id == id).for_each(|f| f.removed = true);
        self.mobs.spawners.blocks.items.iter_mut().filter(|o| o.id == id).for_each(|o| o.removed = true);
        self.hook_kill(id);
        if !self.walk.on() {
            leave(self);
        }
        Some(pos)
    }

    /// An entity has moved or turned outside its continuous tracking: told to the clients.
    pub(crate) fn announce_still_move(
        &self,
        id: i32,
        pos: [f64; 3],
        velocity: [f64; 3],
        [yaw, pitch]: [f32; 2],
        on_ground: bool,
    ) {
        let _ = self.send(Event::Entity(EntityEvent::Teleport(TeleportEntity {
            id,
            pos,
            velocity,
            yaw,
            pitch,
            relative: 0,
            on_ground,
        })));
    }
}
