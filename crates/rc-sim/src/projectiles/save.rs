//! Saving projectiles (the game's format): chunk entities (`entities/`), clouds, and
//! the player's Ender pearls in their file (`ender_pearls`, dimension included).

use std::collections::BTreeMap;

use rc_proto::nbt::Nbt;
use rc_proto_v777::entity::Meta;

use super::{PKind, Pickup, Proj};
use crate::nbtio::{f64s, int, set};
use crate::player::Stack;
use crate::server::Server;

pub fn uuid_nbt(u: u128) -> Nbt {
    crate::nbtio::uuid_nbt(u)
}

pub fn uuid_of(v: Option<&Nbt>) -> Option<u128> {
    crate::nbtio::uuid(v)
}

fn dbl(v: [f64; 3]) -> Nbt {
    Nbt::List(v.iter().map(|&x| Nbt::Double(x)).collect())
}

fn byte(b: bool) -> Nbt {
    Nbt::Byte(i8::from(b))
}

fn flag(e: &Nbt, k: &str) -> bool {
    int(e, k).is_some_and(|v| v != 0)
}

impl Server {
    /// NBT of a projectile (+ own fields).
    pub(crate) fn proj_to_nbt(&self, p: &Proj) -> Nbt {
        let mut f = self.proj_common_nbt(p, p.kind.name());
        if let Some(o) = p.owner {
            f.push(("Owner".into(), uuid_nbt(o)));
        }
        if p.left_owner {
            f.push(("LeftOwner".into(), byte(true)));
        }
        // The Eye of Ender is not a projectile: neither this field, nor an owner.
        if p.kind != PKind::EyeOfEnder {
            f.push(("HasBeenShot".into(), byte(p.has_been_shot)));
        }
        match p.kind {
            k if k.arrow_like() => {
                f.push(("life".into(), Nbt::Short(p.life as i16)));
                if let Some(s) = p.last_state {
                    f.push(("inBlockState".into(), self.states.palette_entry(&self.data, s)));
                }
                f.push(("shake".into(), Nbt::Byte(p.shake as i8)));
                f.push(("inGround".into(), byte(p.in_ground)));
                f.push(("pickup".into(), Nbt::Byte(p.pickup as i8)));
                f.push(("damage".into(), Nbt::Double(p.damage)));
                f.push(("crit".into(), byte(p.crit)));
                f.push(("PierceLevel".into(), Nbt::Byte(p.pierce as i8)));
                f.push(("SoundEvent".into(), Nbt::String(p.hit_sound.into())));
                f.push(("item".into(), p.item.to_nbt(None)));
                if let Some(w) = &p.weapon {
                    f.push(("weapon".into(), w.to_nbt(None)));
                }
                if k == PKind::SpectralArrow {
                    f.push(("Duration".into(), Nbt::Int(p.spectral_duration)));
                }
                if k == PKind::Trident {
                    f.push(("DealtDamage".into(), byte(p.dealt_damage)));
                }
            }
            PKind::Firework => {
                f.push(("Life".into(), Nbt::Int(p.fw_life)));
                f.push(("LifeTime".into(), Nbt::Int(p.fw_lifetime)));
                f.push(("FireworksItem".into(), p.item.to_nbt(None)));
                f.push(("ShotAtAngle".into(), byte(p.at_angle)));
            }
            // F15: dragon fireball (no item), shulker bullet (target, segment).
            PKind::DragonFireball => f.push(("acceleration_power".into(), Nbt::Double(p.accel))),
            PKind::ShulkerBullet => {
                if let Some(b) = &p.bullet {
                    b.save(&mut f);
                }
            }
            PKind::LlamaSpit => {}
            // F16: wither skull (no item, `dangerous` flag).
            PKind::WitherSkull => {
                f.push(("acceleration_power".into(), Nbt::Double(p.accel)));
                f.push(("dangerous".into(), byte(p.dangerous)));
            }
            k if k.hurting() => {
                f.push(("acceleration_power".into(), Nbt::Double(p.accel)));
                // F14: the wind charge writes no item.
                if !k.wind() {
                    f.push(("Item".into(), p.item.to_nbt(None)));
                }
                if k == PKind::LargeFireball {
                    f.push(("ExplosionPower".into(), Nbt::Byte(p.power as i8)));
                }
            }
            _ => f.push(("Item".into(), p.item.to_nbt(None))),
        }
        Nbt::Compound(f)
    }

