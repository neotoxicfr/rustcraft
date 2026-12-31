//! Items that aim with their own ray, fluids included (`interactions.md` § 3.5), on the
//! integrated server side: empty bucket (sources, waterlogged blocks, powder snow), water and
//! lava buckets, empty bottle, lily pad and frogspawn. The game leaves the acting player out of
//! the sounds of these uses (their client plays them itself): they go to the other players near
//! by only. Boats and rafts: placed on the block or fluid the ray meets (`boat/placement.rs`).

use rc_data::{PropKey, flags};
use rc_physics::ray::{FACES, Fluids, RayHit, RayWorld, item_clip};

use crate::blocks::rules::*;
use crate::blocks::Dir;
use crate::blocks::level::Fluid;
use crate::mobs::brains::InteractSwing;
use crate::mobs::mob::Ent;
use crate::player::Stack;
use crate::server::Server;

#[cfg(test)]
mod tests;

type P = [i32; 3];

/// Server world seen by a ray: block outlines (item ray), or collision shapes
/// if the second field is true.
pub(crate) struct SimRay<'a>(pub &'a Server, pub bool);

impl RayWorld for SimRay<'_> {
    fn outline(&self, p: P) -> &[rc_data::Aabb] {
        let state = self.0.get(p);
        if let Some(lid) = rc_physics::lid::raised_at(&self.0.bs.lids, state, p) {
            return std::slice::from_ref(&lid.shape);
        }
        let info = self.0.view().info(state);
        self.0.data.shape(if self.1 { info.collision } else { info.outline })
    }

    fn interaction(&self, p: P) -> &[rc_data::Aabb] {
        rc_physics::ray::interaction_shape(&self.0.data, self.0.get(p))
    }

    fn fluid(&self, p: P) -> Option<(bool, f64)> {
        let f = self.0.fluid_at(p);
        if f.is_empty() {
            return None;
        }
        // Same fluid above: full shape, otherwise amount / 9.
        let above = self.0.fluid_at([p[0], p[1] + 1, p[2]]).kind == f.kind;
        Some((f.source, if above { 1.0 } else { f64::from(f32::from(f.amount) / 9.0) }))
    }
}

fn stack(id: &str) -> Stack {
    Stack { id: id.into(), count: 1, components: None }
}

/// Sound of a bucket filled into `filled` (water also for a bubble column or a waterlogged block).
fn bucket_fill_sound(filled: &str) -> &'static str {
    match filled {
        "minecraft:lava_bucket" => "minecraft:item.bucket.fill_lava",
        "minecraft:powder_snow_bucket" => "minecraft:item.bucket.fill_powder_snow",
        _ => "minecraft:item.bucket.fill",
    }
}

impl Server {
    /// Item ray from the player's eyes, over their block interaction range.
    pub(crate) fn item_ray(&self, mode: Fluids) -> RayHit {
        let eye = [self.pos[0], self.pos[1] + self.ent_eye_height(crate::commands::ents::E::Player), self.pos[2]];
        let range = self.player_attribute("minecraft:block_interaction_range");
        item_clip(&SimRay(self, false), eye, self.pitch, self.yaw, range, mode)
    }

    /// `use_item` of items with their own ray; true if the item is handled here.
    pub(crate) fn ray_item_use(&mut self, hand: i32) -> bool {
        if self.game_mode == 3 || self.life.vit.dead {
            return false;
        }
        let slot = self.hand_slot(hand);
        let Some(s) = self.slots[slot].clone() else { return false };
        use crate::boat::placement::boat_kind_of_item;
        if boat_kind_of_item(&s.id).is_some() {
            // The boat is the one the stack's entity data names; without it, nothing is placed.
            if let Some(kind) = self.egg_entity_type(&s).and_then(|id| boat_kind_of_item(&id)) {
                self.boat_item_use(slot, &s, kind);
            }
            return true;
        }
        match s.id.as_str() {
            "minecraft:bucket" => self.bucket_fill_use(slot, &s),
            "minecraft:water_bucket" | "minecraft:lava_bucket" => self.bucket_empty_use(slot, &s),
            "minecraft:sulfur_cube_bucket" => self.cube_bucket_use(slot, &s),
            "minecraft:glass_bottle" => self.bottle_use(slot),
            "minecraft:lily_pad" | "minecraft:frogspawn" => self.on_water_use(slot, &s.id),
            id if id.ends_with("_spawn_egg") => return self.egg_fluid_use(slot, id),
            _ => return false,
        }
        true
    }

