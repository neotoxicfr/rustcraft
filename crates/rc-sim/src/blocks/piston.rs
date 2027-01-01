//! Pistons (§ 3.9): quasi-connectivity, extend and retract events (fast retraction),
//! structure resolution (lines, sticky branches, limit of 12), movement with the
//! game's hashed table, moving blocks (ticking block entity), heads.

use rc_data::{PropKey, sim_bits};

use super::level::Mover;
use super::piston_plan::{PistonWorld, Resolver};
use super::{Dir, JavaMap, Kind, P, above, flag, rel, rel_n};
use crate::blocks::rules::*;
use crate::decoration::DKind;
use crate::mobs::mob::Mob;
use crate::server::Server;
use rc_physics::Aabb;
use rc_physics::piston::{Moving, PistonTarget, Sweep, carry_stuck, push_collided};

/// Mob pushed by a piston: piston-driven movement with server collisions.
struct MobTarget<'a> {
    s: &'a mut Server,
    m: &'a mut Mob,
}

impl PistonTarget for MobTarget<'_> {
    fn bbox(&self) -> Aabb {
        self.m.bbox()
    }
    fn position(&self) -> [f64; 3] {
        self.m.pos()
    }
    fn grounded(&self) -> bool {
        self.m.on_ground
    }
    fn supported_by(&self, p: [i32; 3]) -> bool {
        self.m.support == Some(p)
    }
    fn launch(&mut self, axis: usize, v: f64) {
        self.m.vel[axis] = v;
        self.m.needs_sync = true;
    }
    fn piston_push(&mut self, d: [f64; 3]) {
        // Without physics (dragon; a vex only during its own tick): placed as is, no ceiling.
        if self.m.kind == crate::mobs::species::Kind::EnderDragon {
            self.m.add_pos(d);
            return;
        }
        let d = self.m.piston_deltas.limit(self.s.time, d);
        let from = self.m.pos();
        // The push is swept alone, then forgotten: the movements of the mob's own tick are set
        // aside meanwhile, so its own pass does not sweep the push a second time. A buffer kept
        // by the server takes their place: recording the push allocates nothing.
        let push_record = std::mem::take(&mut self.s.contact.mob_push_moves);
        let own_moves = std::mem::replace(&mut self.m.inside, push_record);
        // Capped to zero: no movement, but the blocks where it stands still act, as in the game.
        if d != [0.0; 3] {
            // Piston push: the slowdown is cleared (zero velocity) without reducing the push.
            if self.m.stuck.iter().map(|v| v * v).sum::<f64>() > 1.0e-7 {
                self.m.stuck = [0.0; 3];
                self.m.vel = [0.0; 3];
            }
            let moved = self.s.mob_move(self.m, d);
            self.m.track.replay(moved);
        }
        self.s.mob_block_effects_along(self.m, from);
        self.s.contact.mob_push_moves = std::mem::replace(&mut self.m.inside, own_moves);
    }
}

/// Projectile pushed by a piston (a piston movement): moved as is without physics, otherwise
/// under its own cap per tick and with collisions; launched by a slime block like any entity
/// that simulates its own movement.
struct ProjectileTarget<'a> {
    s: &'a mut Server,
    p: &'a mut crate::projectiles::Proj,
}

impl PistonTarget for ProjectileTarget<'_> {
    fn bbox(&self) -> Aabb {
        self.p.bbox()
    }
    fn position(&self) -> [f64; 3] {
        self.p.pos
    }
    fn grounded(&self) -> bool {
        self.p.on_ground
    }
    // A projectile keeps no supporting block: only the centred test of the honey drag applies.
    fn supported_by(&self, _: [i32; 3]) -> bool {
        false
    }
    fn launch(&mut self, axis: usize, v: f64) {
        self.p.vel[axis] = v;
    }
    fn piston_push(&mut self, d: [f64; 3]) {
        self.s.proj_piston_move(self.p, d);
    }
}

/// Something attached to a block (frame, painting, knot, cushion) in the piston's way: the first
/// non-zero push kills it and drops its item; never on the ground, never launched visibly.
struct AttachedTarget<'a> {
    s: &'a mut Server,
    id: i32,
    b: Aabb,
    pos: [f64; 3],
}

