//! Shape updates by family (§ 1.8, § 2.13): connections (fences, walls, panes, stairs,
//! double chests), linked halves (doors, beds, double plants), blocks that no longer
//! hold (torches, levers, plants, carpets, snow…), scheduled ticks (fluids, sand,
//! leaves, sugar cane, cactus, observers).

use rc_data::PropKey;

use super::{Dir, Kind, P, above, below, rel};
use super::rules::*;
use crate::server::Server;

impl Server {
    pub(crate) fn shape_of(&mut self, s: u32, kind: Kind, p: P, dir: Dir, np: P, ns: u32) -> u32 {
        let v = self.view();
        match kind {
            Kind::Observer => self.observer_update_shape(s, p, dir),
            Kind::PistonHead => {
                if dir.opposite() == v.facing(s) && !self.piston_head_survives(s, p) {
                    self.air()
                } else {
                    s
                }
            }
            Kind::Water | Kind::Lava => self.liquid_update_shape(s, p, dir, ns),
            Kind::BubbleColumn => self.bubble_column_update_shape(s, p, dir, ns),
            Kind::Falling { .. } | Kind::Anvil => {
                let b = v.block(s);
                self.schedule_tick(p, b, 2);
                s
            }
            Kind::DragonEgg => {
                let b = v.block(s);
                self.schedule_tick(p, b, 5);
                s
            }
            Kind::ConcretePowder => {
                if self.touches_liquid(p) {
                    let c = self.bs.t.pair[v.block(s) as usize];
                    self.view().default_state(c)
                } else {
                    let b = v.block(s);
                    self.schedule_tick(p, b, 2);
                    s
                }
            }
            Kind::Leaves => {
                let d = self.leaf_distance_of(ns) + 1;
                if v.get_int(s, PropKey::Distance) != d {
                    let b = v.block(s);
                    self.schedule_tick(p, b, 1);
                }
                s
            }
            Kind::SugarCane | Kind::Cactus => {
                if !self.can_survive(s, p) {
                    let b = v.block(s);
                    self.schedule_tick(p, b, 1);
                }
                s
            }
            Kind::Farmland => {
                if dir == Dir::Up && !self.can_survive(s, p) {
                    let b = v.block(s);
                    self.schedule_tick(p, b, 1);
                }
                s
            }
            Kind::GrowingHead { up } => self.growing_update_shape(s, p, dir, ns, true, up),
            Kind::GrowingBody { up } => self.growing_update_shape(s, p, dir, ns, false, up),
            Kind::Support(sup) => self.support_update_shape(sup, s, p, dir),
            Kind::Bamboo { sapling } => self.bamboo_update_shape(s, p, dir, ns, sapling),
            Kind::Scaffolding => {
                let b = v.block(s);
                self.schedule_tick(p, b, 1);
                s
            }
            Kind::BigDripleaf | Kind::BigDripleafStem => self.dripleaf_update_shape(s, kind, p, dir, ns),
            Kind::ChorusFlower | Kind::ChorusPlant => self.chorus_update_shape(s, kind, p, dir, ns),
            Kind::HangingMoss => self.hanging_moss_update_shape(s, p),
            Kind::Speleothem { .. } => self.speleothem_update_shape(s, p, dir), // G6-F09a
            Kind::PotentSulfur => self.potent_sulfur_update_shape(s, p),     // G6-F09a
            // Beehive: a neighbouring fire makes the bees come out.
            Kind::Beehive => {
                if v.kind(self.get(np)) == Kind::Fire {
                    self.hive_fire_near(p);
                }
                s
            }
            // Covered dirt path: turns back into dirt on the next tick (like
            // farmland).
            _ if dir == Dir::Up && v.block(s) == self.bs.t.block_id("minecraft:dirt_path") => {
                if !self.can_survive(s, p) {
                    let b = v.block(s);
                    self.schedule_tick(p, b, 1);
                }
                s
            }
            _ => self.still_shape(s, kind, p, dir, np, ns),
        }
    }

    pub(crate) fn chest_other_half(&self, s: u32, p: P) -> Option<P> {
        let v = self.view();
        if v.kind(s) != Kind::Chest || v.get(s, PropKey::Type).is_none_or(|t| t == "single") {
            return None;
        }
        Some(rel(p, self.chest_connected_dir(s)))
    }

