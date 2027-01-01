//! What a spear does to the entities that are neither a mob, a player nor a part of the Ender
//! dragon: armor stands, mannequins, what hangs or lies on a block, interaction entities, minecarts
//! and boats, End crystals, primed TNT, falling blocks, shulker bullets and the projectiles a hit
//! sends back. The spears of the player (`player_spear`) and of the mobs (`mobs::piglins::spear`)
//! find them the same way; each then has its own stab, as in the game: the player's is stopped by
//! what stops its plain hits and pushes anything, a mob's only pushes the living ones.

use rc_client::{EntityEvent, Event};

use crate::aimable::Search;
use crate::blocks::entities::EntKind;
use crate::building_blockers::moving_block_box;
use crate::commands::ents::E;
use crate::decoration::DKind;
use crate::ench_fx::{Hit, Side};
use crate::mobs::mob::{Ent, Mob};
use crate::mobs::mth::{DEG, block_of, cos, sin};
use crate::mobs::piglins::spear::ReachSegment;
use crate::player::Stack;
use crate::player_spear::{STAB_BASE_KNOCKBACK, StabEffects};
use crate::projectiles::PKind;
use crate::projectiles::physics::redirectable;
use crate::server::Server;

/// Kinds a spear tells apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ObjectKind {
    Stand,
    Mannequin,
    /// Painting, frame, cushion, lead knot.
    Attached,
    Interaction,
    /// Minecart or boat.
    Vehicle,
    Crystal,
    Tnt,
    FallingBlock,
    /// Projectile of the kinds a hit sends back.
    Redirectable,
    ShulkerBullet,
}

/// An entity a spear reaches (entity id and kind).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SpearObject {
    pub id: i32,
    pub kind: ObjectKind,
}

impl SpearObject {
    /// Knocked back as living entities are, and counted by the `spear_mobs` criterion.
    pub(crate) fn living(self) -> bool {
        matches!(self.kind, ObjectKind::Stand | ObjectKind::Mannequin)
    }
}

impl Server {
    /// The objects along the reach `seg` of a spear whose carrier's root vehicle is `root`, added to
    /// `out`: alive, not invulnerable, and what the carrier rides left out.
    pub(crate) fn spear_objects(&self, seg: &ReachSegment, margin: f64, root: i32, out: &mut Vec<SpearObject>) {
        let search = Search::of(&seg.search_area(margin));
        let hit = |pos: [f64; 3], b: rc_physics::Aabb| search.finds(pos, &b) && self.reach_segment_hits(seg, &b, margin);
        let object = |id: i32, kind: ObjectKind| SpearObject { id, kind };
        for (id, e) in self.kept_entities_of(&search) {
            if crate::decoration::invulnerable(e) || *id == root {
                continue;
            }
            let pos = crate::nbtio::f64s::<3>(e.get("Pos")).unwrap_or_default();
            if !self.aimable_kept_box(e).is_some_and(|b| hit(pos, b)) {
                continue;
            }
            let kind = match crate::decoration::kind_of(e) {
                None => ObjectKind::Interaction,
                Some(DKind::Stand) => ObjectKind::Stand,
                Some(DKind::Mannequin) if crate::nbtio::float(e, "Health").is_some_and(|h| h <= 0.0) => continue,
                Some(DKind::Mannequin) => ObjectKind::Mannequin,
                Some(_) => ObjectKind::Attached,
            };
            out.push(object(*id, kind));
        }
        let carts = self.carts.list.iter().flatten();
        let carts = carts.filter(|c| !c.removed && !c.invulnerable && c.invulnerable_time <= 0 && c.id != root);
        out.extend(carts.filter(|c| hit(c.pos, c.bbox())).map(|c| object(c.id, ObjectKind::Vehicle)));
        let crystals = self.mobs.end.crystals.iter().filter(|c| !c.removed && !c.invulnerable && c.invulnerable_time <= 0);
        out.extend(crystals.filter(|c| hit(c.pos, c.bbox())).map(|c| object(c.id, ObjectKind::Crystal)));
        let blocks = self.bs.entities.list.iter().filter(|e| !e.removed && !e.common.protected());
        let blocks = blocks.filter(|e| hit(e.pos, moving_block_box(e.pos)));
        out.extend(blocks.map(|e| {
            object(e.id, if matches!(e.kind, EntKind::Tnt(_)) { ObjectKind::Tnt } else { ObjectKind::FallingBlock })
        }));
        out.extend(self.proj.list.iter().filter(|p| !p.removed && !p.common.protected()).filter_map(|p| {
            let kind = match p.kind {
                PKind::ShulkerBullet => ObjectKind::ShulkerBullet,
                k if redirectable(k) => ObjectKind::Redirectable,
                _ => return None,
            };
            hit(p.pos, p.bbox()).then_some(object(p.id, kind))
        }));
    }