impl PistonTarget for AttachedTarget<'_> {
    fn bbox(&self) -> Aabb {
        self.b
    }
    fn position(&self) -> [f64; 3] {
        self.pos
    }
    fn grounded(&self) -> bool {
        false
    }
    fn supported_by(&self, _: [i32; 3]) -> bool {
        false
    }
    fn launch(&mut self, _: usize, _: f64) {}
    fn piston_push(&mut self, d: [f64; 3]) {
        self.s.deco_attached_moved(self.id, d);
    }
}

/// Armor stand or mannequin pushed by a piston (a piston movement): its own cap per tick, its
/// collisions; a weightless stand placed as is. Box and position re-read after each push (the
/// fix out of a retracting base reads them).
struct LivingDecoTarget<'a> {
    s: &'a mut Server,
    id: i32,
    b: crate::decoration::stand::PistonBody,
}

impl PistonTarget for LivingDecoTarget<'_> {
    fn bbox(&self) -> Aabb {
        self.b.bbox
    }
    fn position(&self) -> [f64; 3] {
        self.b.pos
    }
    fn grounded(&self) -> bool {
        self.b.on_ground
    }
    fn supported_by(&self, p: [i32; 3]) -> bool {
        self.b.support == Some(p)
    }
    fn launch(&mut self, axis: usize, v: f64) {
        self.s.deco_launch(self.id, axis, v);
    }
    fn piston_push(&mut self, d: [f64; 3]) {
        self.s.deco_piston_move(self.id, d);
        if let Some(b) = self.s.deco_piston_body(self.id) {
            self.b = b;
        }
    }
}

/// End crystal pushed by a piston: an entity like another, except that nothing but the push ever
/// moves it. Box and position as the last push left them (a cactus on the way destroys it).
struct CrystalTarget<'a> {
    s: &'a mut Server,
    id: i32,
    bbox: Aabb,
    pos: [f64; 3],
    on_ground: bool,
}

impl PistonTarget for CrystalTarget<'_> {
    fn bbox(&self) -> Aabb {
        self.bbox
    }
    fn position(&self) -> [f64; 3] {
        self.pos
    }
    fn grounded(&self) -> bool {
        self.on_ground
    }
    fn supported_by(&self, p: [i32; 3]) -> bool {
        self.on_ground && rc_physics::support_of(&self.s.world(), &self.bbox, self.pos) == Some(p)
    }
    fn launch(&mut self, axis: usize, v: f64) {
        self.s.crystal_launch(self.id, axis, v);
    }
    fn piston_push(&mut self, d: [f64; 3]) {
        self.s.crystal_piston_move(self.id, d);
        if let Some(c) = self.s.crystal(self.id) {
            (self.bbox, self.pos, self.on_ground) = (c.bbox(), c.pos, c.on_ground);
        }
    }
}

/// Minecart pushed by a piston (a piston movement): its own cap per tick, a stuck state cleared
/// without slowing the push, its collisions, then the block effects twice (those of its own
/// move, then those the piston applies after any pushed entity).
struct CartTarget<'a> {
    s: &'a mut Server,
    c: &'a mut crate::minecart::Cart,
}

impl PistonTarget for CartTarget<'_> {
    fn bbox(&self) -> Aabb {
        self.c.bbox()
    }
    fn position(&self) -> [f64; 3] {
        self.c.pos
    }
    fn grounded(&self) -> bool {
        self.c.on_ground
    }
    fn supported_by(&self, p: [i32; 3]) -> bool {
        self.c.support == Some(p)
    }
    fn launch(&mut self, axis: usize, v: f64) {
        self.c.vel[axis] = v;
    }
    fn piston_push(&mut self, d: [f64; 3]) {
        self.s.cart_piston_move(self.c, d);
    }
}

impl PistonWorld for Server {
    #[inline]
    fn state(&self, p: P) -> u32 {
        self.get(p)
    }
    fn min_y(&self) -> i32 {
        self.dim.height.min_y
    }
    fn max_y(&self) -> i32 {
        self.top_y() - 1
    }
    fn in_border(&self, p: P) -> bool {
        Self::block_in_border(self.border_bounds(), p)
    }
}