    /// Whether the player may use `item` against the block at `p`: always, except in adventure mode,
    /// where the stack's `can_place_on` must accept that block.
    pub(crate) fn may_use_at(&mut self, item: &Stack, p: P) -> bool {
        self.game_mode != 2 || self.adventure_can_place_on(Some(item), p)
    }

    /// Sulfur cube bucket: the cube comes out on the face touched (no liquid does).
    fn cube_bucket_use(&mut self, slot: usize, held: &Stack) {
        let hit = self.item_ray(Fluids::None);
        if hit.miss || !self.may_interact(hit.pos) || !self.may_use_at(held, hit.pos) {
            return;
        }
        if self.sulfur_bucket_use(slot, hit.pos, i32::from(hit.face)) {
            self.mobs.interaction_swing = InteractSwing::Predicted;
            self.broadcast_menus();
        }
    }

    /// Empty bucket: water or lava source, waterlogged block, powder snow.
    fn bucket_fill_use(&mut self, slot: usize, held: &Stack) {
        let hit = self.item_ray(Fluids::SourceOnly);
        // A block beyond the world border is out of reach, like for the other buckets.
        if hit.miss || !self.may_interact(hit.pos) || !self.may_use_at(held, hit.pos) {
            return;
        }
        let p = hit.pos;
        let Some(taken) = self.bucket_pickup_at(p) else { return };
        self.award_stat("minecraft:used", "minecraft:bucket", 1);
        // Player category, at the player's feet.
        let feet = self.pos;
        self.play_sound_for_others(bucket_fill_sound(taken), 7, feet, 1.0, 1.0);
        self.game_event_block("minecraft:fluid_pickup", p, Some(Ent::Player), None);
        let taken = stack(taken);
        self.trig_filled_bucket(&taken);
        self.mobs.interaction_swing = InteractSwing::Predicted;
        self.filled_result(slot, taken, true);
    }

