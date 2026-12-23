//! What the block under a body does as the body steps on it or bounces off it: the steps of the
//! vehicles, the bounce heard under the player, the vehicles and the bodies that are not alive.

use crate::minecart::Cart;
use crate::mobs::mob::Ent;
use crate::mobs::recent::vibration::Src;
use crate::server::Server;

type P = [i32; 3];

/// A fall the player bounces off from: farther than the first tick of a fall, whose speed does not
/// exceed the gravity yet.
const BOUNCING_FALL: f64 = 0.08;

impl Server {
    /// Vehicle `c` on the ground on the block at `under` (position and state, 0.2 below it), each
    /// time its block effects run: a slime block holds back its sideways speed, a redstone ore
    /// lights up, a sculk sensor hears a step, a shrieker answers the player steering it.
    pub(crate) fn cart_step_on(&mut self, c: &mut Cart, under: (P, u32)) {
        let vy = c.vel[1].abs();
        if vy < 0.1 && self.phys.is_slime(under.1) {
            let k = 0.4 + vy * 0.2;
            c.vel[0] *= k;
            c.vel[2] *= k;
        }
        let pos = c.pos;
        // `Src::Item`: a body whose step a shrieker answers for the player behind it.
        let step = |s: &mut Server, player: Option<Ent>| {
            s.object_step_on(under, pos, || Src::Item { owner: player, dampens: false });
        };
        let pilot = c.passengers.first().filter(|_| crate::boat::riding::player_pilots(c)).map(|p| p.id());
        match pilot {
            None => step(self, None),
            Some(id) if id == self.player_id => step(self, Some(Ent::Player)),
            // A LAN guest: warned itself, with its own warning level.
            Some(id) => {
                let warns = self.mobs.rec.vib_blocks.contains_key(&under.0);
                if !warns || self.on_player_by_id(id, |s| step(s, Some(Ent::Player))).is_none() {
                    step(self, None);
                }
            }
        }
    }

    /// A body at `pos`, held by `support`, bounces off the block of state `effect` (0.2 under it):
    /// the shelf mushroom's sound at the block that affects its movement, for everyone (`heard`:
    /// not for a dropped item nor a primed TNT), then the `bounce` event.
    pub(crate) fn bounced_off(&mut self, pos: [f64; 3], support: Option<P>, effect: u32, heard: bool, src: Src) {
        if heard && self.data.block_of(effect).is_some_and(|b| b.name == "minecraft:shelf_mushroom") {
            let below = self.on_pos(pos, support, 0.500_001);
            self.block_sound(below, "minecraft:block.shelf_mushroom.bounce", 1.0, 1.0);
        }
        self.game_event_src("minecraft:bounce", pos, Some(src), None);
    }

    /// The player landed after falling `fall` blocks on the block of state `effect`: it bounces
    /// unless it sneaks (or the block suppresses bounces). Its own client moves it and plays
    /// nothing. The game compares the speed of its server's fall, which we do not simulate: under
    /// slow falling, whose fall distance stays at zero, the bounce remains silent.
    pub(crate) fn player_bounces(&mut self, fall: f64, support: Option<P>, effect: u32) {
        let bouncy = self.phys.bounce.get(effect as usize).is_some_and(|b| *b > 0.0);
        if fall > BOUNCING_FALL && bouncy && !self.sneaking && !self.phys.suppresses_bounce(effect) {
            self.bounced_off(self.pos, support, effect, true, Src::Living(Ent::Player));
        }
    }
}