    /// The fields every entity writes, for projectile `p` (a fishing bobber too) of type `ty`.
    pub(crate) fn proj_common_nbt(&self, p: &Proj, ty: &str) -> Vec<(String, Nbt)> {
        let mut f: Vec<(String, Nbt)> = vec![("id".into(), Nbt::String(ty.into()))];
        let part = crate::drops::Part {
            pos: p.pos,
            vel: p.vel,
            rot: [p.yaw, p.pitch],
            fall: 0.0,
            fire: p.fire.clamp(-32768, 32767),
            on_ground: p.on_ground,
            common: p.common,
            cooldown: self.portal_cooldown(p.id),
            uuid: p.uuid,
        };
        crate::drops::write_common(&mut f, part, &p.kept);
        f
    }

    /// The projectile of slot `i` read back from the compound of a `/data` change: what the
    /// compound carries is read again, the identifier, the UUID and the flight in progress stay;
    /// the values that changed go out with its next tracking.
    pub(crate) fn proj_modified(&mut self, i: usize, n: &Nbt) {
        let was = self.proj.list[i].clone();
        let before = was.own_tick.is_on().then(|| self.proj_to_nbt(&was));
        let Some(mut p) = self.proj_reread(&was, n) else { return };
        if let Some(before) = before {
            p.own_tick.note(|c| c.rewritten(&before, n));
        }
        self.proj.list[i] = p;
    }

    /// Projectile `was` with what the compound `n` carries read again.
    pub(super) fn proj_reread(&mut self, was: &Proj, n: &Nbt) -> Option<Proj> {
        let mut compound = n.clone();
        // `/data` works on the compound without its type.
        set(&mut compound, "id", Nbt::String(was.kind.name().into()));
        set(&mut compound, "UUID", uuid_nbt(was.uuid));
        if f64s::<3>(n.get("Pos")).is_none() {
            set(&mut compound, "Pos", dbl([0.0; 3]));
        }
        let read = self.proj_read(was.id, &compound)?;
        let mut p = Proj {
            id: was.id,
            uuid: was.uuid,
            removed: was.removed,
            tick_count: was.tick_count,
            rng: was.rng,
            in_water: was.in_water,
            first_tick: was.first_tick,
            rank: was.rank,
            horizontal_collision: was.horizontal_collision,
            piston_deltas: was.piston_deltas,
            sync_velocity: was.sync_velocity,
            in_ground_time: was.in_ground_time,
            pierced: was.pierced.clone(),
            pierce_killed: was.pierce_killed.clone(),
            no_physics: was.no_physics,
            return_ticks: was.return_ticks,
            last_deflected_by: was.last_deflected_by,
            attached: was.attached,
            eye_target: was.eye_target,
            eye_survive: was.eye_survive,
            ticket_timer: was.ticket_timer,
            meta: was.meta.clone(),
            kept: was.kept.clone(),
            track: was.track.clone(),
            own_tick: was.own_tick.clone(),
            needs_sync: true,
            ..read
        };
        let (values, kept) = (read.meta, read.kept);
        for (index, value, _) in values {
            p.set_meta(index, value);
        }
        p.set_kept(kept);
        p.sync_arrow_flags();
        Some(p)
    }

    /// Projectile re-read (new network identifier).
    pub(crate) fn proj_from_nbt(&mut self, e: &Nbt) -> Option<Proj> {
        PKind::from_name(e.get("id").and_then(Nbt::as_str)?)?;
        f64s::<3>(e.get("Pos"))?;
        let id = self.proj_new_id();
        self.proj_read(id, e)
    }