    /// Taking a liquid with the bucket from the block at `p` (water or lava source, bubble column, powder
    /// snow, waterlogged block): block emptied, filled bucket returned; `None` if nothing to take.
    pub(crate) fn bucket_pickup_at(&mut self, p: P) -> Option<&'static str> {
        let s = self.get(p);
        let name = self.data.block_of(s).map(|b| b.name.clone()).unwrap_or_default();
        let source = self.view().get_int(s, PropKey::Level) == 0;
        let wet = self.view().has(s, PropKey::Waterlogged) && self.view().get_bool(s, PropKey::Waterlogged);
        Some(match name.as_str() {
            "minecraft:water" | "minecraft:lava" if source => {
                let air = self.air();
                self.set_block(p, air, 11);
                if name == "minecraft:water" { "minecraft:water_bucket" } else { "minecraft:lava_bucket" }
            }
            "minecraft:bubble_column" => {
                let air = self.air();
                self.set_block(p, air, 11);
                "minecraft:water_bucket"
            }
            "minecraft:powder_snow" => {
                let air = self.air();
                self.set_block(p, air, 11);
                self.level_event(2001, p, s as i32);
                "minecraft:powder_snow_bucket"
            }
            _ if wet => {
                let dry = self.view().set_bool(s, PropKey::Waterlogged, false);
                self.set_update(p, dry);
                if !self.can_place_at(dry, p) {
                    self.destroy_block(p, true, 512);
                }
                "minecraft:water_bucket"
            }
            _ => return None,
        })
    }

    /// Water or lava bucket: in the targeted waterloggable block (water), otherwise in front of the face touched.
    fn bucket_empty_use(&mut self, slot: usize, held: &Stack) {
        let hit = self.item_ray(Fluids::None);
        if hit.miss || !self.may_interact(hit.pos) || !self.may_use_at(held, hit.pos) {
            return;
        }
        let water = held.id == "minecraft:water_bucket";
        let d = FACES[usize::from(hit.face.min(5))];
        let next = [hit.pos[0] + d[0], hit.pos[1] + d[1], hit.pos[2] + d[2]];
        let container = water && self.liquid_container(hit.pos);
        let place = if container { hit.pos } else { next };
        if !self.bucket_empty_at(place, water, Some(next), Some(Ent::Player)) {
            return;
        }
        if self.trig_active("minecraft:placed_block") {
            self.trig_location("minecraft:placed_block", place, Some(held));
        }
        self.award_stat("minecraft:used", &held.id, 1);
        let result = if self.game_mode == 1 { held.clone() } else { stack("minecraft:bucket") };
        self.mobs.interaction_swing = InteractSwing::Predicted;
        self.filled_result(slot, result, true);
    }

    /// Waterloggable block that accepts water: the double slab refuses, the
    /// barrier only accepts a player in creative (`by_creative`), not flowing water.
    pub(crate) fn accepts_water(&self, s: u32, by_creative: bool) -> bool {
        let v = self.view();
        if matches!(v.kind(s), crate::blocks::Kind::Slab) && v.get(s, PropKey::Type) == Some("double") {
            return false;
        }
        if self.data.block_of(s).is_some_and(|b| b.name == "minecraft:barrier") {
            return by_creative;
        }
        true
    }

    /// The block at `p` is a liquid container (waterloggable, seagrass, kelp).
    fn liquid_container(&self, p: P) -> bool {
        self.view().sim(self.get(p)) & rc_data::model::sim_bits::LIQUID_CONTAINER != 0
    }

    /// Emptying at `p`; second attempt in `retry`, ignoring
    /// sneaking. `by`: the player (sound played by their client), none for a
    /// dispenser (sound for everyone).
    pub(crate) fn bucket_empty_at(&mut self, p: P, water: bool, retry: Option<P>, by: Option<Ent>) -> bool {
        let s = self.get(p);
        let info = self.view().info(s);
        let air = self.view().is_air(s);
        let portal = matches!(self.bname(p), "minecraft:end_portal" | "minecraft:end_gateway");
        let may_replace = !portal && (info.has(flags::REPLACEABLE) || !info.has(flags::LEGACY_SOLID));
        // Liquid container (waterloggables, seagrasses, kelps): water enters without breaking anything;
        // already waterlogged or refusal (seagrasses): success with no effect, like the game.
        let container = water && self.liquid_container(p);
        let loggable = container
            && self.view().has(s, PropKey::Waterlogged)
            && self.accepts_water(s, by == Some(Ent::Player) && self.game_mode == 1);
        let inside = air || ((may_replace || loggable) && (!self.sneaking || retry.is_none()));
        if !inside {
            return retry.is_some_and(|q| self.bucket_empty_at(q, water, None, by));
        }
        if water && self.water_evaporates_at(p) {
            // Out of the world's height, the bucket stays full (since 26.4.1).
            let inside = self.in_height(p[1]);
            if inside {
                self.water_evaporates(p, by.is_some());
            }
            return inside;
        }
        if container {
            if loggable && !self.view().get_bool(s, PropKey::Waterlogged) {
                self.place_water_in(p, s); // G6-F01: campfire, dried ghast
            }
        } else {
            if may_replace && !info.has(flags::LIQUID) {
                self.destroy_block(p, true, 512);
            }
            let f = Fluid { kind: if water { 1 } else { 2 }, source: true, amount: 8, falling: false };
            let src = self.legacy_block(f);
            if !self.set_block(p, src, 11) && !self.fluid_of(s).source {
                return false;
            }
        }
        // Emptying sound: for everyone except the author (played by their client); without an author, for everyone.
        let snd = if water { "minecraft:item.bucket.empty" } else { "minecraft:item.bucket.empty_lava" };
        if by.is_some() {
            self.block_sound_for_others(p, snd, 1.0, 1.0);
        } else {
            self.block_sound(p, snd, 1.0, 1.0);
        }
        self.game_event_block("minecraft:fluid_place", p, by, None);
        true
    }

    /// Whether water evaporates at `p`: environment attribute of the biome, otherwise of the
    /// dimension type (the Nether's in the game's data, whatever the dimension is named).
    pub(crate) fn water_evaporates_at(&self, p: P) -> bool {
        crate::mobs::piglins::env_bool(self, p, "minecraft:gameplay/water_evaporates", false)
    }

    /// Water that evaporates (dimension that forbids it): extinguish sound (to the others only when
    /// a player empties it: their client plays it) and smoke for everyone.
    pub(crate) fn water_evaporates(&mut self, p: P, by_player: bool) {
        let pitch = 2.6 + (self.mobs.rng.next_float() - self.mobs.rng.next_float()) * 0.8;
        if by_player {
            self.block_sound_for_others(p, "minecraft:block.fire.extinguish", 0.5, pitch);
        } else {
            self.block_sound(p, "minecraft:block.fire.extinguish", 0.5, pitch);
        }
        let at = p.map(f64::from);
        self.particles_full("minecraft:large_smoke", 0, at, [1.0; 3], [0.0; 3], 8, 1);
    }

    /// Empty bottle within two blocks of the first breath cloud of a living dragon: the cloud
    /// shrinks by half a block and the bottle becomes dragon's breath. False if there is none.
    fn bottle_dragon_breath(&mut self, slot: usize) -> bool {
        use crate::mobs::species::Kind;
        let near = crate::projectiles::physics::inflate(&self.player_aabb(), 2.0);
        let of_dragon = |c: &crate::projectiles::cloud::Cloud| {
            self.mobs.list.iter().any(|m| m.kind == Kind::EnderDragon && !m.removed && Some(m.uuid) == c.owner)
        };
        let breath = |c: &crate::projectiles::cloud::Cloud| !c.removed && c.bbox().intersects(&near) && of_dragon(c);
        let Some(i) = self.proj.clouds.iter().position(breath) else { return false };
        let cloud = &mut self.proj.clouds[i];
        cloud.set_radius(cloud.radius - 0.5);
        let id = cloud.id;
        let feet = self.pos;
        self.play_sound("minecraft:item.bottle.fill_dragonbreath", 6, feet, 1.0, 1.0);
        self.game_event_at("minecraft:fluid_pickup", feet, Some(Ent::Player));
        let bottle = self.slots[slot].clone();
        let seen = crate::progress::pred::Who::E(crate::commands::ents::E::Other(id));
        self.trig_entity_interact(bottle.as_ref(), seen);
        self.award_stat("minecraft:used", "minecraft:glass_bottle", 1);
        self.mobs.interaction_swing = InteractSwing::Predicted;
        self.filled_result(slot, Stack { id: "minecraft:dragon_breath".into(), count: 1, components: None }, true);
        true
    }

    /// Empty bottle: dragon's breath first, otherwise a targeted water source makes a water bottle.
    fn bottle_use(&mut self, slot: usize) {
        if self.bottle_dragon_breath(slot) {
            return;
        }
        let hit = self.item_ray(Fluids::SourceOnly);
        if hit.miss || !self.may_interact(hit.pos) || self.fluid_at(hit.pos).kind != 1 {
            return;
        }
        // Neutral category, at the player's feet.
        let feet = self.pos;
        self.play_sound_for_others("minecraft:item.bottle.fill", 6, feet, 1.0, 1.0);
        self.game_event_block("minecraft:fluid_pickup", hit.pos, Some(Ent::Player), None);
        self.award_stat("minecraft:used", "minecraft:glass_bottle", 1);
        let water = Stack {
            id: "minecraft:potion".into(),
            count: 1,
            components: Some(rc_proto::nbt::Nbt::Compound(vec![(
                "minecraft:potion_contents".into(),
                rc_proto::nbt::Nbt::Compound(vec![(
                    "potion".into(),
                    rc_proto::nbt::Nbt::String("minecraft:water".into()),
                )]),
            )])),
        };
        self.mobs.interaction_swing = InteractSwing::Predicted;
        self.filled_result(slot, water, true);
    }

    /// Spawn egg aiming at a source (liquid block): what it names (a mob or another entity)
    /// placed in that block, with no vertical offset. True if the egg is handled here.
    fn egg_fluid_use(&mut self, slot: usize, item: &str) -> bool {
        let Some(egg) = self.slots[slot].clone() else { return false };
        let Some(type_name) = self.egg_entity_type(&egg) else { return false };
        let hit = self.item_ray(Fluids::SourceOnly);
        if hit.miss || !self.entity_type_may_spawn(&type_name) {
            return true;
        }
        let liquid = self
            .data
            .block_of(self.get(hit.pos))
            .is_some_and(|b| matches!(b.name.as_str(), "minecraft:water" | "minecraft:lava"));
        // Adventure: the block tested is the one behind the source, on the far side of the face touched.
        let d = FACES[usize::from(hit.face.min(5))];
        let behind = [hit.pos[0] - d[0], hit.pos[1] - d[1], hit.pos[2] - d[2]];
        if !liquid || !self.may_interact(hit.pos) || !self.may_use_at(&egg, behind) {
            return true;
        }
        let p = hit.pos;
        let pos = [f64::from(p[0]) + 0.5, f64::from(p[1]), f64::from(p[2]) + 0.5];
        if !self.spawn_from_egg(&type_name, pos, &egg, self.cmd.op > 0) {
            return true;
        }
        if self.game_mode != 1
            && let Some(s) = &mut self.slots[slot]
        {
            s.count -= 1;
            if s.count <= 0 {
                self.slots[slot] = None;
            }
        }
        self.broadcast_menus();
        self.mobs.interaction_swing = InteractSwing::Predicted;
        self.game_event_block("minecraft:entity_place", p, Some(Ent::Player), None);
        self.award_stat("minecraft:used", item, 1);
        true
    }

    /// Lily pad, frogspawn: ordinary placement above the targeted block (sources only),
    /// or above the block where the ray ends if it touches nothing. No adventure mode
    /// check on this path (neither does the game: placement allowed in adventure).
    fn on_water_use(&mut self, slot: usize, item: &str) {
        let hit = self.item_ray(Fluids::SourceOnly);
        if hit.miss {
            return;
        }
        let clicked = [hit.pos[0], hit.pos[1] + 1, hit.pos[2]];
        if self.place_item_from(slot, item, clicked, Dir::from_index(usize::from(hit.face.min(5))), hit.at, true) {
            self.award_stat("minecraft:used", item, 1);
            self.mobs.interaction_swing = InteractSwing::Predicted;
        } else if clicked[1] >= self.top_y() {
            self.build_limit_message(true);
        }
    }
}