    /// Where the object `o` stands; `None` once it is gone.
    fn spear_object_pos(&self, o: SpearObject) -> Option<[f64; 3]> {
        match o.kind {
            ObjectKind::Vehicle => self.cart_ref(o.id).map(|c| c.pos),
            ObjectKind::Crystal => self.crystal(o.id).map(|c| c.pos),
            ObjectKind::Tnt | ObjectKind::FallingBlock => {
                self.bs.entities.list.iter().find(|e| e.id == o.id && !e.removed).map(|e| e.pos)
            }
            ObjectKind::Redirectable | ObjectKind::ShulkerBullet => {
                self.proj.list.iter().find(|p| p.id == o.id && !p.removed).map(|p| p.pos)
            }
            _ => crate::nbtio::f64s::<3>(self.other(o.id)?.get("Pos")),
        }
    }

    /// Speed of the object `o` known to the server, blocks per tick: a boat a player pilots moves at
    /// the speed its client sent, and what the game never measures (crystals, blocks, what hangs,
    /// interaction entities) does not move for a spear.
    pub(crate) fn spear_object_speed(&self, o: SpearObject) -> [f64; 3] {
        let speed = match o.kind {
            ObjectKind::Vehicle => self.cart_ref(o.id).map(|c| self.pilot_of_cart(c).unwrap_or(c.known_speed)),
            ObjectKind::Stand | ObjectKind::Mannequin => self.deco_known_speed(o.id),
            ObjectKind::Redirectable | ObjectKind::ShulkerBullet => {
                let p = self.proj.list.iter().find(|p| p.id == o.id);
                p.map(|p| match p.bullet.as_deref() {
                    Some(b) => b.known_speed,
                    None => std::array::from_fn(|k| p.pos[k] - p.old_pos[k]),
                })
            }
            _ => None,
        };
        speed.unwrap_or_default()
    }

    /// Damage of a stab of type `ty` by `by` on the object `o`; true if it landed (a crystal blows
    /// up, a bullet breaks, what hangs falls; a primed TNT, a falling block, an interaction entity
    /// and a fireball take none).
    fn spear_object_hurt(&mut self, o: SpearObject, ty: &str, amount: f32, by: Ent) -> bool {
        match o.kind {
            ObjectKind::Stand | ObjectKind::Mannequin | ObjectKind::Attached => {
                let from = self.ent_pos(by);
                self.deco_hurt(o.id, ty, amount, Some(by), from).unwrap_or(false)
            }
            ObjectKind::Vehicle => {
                let Some((i, mut c)) = self.cart_take(o.id) else { return false };
                let hurt = self.cart_hurt(&mut c, ty, amount, Some(by));
                self.cart_put(i, c);
                hurt
            }
            ObjectKind::Crystal => self.crystal_hurt(o.id, ty, Some(by)),
            ObjectKind::ShulkerBullet => self.bullet_destroy(o.id),
            ObjectKind::Interaction | ObjectKind::Tnt | ObjectKind::FallingBlock | ObjectKind::Redirectable => false,
        }
    }

    // ---------- The player's stab ----------

