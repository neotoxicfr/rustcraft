//! Shape updates during generation (templates placed without known shape, § 10.3):
//! connections (fences, panes and bars, walls, stairs, fence gates), linked halves (doors),
//! attached blocks that no longer hold (torches, ladders, signs, banners, lanterns); the
//! rest goes through the decoration rules (`decor_rules::update_shape`).

use crate::decor_blocks::{BlockId, BlockSet, Blocks, Dir, Prop, State};
use crate::decor_region::{Region, add};

const H4: [Dir; 4] = [Dir::North, Dir::East, Dir::South, Dir::West];

fn short(name: &str) -> &str {
    name.strip_prefix("minecraft:").unwrap_or(name)
}

fn in_tag(r: &Region, s: State, t: &str) -> bool {
    r.b.tag(t).is_some_and(|t| r.b.in_tag(s, t))
}

fn exception(r: &Region, s: State) -> bool {
    let n = short(r.b.block_name(r.b.block(s)));
    in_tag(r, s, "minecraft:leaves")
        || matches!(n, "barrier" | "carved_pumpkin" | "jack_o_lantern" | "melon" | "pumpkin")
        || n.ends_with("shulker_box")
}

fn is_pane(r: &Region, s: State) -> bool {
    let n = short(r.b.block_name(r.b.block(s)));
    n == "iron_bars" || n.ends_with("glass_pane") || n.ends_with("_bars")
}

fn facing(r: &Region, s: State) -> Option<Dir> {
    r.b.prop("facing").and_then(|f| r.b.get_dir(s, f))
}

fn get<'a>(r: &'a Region, s: State, k: &str) -> Option<&'a str> {
    r.b.prop(k).and_then(|p| r.b.get_str(s, p))
}

fn set(r: &Region, s: State, k: &str, v: &str) -> State {
    match r.b.prop(k) {
        Some(p) if r.b.has(s, p) => r.b.with_str(s, p, v),
        _ => s,
    }
}

fn gate_aligned(r: &Region, n: State, d: Dir) -> bool {
    in_tag(r, n, "minecraft:fence_gates") && facing(r, n).is_some_and(|f| f.axis() == d.cw().axis())
}

fn legacy_solid(r: &Region, s: State) -> bool {
    r.b.has_flag(s, rc_data::flags::LEGACY_SOLID)
}

fn is_stairs(r: &Region, s: State) -> bool {
    in_tag(r, s, "minecraft:stairs")
}

fn stairs_take(r: &Region, s: State, p: [i32; 3], d: Dir) -> bool {
    let n = r.get_p(add(p, d));
    !is_stairs(r, n) || facing(r, n) != facing(r, s) || get(r, n, "half") != get(r, s, "half")
}

fn stairs_shape(r: &Region, s: State, p: [i32; 3]) -> &'static str {
    let Some(f) = facing(r, s) else { return "straight" };
    let half = get(r, s, "half");
    let behind = r.get_p(add(p, f));
    if is_stairs(r, behind)
        && get(r, behind, "half") == half
        && let Some(bf) = facing(r, behind)
        && bf.axis() != f.axis()
        && stairs_take(r, s, p, bf.opposite())
    {
        return if bf == f.ccw() { "outer_left" } else { "outer_right" };
    }
    let front = r.get_p(add(p, f.opposite()));
    if is_stairs(r, front)
        && get(r, front, "half") == half
        && let Some(ff) = facing(r, front)
        && ff.axis() != f.axis()
        && stairs_take(r, s, p, ff)
    {
        return if ff == f.ccw() { "inner_left" } else { "inner_right" };
    }
    "straight"
}

/// Does a wall join its neighbour `n` in direction `d`? The face of `n` that counts is the one
/// towards the wall.
fn wall_connects(r: &Region, n: State, d: Dir) -> bool {
    in_tag(r, n, "minecraft:walls")
        || (!exception(r, n) && r.b.sturdy(n, d.opposite()))
        || is_pane(r, n)
        || gate_aligned(r, n, d)
}

/// Sides and post of a wall (connections north, east, south, west) from the block above.
fn wall_shape(r: &Region, s: State, top: State, c: [bool; 4]) -> State {
    let zones = r.b.facts(top).wall_down;
    let mut ns = s;
    for (i, d) in H4.iter().enumerate() {
        let side = if !c[i] {
            "none"
        } else if zones >> i & 1 != 0 {
            "tall"
        } else {
            "low"
        };
        ns = set(r, ns, d.name(), side);
    }
    let up = if in_tag(r, top, "minecraft:walls") && get(r, top, "up") == Some("true") {
        true
    } else {
        let g = |d: Dir| get(r, ns, d.name()).unwrap_or("none");
        let (n, so, e, w) = (g(Dir::North), g(Dir::South), g(Dir::East), g(Dir::West));
        let (nn, sn, en, wn) = (n == "none", so == "none", e == "none", w == "none");
        if (nn && sn && wn && en) || nn != sn || wn != en {
            true
        } else if (n == "tall" && so == "tall") || (e == "tall" && w == "tall") {
            false
        } else {
            in_tag(r, top, "minecraft:wall_post_override") || zones & 16 != 0
        }
    };
    set(r, ns, "up", if up { "true" } else { "false" })
}

/// New state of `s` at `p` when the neighbour in direction `d` is `n`: families by
/// precomputed sets (`RUSTCRAFT_OPT_SHAPE_KEYS`, default) or by names (old path).
#[inline]
pub fn update(r: &Region, s: State, p: [i32; 3], d: Dir, n: State) -> State {
    if r.b.shape.opt { keyed::update(r, s, p, d, n) } else { update_by_name(r, s, p, d, n) }
}

/// New path, called directly (equivalence proofs).
#[cfg(test)]
pub(crate) fn update_keyed(r: &Region, s: State, p: [i32; 3], d: Dir, n: State) -> State {
    keyed::update(r, s, p, d, n)
}