/// Fresh flat world (the 26.3 data cache and the client jar are required).
#[cfg(test)]
mod border_and_type_tests {
    use crate::other_dimension_send_tests::{new_world, run};
    use crate::player::Stack;

    /// An empty bucket aimed at a water source beyond the world border takes nothing, like the
    /// other buckets; the same source inside the border is taken. Fails on the code before (the
    /// border was not checked for an empty bucket).
    #[test]
    fn an_empty_bucket_takes_nothing_beyond_the_border() {
        let (mut p, _dir) = new_world("bucket-border");
        // Feet on the grass at x 1.5, facing east and down onto the source at (3, -61, 0).
        (p.s.pos, p.s.yaw, p.s.pitch) = ([1.5, -60.0, 0.5], -90.0, 41.5);
        let use_bucket = |p: &mut crate::blocks::probe::Probe| {
            run(p, "setblock 3 -61 0 minecraft:water");
            let slot = 36 + p.s.held as usize;
            p.s.slots[slot] = Some(Stack { id: "minecraft:bucket".into(), count: 1, components: None });
            p.s.ray_item_use(0);
            p.s.slots[slot].as_ref().map(|s| s.id.clone())
        };
        assert_eq!(use_bucket(&mut p).as_deref(), Some("minecraft:water_bucket"), "inside the border: taken");
        run(&mut p, "worldborder set 5");
        assert_eq!(use_bucket(&mut p).as_deref(), Some("minecraft:bucket"), "beyond the border: nothing taken");
        let water = p.s.default_state("minecraft:water");
        assert_eq!(p.s.get([3, -61, 0]), water, "the source stays");
    }

