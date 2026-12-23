//! Entities a player can aim at, as the game flags them for the aims the server works out by
//! itself (brush, boat placement): every living entity still in the world, even dead (a spectator
//! and a marker armor stand aside), the parts of the Ender dragon instead of its body, vehicles,
//! what hangs on a block, cushions, End crystals, interaction entities, falling blocks, primed TNT,
//! shulker bullets and the projectiles a hit sends back. Never an item, an orb or an arrow. A spear
//! finds the same ones (`spear_objects`), beside the mobs and players.

use rc_physics::Aabb;
use rc_proto::nbt::Nbt;

use crate::building_blockers::moving_block_box;
use crate::decoration::DKind;
use crate::mobs::end::dragon::{PART_SIZES, part_box};
use crate::mobs::species::Kind;
use crate::projectiles::PKind;
use crate::projectiles::physics::redirectable;
use crate::server::Server;

/// The game's search of the entities around a box: it only opens the 16-block sections that the box
/// reaches, 2 blocks wider across and 4 blocks deeper. An entity standing in another section is
/// missed, even when its own box comes into the area.
pub(crate) struct Search {
    area: Aabb,
    min: [i32; 3],
    max: [i32; 3],
}

impl Search {
    pub(crate) fn of(area: &Aabb) -> Search {
        let s = |v: f64| (v.floor() as i32) >> 4;
        Search {
            area: *area,
            min: [s(area.min[0] - 2.0), s(area.min[1] - 4.0), s(area.min[2] - 2.0)],
            max: [s(area.max[0] + 2.0), s(area.max[1]), s(area.max[2] + 2.0)],
        }
    }

    /// An entity standing at `pos`, of box `b`, is found.
    pub(crate) fn finds(&self, pos: [f64; 3], b: &Aabb) -> bool {
        let section = pos.map(|v| (v.floor() as i32) >> 4);
        (0..3).all(|k| self.min[k] <= section[k] && section[k] <= self.max[k]) && b.intersects(&self.area)
    }
}

impl Server {
    /// The player's gaze, from the eyes over `range` blocks.
    pub(crate) fn gaze_segment(&self, range: f64) -> ([f64; 3], [f64; 3]) {
        let from = [self.pos[0], self.player_eye_y(), self.pos[2]];
        let view = crate::mobs::cubes::view_vector(self.pitch, self.yaw);
        (from, std::array::from_fn(|k| from[k] + view[k] * range))
    }

    /// Where the entities along the gaze `from`-`to` are looked for: the player's box stretched
    /// along it, one block larger.
    pub(crate) fn gaze_search_area(&self, from: [f64; 3], to: [f64; 3]) -> Aabb {
        self.player_aabb().expand_towards(std::array::from_fn(|k| to[k] - from[k])).inflate([1.0; 3])
    }

    /// Whether an entity one can aim at, found around `area` (the player itself left out, not its
    /// vehicle), passes `hit`, given its box and by how much it is easier to aim at than its box.
    pub(crate) fn aimable_entity(&self, area: &Aabb, hit: impl Fn(&Aabb, f64) -> bool) -> bool {
        let search = Search::of(area);
        let found = |pos: [f64; 3], b: Aabb, ease: f64| search.finds(pos, &b) && hit(&b, ease);
        let part_hit = |b: Aabb| b.intersects(area) && hit(&b, 0.0);
        self.mobs.list.iter().filter(|m| !m.removed).any(|m| match m.end.dragon.as_ref() {
            Some(d) if m.kind == Kind::EnderDragon => (0..PART_SIZES.len()).any(|i| part_hit(part_box(d, i))),
            _ => found(m.pos(), m.bbox(), 0.0),
        }) || self.lan_others_here().any(|c| c.game_mode != 3 && found(c.pos, crate::mobs::guest_box(c), 0.0))
            || self.carts.list.iter().flatten().any(|c| !c.removed && found(c.pos, c.bbox(), 0.0))
            || self.bs.entities.list.iter().any(|e| !e.removed && found(e.pos, moving_block_box(e.pos), 0.0))
            || self.mobs.end.crystals.iter().any(|c| !c.removed && found(c.pos, c.bbox(), 0.0))
            || self.proj.list.iter().any(|p| {
                !p.removed && (p.kind == PKind::ShulkerBullet || redirectable(p.kind)) && found(p.pos, p.bbox(), 1.0)
            })
            || self.kept_entities_of(&search).any(|(_, e)| {
                let pos = crate::nbtio::f64s::<3>(e.get("Pos")).unwrap_or_default();
                self.aimable_kept_box(e).is_some_and(|b| found(pos, b, 0.0))
            })
    }

    /// The entities kept as compounds (decorations, displays, interaction entities) in the chunk
    /// columns `search` opens.
    pub(crate) fn kept_entities_of<'a>(&'a self, search: &Search) -> impl Iterator<Item = &'a (i32, Nbt)> + use<'a> {
        let ([x0, _, z0], [x1, _, z1]) = (search.min, search.max);
        let columns = (x0..=x1).flat_map(move |x| (z0..=z1).map(move |z| (x, z)));
        columns.filter_map(|c| self.entities.get(&c)).flatten()
    }

    /// Box of a kept entity one can aim at; `None` for the others.
    pub(crate) fn aimable_kept_box(&self, e: &Nbt) -> Option<Aabb> {
        if let Some(b) = Self::interaction_box(e) {
            return Some(b);
        }
        let marker = crate::nbtio::int(e, "Marker").is_some_and(|v| v != 0);
        if marker && crate::decoration::kind_of(e) == Some(DKind::Stand) {
            return None;
        }
        self.deco_box(e)
    }
}