/// Old path: tags and properties looked up by name at each call.
pub(crate) fn update_by_name(r: &Region, s: State, p: [i32; 3], d: Dir, n: State) -> State {
    let b = r.b;
    if b.is_air(s) {
        return s;
    }
    let air = b.default_state(b.k.air);
    let name = short(b.block_name(b.block(s)));
    if in_tag(r, s, "minecraft:fences") {
        if !d.is_horizontal() {
            return s;
        }
        let wooden = in_tag(r, s, "minecraft:wooden_fences");
        let same = in_tag(r, n, "minecraft:fences") && in_tag(r, n, "minecraft:wooden_fences") == wooden;
        let c = (!exception(r, n) && b.sturdy(n, d.opposite())) || same || gate_aligned(r, n, d.opposite());
        return set(r, s, d.name(), if c { "true" } else { "false" });
    }
    if is_pane(r, s) {
        if !d.is_horizontal() {
            return s;
        }
        let c = (!exception(r, n) && b.sturdy(n, d.opposite())) || is_pane(r, n) || in_tag(r, n, "minecraft:walls");
        return set(r, s, d.name(), if c { "true" } else { "false" });
    }
    if in_tag(r, s, "minecraft:walls") {
        let cur = H4.map(|dd| get(r, s, dd.name()).is_some_and(|v| v != "none"));
        return match d {
            Dir::Down => s,
            Dir::Up => wall_shape(r, s, n, cur),
            _ => {
                let mut c = cur;
                let i = H4.iter().position(|&x| x == d).unwrap_or(0);
                c[i] = wall_connects(r, n, d);
                wall_shape(r, s, r.get_p(add(p, Dir::Up)), c)
            }
        };
    }
    if is_stairs(r, s) {
        return if d.is_horizontal() { set(r, s, "shape", stairs_shape(r, s, p)) } else { s };
    }
    if in_tag(r, s, "minecraft:fence_gates") {
        let Some(f) = facing(r, s) else { return s };
        if f.cw().axis() != d.axis() {
            return s;
        }
        let o = r.get_p(add(p, d.opposite()));
        let w = in_tag(r, n, "minecraft:walls") || in_tag(r, o, "minecraft:walls");
        return set(r, s, "in_wall", if w { "true" } else { "false" });
    }
    if in_tag(r, s, "minecraft:doors") {
        let half = get(r, s, "half").unwrap_or("lower");
        let lower = half == "lower";
        if d.axis() != 1 || lower != (d == Dir::Up) {
            if lower && d == Dir::Down && !b.sturdy(r.get_p(add(p, Dir::Down)), Dir::Up) {
                return air;
            }
            return s;
        }
        if b.block(n) == b.block(s) && get(r, n, "half") != Some(half) {
            return set(r, n, "half", half);
        }
        return air;
    }
    match name {
        "torch" | "soul_torch" | "redstone_torch" | "copper_torch" => {
            if d == Dir::Down && b.facts(n).center & (1 << Dir::Up as u8) == 0 {
                return air;
            }
            return s;
        }
        "wall_torch" | "soul_wall_torch" | "redstone_wall_torch" | "copper_wall_torch" | "ladder" => {
            if let Some(f) = facing(r, s)
                && d.opposite() == f
                && !b.sturdy(n, f)
            {
                return air;
            }
            return s;
        }
        "lantern" | "soul_lantern" | "copper_lantern" => {
            let hanging = get(r, s, "hanging") == Some("true");
            let c = if hanging { Dir::Up } else { Dir::Down };
            if d == c {
                let ok = if hanging {
                    b.facts(n).center & (1 << Dir::Down as u8) != 0
                } else {
                    b.facts(n).center & (1 << Dir::Up as u8) != 0
                };
                if !ok {
                    return air;
                }
            }
            return s;
        }
        _ => {}
    }
    if name.ends_with("_wall_banner") || name.ends_with("_wall_sign") {
        if let Some(f) = facing(r, s)
            && d == f.opposite()
            && !legacy_solid(r, n)
        {
            return air;
        }
        return s;
    }
    if (name.ends_with("_banner") || name.ends_with("_sign")) && !name.contains("hanging") {
        if d == Dir::Down && !legacy_solid(r, n) {
            return air;
        }
        return s;
    }
    crate::decor_rules::update_shape(r, s, p, d, n)
}

/// Block families of the shape updates and own properties, resolved once at the
/// construction of the blocks (the tags are in `Blocks::rules`).
#[derive(Debug, Clone)]
pub struct ShapeKeys {
    /// `RUSTCRAFT_OPT_SHAPE_KEYS` (read at construction; the proofs switch both paths).
    pub(crate) opt: bool,
    /// Blocks never connected through their full face (except foliage, tested by tag).
    exception: BlockSet,
    pane: BlockSet,
    torch: BlockSet,
    /// Wall torches and ladders.
    wall_torch: BlockSet,
    lantern: BlockSet,
    /// Wall banners and signs.
    wall_attached: BlockSet,
    /// Banners and signs placed on the ground (except hanging signs).
    standing: BlockSet,
    /// All the families handled here: a block outside this set goes straight to the decoration rules.
    any: BlockSet,
    /// Blocks that no shape update changes (outside the families, general rule without effect).
    inert: BlockSet,
    /// Ticks the update schedules, by block.
    ticks: Vec<Ticks>,
    shape: Prop,
    in_wall: Prop,
}