    /// In a data pack dimension of the Nether's type, water poured from a bucket or a fish bucket
    /// evaporates, melting ice leaves nothing and a wet sponge dries; in the overworld the water
    /// stays. Fails on the code before (only the dimension named `minecraft:the_nether` did).
    #[test]
    fn water_evaporates_by_the_dimension_type() {
        let (mut p, _dir) = new_world("water-evaporates-type");
        let (air, at) = (p.s.default_state("minecraft:air"), [2, -60, 2]);
        let (ice, wet) = (p.s.default_state("minecraft:frosted_ice"), p.s.default_state("minecraft:wet_sponge"));
        p.s.wgs.add_dimension_for_test("test:alias", crate::dims::NETHER);
        p.s.dim.rename("test:alias");
        let poured = p.s.bucket_empty_at(at, true, None, None);
        let evaporated = p.s.get(at) == air;
        assert!(p.s.empty_water(at, None, "minecraft:item.bucket.empty_fish", true), "fish bucket poured");
        let fish = p.s.get(at);
        p.s.set_update(at, ice);
        p.s.frosted_ice_melt(at);
        let melted = p.s.get(at);
        p.s.set_update(at, wet);
        let sponge = p.s.get(at);
        p.s.set_update(at, air);
        p.s.dim.rename(crate::dims::OVERWORLD);
        assert!(poured && evaporated, "Nether type: the water evaporates");
        let dry = p.s.default_state("minecraft:sponge");
        assert_eq!((fish, melted, sponge), (air, air, dry), "Nether type: (fish bucket, melted ice, sponge)");
        assert!(p.s.bucket_empty_at(at, true, None, None), "poured in the overworld");
        assert_ne!(p.s.get(at), air, "overworld: the water stays");
    }
}