    /// Stab of the player's weapon of `hand` on the object `o`; true if it touched it. What stops a
    /// plain hit stops the stab too: a stand or something hung where the player may not interact, a
    /// falling block, an interaction entity without a response; what hangs falls at once. A
    /// projectile a hit sends back is sent back by a stab that knocks back, and nothing else. Then
    /// damage, the two pushes, and, if any of them happened, the enchantment spark, the last target
    /// forgotten, the after-hit effects of a hurt, the wear and the statistics on a living target,
    /// the exhaustion.
    pub(crate) fn player_stab_object(&mut self, o: SpearObject, hand: i32, fx: StabEffects) -> bool {
        let Some(pos) = self.spear_object_pos(o) else { return false };
        if self.skips_player_stab(o, pos) {
            return false;
        }
        let slot = self.hand_slot(hand);
        let weapon = self.slots[slot].clone();
        let ty = self.weapon_damage_type(weapon.as_ref(), false, "minecraft:player_attack");
        let target = E::Other(o.id);
        let (base, magic) = self.stab_damage(hand, fx.damage, &ty, Side::Other(target, pos));
        if fx.deals_knockback
            && o.kind == ObjectKind::Redirectable
            && let Some(i) = self.proj.list.iter().position(|p| p.id == o.id && !p.removed)
            && self.deflect_by_player_hit(i)
        {
            return true;
        }
        let total = if fx.deals_damage { base + magic } else { 0.0 };
        let health = |s: &Server| s.deco_nbt(o.id).map_or(0.0, |e| crate::nbtio::float(e, "Health").unwrap_or(20.0));
        let health_before = health(self);
        let hurt = fx.deals_damage && self.spear_object_hurt(o, &ty, total, Ent::Player);
        if fx.deals_knockback {
            let own = self.stab_weapon_knockback(&ty, Side::Other(target, pos));
            for power in [STAB_BASE_KNOCKBACK, own].into_iter().filter(|&power| power > 0.0) {
                self.player_pushes_object(o, power);
                self.player_gave_knockback();
            }
        }
        if !hurt && !fx.deals_knockback {
            return false;
        }
        if magic > 0.0 {
            let _ = self.send(Event::Entity(EntityEvent::Animate { id: o.id, action: 2 }));
        }
        self.set_last_hurt_mob(Some(Ent::Player), None);
        if hurt {
            self.stab_effects_on_object(o, pos, &ty, weapon.as_ref(), Side::Player);
        }
        if o.living() {
            // The health of a stand never moves under a hit, even one that breaks it.
            let dealt = if o.kind == ObjectKind::Mannequin { health_before - health(self) } else { 0.0 };
            let height = self.deco_nbt(o.id).and_then(|e| self.deco_box(e)).map_or(0.0, |b| b.max[1] - b.min[1]);
            self.stab_on_living(slot, weapon.as_ref(), dealt, [pos[0], pos[1] + height * 0.5, pos[2]]);
        }
        let invulnerable = self.abilities().invulnerable;
        self.life.vit.exhaust(0.1, invulnerable);
        true
    }

    /// The object `o` at `pos` ends the player's stab before any damage.
    fn skips_player_stab(&mut self, o: SpearObject, pos: [f64; 3]) -> bool {
        match o.kind {
            ObjectKind::FallingBlock => true,
            ObjectKind::Stand => !self.may_interact(block_of(pos)),
            ObjectKind::Attached => self.attached_skips_player_attack(o.id),
            ObjectKind::Interaction => self.interaction_struck(o.id) != Some(true),
            _ => false,
        }
    }

    /// One push of the player's stab, along its yaw: a living target is knocked back, anything else
    /// gains the push as velocity and 0.1 up. What hangs falls, nobody credited.
    fn player_pushes_object(&mut self, o: SpearObject, power: f32) {
        let (s, c) = (sin(self.yaw * DEG), cos(self.yaw * DEG));
        // The game multiplies in single precision before widening.
        let push = [f64::from(-s * power), 0.1, f64::from(c * power)];
        let add = |v: &mut [f64; 3]| *v = std::array::from_fn(|k| v[k] + push[k]);
        match o.kind {
            ObjectKind::Stand | ObjectKind::Mannequin => {
                self.deco_knockback(o.id, f64::from(power), f64::from(s), f64::from(-c));
            }
            ObjectKind::Attached => {
                self.deco_attached_moved(o.id, push);
            }
            ObjectKind::Interaction => self.interaction_pushed(o.id, push),
            ObjectKind::Vehicle => {
                if let Some((i, mut c)) = self.cart_take(o.id) {
                    add(&mut c.vel);
                    c.needs_sync = true;
                    self.cart_put(i, c);
                }
            }
            ObjectKind::Crystal => {
                if let Some(c) = self.mobs.end.crystals.iter_mut().find(|c| c.id == o.id && !c.removed) {
                    add(&mut c.vel);
                    c.track.needs_sync = true;
                }
            }
            ObjectKind::Tnt | ObjectKind::FallingBlock => {
                if let Some(e) = self.bs.entities.list.iter_mut().find(|e| e.id == o.id && !e.removed) {
                    add(&mut e.vel);
                    e.track.needs_sync = true;
                }
            }
            ObjectKind::Redirectable | ObjectKind::ShulkerBullet => {
                if let Some(p) = self.proj.list.iter_mut().find(|p| p.id == o.id && !p.removed) {
                    p.push(push);
                }
            }
        }
    }