/// Ticks a block asks for when its shape is updated, those of the water it holds aside.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Ticks {
    #[default]
    None,
    /// Its distance to a trunk is computed again.
    Leaves,
    /// Whatever the neighbour, after this delay: falling and brushable blocks, creaking heart, scaffolding.
    Always(i32),
    /// Only when it no longer holds: it breaks at its tick.
    Unsupported,
    Liquid,
    BubbleColumn,
    Seagrass,
    /// Vines which grow from their end, and kelp: `other`, the block of its stem for an end, of its end for
    /// a stem.
    Growing {
        other: BlockId,
        end: bool,
        up: bool,
        kelp: bool,
    },
    /// Dirt path, farmland: dirt again at its tick, once under a full block.
    Covered,
    Observer,
    /// Living coral, which dies out of water.
    Coral(Coral),
    ChorusPlant,
    ChorusFlower,
    DripleafStem,
    HangingMoss,
    /// Stalactites and stalagmites.
    Speleothem,
    /// Ladder, sea pickle: gone at once without their support, before their water is asked to flow.
    GoesDry,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Coral {
    Block,
    Standing,
    OnWall,
}

impl Ticks {
    /// `name`: without its namespace.
    fn of(b: &Blocks, id: BlockId, name: &str) -> Ticks {
        use crate::decor_rules::Kind;
        if let Some((other, end, up)) = match name {
            "kelp" => Some(("kelp_plant", true, true)),
            "kelp_plant" => Some(("kelp", false, true)),
            "twisting_vines" => Some(("twisting_vines_plant", true, true)),
            "twisting_vines_plant" => Some(("twisting_vines", false, true)),
            "weeping_vines" => Some(("weeping_vines_plant", true, false)),
            "weeping_vines_plant" => Some(("weeping_vines", false, false)),
            "cave_vines" => Some(("cave_vines_plant", true, false)),
            "cave_vines_plant" => Some(("cave_vines", false, false)),
            _ => None,
        } {
            let other = b.block_id(&format!("minecraft:{other}")).unwrap_or(id);
            return Ticks::Growing { other, end, up, kelp: name.starts_with("kelp") };
        }
        if name.contains("_coral") && !name.starts_with("dead_") {
            return Ticks::Coral(match name {
                _ if name.ends_with("_block") => Coral::Block,
                _ if name.ends_with("_wall_fan") => Coral::OnWall,
                _ => Coral::Standing,
            });
        }
        match name {
            "water" | "lava" => Ticks::Liquid,
            "bubble_column" => Ticks::BubbleColumn,
            "sand" | "red_sand" | "gravel" | "suspicious_sand" | "suspicious_gravel" => Ticks::Always(2),
            "anvil" | "chipped_anvil" | "damaged_anvil" => Ticks::Always(2),
            "dragon_egg" => Ticks::Always(5),
            "dirt_path" | "farmland" => Ticks::Covered,
            "observer" => Ticks::Observer,
            "chorus_plant" => Ticks::ChorusPlant,
            "chorus_flower" => Ticks::ChorusFlower,
            "big_dripleaf_stem" => Ticks::DripleafStem,
            "pale_hanging_moss" => Ticks::HangingMoss,
            "pointed_dripstone" | "sulfur_spike" | "icicle" => Ticks::Speleothem,
            "ladder" | "sea_pickle" => Ticks::GoesDry,
            // Goes at once.
            "bamboo_sapling" => Ticks::None,
            "creaking_heart" | "scaffolding" => Ticks::Always(1),
            _ if name.ends_with("_concrete_powder") => Ticks::Always(2),
            _ if b.has(b.default_state(id), b.p.distance) => Ticks::Leaves,
            _ => match b.kind(id) {
                Kind::SugarCane | Kind::Cactus | Kind::Bamboo => Ticks::Unsupported,
                Kind::Seagrass => Ticks::Seagrass,
                _ => Ticks::None,
            },
        }
    }
}

fn tagged(b: &Blocks, s: State, t: u16) -> bool {
    t != u16::MAX && b.in_tag(s, t)
}

/// The water of a block which can hold some flows.
fn held_water(r: &mut Region, s: State, p: [i32; 3]) {
    if r.b.water_source(s) && r.b.prop("waterlogged").is_some_and(|w| r.b.has(s, w)) {
        r.schedule_flow(p, s);
    }
}

fn chorus_plant_holds(r: &Region, plant: BlockId, p: [i32; 3]) -> bool {
    let b = r.b;
    let bears = |q: [i32; 3]| {
        let s = r.get_p(q);
        b.is(s, plant) || tagged(b, s, b.rules.supports_chorus)
    };
    let below = add(p, Dir::Down);
    let between = !b.is_air(r.get_p(add(p, Dir::Up))) && !b.is_air(r.get_p(below));
    for side in Dir::NESW.map(|d| add(p, d)) {
        if b.is(r.get_p(side), plant) {
            if between {
                return false;
            }
            if bears(add(side, Dir::Down)) {
                return true;
            }
        }
    }
    bears(below)
}

fn chorus_flower_holds(r: &Region, p: [i32; 3]) -> bool {
    let b = r.b;
    let plant = |s: State| b.shape.ticks[b.block(s) as usize] == Ticks::ChorusPlant;
    let below = r.get_p(add(p, Dir::Down));
    if plant(below) || tagged(b, below, b.rules.supports_chorus_flower) {
        return true;
    }
    // Over a void, one branch beside it and nothing else.
    let sides = Dir::NESW.map(|d| r.get_p(add(p, d)));
    b.is_air(below)
        && sides.iter().all(|&s| plant(s) || b.is_air(s))
        && sides.iter().filter(|&&s| plant(s)).count() == 1
}

