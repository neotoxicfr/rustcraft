//! Leads of boats and rafts: a boat is held and holds like a mob, always at four points when its
//! holder allows it, but it follows nobody and has no home; a minecart takes no lead.

use super::super::brains::InteractSwing;
use super::super::mob::Ent;
use super::{Anchor, BREAK, Hold, Holder, LEAD, NEUTRAL, TIED, UNTIED, dist, lead_item, spring, tie};
use crate::minecart::Cart;
use crate::server::Server;

/// Snap distance (centre to centre), and distance beyond which the spring pulls.
const SNAP: f64 = 12.0;
const ELASTIC: f64 = 6.0;

impl Server {
    /// Boat `c` can switch to holder `h` (not itself, within snap range).
    fn boat_can_attach(&self, c: &Cart, h: Holder, hi: &Hold) -> bool {
        h != Holder::Boat(c.id) && dist(self.hold_boat(c).center, hi.center) <= SNAP
    }

    /// Sets (or changes) the holder; the old knot, if it no longer holds any, disappears.
    fn boat_leash_set(&mut self, c: &mut Cart, h: Holder, anchor: Anchor) {
        if let Some(o) = tie(&mut c.leash, h, anchor)
            && o != h
        {
            self.leashee_removed(o);
        }
        self.boat_send_link(c);
    }

    /// `set_entity_link` to the players who track the boat.
    fn boat_send_link(&self, c: &Cart) {
        if c.track.observers.any() {
            self.send_link_of(c.id, c.leash.as_deref());
        }
    }

    /// Removes the lead of boat `c` (`drop_lead`: its item falls), if somebody holds it.
    pub(crate) fn boat_leash_drop(&mut self, c: &mut Cart, drop_lead: bool) {
        let Some(h) = c.leash.as_deref().and_then(|l| l.holder) else { return };
        c.leash = None;
        if drop_lead {
            self.cart_spawn_at_location(c, lead_item());
        }
        self.boat_send_link(c);
        self.leashee_removed(h);
    }

    /// Boat `c`, taken out of the world it leaves, goes to another one: like
    /// [`Server::leash_leave_world`].
    pub(crate) fn boat_leash_leave_world(&mut self, c: &mut Cart) {
        let age = c.tick_count;
        let left = c.leash.as_deref_mut().and_then(|l| l.leave_world(age));
        if let Some(h) = left {
            self.leashee_removed(h);
        }
    }

    /// Switches boat `id` to holder `h` if it can.
    pub(super) fn boat_leash_transfer(&mut self, id: i32, h: Holder, hi: &Hold, anchor: Anchor) -> bool {
        let Some((i, mut c)) = self.cart_take(id) else { return false };
        let ok = self.boat_can_attach(&c, h, hi);
        if ok {
            self.boat_leash_set(&mut c, h, anchor);
        }
        self.cart_put(i, c);
        ok
    }

    /// Lead tick of a boat, at the end of its base tick: the waiting lead looks for its holder;
    /// then the lead snaps, pulls (a boat its player pilots is held still by the server afterwards)
    /// and turns the boat.
    pub(crate) fn boat_leash_tick(&mut self, c: &mut Cart) {
        let Some(l) = c.leash.as_deref() else { return };
        if l.holder.is_none() {
            let (anchor, since) = (l.anchor, l.waiting_since);
            if let Some(h) = self.leash_find_holder(anchor) {
                self.boat_leash_set(c, h, anchor);
            } else if c.tick_count - since > 100 {
                self.cart_spawn_at_location(c, lead_item());
                c.leash = None;
            }
        }
        let Some(l) = c.leash.as_deref() else { return };
        let (Some(h), mut angular) = (l.holder, l.angular) else { return };
        let Some(hi) = self.hold_of(l).filter(|i| i.ok) else {
            let drops = self.rule("minecraft:entity_drops", true);
            self.boat_leash_drop(c, drops);
            return;
        };
        // A holder away in another world keeps the boat, without pull, snap or turn.
        if !hi.here {
            return;
        }
        self.happy_ghast_shows_attachments(h);
        let held = self.hold_boat(c);
        let d = dist(hi.center, held.center);
        if d > SNAP {
            self.world_sound(BREAK, NEUTRAL, hi.pos, 1.0, 1.0);
            self.boat_leash_drop(c, true);
        } else if d > ELASTIC - f64::from(hi.w) - f64::from(held.w)
            && let Some(pull) = spring(&held, held.known, &hi, hi.quad, ELASTIC, &mut angular)
        {
            c.vel = std::array::from_fn(|a| c.vel[a] + pull[a]);
            if c.vel[1] > -0.5 && c.fall_distance > 1.0 {
                c.fall_distance = 1.0;
            }
        }
        c.yaw = (f64::from(c.yaw) - angular) as f32;
        let friction = if c.on_ground {
            self.friction_at(self.cart_on_pos(c, 0.500_001)) * 0.91
        } else if c.in_water || c.in_lava {
            0.8
        } else {
            0.91
        };
        if let Some(l) = c.leash.as_deref_mut() {
            l.angular = angular * f64::from(friction);
        }
    }