impl Server {
    fn piston_state(&self, sticky: bool) -> u32 {
        let t = &self.bs.t;
        self.view().default_state(if sticky { t.id.sticky_piston } else { t.id.piston })
    }

    /// Power by quasi-connectivity.
    fn piston_powered(&self, p: P, push: Dir) -> bool {
        for d in Dir::ALL {
            if d != push && self.has_signal(rel(p, d), d) {
                return true;
            }
        }
        if self.has_signal(p, Dir::Down) {
            return true;
        }
        let a = above(p);
        Dir::ALL.iter().any(|&d| d != Dir::Down && self.has_signal(rel(a, d), d))
    }

    /// Check.
    pub(crate) fn piston_check(&mut self, p: P, s: u32) {
        let v = self.view();
        let dir = v.facing(s);
        let extend = self.piston_powered(p, dir);
        let extended = v.get_bool(s, PropKey::Extended);
        let b = v.block(s);
        if extend && !extended {
            if (Resolver { v: &v, w: self }).resolve(p, dir, true).is_some() {
                self.block_event(p, b, 0, dir as i32);
            }
        } else if !extend && extended {
            let pushed = rel_n(p, dir, 2);
            let ps = self.get(pushed);
            let mut event = 1;
            if self.view().kind(ps) == Kind::MovingPiston
                && self.view().facing(ps) == dir
                && let Some(m) = self.bs.movers.get(&pushed)
                && m.extending
                && (m.progress_o < 0.5 || self.time == m.last_ticked || self.bs.handling_tick)
            {
                event = 2;
            }
            self.block_event(p, b, event, dir as i32);
        }
    }

    pub(crate) fn piston_trigger(&mut self, s: u32, p: P, a: i32, b: i32, sticky: bool) -> bool {
        let dir = self.view().facing(s);
        let extended = self.view().set_bool(s, PropKey::Extended, true);
        let extend = self.piston_powered(p, dir);
        if extend && (a == 1 || a == 2) {
            self.set_block(p, extended, flag::CLIENTS);
            return false;
        }
        if !extend && a == 0 {
            return false;
        }
        if a == 0 {
            if !self.move_blocks(p, dir, true, sticky) {
                return false;
            }
            self.set_block(p, extended, flag::NEIGHBORS | flag::CLIENTS | flag::MOVED);
            let pitch = self.bs.rng.next_float() * 0.25 + 0.6;
            self.block_sound(p, "minecraft:block.piston.extend", 0.5, pitch);
            self.game_event_block("minecraft:block_activate", p, None, Some(extended));
        } else if a == 1 || a == 2 {
            let head = rel(p, dir);
            if self.bs.movers.contains_key(&head) {
                self.mover_final_tick(head);
            }
            let mp = self.moving_piston_state(dir, sticky);
            self.set_block(p, mp, flag::INVISIBLE | flag::KNOWN_SHAPE | flag::SKIP_BE_SIDE_EFFECTS);
            let base = self.view().set_dir(self.piston_state(sticky), PropKey::Facing, Dir::from_index((b & 7) as usize));
            self.add_mover(p, base, dir, false, true);
            let mpb = self.bs.t.id.moving_piston;
            self.update_neighbors_at(p, mpb);
            self.update_neighbour_shapes(mp, p, flag::CLIENTS, 512);
            if sticky {
                let two = rel_n(p, dir, 2);
                let ms = self.get(two);
                let mut piece = false;
                if self.view().kind(ms) == Kind::MovingPiston
                    && let Some(m) = self.bs.movers.get(&two)
                    && m.dir == dir
                    && m.extending
                {
                    self.mover_final_tick(two);
                    piece = true;
                }
                if !piece {
                    let v = self.view();
                    let pull_ok = a == 1
                        && !v.is_air(ms)
                        && (Resolver { v: &v, w: self }).pushable(ms, two, dir.opposite(), false, dir)
                        && (v.push_reaction(ms) == sim_bits::PUSH_NORMAL || matches!(v.kind(ms), Kind::Piston { .. }));
                    if pull_ok {
                        self.move_blocks(p, dir, false, sticky);
                    } else {
                        self.remove_block(head, false);
                    }
                }
            } else {
                self.remove_block(head, false);
            }
            let pitch = self.bs.rng.next_float() * 0.15 + 0.6;
            self.block_sound(p, "minecraft:block.piston.contract", 0.5, pitch);
            self.game_event_block("minecraft:block_deactivate", p, None, Some(mp));
        }
        true
    }