/// Schedules the ticks the game does as it updates the shape of `s` at `p` from the neighbour `n` in direction
/// `d`: they run once the chunk ticks (leaves count their distance again, sand falls, water flows).
pub fn schedule(r: &mut Region, s: State, p: [i32; 3], d: Dir, n: State) {
    let b = r.b;
    let block = b.block(s);
    let ticks = b.shape.ticks[block as usize];
    match ticks {
        Ticks::None => held_water(r, s, p),
        Ticks::GoesDry => {
            if !b.is_air(update(r, s, p, d, n)) {
                held_water(r, s, p);
            }
        }
        Ticks::Leaves => {
            r.schedule_flow(p, s);
            let through = if b.in_tag(n, b.rules.prevents_leaf_decay) { 0 } else { b.get_int(n, b.p.distance).unwrap_or(7) };
            if b.get_int(s, b.p.distance) != Some(through + 1) {
                r.schedule_block_tick(p, block, 1);
            }
        }
        Ticks::Always(delay) => {
            r.schedule_flow(p, s);
            r.schedule_block_tick(p, block, delay);
        }
        Ticks::Unsupported => {
            if !crate::decor_rules::can_survive(r, s, p) {
                r.schedule_block_tick(p, block, 1);
            }
        }
        Ticks::Seagrass => {
            if crate::decor_rules::can_survive(r, s, p) {
                r.schedule_flow(p, s);
            }
        }
        Ticks::Growing { other, end, up, kelp } => {
            let grows = if up { Dir::Up } else { Dir::Down };
            let same = |q: State| b.is(q, block) || b.is(q, other);
            if d == grows.opposite() {
                let held = r.get_p(add(p, d));
                let refused = kelp && tagged(b, held, b.rules.cannot_support_kelp);
                if refused || !same(held) && !b.sturdy(held, grows) {
                    r.schedule_block_tick(p, block, 1);
                } else if end && same(r.get_p(add(p, grows))) {
                    return;
                }
            }
            // An end which becomes a stem, or a stem an end, asks for nothing.
            if kelp && (d != grows || same(n) != end) {
                r.schedule_flow(p, s);
            }
        }
        Ticks::Covered => {
            if d == Dir::Up {
                let above = r.get_p(add(p, Dir::Up));
                let spared = if b.is(s, b.k.farmland) { b.rules.maintains_farmland } else { b.rules.fence_gates };
                if b.legacy_solid(above) && !tagged(b, above, spared) {
                    r.schedule_block_tick(p, block, 1);
                }
            }
        }
        Ticks::Observer => {
            if facing(r, s) == Some(d) && get(r, s, "powered") != Some("true") {
                r.schedule_block_tick(p, block, 2);
            }
        }
        Ticks::Coral(coral) => {
            // Its support lost, it goes at once.
            let lost = match coral {
                Coral::Block => false,
                Coral::Standing => d == Dir::Down && !b.sturdy(r.get_p(add(p, d)), Dir::Up),
                Coral::OnWall => facing(r, s) == Some(d.opposite()) && !b.sturdy(r.get_p(add(p, d)), d.opposite()),
            };
            if lost {
                return;
            }
            held_water(r, s, p);
            if !b.water_source(s) && Dir::ALL.iter().all(|&d| b.fluid(r.get_p(add(p, d))) != 1) {
                let delay = 60 + r.region_rng.next_int_bounded(40);
                r.schedule_block_tick(p, block, delay);
            }
        }
        Ticks::ChorusPlant => {
            if !chorus_plant_holds(r, block, p) {
                r.schedule_block_tick(p, block, 1);
            }
        }
        Ticks::ChorusFlower => {
            if d != Dir::Up && !chorus_flower_holds(r, p) {
                r.schedule_block_tick(p, block, 1);
            }
        }
        Ticks::DripleafStem => {
            if d.axis() == 1 {
                let [below, above] = [Dir::Down, Dir::Up].map(|d| r.get_p(add(p, d)));
                let held = b.is(below, block) || tagged(b, below, b.rules.supports_big_dripleaf);
                if !held || !b.is(above, block) && !b.is(above, b.k.big_dripleaf) {
                    r.schedule_block_tick(p, block, 1);
                }
            }
            held_water(r, s, p);
        }
        Ticks::HangingMoss => {
            let above = r.get_p(add(p, Dir::Up));
            if !b.is(above, block) && !crate::decor_rules::can_attach_to(b, above, Dir::Up) {
                r.schedule_block_tick(p, block, 1);
            }
        }
        Ticks::Speleothem => {
            held_water(r, s, p);
            let towards = |q: State| b.prop("vertical_direction").and_then(|v| b.get_dir(q, v));
            let Some(tip) = towards(s) else { return };
            if d == tip.opposite() {
                let base = r.get_p(add(p, d));
                if !b.sturdy(base, tip) && !(b.is(base, block) && towards(base) == Some(tip)) {
                    r.schedule_block_tick(p, block, if tip == Dir::Down { 2 } else { 1 });
                }
            }
        }
        Ticks::Liquid => {
            if b.is_source(s) || b.is_source(n) {
                r.schedule_flow(p, s);
            }
            if d == Dir::Down && b.water_source(s) && (b.is(n, b.k.soul_sand) || b.is(n, b.k.magma_block)) {
                r.schedule_block_tick(p, block, 20);
            }
        }
        Ticks::BubbleColumn => {
            r.schedule_flow(p, s);
            let below = r.get_p(add(p, Dir::Down));
            let held = [block, b.k.soul_sand, b.k.magma_block].contains(&b.block(below));
            if !held || d == Dir::Down || d == Dir::Up && b.is(n, b.k.water) && b.water_source(n) {
                r.schedule_block_tick(p, block, 5);
            }
        }
    }
}

impl ShapeKeys {
    /// Block of a family handled here (equivalence proofs).
    #[cfg(test)]
    pub(crate) fn in_family(&self, b: BlockId) -> bool {
        self.any.contains(b)
    }

    /// No family (while the blocks are being built).
    pub fn empty(blocks: usize) -> ShapeKeys {
        ShapeKeys {
            opt: crate::opt::shape_keys(),
            exception: BlockSet::with_capacity(blocks),
            pane: BlockSet::with_capacity(blocks),
            torch: BlockSet::with_capacity(blocks),
            wall_torch: BlockSet::with_capacity(blocks),
            lantern: BlockSet::with_capacity(blocks),
            wall_attached: BlockSet::with_capacity(blocks),
            standing: BlockSet::with_capacity(blocks),
            any: BlockSet::with_capacity(blocks),
            inert: BlockSet::with_capacity(blocks),
            ticks: Vec::new(),
            shape: Prop(u8::MAX),
            in_wall: Prop(u8::MAX),
        }
    }