    /// After-hit effects of a stab by `attacker` that hurt the object `o`.
    fn stab_effects_on_object(&mut self, o: SpearObject, pos: [f64; 3], ty: &str, weapon: Option<&Stack>, attacker: Side<'_>) {
        // A vehicle in hand takes them itself (the fire of the weapon).
        let mut taken = if o.kind == ObjectKind::Vehicle { self.cart_take(o.id) } else { None };
        let victim = match &mut taken {
            Some((_, c)) => Side::Cart(c),
            None => Side::Other(E::Other(o.id), pos),
        };
        self.post_attack(&mut Hit { ty, victim, attacker: Some(attacker), proj: None, direct: true }, weapon);
        if let Some((i, c)) = taken {
            self.cart_put(i, c);
        }
    }

    // ---------- A mob's stab ----------

    /// Stab of the spear in use by mob `m` (held out of the list) on the object `o`: damage, then the
    /// two knockbacks on a living target alone, each slowing the mob, then the after-hit effects of a
    /// hurt; true if it hurt, or was one that knocks back (whatever the target makes of it).
    pub(crate) fn mob_stab_object(&mut self, m: &mut Mob, o: SpearObject, fx: StabEffects) -> bool {
        let Some(pos) = self.spear_object_pos(o) else { return false };
        let weapon = m.equipment[usize::from(m.use_off_hand)].clone();
        let ty = self.weapon_damage_type(weapon.as_ref(), false, "minecraft:mob_attack");
        let target = E::Other(o.id);
        let dmg = self.mob_blow_value_on(m, target, pos, &ty, weapon.as_ref(), "minecraft:damage", fx.damage);
        let hurt = fx.deals_damage && self.mob_hurts_object(m, o, pos, &ty, dmg);
        if fx.deals_knockback && o.living() {
            // 0.4 then the attacker's knockback, after the enchantments of its main hand.
            let main = m.equipment[0].clone();
            let own = m.attrs.attack_knockback.value() as f32;
            let own = self.mob_blow_value_on(m, target, pos, &ty, main.as_ref(), "minecraft:knockback", own) / 2.0;
            for power in [STAB_BASE_KNOCKBACK, own].into_iter().filter(|&power| power > 0.0) {
                let (s, c) = (sin(m.yaw * DEG), cos(m.yaw * DEG));
                self.deco_knockback(o.id, f64::from(power), f64::from(s), f64::from(-c));
                m.vel[0] *= 0.6;
                m.vel[2] *= 0.6;
            }
        }
        if hurt {
            self.stab_effects_on_object(o, pos, &ty, weapon.as_ref(), Side::Mob(m));
        }
        let affected = hurt || fx.deals_knockback;
        if affected {
            m.last_hurt_mob = None;
        }
        affected
    }

    /// [`Self::spear_object_hurt`] by mob `m`, found by the lookups for that time. The blast of a
    /// crystal reaches it too, out of the list as it is.
    fn mob_hurts_object(&mut self, m: &mut Mob, o: SpearObject, pos: [f64; 3], ty: &str, dmg: f32) -> bool {
        let by = Ent::Mob(m.id);
        self.ghost_push(m);
        // Seen before the blast opens the walls: the game hurts first, then breaks the blocks.
        let seen = (o.kind == ObjectKind::Crystal).then(|| self.seen_percent(pos, &m.bbox()));
        let hurt = self.spear_object_hurt(o, ty, dmg, by);
        if hurt && seen.is_some() {
            let outer = self.proj.hitting.replace(o.id);
            self.blast_hits_mob(m, pos, 12.0, Some(by), "minecraft:player_explosion", seen);
            self.proj.hitting = outer;
        }
        self.ghost_pop();
        if o.kind == ObjectKind::FallingBlock
            && let Some(e) = self.bs.entities.list.iter_mut().find(|e| e.id == o.id)
        {
            e.track.sync_velocity = true; // unhurt, but its velocity is sent again
        }
        hurt
    }

    /// Velocity added to interaction entity `id`, which never moves (kept in its compound).
    fn interaction_pushed(&mut self, id: i32, push: [f64; 3]) {
        let list = self.entities.iter().find_map(|(c, l)| l.iter().position(|e| e.0 == id).map(|k| (*c, k)));
        if let Some((c, k)) = list {
            self.push_still(c, k, push);
        }
    }
}