    fn moving_piston_state(&self, dir: Dir, sticky: bool) -> u32 {
        let v = self.view();
        let s = v.set_dir(v.default_state(self.bs.t.id.moving_piston), PropKey::Facing, dir);
        v.set(s, PropKey::Type, if sticky { "sticky" } else { "normal" })
    }

    fn move_blocks(&mut self, piston: P, dir: Dir, extending: bool, sticky: bool) -> bool {
        let arm = rel(piston, dir);
        if !extending && self.view().kind(self.get(arm)) == Kind::PistonHead {
            let air = self.air();
            self.set_block(arm, air, flag::INVISIBLE | flag::KNOWN_SHAPE | flag::SKIP_BE_SIDE_EFFECTS);
        }
        let Some(st) = (Resolver { v: &self.view(), w: self }).resolve(piston, dir, extending) else { return false };
        let mut delete: JavaMap<u32> = JavaMap::new();
        let mut shapes = Vec::with_capacity(st.to_push.len());
        for &q in &st.to_push {
            let s = self.get(q);
            shapes.push(s);
            delete.insert(q, s);
        }
        let push_dir = if extending { dir } else { dir.opposite() };
        let mut to_update: Vec<u32> = Vec::new();
        for &q in st.to_destroy.iter().rev() {
            let s = self.get(q);
            // Loot of the crushed block (no tool); the server sends no break effect:
            // the client replays the piston.
            self.drop_resources(q, s, None);
            let air = self.air();
            self.set_block(q, air, flag::CLIENTS | flag::KNOWN_SHAPE);
            let c = [f64::from(q[0]) + 0.5, f64::from(q[1]) + 0.5, f64::from(q[2]) + 0.5];
            self.game_event_src("minecraft:block_destroy", c, None, Some(s));
            to_update.push(s);
        }
        for i in (0..st.to_push.len()).rev() {
            let q = st.to_push[i];
            let s = self.get(q);
            let t = rel(q, push_dir);
            delete.remove(t);
            let mp = self.moving_piston_state(dir, false);
            let mp = self.view().set(mp, PropKey::Type, "normal");
            self.set_block(t, mp, flag::INVISIBLE | flag::MOVED | flag::SKIP_BE_SIDE_EFFECTS);
            self.add_mover(t, shapes[i], dir, extending, false);
            to_update.push(s);
        }
        if extending {
            let v = self.view();
            let head = v.set_dir(v.default_state(self.bs.t.id.piston_head), PropKey::Facing, dir);
            let head = v.set(head, PropKey::Type, if sticky { "sticky" } else { "normal" });
            let mp = self.moving_piston_state(dir, sticky);
            delete.remove(arm);
            self.set_block(arm, mp, flag::INVISIBLE | flag::MOVED | flag::SKIP_BE_SIDE_EFFECTS);
            self.add_mover(arm, head, dir, true, true);
        }
        let air = self.air();
        let entries: Vec<(P, u32)> = delete.iter().copied().collect();
        for &(q, _) in &entries {
            self.set_block(q, air, flag::CLIENTS | flag::KNOWN_SHAPE | flag::MOVED);
        }
        for &(q, old) in &entries {
            self.update_indirect_shapes(old, q, flag::CLIENTS, 512);
            self.update_neighbour_shapes(air, q, flag::CLIENTS, 512);
            self.update_indirect_shapes(air, q, flag::CLIENTS, 512);
        }
        // One orientation, facing the push, for every series below (redstone experiments).
        let orientation = self.experimental_orientation(Some(push_dir), None);
        let mut k = 0;
        for &q in st.to_destroy.iter().rev() {
            let s = to_update[k];
            k += 1;
            self.affect_after_removal(s, q, false);
            self.update_indirect_shapes(s, q, flag::CLIENTS, 512);
            let b = self.view().block(s);
            self.update_neighbors_oriented(q, b, orientation);
        }
        for &q in st.to_push.iter().rev() {
            let b = self.view().block(to_update[k]);
            k += 1;
            self.update_neighbors_oriented(q, b, orientation);
        }
        if extending {
            let hb = self.bs.t.id.piston_head;
            self.update_neighbors_oriented(arm, hb, orientation);
        }
        true
    }