    pub fn new(b: &Blocks) -> ShapeKeys {
        let n = b.block_count();
        let mut k = ShapeKeys {
            shape: b.prop("shape").unwrap_or(Prop(u8::MAX)),
            in_wall: b.prop("in_wall").unwrap_or(Prop(u8::MAX)),
            ..ShapeKeys::empty(n)
        };
        // Same name tests as the old path, done once per block.
        for i in 0..n {
            let id = i as BlockId;
            let name = short(b.block_name(id));
            if matches!(name, "barrier" | "carved_pumpkin" | "jack_o_lantern" | "melon" | "pumpkin")
                || name.ends_with("shulker_box")
            {
                k.exception.insert(id);
            }
            let sets = [
                (&mut k.pane, name == "iron_bars" || name.ends_with("glass_pane") || name.ends_with("_bars")),
                (&mut k.torch, matches!(name, "torch" | "soul_torch" | "redstone_torch" | "copper_torch")),
                (
                    &mut k.wall_torch,
                    matches!(
                        name,
                        "wall_torch" | "soul_wall_torch" | "redstone_wall_torch" | "copper_wall_torch" | "ladder"
                    ),
                ),
                (&mut k.lantern, matches!(name, "lantern" | "soul_lantern" | "copper_lantern")),
                (&mut k.wall_attached, name.ends_with("_wall_banner") || name.ends_with("_wall_sign")),
                (
                    &mut k.standing,
                    (name.ends_with("_banner") || name.ends_with("_sign")) && !name.contains("hanging"),
                ),
            ];
            let mut hit = false;
            for (set, yes) in sets {
                if yes {
                    set.insert(id);
                    hit = true;
                }
            }
            k.ticks.push(Ticks::of(b, id, name));
            let t = &b.rules;
            if hit
                || [t.fences, t.walls, t.stairs, t.fence_gates, t.doors]
                    .iter()
                    .any(|&tg| tg != u16::MAX && b.tag_contains(tg, id))
            {
                k.any.insert(id);
            } else if crate::decor_rules::shape_inert(b, id) {
                k.inert.insert(id);
            }
        }
        k
    }

    /// Block that no shape update changes.
    #[inline]
    pub fn inert(&self, b: BlockId) -> bool {
        self.inert.contains(b)
    }
}

/// Shape updates without lookup by name: same tests, in the same order, as
/// [`update_by_name`].
mod keyed {
    use super::{H4, ShapeKeys};
    use crate::decor_blocks::{Blocks, Dir, State};
    use crate::decor_region::{Region, add};
    use crate::decor_rules::face_prop;

    #[inline]
    fn tg(b: &Blocks, s: State, t: u16) -> bool {
        t != u16::MAX && b.in_tag(s, t)
    }

    #[inline]
    fn k(b: &Blocks) -> &ShapeKeys {
        &b.shape
    }

    fn exception(b: &Blocks, s: State) -> bool {
        tg(b, s, b.rules.leaves) || k(b).exception.contains(b.block(s))
    }

    fn is_pane(b: &Blocks, s: State) -> bool {
        k(b).pane.contains(b.block(s))
    }

    fn facing(b: &Blocks, s: State) -> Option<Dir> {
        b.get_dir(s, b.p.facing)
    }

    fn half(b: &Blocks, s: State) -> Option<&str> {
        b.get_str(s, b.p.half)
    }

    fn gate_aligned(b: &Blocks, n: State, d: Dir) -> bool {
        tg(b, n, b.rules.fence_gates) && facing(b, n).is_some_and(|f| f.axis() == d.cw().axis())
    }

    fn is_stairs(b: &Blocks, s: State) -> bool {
        tg(b, s, b.rules.stairs)
    }

    fn stairs_take(r: &Region, s: State, p: [i32; 3], d: Dir) -> bool {
        let b = r.b;
        let n = r.get_p(add(p, d));
        !is_stairs(b, n) || facing(b, n) != facing(b, s) || half(b, n) != half(b, s)
    }