    /// "Lead" part of a player's click on boat `c` with the item of `slot`, before boarding it or
    /// opening its chest: while sneaking, the animals and boats the player holds switch to it;
    /// shears cut all its leads; detached if the player holds it; a lead in hand attaches it.
    /// True if the click is consumed.
    pub(crate) fn boat_leash_interact(&mut self, c: &mut Cart, slot: usize) -> bool {
        if self.sneaking && !c.removed {
            let hi = self.hold_boat(c);
            let (h, anchor) = (Holder::Boat(c.id), Anchor::Uuid(c.uuid));
            let mut any = false;
            for id in self.leashed_in_area(hi.center, Holder::Player) {
                any |= self.leash_transfer(id, h, &hi, anchor);
            }
            if any {
                self.game_event_block("minecraft:entity_action", c.block_pos(), Some(Ent::Player), None);
                self.boat_leash_sound(c, TIED);
                self.mobs.interaction_swing = InteractSwing::ServerOnly;
                return true;
            }
        }
        let held = self.slots[slot].as_ref().map(|s| s.id.clone()).unwrap_or_default();
        if held == "minecraft:shears" && self.boat_shear_off_all(c, true) {
            self.hurt_item(slot, 1);
            self.mobs.interaction_swing = InteractSwing::Predicted;
            return true;
        }
        if c.removed {
            return false;
        }
        if self.held_by(c.leash.as_deref(), Holder::Player) {
            self.boat_leash_drop(c, self.game_mode != 1);
            self.game_event_at("minecraft:entity_interact", c.pos, Some(Ent::Player));
            self.boat_leash_sound(c, UNTIED);
            self.mobs.interaction_swing = InteractSwing::Predicted;
            return true;
        }
        // A boat another player holds is not taken from that player.
        let of_a_player = c.leash.as_deref().is_some_and(|l| l.holder == Some(Holder::Player));
        if held == LEAD && !of_a_player && self.boat_can_attach(c, Holder::Player, &self.hold_player()) {
            self.boat_leash_drop(c, true);
            let u = self.uuid;
            self.boat_leash_set(c, Holder::Player, Anchor::Uuid(u));
            self.boat_leash_sound(c, TIED);
            self.consume_held(slot);
            self.send_slot(slot);
            self.mobs.interaction_swing = InteractSwing::ServerOnly;
            return true;
        }
        false
    }

    /// Shears on boat `c` (a player's or a dispenser's): its own lead then all those it holds fall;
    /// true if at least one fell.
    pub(crate) fn boat_shear_off_all(&mut self, c: &mut Cart, by_player: bool) -> bool {
        let ids = self.leashed_in_area(self.hold_boat(c).center, Holder::Boat(c.id));
        let own_cut = c.leash.as_deref().is_some_and(|l| l.holder.is_some());
        self.boat_leash_drop(c, true);
        let category = if by_player { 7 } else { NEUTRAL };
        self.shear_off_held(ids, own_cut, c.pos, category, by_player)
    }

    fn boat_leash_sound(&mut self, c: &Cart, name: &str) {
        if !c.silent {
            self.world_sound(name, NEUTRAL, c.pos, 1.0, 1.0);
        }
    }
}