    fn add_mover(&mut self, p: P, moved: u32, dir: Dir, extending: bool, source: bool) {
        self.remove_block_entity(p);
        let id = self.add_ticker(p, crate::blocks::ticks::TickerFamily::Mover);
        self.bs.movers.insert(
            p,
            Mover { id, moved, dir, extending, source, progress: 0.0, progress_o: 0.0, last_ticked: i64::MIN },
        );
    }

    /// Forced finalisation (§ 3.9).
    pub(crate) fn mover_final_tick(&mut self, p: P) {
        let Some(m) = self.bs.movers.get(&p).copied() else { return };
        if m.progress_o >= 1.0 {
            return;
        }
        self.bs.movers.remove(&p);
        if self.view().kind(self.get(p)) == Kind::MovingPiston {
            let ns = if m.source { self.air() } else { self.update_from_neighbour_shapes(m.moved, p) };
            self.set_update(p, ns);
            let b = self.view().block(ns);
            let orientation = self.experimental_orientation(Some(m.push_direction()), None);
            self.neighbor_changed_oriented(p, b, orientation);
        }
    }

    /// Entities touched by the moving block at `p` going to `next`: pushed by the
    /// swept area (mobs, minecarts and boats, projectiles and fishing bobbers, items, orbs, primed
    /// TNT, falling blocks, End crystals, armor stands and mannequins, players; what hangs on a block
    /// falls), then dragged by honey.
    fn mover_push_entities(&mut self, p: P, m: &Moving, next: f32) {
        let sweep = self.phys.piston_sweep(p, m, next);
        let carry = self.phys.honey_carry(p, m, next);
        let prev = self.bs.noclip.replace(m.movement());
        // All pushed entities first, then those dragged by honey.
        if let Some(sw) = &sweep {
            self.push_targets(sw.area, Some(sw), None, p);
        }
        if let Some(c) = &carry {
            self.push_targets(c.0, None, Some(c), p);
        }
        self.bs.noclip = prev;
    }

    /// Players, mobs, minecarts and boats, projectiles, items, orbs, TNT, falling blocks, End
    /// crystals and decorations whose box touches `area`, pushed or dragged.
    fn push_targets(&mut self, area: Aabb, sw: Option<&Sweep>, carry: Option<&(Aabb, u8, f64)>, p: P) {
        let apply = |e: &mut dyn PistonTarget| {
            if let Some(sw) = sw {
                push_collided(sw, p, e);
            }
            if let Some(c) = carry {
                carry_stuck(c, p, e);
            }
        };
        self.push_players(&area, &apply);
        for i in 0..self.mobs.list.len() {
            if !self.mobs.list.get(i).is_some_and(|o| !o.removed && o.touches(&area)) {
                continue;
            }
            let Some(mut o) = self.mobs.list.take(i) else { continue };
            apply(&mut MobTarget { s: self, m: &mut o });
            self.mobs.list.put(i, o);
        }
        for i in 0..self.carts.list.len() {
            if !self.carts.list[i].as_ref().is_some_and(|c| !c.removed && c.bbox().intersects(&area)) {
                continue;
            }
            let Some(mut c) = self.carts.list[i].take() else { continue };
            apply(&mut CartTarget { s: self, c: &mut c });
            self.carts.list[i] = Some(c);
        }
        for i in 0..self.proj.list.len() {
            if self.proj.list[i].removed || !self.proj.list[i].bbox().intersects(&area) {
                continue;
            }
            self.with_projectile_out_of_slot(i, |s, p| apply(&mut ProjectileTarget { s, p }));
        }
        // A bobber is out of its slot while it is pushed, as during its own tick.
        for i in 0..self.proj.hooks.len() {
            if !self.proj.hooks[i].as_ref().is_some_and(|h| !h.p.removed && h.p.bbox().intersects(&area)) {
                continue;
            }
            let Some(mut h) = self.proj.hooks[i].take() else { continue };
            apply(&mut ProjectileTarget { s: self, p: &mut h.p });
            self.proj.hooks[i] = Some(h);
        }
        // Primed TNT and falling blocks (the game's default "push" reaction), items and orbs: each
        // push followed by the effects of the blocks it crossed.
        self.push_sim_entities(&area, &apply);
        self.push_items_and_orbs(&area, &apply);
        for id in self.crystals_touching(&area) {
            let Some(c) = self.crystal(id) else { continue };
            let (bbox, pos, on_ground) = (c.bbox(), c.pos, c.on_ground);
            apply(&mut CrystalTarget { s: self, id, bbox, pos, on_ground });
        }
        // Decorations: attached to a block (knocked off), armor stands and mannequins (moved).
        for (id, k) in self.deco_touching(&area, false) {
            if matches!(k, DKind::Stand | DKind::Mannequin) {
                if let Some(b) = self.deco_piston_body(id) {
                    apply(&mut LivingDecoTarget { s: self, id, b });
                }
                continue;
            }
            let Some((b, pos)) = self.deco_nbt(id).and_then(|e| Some((self.deco_box(e)?, crate::nbtio::f64s::<3>(e.get("Pos"))?)))
            else {
                continue;
            };
            apply(&mut AttachedTarget { s: self, id, b, pos });
        }
    }