    /// Projectile `id` read from its compound.
    fn proj_read(&mut self, id: i32, e: &Nbt) -> Option<Proj> {
        let kind = PKind::from_name(e.get("id").and_then(Nbt::as_str)?)?;
        f64s::<3>(e.get("Pos"))?;
        let pos = crate::nbtio::entity_pos(e);
        self.load_portal_cooldown(id, e);
        let item_key = match kind {
            k if k.arrow_like() => "item",
            PKind::Firework => "FireworksItem",
            _ => "Item",
        };
        let item = e.get(item_key).and_then(Stack::from_nbt).unwrap_or_else(|| Stack {
            id: kind.default_item().into(),
            count: 1,
            components: None,
        });
        let mut p = Proj::new(kind, id, pos, item);
        p.vel = crate::nbtio::motion(e.get("Motion")).unwrap_or_default();
        [p.yaw, p.pitch] = crate::nbtio::entity_rot(e);
        if let Some(u) = uuid_of(e.get("UUID")) {
            p.uuid = u;
        }
        (p.fire, p.on_ground, _, p.common) = crate::drops::read_common(e);
        p.set_kept(crate::common_fields::Kept::read(e));
        p.owner = uuid_of(e.get("Owner"));
        p.left_owner = flag(e, "LeftOwner");
        p.has_been_shot = flag(e, "HasBeenShot");
        if kind.arrow_like() {
            p.life = int(e, "life").unwrap_or(0) as i32;
            p.last_state = e.get("inBlockState").and_then(|s| self.states.state_of(&self.data, s));
            p.shake = (int(e, "shake").unwrap_or(0) & 255) as i32;
            p.in_ground = flag(e, "inGround");
            p.damage = match e.get("damage") {
                Some(Nbt::Double(d)) => *d,
                _ => 2.0,
            };
            p.pickup = match int(e, "pickup").unwrap_or(0) {
                1 => Pickup::Allowed,
                2 => Pickup::CreativeOnly,
                _ => Pickup::Disallowed,
            };
            p.crit = flag(e, "crit");
            p.pierce = int(e, "PierceLevel").unwrap_or(0) as u8;
            if let Some(s) = e.get("SoundEvent").and_then(Nbt::as_str) {
                p.hit_sound = match s {
                    "minecraft:item.crossbow.hit" => "minecraft:item.crossbow.hit",
                    "minecraft:item.trident.hit_ground" => "minecraft:item.trident.hit_ground",
                    _ => "minecraft:entity.arrow.hit",
                };
            }
            p.weapon = e.get("weapon").and_then(Stack::from_nbt);
            p.spectral_duration = int(e, "Duration").unwrap_or(200) as i32;
            p.dealt_damage = flag(e, "DealtDamage");
            if kind == PKind::Arrow {
                p.set_meta(11, Meta::Int(super::hits::arrow_color(&p.item)));
            }
            if kind == PKind::Trident {
                let ctx = super::ench::Ctx { this: Some("minecraft:trident"), ..Default::default() };
                p.loyalty = self
                    .ench_value(&p.item, "minecraft:trident_return_acceleration", 0.0, &ctx)
                    .clamp(0.0, 127.0) as u8;
                p.set_meta(11, Meta::Byte(p.loyalty as i8));
                p.set_meta(12, Meta::Bool(crate::enchanting::has_any(&self.life.items, &p.item)));
            }
        } else if kind == PKind::Firework {
            p.fw_life = int(e, "Life").unwrap_or(0) as i32;
            p.fw_lifetime = int(e, "LifeTime").unwrap_or(0) as i32;
            p.at_angle = flag(e, "ShotAtAngle");
            let net = self.net(Some(&p.item));
            p.set_meta(8, Meta::Item(net));
            p.set_meta(10, Meta::Bool(p.at_angle));
        } else {
            if kind.hurting()
                && let Some(Nbt::Double(a)) = e.get("acceleration_power")
            {
                p.accel = *a;
            }
            if kind == PKind::LargeFireball {
                p.power = int(e, "ExplosionPower").unwrap_or(1) as i32;
            }
            if kind == PKind::ShulkerBullet {
                p.bullet = Some(Box::new(crate::mobs::end::bullet::BulletState::load(e)));
            }
            if kind == PKind::WitherSkull {
                p.dangerous = flag(e, "dangerous");
                p.set_meta(8, Meta::Bool(p.dangerous));
            } else if kind.carries_item() && !kind.wind() {
                // F14: the wind charge has no item; F15: nor the dragon fireball, nor the bullet.
                let net = self.net(Some(&p.item));
                p.set_meta(8, Meta::Item(net));
            }
        }
        p.sync_arrow_flags();
        p.sync_fire_flag();
        Some(p)
    }

    /// Projectiles and clouds read with a chunk: made live.
    pub(crate) fn adopt_projectiles(&mut self, loaded: &[(i32, i32)]) {
        for c in loaded {
            if !self.proj.adopted.insert(*c) {
                continue;
            }
            let Some(list) = self.entities.get_mut(c) else { continue };
            type Ents = Vec<(i32, Nbt)>;
            let (mine, rest): (Ents, Ents) = std::mem::take(list).into_iter().partition(|(_, e)| {
                e.get("id")
                    .and_then(Nbt::as_str)
                    .is_some_and(|n| PKind::from_name(n).is_some() || n == "minecraft:area_effect_cloud")
            });
            *list = rest;
            if mine.is_empty() {
                continue;
            }
            self.life.drop_chunks.insert(*c);
            for (_, e) in mine {
                if e.get("id").and_then(Nbt::as_str) == Some("minecraft:area_effect_cloud") {
                    let id = self.cloud_load(&e);
                    self.passengers_to_read(id, crate::nbtio::list(e.get("Passengers")));
                } else if let Some(p) = self.proj_from_nbt(&e)
                    && !self.pearl_already_here(&p)
                {
                    let id = p.id;
                    self.proj_add(p);
                    self.passengers_to_read(id, crate::nbtio::list(e.get("Passengers")));
                }
            }
        }
    }