    /// The half that makes a double chest with the one at `p` (state `s`): the neighbour it points
    /// to, when that is the same block of the opposite type, facing the same way, with its block
    /// entity. Otherwise the chest counts as a single one.
    pub(crate) fn chest_partner(&self, s: u32, p: P) -> Option<P> {
        let other = self.chest_other_half(s, p)?;
        let (v, o) = (self.view(), self.get(other));
        let paired = v.block(o) == v.block(s)
            && v.get(o, PropKey::Type).is_some_and(|t| t != "single" && Some(t) != v.get(s, PropKey::Type))
            && v.facing(o) == v.facing(s)
            && self.be_get(other).is_some();
        paired.then_some(other)
    }

    /// Raw light (max of sky, block) at `p`, without sky darkening.
    pub(crate) fn raw_brightness(&self, p: P) -> i32 {
        let (sky, block) = self.light(p);
        i32::from(sky.max(block))
    }

    /// Sky light (`sky`) or block light stored at `p` (the reading of [`Server::light`]).
    pub(crate) fn light_at(&self, p: P, sky: bool) -> i32 {
        let (sky_level, block_level) = self.light(p);
        i32::from(if sky { sky_level } else { block_level })
    }
}

/// Survival, attachment and connection rules, shared by the server and the client's
/// placement prediction (one source, read through [`BlockReader`]).
pub(crate) trait ShapeRules: BlockReader {
    /// The jukebox at `p` is under a container that feeds it its discs: tag `jukebox_containers`,
    /// not half of a double chest.
    fn jukebox_in_playlist(&self, p: P) -> bool {
        let v = self.view();
        let top = self.get(above(p));
        self.tag_id(crate::tag_bits::TagId::JukeboxContainers, v.block(top))
            && v.data.block_of(top).is_some_and(|b| super::entities::container_slots(&b.name).is_some())
            && matches!(v.get(top, PropKey::Type), None | Some("single"))
    }

    /// Jukebox state `s` at `p` with the `playlist_mode` its container above gives it.
    fn jukebox_with_playlist(&self, s: u32, p: P) -> u32 {
        self.view().set_bool(s, PropKey::PlaylistMode, self.jukebox_in_playlist(p))
    }

    /// "Snowable" block (grass, podzol, mycelium).
    fn snowy_block(&self, s: u32) -> bool {
        matches!(self.state_name(s), "minecraft:grass_block" | "minecraft:podzol" | "minecraft:mycelium")
    }

    /// Grass, podzol, mycelium `s` whose neighbour above became `ns`: snowy according to it (tag
    /// `snow`); `None` for any other block or side.
    fn snowy_shape(&self, s: u32, dir: Dir, ns: u32) -> Option<u32> {
        let v = self.view();
        let snowy = || self.tag("minecraft:snow", v.block(ns));
        (dir == Dir::Up && self.snowy_block(s)).then(|| v.set_bool(s, PropKey::Snowy, snowy()))
    }