    fn stairs_shape(r: &Region, s: State, p: [i32; 3]) -> &'static str {
        let b = r.b;
        let Some(f) = facing(b, s) else { return "straight" };
        let h = half(b, s);
        let behind = r.get_p(add(p, f));
        if is_stairs(b, behind)
            && half(b, behind) == h
            && let Some(bf) = facing(b, behind)
            && bf.axis() != f.axis()
            && stairs_take(r, s, p, bf.opposite())
        {
            return if bf == f.ccw() { "outer_left" } else { "outer_right" };
        }
        let front = r.get_p(add(p, f.opposite()));
        if is_stairs(b, front)
            && half(b, front) == h
            && let Some(ff) = facing(b, front)
            && ff.axis() != f.axis()
            && stairs_take(r, s, p, ff)
        {
            return if ff == f.ccw() { "inner_left" } else { "inner_right" };
        }
        "straight"
    }

    fn wall_connects(b: &Blocks, n: State, d: Dir) -> bool {
        tg(b, n, b.rules.walls)
            || (!exception(b, n) && b.sturdy(n, d.opposite()))
            || is_pane(b, n)
            || gate_aligned(b, n, d)
    }

    fn wall_shape(b: &Blocks, s: State, top: State, c: [bool; 4]) -> State {
        let zones = b.facts(top).wall_down;
        let mut ns = s;
        for (i, d) in H4.iter().enumerate() {
            let side = if !c[i] {
                "none"
            } else if zones >> i & 1 != 0 {
                "tall"
            } else {
                "low"
            };
            ns = b.with_str(ns, face_prop(b, *d), side);
        }
        let up = if tg(b, top, b.rules.walls) && b.get_bool(top, b.p.up) == Some(true) {
            true
        } else {
            let g = |d: Dir| b.get_str(ns, face_prop(b, d)).unwrap_or("none");
            let (n, so, e, w) = (g(Dir::North), g(Dir::South), g(Dir::East), g(Dir::West));
            let (nn, sn, en, wn) = (n == "none", so == "none", e == "none", w == "none");
            if (nn && sn && wn && en) || nn != sn || wn != en {
                true
            } else if (n == "tall" && so == "tall") || (e == "tall" && w == "tall") {
                false
            } else {
                tg(b, top, b.rules.wall_post_override) || zones & 16 != 0
            }
        };
        b.with_bool(ns, b.p.up, up)
    }

    pub(super) fn update(r: &Region, s: State, p: [i32; 3], d: Dir, n: State) -> State {
        let b = r.b;
        if b.is_air(s) {
            return s;
        }
        let bl = b.block(s);
        let k = k(b);
        if !k.any.contains(bl) {
            return crate::decor_rules::update_shape(r, s, p, d, n);
        }
        let air = b.default_state(b.k.air);
        let t = &b.rules;
        if tg(b, s, t.fences) {
            if !d.is_horizontal() {
                return s;
            }
            let wooden = tg(b, s, t.wooden_fences);
            let same = tg(b, n, t.fences) && tg(b, n, t.wooden_fences) == wooden;
            let c = (!exception(b, n) && b.sturdy(n, d.opposite())) || same || gate_aligned(b, n, d.opposite());
            return b.with_bool(s, face_prop(b, d), c);
        }
        if k.pane.contains(bl) {
            if !d.is_horizontal() {
                return s;
            }
            let c = (!exception(b, n) && b.sturdy(n, d.opposite())) || is_pane(b, n) || tg(b, n, t.walls);
            return b.with_bool(s, face_prop(b, d), c);
        }
        if tg(b, s, t.walls) {
            let cur = H4.map(|dd| b.get_str(s, face_prop(b, dd)).is_some_and(|v| v != "none"));
            return match d {
                Dir::Down => s,
                Dir::Up => wall_shape(b, s, n, cur),
                _ => {
                    let mut c = cur;
                    let i = H4.iter().position(|&x| x == d).unwrap_or(0);
                    c[i] = wall_connects(b, n, d);
                    wall_shape(b, s, r.get_p(add(p, Dir::Up)), c)
                }
            };
        }
        if is_stairs(b, s) {
            return if d.is_horizontal() { b.with_str(s, k.shape, stairs_shape(r, s, p)) } else { s };
        }
        if tg(b, s, t.fence_gates) {
            let Some(f) = facing(b, s) else { return s };
            if f.cw().axis() != d.axis() {
                return s;
            }
            let o = r.get_p(add(p, d.opposite()));
            let w = tg(b, n, t.walls) || tg(b, o, t.walls);
            return b.with_bool(s, k.in_wall, w);
        }
        if tg(b, s, t.doors) {
            let h = half(b, s).unwrap_or("lower");
            let lower = h == "lower";
            if d.axis() != 1 || lower != (d == Dir::Up) {
                if lower && d == Dir::Down && !b.sturdy(r.get_p(add(p, Dir::Down)), Dir::Up) {
                    return air;
                }
                return s;
            }
            if b.block(n) == bl && half(b, n) != Some(h) {
                return b.with_str(n, b.p.half, h);
            }
            return air;
        }
        if k.torch.contains(bl) {
            if d == Dir::Down && b.facts(n).center & (1 << Dir::Up as u8) == 0 {
                return air;
            }
            return s;
        }
        if k.wall_torch.contains(bl) {
            if let Some(f) = facing(b, s)
                && d.opposite() == f
                && !b.sturdy(n, f)
            {
                return air;
            }
            return s;
        }
        if k.lantern.contains(bl) {
            let hanging = b.get_bool(s, b.p.hanging) == Some(true);
            let c = if hanging { Dir::Up } else { Dir::Down };
            if d == c {
                let ok = if hanging {
                    b.facts(n).center & (1 << Dir::Down as u8) != 0
                } else {
                    b.facts(n).center & (1 << Dir::Up as u8) != 0
                };
                if !ok {
                    return air;
                }
            }
            return s;
        }
        if k.wall_attached.contains(bl) {
            if let Some(f) = facing(b, s)
                && d == f.opposite()
                && !b.legacy_solid(n)
            {
                return air;
            }
            return s;
        }
        if k.standing.contains(bl) {
            if d == Dir::Down && !b.legacy_solid(n) {
                return air;
            }
            return s;
        }
        crate::decor_rules::update_shape(r, s, p, d, n)
    }
}

/// Order of the neighbours of the game's shape updates.
pub const ORDER: [Dir; 6] = [Dir::West, Dir::East, Dir::North, Dir::South, Dir::Down, Dir::Up];

/// Shape recomputed from the six neighbours (game order), and the ticks it asks for.
fn from_neighbours(r: &mut Region, s: State, p: [i32; 3]) -> State {
    let mut s = s;
    for d in ORDER {
        let n = r.get_p(add(p, d));
        schedule(r, s, p, d, n);
        s = update(r, s, p, d, n);
    }
    s
}

/// The faces of a volume between a full cell and an empty one, in the game's order: along z, along y, then
/// along x; from the full cell, towards the empty one.
pub(crate) fn faces<C>(
    c: &mut C,
    size: [i32; 3],
    full: impl Fn(&C, [i32; 3]) -> bool,
    mut face: impl FnMut(&mut C, [i32; 3], Dir),
) {
    // Axis walked last, then the two others, outer one first.
    for (along, outer, inner, back, ahead) in
        [(2, 0, 1, Dir::North, Dir::South), (1, 2, 0, Dir::Down, Dir::Up), (0, 1, 2, Dir::West, Dir::East)]
    {
        let mut p = [0; 3];
        for a in 0..size[outer] {
            for b in 0..size[inner] {
                (p[outer], p[inner]) = (a, b);
                let mut last = false;
                for at in 0..=size[along] {
                    p[along] = at;
                    let now = at != size[along] && full(c, p);
                    if !last && now {
                        face(c, p, back);
                    }
                    if last && !now {
                        p[along] = at - 1;
                        face(c, p, ahead);
                    }
                    last = now;
                }
            }
        }
    }
}