    /// Projectiles to write into the entity chunks (the pearls of a player in game, host or LAN
    /// guest, excluded: they go into that player's file, and leave the world with them).
    pub(crate) fn projectiles_into_chunks(&self, by_chunk: &mut BTreeMap<(i32, i32), Vec<Nbt>>) {
        for p in self.proj.list.iter().filter(|p| !p.removed) {
            if self.player_pearl(p) || self.rides.carried(p.id) {
                continue;
            }
            let c = ((p.pos[0].floor() as i32) >> 4, (p.pos[2].floor() as i32) >> 4);
            by_chunk.entry(c).or_default().push(self.with_passengers(p.id, self.proj_to_nbt(p)));
        }
        for cl in self.proj.clouds.iter().filter(|c| !c.removed && !self.rides.carried(c.id)) {
            let c = ((cl.pos[0].floor() as i32) >> 4, (cl.pos[2].floor() as i32) >> 4);
            by_chunk.entry(c).or_default().push(self.with_passengers(cl.id, cl.to_nbt(self.portal_cooldown(cl.id))));
        }
    }

    /// Player's pearls written in their file (`ender_pearls`), including those of parked
    /// dimensions (passed through a portal or left behind). Those of the file not read yet (a
    /// save before the first entity walk) are written back as they were read.
    pub(crate) fn proj_player_nbt(&self, root: &mut Nbt) {
        let here = std::iter::once((&self.dim.name, &self.proj.list));
        let parked = self.dims.parked.iter().map(|w| (&w.dim.name, &w.proj.list));
        let waiting = if self.proj_player.pearls_read {
            self.proj_player.pending_pearls.as_slice()
        } else {
            crate::nbtio::list(self.pdata.root.get("ender_pearls"))
        };
        let pearls: Vec<Nbt> = here
            .chain(parked)
            .flat_map(|(dim, list)| {
                list.iter()
                    .filter(|p| !p.removed && p.kind == PKind::EnderPearl && p.owner == Some(self.uuid))
                    .map(move |p| (dim, p))
            })
            .map(|(dim, p)| {
                let mut n = self.proj_to_nbt(p);
                set(&mut n, "ender_pearl_dimension", Nbt::String(dim.clone()));
                n
            })
            .chain(waiting.iter().cloned())
            .collect();
        if pearls.is_empty() {
            crate::nbtio::remove(root, "ender_pearls");
        } else {
            set(root, "ender_pearls", Nbt::List(pearls));
        }
    }

    /// Whether `p` is a pearl that flies in this world already: like the game, a second entity
    /// with a UUID in use is refused. The worlds saved up to v0.0.7 hold a LAN guest's pearl both
    /// in the chunk and in the guest's file.
    fn pearl_already_here(&self, p: &Proj) -> bool {
        p.kind == PKind::EnderPearl
            && self.proj.list.iter().any(|q| !q.removed && q.kind == PKind::EnderPearl && q.uuid == p.uuid)
    }

    /// On the player's first tick (host or LAN guest): pearls from the player's file put back,
    /// each in the dimension it was saved in (this one without a dimension), with its ticket there; a pearl of a dimension the
    /// world does not have is dropped, like the game's.
    pub(crate) fn proj_restore_pearls(&mut self) {
        if !self.proj_player.pearls_read {
            self.proj_player.pearls_read = true;
            let list = crate::nbtio::list(self.pdata.root.get("ender_pearls")).to_vec();
            self.proj_player.pending_pearls = list;
        }
        if self.proj_player.pending_pearls.is_empty() || self.player_is_hidden() {
            return;
        }
        let dim = self.dim.name.clone();
        let known = self.world_dimensions();
        for n in std::mem::take(&mut self.proj_player.pending_pearls) {
            match n.get("ender_pearl_dimension").and_then(Nbt::as_str) {
                Some(d) if d != dim => {
                    if known.iter().any(|k| k == d) {
                        let d = d.to_owned();
                        self.in_world(&d, |s| s.restore_pearl_here(&n));
                    }
                }
                _ => self.restore_pearl_here(&n),
            }
        }
    }