    /// Shape update of a block that only changes its state (no tick, no draw): new state, air when
    /// it no longer holds. Read by the server and by the client's prediction.
    fn still_shape(&self, s: u32, kind: Kind, p: P, dir: Dir, np: P, ns: u32) -> u32 {
        let v = self.view();
        match kind {
            Kind::Wire => self.wire_update_shape(s, p, dir, ns),
            Kind::Repeater => {
                if dir == Dir::Down && !(v.rigid_up(ns) && self.lid_bears(np, Dir::Up)) {
                    self.air_state()
                } else if dir.axis() != v.facing(s).axis() {
                    let locked = self.repeater_locked(p, s);
                    self.view().set_bool(s, PropKey::Locked, locked)
                } else {
                    s
                }
            }
            Kind::Comparator => {
                if dir == Dir::Down && !(v.rigid_up(ns) && self.lid_bears(np, Dir::Up)) {
                    self.air_state()
                } else {
                    s
                }
            }
            Kind::RedstoneTorch | Kind::Torch => {
                if dir == Dir::Down
                    && !(v.center_up(self.support_state(below(p))) && self.lid_bears(below(p), Dir::Up))
                {
                    self.air_state()
                } else {
                    s
                }
            }
            Kind::RedstoneWallTorch | Kind::WallTorch => {
                let f = v.facing(s);
                if dir.opposite() == f && !self.wall_attach(p, f) { self.air_state() } else { s }
            }
            // The grindstone is not here: it holds without support.
            Kind::Lever | Kind::Button { .. } => {
                let c = super::redstone::connected_dir(&v, s);
                if c.opposite() == dir && !self.face_attach(p, c.opposite()) { self.air_state() } else { s }
            }
            Kind::Plate { .. } | Kind::WeightedPlate { .. } => {
                let b = self.support_state(below(p));
                let holds = (v.rigid_up(b) || v.center_up(b)) && self.lid_bears(below(p), Dir::Up);
                if dir == Dir::Down && !holds { self.air_state() } else { s }
            }
            Kind::Fence => {
                if dir.horizontal() {
                    let c = self.fence_connects(s, ns, v.sturdy(ns, dir.opposite()), dir.opposite());
                    self.view().set_bool(s, dir.key(), c)
                } else {
                    s
                }
            }
            Kind::Pane => {
                if dir.horizontal() {
                    let c = self.pane_attaches(ns, v.sturdy(ns, dir.opposite()));
                    self.view().set_bool(s, dir.key(), c)
                } else {
                    s
                }
            }
            Kind::Wall => match dir {
                Dir::Down => s,
                Dir::Up => {
                    let c = [Dir::North, Dir::East, Dir::South, Dir::West].map(|d| v.get(s, d.key()) != Some("none"));
                    self.wall_shape(s, np, ns, c)
                }
                _ => {
                    let mut c =
                        [Dir::North, Dir::East, Dir::South, Dir::West].map(|d| v.get(s, d.key()) != Some("none"));
                    let i = [Dir::North, Dir::East, Dir::South, Dir::West].iter().position(|&d| d == dir).unwrap_or(0);
                    c[i] = self.wall_connects(ns, v.sturdy(ns, dir.opposite()), dir.opposite());
                    let a = above(p);
                    let as_ = self.get(a);
                    self.wall_shape(s, a, as_, c)
                }
            },
            Kind::Stairs => {
                if dir.horizontal() {
                    let sh = self.stairs_shape(s, p);
                    self.view().set(s, PropKey::Shape, sh)
                } else {
                    s
                }
            }
            Kind::FenceGate => {
                if v.facing(s).clockwise().axis() != dir.axis() {
                    s
                } else {
                    let o = self.get(rel(p, dir.opposite()));
                    let in_wall = self.is_wall(ns) || self.is_wall(o);
                    self.view().set_bool(s, PropKey::InWall, in_wall)
                }
            }
            Kind::Door { .. } => {
                let half = v.get(s, PropKey::Half).unwrap_or("lower");
                let lower = half == "lower";
                if dir.axis() != 1 || lower != (dir == Dir::Up) {
                    if lower
                        && dir == Dir::Down
                        && !(v.sturdy(self.support_state(below(p)), Dir::Up) && self.lid_bears(below(p), Dir::Up))
                    {
                        self.air_state()
                    } else {
                        s
                    }
                } else if matches!(v.kind(ns), Kind::Door { .. }) && v.get(ns, PropKey::Half) != Some(half) {
                    self.view().set(ns, PropKey::Half, half)
                } else {
                    self.air_state()
                }
            }
            Kind::Bed => {
                let part = v.get(s, PropKey::Part).unwrap_or("foot");
                let f = v.facing(s);
                let nd = if part == "foot" { f } else { f.opposite() };
                if dir == nd {
                    if v.block(ns) == v.block(s) && v.get(ns, PropKey::Part) != Some(part) {
                        let occ = v.get_bool(ns, PropKey::Occupied);
                        self.view().set_bool(s, PropKey::Occupied, occ)
                    } else {
                        self.air_state()
                    }
                } else {
                    s
                }
            }
            Kind::DoublePlant => self.double_plant_shape(s, p, dir, ns),
            // Pitcher crop: double plant rule once tall (age 3+),
            // otherwise a simple survival test.
            Kind::PitcherCrop => {
                if v.get_int(s, PropKey::Age) >= 3 {
                    self.double_plant_shape(s, p, dir, ns)
                } else if self.can_survive(s, p) {
                    s
                } else {
                    self.air_state()
                }
            }
            Kind::Bush
            | Kind::DeadBush
            | Kind::Sapling
            | Kind::Crop { .. }
            | Kind::Stem
            | Kind::NetherWart
            | Kind::SweetBerryBush
            | Kind::Mushroom
            | Kind::Carpet
            | Kind::Snow => {
                if self.can_survive(s, p) {
                    s
                } else {
                    self.air_state()
                }
            }
            Kind::AttachedStem => {
                let fruit_ok = {
                    let n = v.data.block_of(ns).map_or("", |b| b.name.as_str());
                    let mine = v.data.block_of(s).map_or("", |b| b.name.as_str());
                    (mine.contains("pumpkin") && n == "minecraft:pumpkin")
                        || (mine.contains("melon") && n == "minecraft:melon")
                };
                if !fruit_ok && dir == v.facing(s) {
                    let stem = self.table().pair[v.block(s) as usize];
                    self.view().set_int(self.view().default_state(stem), PropKey::Age, 7)
                } else if self.can_survive(s, p) {
                    s
                } else {
                    self.air_state()
                }
            }
            Kind::Cocoa => {
                if dir == v.facing(s) && !self.tag_id(crate::tag_bits::TagId::SupportsCocoa, v.block(ns)) {
                    self.air_state()
                } else {
                    s
                }
            }
            Kind::Ladder => {
                let f = v.facing(s);
                if dir.opposite() == f && !self.wall_attach(p, f) { self.air_state() } else { s }
            }
            Kind::Lantern => {
                let hanging = v.get_bool(s, PropKey::Hanging);
                let c = if hanging { Dir::Down } else { Dir::Up };
                if c.opposite() == dir {
                    let support = self.get(rel(p, dir));
                    let ok = if hanging { v.center_down(support) } else { v.center_up(support) };
                    if !(ok && self.lid_bears(rel(p, dir), c)) {
                        return self.air_state();
                    }
                }
                s
            }
            Kind::StandingSign => {
                if dir == Dir::Down
                    && !self.view().info(self.support_state(below(p))).has(rc_data::flags::LEGACY_SOLID)
                {
                    self.air_state()
                } else {
                    s
                }
            }
            Kind::WallSign => {
                let f = v.facing(s);
                if dir.opposite() == f
                    && !self.view().info(self.support_state(rel(p, f.opposite()))).has(rc_data::flags::LEGACY_SOLID)
                {
                    self.air_state()
                } else {
                    s
                }
            }
            Kind::Fire => {
                if self.can_survive(s, p) {
                    let age = v.get_int(s, PropKey::Age);
                    let f = self.fire_state_at(p);
                    if self.view().block(f) == self.table().id.fire { self.view().set_int(f, PropKey::Age, age) } else { f }
                } else {
                    self.air_state()
                }
            }
            Kind::SoulFire => {
                if self.tag_id(crate::tag_bits::TagId::SoulFireBaseBlocks, v.block(self.support_state(below(p)))) {
                    v.default_state(v.block(s))
                } else {
                    self.air_state()
                }
            }
            Kind::Chest => self.chest_shape(s, dir, ns),
            Kind::Rail | Kind::PoweredRail | Kind::DetectorRail => s,
            Kind::TripwireHook => {
                if dir.opposite() == v.facing(s) && !self.hook_survives(s, p) {
                    self.air_state()
                } else {
                    s
                }
            }
            Kind::Tripwire => {
                if dir.horizontal() {
                    let c = self.tripwire_connects(ns, dir);
                    self.view().set_bool(s, dir.key(), c)
                } else {
                    s
                }
            }
            Kind::NoteBlock if dir.axis() == 1 => self.note_with_instrument(s, p),
            Kind::Jukebox => self.jukebox_with_playlist(s, p),
            Kind::Vine => self.vine_update_shape(s, p, dir),
            Kind::Multiface => self.multiface_update_shape(s, p, dir),
            Kind::Bell => self.bell_update_shape(s, p, dir, np, ns),
            // Huge mushroom: the face against the same block goes out (never relit).
            Kind::HugeMushroom if v.block(ns) == v.block(s) => v.set_bool(s, dir.key(), false),
            Kind::PaleMossCarpet => self.moss_carpet_update_shape(s, p),
            // Campfire: signal (high smoke) depending on the hay bale below.
            Kind::Campfire if dir == Dir::Down => {
                let hay = v.block(ns) == self.table().block_id("minecraft:hay_block");
                v.set_bool(s, PropKey::SignalFire, hay)
            }
            _ => s,
        }
    }

