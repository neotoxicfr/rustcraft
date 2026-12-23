//! Shearing, by hand or by a dispenser: which mobs have something to shear and what comes off.

use super::mob::Mob;
use super::species::Kind;
use super::{golems, surface};
use crate::player::Stack;
use crate::server::Server;

impl Server {
    /// Something to shear on the mob: wool or mushrooms on an adult, a snow golem's pumpkin, a
    /// bogged's mushrooms, what a copper golem's antenna holds, a sulfur cube's item.
    fn ready_for_shearing(&self, m: &Mob) -> bool {
        match m.kind {
            Kind::Sheep => !m.sheared && !m.is_baby(),
            Kind::Mooshroom => !m.is_baby(),
            Kind::SnowGolem => m.golem.pumpkin,
            Kind::Bogged => !m.sheared,
            Kind::CopperGolem => m.equipment[super::mounts::SADDLE]
                .as_ref()
                .is_some_and(|held| self.item_tag(&held.id, "minecraft:shearable_from_copper_golem")),
            Kind::SulfurCube => m.has_body_item(),
            _ => false,
        }
    }

    /// The mob sheared with `shears`, as they are before their wear; its sound in `category` (7:
    /// a player's hand, 4: a dispenser). False, and nothing done, when it has nothing to shear.
    /// The wear and the game event are the caller's.
    pub(crate) fn mob_shear(&mut self, m: &mut Mob, category: i32, shears: Option<&Stack>) -> bool {
        if !self.ready_for_shearing(m) {
            return false;
        }
        match m.kind {
            Kind::Sheep => self.sheep_shear(m, category, shears),
            Kind::Mooshroom => surface::mooshroom::shear(self, m, category, shears),
            Kind::SnowGolem => golems::snow::shear(self, m, category, shears),
            Kind::CopperGolem => golems::copper::shear(self, m, category),
            // Its item comes out with the cube's own voice, whoever shears it.
            Kind::SulfurCube => self.sulfur_shear(m),
            _ => self.bogged_shear(m, category, shears),
        }
        true
    }

    /// Mushrooms dropped at the height of the box.
    fn bogged_shear(&mut self, m: &mut Mob, category: i32, shears: Option<&Stack>) {
        self.entity_sound(m.id, "minecraft:entity.bogged.shear", category, 1.0, 1.0);
        let ctx = crate::loot::Ctx { tool: Some(shears), ..Default::default() };
        for mushroom in surface::loot(self, "minecraft:shearing/bogged", &ctx) {
            self.drop_at_height(m, mushroom, f64::from(m.height()));
        }
        m.sheared = true;
    }
}