    /// A pearl of the player's file put back in the world the server works in.
    fn restore_pearl_here(&mut self, n: &Nbt) {
        let Some(p) = self.proj_from_nbt(n) else { return };
        if self.pearl_already_here(&p) {
            return;
        }
        self.proj_add(p);
        // Put back as on the player's entry, outside any entity walk (before it in
        // `tick_entities_with`, after it for a guest of the host's world): it ticks from the next
        // walk on.
        let Some(q) = self.proj.list.last_mut() else { return };
        // L9-TICK: its ticket is placed with it, applied before its first tick.
        let c = ((q.pos[0].floor() as i32) >> 4, (q.pos[2].floor() as i32) >> 4);
        self.proj.pearl_ticket(c, true);
        self.generation_follows_tickets();
    }
}

#[cfg(test)]
mod tests {
    use rc_proto::nbt::Nbt;

    use super::super::{PKind, Proj};
    use crate::blocks::probe::Probe;
    use crate::player::Stack;
    use crate::tests_g3f13::{finish, open};

    const NETHER: &str = "minecraft:the_nether";

    /// The compound of a pearl of the player at `pos`, saved in dimension `dim`.
    fn pearl_nbt(p: &Probe, pos: [f64; 3], dim: &str) -> Nbt {
        let item = Stack { id: "minecraft:ender_pearl".into(), count: 1, components: None };
        let mut pearl = Proj::new(PKind::EnderPearl, 0, pos, item);
        pearl.owner = Some(p.s.uuid);
        let mut n = p.s.proj_to_nbt(&pearl);
        crate::nbtio::set(&mut n, "ender_pearl_dimension", Nbt::String(dim.into()));
        n
    }

    fn saved_pearls(p: &Probe) -> Vec<String> {
        crate::nbtio::list(p.s.player_nbt().get("ender_pearls")).iter().map(|n| format!("{n:?}")).collect()
    }

    /// The player's file saved before the first entity walk read its pearls (a quit before the
    /// first tick): the pearls of the file are written back. Fails on the code before (the list,
    /// still unread, counted as empty and erased `ender_pearls`).
    #[test]
    fn a_save_before_the_pearls_are_read_keeps_them() {
        let (mut p, dir) = open("proj-pearls-unread");
        assert!(!p.s.proj_player.pearls_read, "pearls read before any tick");
        let n = pearl_nbt(&p, [0.5, -50.0, 0.5], "minecraft:overworld");
        crate::nbtio::set(&mut p.s.pdata.root, "ender_pearls", Nbt::List(vec![n.clone()]));
        assert_eq!(saved_pearls(&p), vec![format!("{n:?}")], "pearls of the file lost by the save");
        finish(p, dir);
    }

    /// A pearl saved in the Nether while the player comes back into the overworld: put back in
    /// the Nether with its ticket there (it flies on and may take the player back), and a pearl of
    /// a dimension the world lacks is dropped, like the game's. Fails on the code before (the
    /// Nether pearl waited in the player's list, frozen until the player went there).
    #[test]
    fn file_pearls_go_back_to_their_own_dimension() {
        let (mut p, dir) = open("proj-pearls-dims");
        assert_eq!(p.s.dim.name, "minecraft:overworld");
        let nether = pearl_nbt(&p, [8.5, 100.0, 8.5], NETHER);
        let nowhere = pearl_nbt(&p, [0.5, -50.0, 0.5], "t:nowhere");
        crate::nbtio::set(&mut p.s.pdata.root, "ender_pearls", Nbt::List(vec![nether, nowhere]));
        p.s.proj_restore_pearls();
        assert!(p.s.proj_player.pending_pearls.is_empty(), "pearls left waiting in the player's list");
        assert_eq!(p.s.dim.name, "minecraft:overworld", "the server stayed in the Nether");
        assert!(!p.s.proj.list.iter().any(|q| q.kind == PKind::EnderPearl), "a pearl put back in the overworld");
        let w = p.s.dims.parked.iter().find(|w| w.dim.name == NETHER).expect("Nether opened for its pearl");
        let q = w.proj.list.iter().find(|q| q.kind == PKind::EnderPearl && !q.removed).expect("pearl in the Nether");
        assert_eq!(q.pos, [8.5, 100.0, 8.5]);
        let tickets: Vec<_> = w.proj.tickets.iter().map(|t| (t.chunk, t.live)).collect();
        assert_eq!(tickets, vec![((0, 0), true)], "the pearl's ticket in the Nether");
        let saved = p.s.player_nbt();
        let list = crate::nbtio::list(saved.get("ender_pearls"));
        let dims: Vec<_> = list.iter().map(|n| n.get("ender_pearl_dimension").and_then(Nbt::as_str)).collect();
        assert_eq!(dims, vec![Some(NETHER)], "pearls saved again");
        finish(p, dir);
    }
}