    /// Linked halves of a double plant: the half that loses its sister → air; both test their
    /// survival when anything changes around them, as any plant does.
    fn double_plant_shape(&self, s: u32, p: P, dir: Dir, ns: u32) -> u32 {
        let v = self.view();
        let half = v.get(s, PropKey::Half).unwrap_or("lower");
        let lower = half == "lower";
        if dir.axis() != 1
            || lower != (dir == Dir::Up)
            || (v.block(ns) == v.block(s) && v.get(ns, PropKey::Half) != Some(half))
        {
            if self.can_survive(s, p) { s } else { self.air_state() }
        } else {
            self.air_state()
        }
    }

    fn chest_connected_dir(&self, s: u32) -> Dir {
        let v = self.view();
        let f = v.facing(s);
        if v.get(s, PropKey::Type) == Some("left") { f.clockwise() } else { f.counter_clockwise() }
    }

    fn chest_shape(&self, s: u32, dir: Dir, ns: u32) -> u32 {
        let v = self.view();
        let connects = self.chest_connects(s, ns);
        let mut out = s;
        if connects && dir.horizontal() {
            let nt = v.get(ns, PropKey::Type).unwrap_or("single");
            if v.get(s, PropKey::Type) == Some("single")
                && nt != "single"
                && v.facing(s) == v.facing(ns)
                && self.chest_connected_dir(ns) == dir.opposite()
            {
                out = v.set(s, PropKey::Type, if nt == "left" { "right" } else { "left" });
            }
        } else if !connects && v.get(s, PropKey::Type) != Some("single") && self.chest_connected_dir(s) == dir {
            return v.set(s, PropKey::Type, "single");
        }
        // Copper: the half takes the block of its joined neighbour (oxidation, wax), properties
        // kept; a half that ages therefore drags the other along instead of detaching.
        if connects
            && v.block(ns) != v.block(out)
            && self.copper_chest(v.block(out))
            && v.get(out, PropKey::Type) != Some("single")
            && self.chest_connected_dir(out) == dir
        {
            return self.with_props_of(v.default_state(v.block(ns)), out);
        }
        out
    }

