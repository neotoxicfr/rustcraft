//! Trident thrown by a drowned: created at the drowned's eyes − 0.1,
//! Loyalty and glint read from the item, aimed shot (power 1.6, inaccuracy by difficulty).
//! Flight, damage (8 + Impaling), bounce, embedding, return by Loyalty, network tracking and save:
//! common projectile engine (`projectiles/`, S8), pickup forbidden (mob thrower).

use rc_proto::nbt::Nbt;
use rc_proto_v777::entity::Meta;

use super::super::mob::Mob;
use crate::items::Items;
use crate::player::Stack;
use crate::projectiles::{PKind, Proj};
use crate::server::Server;

/// Does the trident `s` glint once thrown (by a mob or a player)? The item's glint override
/// decides when it is there, off included; without it, the item's own enchantments.
pub(crate) fn glints(items: &Items, s: &Stack) -> bool {
    match crate::items::component(s, "minecraft:enchantment_glint_override").and_then(Nbt::as_i64) {
        Some(v) => v != 0,
        None => !crate::enchanting::read_comp(items, s, "minecraft:enchantments").is_empty(),
    }
}

impl Server {
    /// New trident at `pos` made from the single item `thrown`, without an author.
    pub(crate) fn new_trident(&mut self, pos: [f64; 3], thrown: &Stack) -> Proj {
        let id = self.proj_new_id();
        let mut p = Proj::new(PKind::Trident, id, pos, thrown.clone());
        let ctx = crate::projectiles::ench::Ctx { this: Some("minecraft:trident"), ..Default::default() };
        p.loyalty =
            self.ench_value(thrown, "minecraft:trident_return_acceleration", 0.0, &ctx).clamp(0.0, 127.0) as u8;
        p.set_meta(11, Meta::Byte(p.loyalty as i8));
        p.set_meta(12, Meta::Bool(glints(&self.life.items, thrown)));
        p
    }

    /// Trident thrown (power 1.6) from `start`.
    pub(crate) fn spawn_trident(&mut self, m: &Mob, start: [f64; 3], dir: [f64; 3], uncertainty: f32, item: Stack) {
        let mut thrown = item;
        thrown.count = 1;
        let mut p = self.new_trident(start, &thrown);
        p.owner = Some(m.uuid);
        p.shoot(dir, 1.6, uncertainty);
        self.proj_spawn(p, &thrown);
    }
}