/// Shape updates of a template placed without known shape: faces of the placed volume, then each
/// placed block from its neighbours. `flags`: those of the placement, kept without the neighbour
/// update (1).
pub fn after_template(r: &mut Region, placed: &[[i32; 3]], flags: u32) {
    if placed.is_empty() {
        return;
    }
    let flags = flags & !1;
    let mut lo = placed[0];
    let mut hi = placed[0];
    for p in placed {
        for i in 0..3 {
            lo[i] = lo[i].min(p[i]);
            hi[i] = hi[i].max(p[i]);
        }
    }
    let size = [hi[0] - lo[0] + 1, hi[1] - lo[1] + 1, hi[2] - lo[2] + 1];
    let idx = |p: [i32; 3]| ((p[0] * size[1] + p[1]) * size[2] + p[2]) as usize;
    let mut filled = vec![false; (size[0] * size[1] * size[2]) as usize];
    for p in placed {
        filled[idx([p[0] - lo[0], p[1] - lo[1], p[2] - lo[2]])] = true;
    }
    faces(
        r,
        size,
        |_, p| filled[idx(p)],
        |r, p, d| {
            let p = [lo[0] + p[0], lo[1] + p[1], lo[2] + p[2]];
            let q = add(p, d);
            let s = r.get_p(p);
            let ns = r.get_p(q);
            schedule(r, s, p, d, ns);
            let s2 = update(r, s, p, d, ns);
            if s2 != s {
                r.set_p(p, s2, flags);
            }
            schedule(r, ns, q, d.opposite(), s2);
            let n2 = update(r, ns, q, d.opposite(), s2);
            if n2 != ns {
                r.set_p(q, n2, flags);
            }
        },
    );
    // Each placed block from its neighbours: written without a shape update nor a post-processing
    // mark (flag 16), then its neighbours updated (only the live world has them).
    for p in placed {
        let s = r.get_p(*p);
        let n = from_neighbours(r, s, *p);
        if n != s {
            r.set_p(*p, n, flags | 16);
        }
        if let Some(l) = &mut r.live_log {
            l.push(crate::decor_region::LiveOp::Notify(*p));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{H4, update_by_name, update_keyed};
    use crate::chunkgen::WorldData;
    use crate::decor_blocks::{Blocks, Dir, State};
    use crate::decor_region::{DecoChunk, LiveOp, Region, add};
    use crate::structure::tests::world_data;
    use crate::structure_place::{Placing, place_template};
    use crate::template::{Mirror, Rot, TBlock, Template};

    fn state(b: &Blocks, text: &str) -> State {
        b.state_from_str(text).unwrap_or_else(|| panic!("no state {text}"))
    }

    fn empty_chunks() -> Vec<DecoChunk> {
        (-1..=1).flat_map(|z| (-1..=1).map(move |x| DecoChunk::new(x, z, -64, 384))).collect()
    }

    fn region<'a>(chunks: &'a mut [DecoChunk], b: &'a Blocks) -> Region<'a> {
        let arr: [&mut DecoChunk; 9] = chunks.iter_mut().collect::<Vec<_>>().try_into().unwrap();
        Region::new(arr, b, 63, 1)
    }

    /// Places `blocks` as a template without known shape, its corner at `pos`.
    fn place(w: &WorldData, r: &mut Region, blocks: &[([i32; 3], State)], pos: [i32; 3], flags: u32) {
        let palette: Vec<TBlock> = blocks.iter().map(|&(pos, state)| TBlock { pos, state, nbt: None }).collect();
        let size = std::array::from_fn(|i| 1 + blocks.iter().map(|(p, _)| p[i]).max().unwrap_or(0));
        let t = Template {
            size,
            cats: vec![[palette.len(); 2]],
            palettes: vec![palette],
            jigsaws: vec![Vec::new()],
            entities: Vec::new(),
        };
        let s = Placing {
            mirror: Mirror::None,
            rot: Rot::None,
            pivot: [0, 0, 0],
            bbox: None,
            procs: Vec::new().into(),
            waterlog: false,
            seed: None,
            shared: false,
            known_shape: false,
            entities: None,
        };
        let mut rng = crate::decor_rng::DecoRng::legacy(1);
        assert!(place_template(r, &w.blocks, &w.templates.transforms, 1, &t, pos, pos, &s, &mut rng, flags));
    }

    /// A wall joins a neighbour whose face towards it is full: stairs turning their back to the wall
    /// do, stairs turning their steps to it do not.
    #[test]
    fn a_wall_reads_the_face_of_its_neighbour_that_touches_it() {
        let Some(w) = world_data() else { return };
        let b = &*w.blocks;
        let wall = state(b, "minecraft:cobblestone_wall");
        let mut chunks = empty_chunks();
        let r = region(&mut chunks, b);
        let p = [8, 70, 8];
        for d in H4 {
            for (back, joined) in [(d.opposite(), true), (d, false)] {
                let stairs = state(b, &format!("minecraft:oak_stairs[facing={}]", back.name()));
                for (path, got) in [
                    ("by name", update_by_name(&r, wall, p, d, stairs)),
                    ("keyed", update_keyed(&r, wall, p, d, stairs)),
                ] {
                    let side = b.get_str(got, b.prop(d.name()).expect("side")).expect("side of a wall");
                    assert_eq!(side != "none", joined, "stairs at {d:?}, back to {back:?}, {path}: {side}");
                }
            }
        }
    }

    /// The shape pass of a template keeps the flags of the placement, without the neighbour update;
    /// the pass over the placed blocks adds "no shape update".
    #[test]
    fn the_shape_pass_keeps_the_flags_of_the_placement() {
        let Some(w) = world_data() else { return };
        let fence = state(&w.blocks, "minecraft:oak_fence");
        for (flags, faces, blocks) in [(260, 260, 276), (3, 2, 18), (2, 2, 18)] {
            let mut chunks = empty_chunks();
            let mut r = region(&mut chunks, &w.blocks);
            let p = [8, 70, 8];
            // A fence already there, against the last of the two placed ones.
            r.set_p([10, 70, 8], fence, 2);
            r.live_log = Some(Vec::new());
            place(w, &mut r, &[([0, 0, 0], fence), ([1, 0, 0], fence)], p, flags);
            let ops = r.live_log.take().expect("journal");
            let sets: Vec<(i32, u32)> = ops
                .iter()
                .filter_map(|op| if let LiveOp::Set(q, _, f) = op { Some((q[0], *f)) } else { None })
                .collect();
            let want = [(8, flags), (9, flags), (9, faces), (10, faces), (8, blocks), (9, blocks)];
            assert_eq!(sets, want, "placed with {flags}");
        }
    }

    /// A template block above the build height: the live world refuses the write, so nothing around
    /// it is updated; world generation accepts it without writing (as the game does), and the snowy
    /// grass right below loses its snow to the void read above it.
    #[test]
    fn a_template_block_above_the_build_height_updates_nothing_in_the_live_world() {
        let Some(w) = world_data() else { return };
        let b = &*w.blocks;
        let (stone, snowy) = (state(b, "minecraft:stone"), state(b, "minecraft:grass_block[snowy=true]"));
        let bare = state(b, "minecraft:grass_block[snowy=false]");
        let above = [8, 320, 8];
        let below = add(above, crate::decor_blocks::Dir::Down);
        for (live, want) in [(true, snowy), (false, bare)] {
            let mut chunks = empty_chunks();
            let mut r = region(&mut chunks, b);
            r.set_p(below, snowy, 2);
            r.live_log = live.then(Vec::new);
            place(w, &mut r, &[([0, 0, 0], stone)], above, 2);
            assert_eq!(r.get_p(below), want, "live world: {live}");
            assert_eq!(r.live_log.take().unwrap_or_default(), [], "journal, live world: {live}");
        }
    }

    /// A log or leaves put next to a pale moss carpet gives it the side it had not; the carpet goes with the
    /// block under it.
    #[test]
    fn a_moss_carpet_climbs_the_log_put_next_to_it() {
        let Some(w) = world_data() else { return };
        let b = &*w.blocks;
        let carpet = |sides: &str| state(b, &format!("minecraft:pale_moss_carpet[bottom=true,{sides}]"));
        let plain = carpet("east=none,north=none,south=low,west=low");
        let mut chunks = empty_chunks();
        let mut r = region(&mut chunks, b);
        let p = [8, 70, 8];
        let log = state(b, "minecraft:pale_oak_log");
        for (at, s) in [([8, 69, 8], "minecraft:pale_moss_block"), ([7, 70, 8], "minecraft:dirt"), ([8, 70, 9], "minecraft:dirt")] {
            r.set_p(at, state(b, s), 2);
        }
        r.set_p([9, 70, 8], log, 2);
        for update in [update_by_name, update_keyed] {
            assert_eq!(update(&r, plain, p, Dir::East, log), carpet("east=low,north=none,south=low,west=low"));
        }
        let air = state(b, "minecraft:air");
        r.set_p([8, 69, 8], air, 2);
        for update in [update_by_name, update_keyed] {
            assert_eq!(update(&r, plain, p, Dir::Down, air), air);
        }
    }

    /// A villager of a template keeps the type its data gives, whatever the biome; one without data takes the
    /// biome's.
    #[test]
    fn a_villager_of_a_template_keeps_its_type() {
        use rc_proto::nbt::Nbt;
        let Some(w) = world_data() else { return };
        let mut chunks = empty_chunks();
        let mut r = region(&mut chunks, &w.blocks);
        let data = |ty: &str| Nbt::Compound(vec![("type".into(), Nbt::String(ty.into()))]);
        let villager = |x: i32, more: Vec<(String, Nbt)>| crate::template::TEntity {
            pos: [f64::from(x) + 0.5, 0.0, 0.5],
            block_pos: [x, 0, 0],
            nbt: Nbt::Compound([vec![("id".into(), Nbt::String("minecraft:villager".into()))], more].concat()),
        };
        let t = Template {
            size: [2, 1, 1],
            cats: vec![[1, 1]],
            palettes: vec![vec![TBlock { pos: [0, 0, 0], state: state(&w.blocks, "minecraft:air"), nbt: None }]],
            jigsaws: vec![Vec::new()],
            entities: vec![
                villager(0, vec![("VillagerData".into(), data("minecraft:plains"))]),
                villager(1, Vec::new()),
            ],
        };
        let types: std::sync::Arc<[&'static str]> = vec!["minecraft:taiga"; 256].into();
        let s = Placing {
            mirror: Mirror::None,
            rot: Rot::None,
            pivot: [0, 0, 0],
            bbox: None,
            procs: Vec::new().into(),
            waterlog: false,
            seed: None,
            shared: false,
            known_shape: true,
            entities: Some(Some(types)),
        };
        let mut rng = crate::decor_rng::DecoRng::legacy(1);
        let p = [4, 70, 4];
        assert!(place_template(&mut r, &w.blocks, &w.templates.transforms, 1, &t, p, p, &s, &mut rng, 2));
        let placed: Vec<Nbt> = r.chunks.iter().flat_map(|c| c.entities.clone()).collect();
        let types: Vec<_> = placed.iter().map(|e| e.get("VillagerData").cloned()).collect();
        assert_eq!(types, [Some(data("minecraft:plains")), Some(data("minecraft:taiga"))]);
        assert!(placed.iter().all(|e| matches!(e.get("VillagerDataFinalized"), Some(Nbt::Byte(1)))));
    }
}