    /// Default state `target` that takes the values of the common properties of `from`.
    fn with_props_of(&self, target: u32, from: u32) -> u32 {
        let v = self.view();
        let mut out = target;
        for (name, values, i) in v.props_sorted(from) {
            out = v.set_named(out, name, &values[i]);
        }
        out
    }

    /// Does the block hold in place?
    fn can_survive(&self, s: u32, p: P) -> bool {
        let v = self.view();
        let bp = below(p);
        let b = self.support_state(bp);
        let bb = v.block(b);
        let veg = |tag: &str| self.tag(tag, bb);
        match v.kind(s) {
            // Mangrove propagule: hanging, holds to the block above (dedicated tag);
            // placed, to the block below (other tag).
            Kind::Sapling if v.block(s) == self.table().id.mangrove_propagule => {
                if v.get_bool(s, PropKey::Hanging) {
                    self.tag("minecraft:supports_hanging_mangrove_propagule", v.block(self.get(above(p))))
                } else {
                    veg("minecraft:supports_mangrove_propagule")
                }
            }
            Kind::Bush | Kind::Sapling => veg("minecraft:supports_vegetation"),
            Kind::DeadBush => veg("minecraft:supports_dry_vegetation"),
            Kind::Crop { .. } => self.raw_brightness(p) >= 8 && veg("minecraft:supports_crops"),
            // Each stem (growing or attached) reads its fruit's own support tag; the vanilla data
            // fills both from `supports_stem_crops`, a data pack may not.
            Kind::Stem | Kind::AttachedStem => {
                if self.state_name(s).contains("melon") {
                    veg("minecraft:supports_melon_stem")
                } else {
                    veg("minecraft:supports_pumpkin_stem")
                }
            }
            Kind::NetherWart => veg("minecraft:supports_nether_wart"),
            Kind::SweetBerryBush => veg("minecraft:supports_vegetation"),
            Kind::Mushroom => v.center_up(self.support_state(bp)) && self.lid_bears(bp, Dir::Up),
            Kind::DoublePlant => {
                if v.get(s, PropKey::Half) == Some("upper") {
                    bb == v.block(s) && v.get(b, PropKey::Half) == Some("lower")
                } else if v.block(s) == self.table().id.tall_seagrass {
                    let f = self.fluid_at(p);
                    v.sturdy(b, Dir::Up)
                        && self.lid_bears(bp, Dir::Up)
                        && !veg("minecraft:cannot_support_seagrass")
                        && f.kind == 1
                        && f.source
                } else if v.has(s, PropKey::Facing) {
                    // Small dripleaf: block of its tag, or vegetation ground under a
                    // source water.
                    veg("minecraft:supports_small_dripleaf") || {
                        let f = self.fluid_at(p);
                        f.kind == 1 && f.source && veg("minecraft:supports_vegetation")
                    }
                } else {
                    veg("minecraft:supports_vegetation")
                }
            }
            Kind::PitcherCrop => {
                if v.get(s, PropKey::Half) == Some("upper") {
                    bb == v.block(s) && v.get(b, PropKey::Half) == Some("lower")
                } else {
                    self.raw_brightness(p) >= 8 && veg("minecraft:supports_crops")
                }
            }
            Kind::Carpet => !v.is_air(b),
            Kind::Snow => {
                if veg("minecraft:cannot_support_snow_layer") {
                    false
                } else if veg("minecraft:support_override_snow_layer") {
                    true
                } else {
                    let full_top = self.face_full_up(b) && self.lid_keeps_face(bp, Dir::Up);
                    full_top || (bb == self.table().id.snow && v.get_int(b, PropKey::Layers) == 8)
                }
            }
            Kind::SugarCane => {
                if bb == self.table().id.sugar_cane {
                    return true;
                }
                if veg("minecraft:supports_sugar_cane") {
                    for d in Dir::HORIZONTAL {
                        let q = rel(bp, d);
                        let qs = self.get(q);
                        let f = self.fluid_of(qs);
                        if f.kind == 1 || self.tag_id(crate::tag_bits::TagId::SupportsSugarCaneAdjacently, v.block(qs)) {
                            return true;
                        }
                    }
                }
                false
            }
            Kind::Cactus => {
                for d in Dir::HORIZONTAL {
                    let q = rel(p, d);
                    let qs = self.get(q);
                    if v.legacy_solid(qs) || self.fluid_of(qs).kind == 2 {
                        return false;
                    }
                }
                (bb == self.table().id.cactus || veg("minecraft:supports_cactus"))
                    && !v.info(self.get(above(p))).has(rc_data::flags::LIQUID)
            }
            Kind::Farmland => !v.legacy_solid(self.get(above(p))) || self.maintains_farmland(p),
            Kind::Fire => v.sturdy(b, Dir::Up) && self.lid_bears(bp, Dir::Up) || self.fire_valid_location(p),
            Kind::TripwireHook => self.hook_survives(s, p),
            Kind::Vine => self.vine_survives(s, p),
            Kind::Multiface => self.multiface_survives(s, p),
            Kind::GrowingHead { up } | Kind::GrowingBody { up } => self.growing_survives(s, p, up),
            Kind::Support(sup) => self.support_survives(sup, s, p),
            Kind::Bamboo { .. } => self.bamboo_survives(p),
            Kind::Scaffolding => self.scaffold_distance(p) < 7,
            Kind::BigDripleaf | Kind::BigDripleafStem | Kind::ChorusFlower | Kind::ChorusPlant => {
                self.plant_rule_survives(s, p)
            }
            Kind::Bell => self.bell_survives(s, p),
            Kind::HangingMoss => self.hanging_moss_survives(s, p),
            Kind::PaleMossCarpet => self.moss_carpet_survives(s, p),
            Kind::Speleothem { .. } => self.speleothem_survives(s, p), // G6-F09a
            // Dirt path: nothing solid above, except a fence gate.
            _ if v.block(s) == self.table().block_id("minecraft:dirt_path") => {
                let up = self.get(above(p));
                !v.legacy_solid(up) || v.kind(up) == Kind::FenceGate
            }
            _ => true,
        }
    }