    /// Tick of the moving block (block entity phase).
    pub(crate) fn mover_tick(&mut self, p: P) {
        let Some(m) = self.bs.movers.get_mut(&p) else { return };
        m.last_ticked = self.time;
        m.progress_o = m.progress;
        if m.progress_o >= 1.0 {
            let m = *m;
            self.bs.movers.remove(&p);
            if self.view().kind(self.get(p)) == Kind::MovingPiston {
                let ns = self.update_from_neighbour_shapes(m.moved, p);
                if self.view().is_air(ns) {
                    self.set_block(p, m.moved, 340);
                    self.update_or_destroy(m.moved, ns, p, flag::ALL, 512);
                } else {
                    let ns = if self.view().get_bool(ns, PropKey::Waterlogged) {
                        self.view().set_bool(ns, PropKey::Waterlogged, false)
                    } else {
                        ns
                    };
                    self.set_block(p, ns, flag::NEIGHBORS | flag::CLIENTS | flag::MOVED);
                    let b = self.view().block(ns);
                    let orientation = self.experimental_orientation(Some(m.push_direction()), None);
                    self.neighbor_changed_oriented(p, b, orientation);
                }
            }
        } else {
            let next = m.progress + 0.5;
            let phys = m.physics();
            self.mover_push_entities(p, &phys, next);
            if let Some(m) = self.bs.movers.get_mut(&p) {
                m.progress = next.min(1.0);
            }
        }
    }

    pub(crate) fn piston_head_fitting(&self, head: u32, base: u32) -> bool {
        let v = self.view();
        let sticky = v.get(head, PropKey::Type) == Some("sticky");
        let want = if sticky { self.bs.t.id.sticky_piston } else { self.bs.t.id.piston };
        v.block(base) == want && v.get_bool(base, PropKey::Extended) && v.facing(base) == v.facing(head)
    }

    pub(crate) fn piston_head_survives(&self, head: u32, p: P) -> bool {
        let v = self.view();
        let base = self.get(rel(p, v.facing(head).opposite()));
        self.piston_head_fitting(head, base) || (v.kind(base) == Kind::MovingPiston && v.facing(base) == v.facing(head))
    }

    pub(crate) fn piston_head_removed(&mut self, head: u32, p: P) {
        let bp = rel(p, self.view().facing(head).opposite());
        if self.piston_head_fitting(head, self.get(bp)) {
            self.destroy_block(bp, true, 512);
        }
    }

    /// A head passes the update it gets on to its base (turned towards it under the redstone
    /// experiments).
    pub(crate) fn piston_head_neighbor_changed(
        &mut self,
        s: u32,
        p: P,
        from: u16,
        orientation: Option<super::orientation::Orientation>,
    ) {
        if self.piston_head_survives(s, p) {
            let back = self.view().facing(s).opposite();
            self.neighbor_changed_oriented(rel(p, back), from, orientation.map(|o| o.with_front(back)));
        }
    }

    /// Piston placed by a player.
    pub(crate) fn piston_placed_by_player(&mut self, p: P, s: u32) {
        self.piston_check(p, s);
    }
}