    fn face_full_up(&self, s: u32) -> bool {
        let info = self.view().info(s);
        let m = self.table().face_masks.get(info.collision as usize).map_or([0; 4], |m| m[Dir::Up as usize]);
        m.iter().all(|&w| w == u64::MAX)
    }

    fn wall_attach(&self, p: P, facing: Dir) -> bool {
        let q = rel(p, facing.opposite());
        self.view().sturdy(self.support_state(q), facing) && self.lid_bears(q, facing)
    }

    fn face_attach(&self, p: P, toward: Dir) -> bool {
        let q = rel(p, toward);
        self.view().sturdy(self.support_state(q), toward.opposite()) && self.lid_bears(q, toward.opposite())
    }

    fn connection_exception(&self, s: u32) -> bool {
        let v = self.view();
        let n = v.data.block_of(s).map_or("", |b| b.name.as_str());
        v.kind(s) == Kind::Leaves
            || matches!(
                n,
                "minecraft:barrier"
                    | "minecraft:carved_pumpkin"
                    | "minecraft:jack_o_lantern"
                    | "minecraft:melon"
                    | "minecraft:pumpkin"
            )
            || self.tag_id(crate::tag_bits::TagId::ShulkerBoxes, v.block(s))
    }

    fn fence_connects(&self, me: u32, s: u32, solid: bool, d: Dir) -> bool {
        let v = self.view();
        let same = self.tag_id(crate::tag_bits::TagId::Fences, v.block(s))
            && self.tag_id(crate::tag_bits::TagId::WoodenFences, v.block(s)) == self.tag_id(crate::tag_bits::TagId::WoodenFences, v.block(me));
        let gate = v.kind(s) == Kind::FenceGate && v.facing(s).axis() == d.clockwise().axis();
        (!self.connection_exception(s) && solid) || same || gate
    }

    fn pane_attaches(&self, s: u32, solid: bool) -> bool {
        (!self.connection_exception(s) && solid) || self.view().kind(s) == Kind::Pane || self.is_wall(s)
    }

    fn is_wall(&self, s: u32) -> bool {
        self.tag_id(crate::tag_bits::TagId::Walls, self.view().block(s))
    }

    fn wall_connects(&self, s: u32, solid: bool, d: Dir) -> bool {
        let v = self.view();
        let gate = v.kind(s) == Kind::FenceGate && v.facing(s).axis() == d.clockwise().axis();
        self.is_wall(s) || (!self.connection_exception(s) && solid) || v.kind(s) == Kind::Pane || gate
    }

    /// Sides and post of a wall from the connections (north, east, south, west) and the block
    /// above.
    fn wall_shape(&self, s: u32, _top: P, top_s: u32, c: [bool; 4]) -> u32 {
        let v = self.view();
        let info = v.info(top_s);
        let by_outline = self.tag_id(crate::tag_bits::TagId::WallSideShapeOverride, v.block(top_s));
        let above = if by_outline { info.outline } else { info.collision };
        let above_mask = self.table().face_masks.get(above as usize).map_or([0; 4], |m| m[Dir::Down as usize]);
        let covered = |x0: usize, x1: usize, z0: usize, z1: usize| {
            (x0..x1).all(|x| {
                (z0..z1).all(|z| {
                    let bit = x * 16 + z;
                    above_mask[bit / 64] & (1 << (bit % 64)) != 0
                })
            })
        };
        // Test zones (sixteenths): sides towards the north, east, south, west; central post.
        let tests = [(7, 9, 0, 9), (7, 16, 7, 9), (7, 9, 7, 16), (0, 9, 7, 9)];
        let mut ns = s;
        for (i, d) in [Dir::North, Dir::East, Dir::South, Dir::West].iter().enumerate() {
            let side = if c[i] {
                let (x0, x1, z0, z1) = tests[i];
                if covered(x0, x1, z0, z1) { "tall" } else { "low" }
            } else {
                "none"
            };
            ns = v.set(ns, d.key(), side);
        }
        let post = {
            let top_post = v.kind(top_s) == Kind::Wall && v.get_bool(top_s, PropKey::Up);
            if top_post {
                true
            } else {
                let g = |d: Dir| v.get(ns, d.key()).unwrap_or("none");
                let (n, so, e, w) = (g(Dir::North), g(Dir::South), g(Dir::East), g(Dir::West));
                let (nn, sn, en, wn) = (n == "none", so == "none", e == "none", w == "none");
                let corner = (nn && sn && wn && en) || nn != sn || wn != en;
                if corner {
                    true
                } else {
                    let high = (n == "tall" && so == "tall") || (e == "tall" && w == "tall");
                    if high {
                        false
                    } else {
                        self.tag_id(crate::tag_bits::TagId::WallPostOverride, v.block(top_s)) || covered(7, 9, 7, 9)
                    }
                }
            }
        };
        v.set_bool(ns, PropKey::Up, post)
    }

    fn stairs_shape(&self, s: u32, p: P) -> &'static str {
        let v = self.view();
        let facing = v.facing(s);
        let half = v.get(s, PropKey::Half);
        let behind = self.get(rel(p, facing));
        if v.kind(behind) == Kind::Stairs && v.get(behind, PropKey::Half) == half {
            let bf = v.facing(behind);
            if bf.axis() != facing.axis() && self.stairs_can_take(s, p, bf.opposite()) {
                return if bf == facing.counter_clockwise() { "outer_left" } else { "outer_right" };
            }
        }
        let front = self.get(rel(p, facing.opposite()));
        if v.kind(front) == Kind::Stairs && v.get(front, PropKey::Half) == half {
            let ff = v.facing(front);
            if ff.axis() != facing.axis() && self.stairs_can_take(s, p, ff) {
                return if ff == facing.counter_clockwise() { "inner_left" } else { "inner_right" };
            }
        }
        "straight"
    }

    fn stairs_can_take(&self, s: u32, p: P, d: Dir) -> bool {
        let v = self.view();
        let n = self.get(rel(p, d));
        v.kind(n) != Kind::Stairs || v.facing(n) != v.facing(s) || v.get(n, PropKey::Half) != v.get(s, PropKey::Half)
    }

    /// Can chest `me` join state `other`? Same block for wooden chests;
    /// for copper, any copper chest (oxidation and wax mixed).
    fn chest_connects(&self, me: u32, other: u32) -> bool {
        let v = self.view();
        let (a, b) = (v.block(me), v.block(other));
        if self.copper_chest(a) { self.copper_chest(b) && v.has(other, PropKey::Type) } else { a == b }
    }

    fn copper_chest(&self, b: u16) -> bool {
        self.tag("minecraft:copper_chests", b)
    }

    /// A double copper chest takes the lowest oxidation of the two halves; mixed wax → both
    /// without wax.
    fn least_oxidized_chest(&self, s: u32, p: P) -> u32 {
        use crate::mobs::golems::build::{copper_age, is_copper_chest};
        let v = self.view();
        let t = v.get(s, PropKey::Type).unwrap_or("single");
        if t == "single" {
            return s;
        }
        let f = v.facing(s);
        let d = if t == "left" { f.clockwise() } else { f.counter_clockwise() };
        let other = self.get(rel(p, d));
        let (a, b) = (self.state_name(s).to_owned(), self.state_name(other).to_owned());
        if !is_copper_chest(&b) {
            return s;
        }
        let waxed = |n: &str| n.contains("waxed_");
        let (mut na, mut nb) = (a.clone(), b.clone());
        if waxed(&a) != waxed(&b) {
            na = a.replace("waxed_", "");
            nb = b.replace("waxed_", "");
        }
        let pick = if copper_age(&a) <= copper_age(&b) { na } else { nb };
        if pick == a {
            return s;
        }
        // Same family of properties (orientation, type, water).
        let mut out = self.data().default_state_of(&pick).unwrap_or(0);
        for prop in [PropKey::Facing, PropKey::Type, PropKey::Waterlogged] {
            if let Some(val) = v.get(s, prop) {
                out = v.set(out, prop, val);
            }
        }
        out
    }
}

impl<W: BlockReader + ?Sized> ShapeRules for W {}
