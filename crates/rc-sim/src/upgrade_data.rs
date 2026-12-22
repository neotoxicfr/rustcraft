//! Blocks the conversion of an old world marked for a shape update (`UpgradeData` of a chunk).
//!
//! Before 1.13 a world stored neither the connections of fences, panes and walls nor the halves of
//! double chests, and the conversion sees one chunk at a time. It leaves in the chunk the cells to
//! update (`Indices`, one list per section from the bottom of the world), the borders to walk
//! (`Sides`, one bit per side or corner) and the scheduled ticks this chunk held for its neighbours.
//! All of it runs once, when the chunk and its eight neighbours are loaded.
//!
//! Until then the field stays in the chunk's root compound: an unfinished chunk or a save carries it.

use rc_data::PropKey;
use rc_proto::nbt::Nbt;

use crate::blocks::ticks::FLUID_NAMES;
use crate::blocks::{Dir, P, flag, rel};
use crate::nbtio::{int, list, remove, set};
use crate::server::Server;

/// Field of a chunk's root compound.
pub(crate) const FIELD: &str = "UpgradeData";
const BLOCK_TICKS: &str = "neighbor_block_ticks";
const FLUID_TICKS: &str = "neighbor_fluid_ticks";

/// Where each bit of `Sides` lies (x, z), in the order the game walks them.
const SIDES: [(i32, i32); 8] = [(0, -1), (1, -1), (1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0), (-1, -1)];

/// Cells of a chunk along one axis for a side lying at `d`: a border, or the row between corners.
fn side_cells(d: i32) -> std::ops::RangeInclusive<i32> {
    match d {
        0 => 1..=14,
        1 => 15..=15,
        _ => 0..=0,
    }
}

fn sides(tag: &Nbt) -> u8 {
    int(tag, "Sides").unwrap_or(0) as u8
}

/// Marked cells (`y << 8 | z << 4 | x`) of section `i` from the bottom, `None` without a list.
fn marked_cells(tag: &Nbt, i: usize) -> Option<&[i32]> {
    match tag.get("Indices")?.get(&i.to_string())? {
        Nbt::IntArray(cells) => Some(cells),
        _ => None,
    }
}

/// A tick kept for a neighbouring chunk: name (empty when it is not a text), position, delay,
/// priority. `None`: the game leaves the entry out.
fn neighbour_tick(t: &Nbt) -> Option<(&str, P, i32, i8)> {
    let field = |k: &str| int(t, k).map(|v| v as i32);
    let pos = [field("x")?, field("y")?, field("z")?];
    Some((t.get("i")?.as_str().unwrap_or(""), pos, field("t")?, field("p")?.clamp(-3, 3) as i8))
}

/// Brings the field of a chunk compound about to be written to what the game writes.
pub(crate) fn to_disk(root: &mut Nbt, sections: usize) {
    let Some(tag) = root.get(FIELD) else { return };
    match written(tag, sections) {
        Some(tag) => set(root, FIELD, tag),
        None => remove(root, FIELD),
    }
}

/// The field as the game writes it: empty lists left out, and no field at all (its ticks included)
/// once no list and no side is left.
fn written(tag: &Nbt, sections: usize) -> Option<Nbt> {
    let marked: Vec<(usize, &[i32])> = (0..sections).filter_map(|i| Some((i, marked_cells(tag, i)?))).collect();
    let sides = sides(tag);
    if sides == 0 && marked.is_empty() {
        return None;
    }
    let mut out = Vec::new();
    let indices: Vec<(String, Nbt)> = marked
        .into_iter()
        .filter(|(_, cells)| !cells.is_empty())
        .map(|(i, cells)| (i.to_string(), Nbt::IntArray(cells.to_vec())))
        .collect();
    if !indices.is_empty() {
        out.push(("Indices".to_owned(), Nbt::Compound(indices)));
    }
    out.push(("Sides".to_owned(), Nbt::Byte(sides as i8)));
    for key in [BLOCK_TICKS, FLUID_TICKS] {
        let ticks = list(tag.get(key));
        if !ticks.is_empty() {
            out.push((key.to_owned(), Nbt::List(ticks.to_vec())));
        }
    }
    Some(Nbt::Compound(out))
}

/// Is the loot of this container still sealed? A table name with a character no identifier allows
/// counts as none, like in the game.
fn is_sealed(be: &Nbt) -> bool {
    let allowed = |b: u8| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'.' | b'-' | b'/' | b':');
    be.get("id").and_then(Nbt::as_str).is_some_and(crate::loot::be::randomizable)
        && be.get("LootTable").and_then(Nbt::as_str).is_some_and(|table| table.bytes().all(allowed))
}

/// How a marked block takes the shape of its neighbours.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Reaction {
    /// None, not even its scheduled ticks: sand does not fall, a sign does not break.
    LeftAlone,
    /// The one it has when a neighbour changes. Leaves are among them: the game has a pass of its
    /// own for them, but feeds it the states their reaction changes, and that reaction only ever
    /// schedules a tick.
    Usual,
    Chest,
    Stem,
}

impl Reaction {
    fn of(name: &str) -> Reaction {
        let name = name.strip_prefix("minecraft:").unwrap_or(name);
        match name {
            "chest" | "trapped_chest" => Reaction::Chest,
            "melon_stem" | "pumpkin_stem" => Reaction::Stem,
            "observer" | "nether_portal" | "anvil" | "chipped_anvil" | "damaged_anvil" | "dragon_egg" | "gravel"
            | "sand" | "red_sand" => Reaction::LeftAlone,
            _ if name.ends_with("_concrete_powder") || is_listed_sign(name) => Reaction::LeftAlone,
            _ => Reaction::Usual,
        }
    }
}

/// The game's list of signs, gaps included: of cherry only the standing one, and none of the woods
/// missing here.
fn is_listed_sign(name: &str) -> bool {
    let wood = ["_wall_hanging_sign", "_hanging_sign", "_wall_sign", "_sign"].iter().find_map(|k| name.strip_suffix(k));
    name == "cherry_sign"
        || matches!(wood, Some("oak" | "spruce" | "birch" | "acacia" | "jungle" | "dark_oak" | "pale_oak" | "poplar"))
}

/// Clients told, neighbours not notified.
const PLACEMENT: u32 = flag::CLIENTS | flag::KNOWN_SHAPE;

impl Server {
    /// Runs what the conversion left to do in the chunks around those of `arrived` (themselves
    /// included, just read or generated) whose eight neighbours are now loaded.
    pub(crate) fn upgrade_marked_chunks(&mut self, arrived: &[(i32, i32)]) {
        for &ch in arrived {
            self.forget_stacks_beside_sealed_loot(ch);
        }
        for &(x, z) in arrived {
            for dx in -1..=1 {
                for dz in -1..=1 {
                    self.upgrade_marked_chunk((x + dx, z + dz));
                }
            }
        }
    }

    /// A container read with its loot still sealed is empty: the game writes the table alone and
    /// reads nothing beside it. Stacks a sealed chest got from [`Self::swap_chest_stacks`] are thus
    /// there for whoever opens it before its chunk is unloaded, and lost afterwards.
    fn forget_stacks_beside_sealed_loot(&mut self, ch: (i32, i32)) {
        let Some(Some(c)) = self.chunks.get_mut(&ch) else { return };
        for be in &mut c.block_entities {
            if is_sealed(be) {
                remove(be, "Items");
            }
        }
    }

    fn upgrade_marked_chunk(&mut self, ch: (i32, i32)) {
        // A chunk that is never written back (unknown identifiers) counts as missing: a chest
        // paired across its border would give its stacks to a chunk that keeps its old file.
        let ready = |c: (i32, i32)| matches!(self.chunks.get(&c), Some(Some(c)) if !c.lossy);
        let Some(Some(c)) = self.chunks.get(&ch) else { return };
        let Some(tag) = c.root.get(FIELD) else { return };
        if !(-1..=1).all(|dx| (-1..=1).all(|dz| ready((ch.0 + dx, ch.1 + dz)))) {
            return;
        }
        let tag = tag.clone();
        if let Some(Some(c)) = self.chunks.get_mut(&ch) {
            remove(&mut c.root, FIELD);
        }
        let (x0, z0, min_y) = (ch.0 << 4, ch.1 << 4, self.dim.height.min_y);
        for i in 0..self.dim.height.sections {
            for &cell in marked_cells(&tag, i).unwrap_or_default() {
                if (0..4096).contains(&cell) {
                    let y = min_y + i as i32 * 16 + (cell >> 8);
                    self.take_neighbour_shapes([x0 + (cell & 15), y, z0 + ((cell >> 4) & 15)]);
                }
            }
        }
        let sides = sides(&tag);
        for (bit, (dx, dz)) in SIDES.into_iter().enumerate() {
            if sides & (1 << bit) == 0 {
                continue;
            }
            for z in side_cells(dz) {
                for y in min_y..self.top_y() {
                    for x in side_cells(dx) {
                        self.take_neighbour_shapes([x0 + x, y, z0 + z]);
                    }
                }
            }
        }
        self.schedule_neighbour_ticks(&tag);
    }

    /// The block at `p` reacts to its six neighbours, each reaction starting from the state the
    /// previous one gave; the last state is then placed (air: the block breaks and drops).
    fn take_neighbour_shapes(&mut self, p: P) {
        let old = self.get(p);
        // Air never reacts, and most of a border is air.
        if self.view().is_air(old) {
            return;
        }
        let (mut state, mut reaction) = (old, Reaction::of(self.state_name(old)));
        let mut swap_with = None;
        for dir in Dir::ALL {
            let np = rel(p, dir);
            let ns = self.get(np);
            let new = match reaction {
                Reaction::LeftAlone => state,
                Reaction::Usual => self.update_shape(state, p, dir, np, ns),
                Reaction::Stem => self.stem_joined_to_fruit(state, dir, ns),
                Reaction::Chest => match self.double_chest_halves(state, dir, ns) {
                    Some((half, other_half)) => {
                        self.set_block(np, other_half, PLACEMENT);
                        // Facing north or east, the halves lie the other way round from the old
                        // game's: the stacks change sides to keep their order on screen.
                        if matches!(self.view().facing(state), Dir::North | Dir::East) {
                            swap_with = Some(np);
                        }
                        half
                    }
                    None => state,
                },
            };
            if new != state {
                state = new;
                reaction = Reaction::of(self.state_name(state));
            }
        }
        self.update_or_destroy(old, state, p, PLACEMENT, 512);
        if let Some(other) = swap_with {
            self.swap_chest_stacks(p, other);
        }
    }

    /// Chest `s` and its neighbour `ns` towards `dir` as the two halves of a double chest: `None`
    /// unless both are single chests of the same kind facing the same way, side by side.
    fn double_chest_halves(&self, s: u32, dir: Dir, ns: u32) -> Option<(u32, u32)> {
        let v = self.view();
        let single = |s: u32| v.get(s, PropKey::Type) == Some("single");
        let facing = v.facing(s);
        if !dir.horizontal() || dir.axis() == facing.axis() || v.block(ns) != v.block(s) || v.facing(ns) != facing {
            return None;
        }
        let (half, other) = if dir == facing.clockwise() { ("left", "right") } else { ("right", "left") };
        (single(s) && single(ns)).then(|| (v.set(s, PropKey::Type, half), v.set(ns, PropKey::Type, other)))
    }

    /// Two chests exchange their stacks and nothing else (name, lock and sealed loot stay).
    fn swap_chest_stacks(&mut self, a: P, b: P) {
        let stacks = |p: P| {
            let be = self.be_get(p)?;
            matches!(be.get("id")?.as_str()?, "minecraft:chest" | "minecraft:trapped_chest")
                .then(|| list(be.get("Items")).to_vec())
        };
        let (Some(of_a), Some(of_b)) = (stacks(a), stacks(b)) else { return };
        for (p, items) in [(a, of_b), (b, of_a)] {
            if let Some(be) = self.be_get_mut(p) {
                set(be, "Items", Nbt::List(items));
            }
        }
    }

    /// Fully grown stem `s` attached to its own fruit `ns` lying towards `dir`, unchanged otherwise.
    /// (A fruit above or below is ignored; the game stops there, no attached stem points that way.)
    fn stem_joined_to_fruit(&self, s: u32, dir: Dir, ns: u32) -> u32 {
        let v = self.view();
        let fruit = self.state_name(s).strip_suffix("_stem");
        if !dir.horizontal() || v.get_int(s, PropKey::Age) != 7 || fruit != Some(self.state_name(ns)) {
            return s;
        }
        let attached = self.table().pair[v.block(s) as usize];
        v.set_dir(v.default_state(attached), PropKey::Facing, dir)
    }

    /// The ticks kept for the neighbours: one whose name is unknown or empty goes to the block or
    /// fluid actually there.
    fn schedule_neighbour_ticks(&mut self, tag: &Nbt) {
        for (name, p, delay, priority) in list(tag.get(BLOCK_TICKS)).iter().filter_map(neighbour_tick) {
            let named = self.table().block_id(name);
            let unnamed = named == u16::MAX || named == self.table().id.air;
            let block = if unnamed { self.state_block(self.get(p)) } else { named };
            self.schedule_tick_priority(p, block, delay, priority);
        }
        for (name, p, delay, priority) in list(tag.get(FLUID_TICKS)).iter().filter_map(neighbour_tick) {
            let name = crate::commands::args::id(name);
            let fluid = match FLUID_NAMES.iter().position(|n| *n == name) {
                Some(named @ 1..) => named as u32,
                _ => u32::from(self.fluid_at(p).type_id()),
            };
            if fluid == 0 || !self.is_loaded(p) {
                continue;
            }
            let (at, sub) = (self.time + i64::from(delay), self.bs.sub_tick);
            self.bs.sub_tick += 1;
            if self.bs.fluid_ticks.schedule(p, fluid, at, priority, sub) {
                self.mark_dirty(p);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blocks::probe::{Probe, state_string};
    use crate::player::Stack;

    /// Chunk of the flat test world the marks go to, and the height of the marked cells (second
    /// section from the bottom, all air).
    const CH: (i32, i32) = (5, 0);
    const Y: i32 = -40;

    /// The state `name` with `props`, written without any reaction, like a converted block.
    fn raw(p: &mut Probe, at: P, name: &str, props: &[(PropKey, &str)]) {
        let v = p.s.view();
        let state = props.iter().fold(v.default_state(p.s.table().block_id(name)), |s, &(k, value)| v.set(s, k, value));
        p.s.set_block(at, state, PLACEMENT | flag::SKIP_ON_PLACE);
    }

    /// `count` items `id` in slot 4 of the container at `pos`.
    fn put(p: &mut Probe, pos: P, id: &str, count: i32) {
        let mut slots = p.s.slots(pos);
        slots[4] = Some(Stack { id: id.to_owned(), count, components: None }.to_nbt(None));
        p.s.store_slots(pos, &slots);
    }

    fn at(p: &Probe, pos: P) -> String {
        state_string(&p.s, p.s.get(pos))
    }

    fn connects_east(p: &Probe, pos: P) -> bool {
        p.s.view().get_bool(p.s.get(pos), PropKey::East)
    }

    fn marks(sides: i8, cells: &[P], ticks: Vec<(String, Nbt)>) -> Nbt {
        let cells = cells.iter().map(|c| ((c[1] & 15) << 8) | ((c[2] & 15) << 4) | (c[0] & 15)).collect();
        let mut fields = vec![
            ("Sides".to_owned(), Nbt::Byte(sides)),
            ("Indices".to_owned(), Nbt::Compound(vec![("1".to_owned(), Nbt::IntArray(cells))])),
        ];
        fields.extend(ticks);
        Nbt::Compound(fields)
    }

    fn mark(p: &mut Probe, tag: Nbt) {
        let c = p.s.chunks.get_mut(&CH).and_then(Option::as_mut).expect("chunk");
        set(&mut c.root, FIELD, tag);
    }

    fn still_marked(p: &Probe) -> bool {
        p.s.chunks.get(&CH).and_then(Option::as_ref).expect("chunk").root.get(FIELD).is_some()
    }

    /// Marked blocks take the shape of their neighbours, once: a fence connects (across the chunk
    /// border on a marked side, corners apart), a torch without support breaks and drops, a grown
    /// stem joins its fruit, gravel does not fall. Unmarked blocks keep the shape they were
    /// converted with.
    #[test]
    fn marked_blocks_take_the_shape_of_their_neighbours() {
        let (mut p, dir) = crate::tests_g3f13::open("upgrade-shapes");
        let [inside, unmarked, side, corner] = [[82, Y, 2], [82, Y, 5], [95, Y, 7], [95, Y, 0]];
        for fence in [inside, unmarked, side, corner] {
            raw(&mut p, fence, "minecraft:oak_fence", &[]);
            raw(&mut p, rel(fence, Dir::East), "minecraft:stone", &[]);
        }
        let (torch, gravel, stem) = ([84, Y, 9], [86, Y, 9], [88, Y, 9]);
        raw(&mut p, torch, "minecraft:torch", &[]);
        raw(&mut p, gravel, "minecraft:gravel", &[]);
        raw(&mut p, rel(stem, Dir::Down), "minecraft:farmland", &[]);
        raw(&mut p, stem, "minecraft:pumpkin_stem", &[(PropKey::Age, "7")]);
        raw(&mut p, rel(stem, Dir::South), "minecraft:pumpkin", &[]);

        // Bit 2: the east side.
        mark(&mut p, marks(4, &[inside, torch, gravel, stem], Vec::new()));
        p.s.upgrade_marked_chunks(&[CH]);

        assert!(connects_east(&p, inside), "marked fence not connected");
        assert!(!connects_east(&p, unmarked), "unmarked fence updated");
        assert!(connects_east(&p, side), "fence of a marked side not connected to the next chunk");
        assert!(!connects_east(&p, corner), "a side does not cover its corners");
        assert_eq!(at(&p, torch), "minecraft:air");
        assert!(p.s.life.drops.iter().any(|d| d.stack.id == "minecraft:torch"), "the broken torch drops");
        assert_eq!(at(&p, stem), "minecraft:attached_pumpkin_stem[facing=south]");
        assert_eq!(at(&p, gravel), "minecraft:gravel");
        assert!(!p.s.has_scheduled_tick(gravel, p.s.table().block_id("minecraft:gravel")), "gravel about to fall");
        assert!(!still_marked(&p), "the update runs once");
        crate::tests_g3f13::finish(p, dir);
    }

    /// Each bit of `Sides` walks its own row or corner and nothing else.
    #[test]
    fn each_side_bit_walks_its_own_cells() {
        let (mut p, dir) = crate::tests_g3f13::open("upgrade-sides");
        // In the order of the bits: north, then clockwise.
        let fences =
            [[87, 0], [95, 0], [95, 7], [95, 15], [87, 15], [80, 15], [80, 7], [80, 0]].map(|[x, z]| [x, Y, z]);
        for (bit, marked) in fences.into_iter().enumerate() {
            for fence in fences {
                raw(&mut p, fence, "minecraft:oak_fence", &[]);
                raw(&mut p, rel(fence, Dir::East), "minecraft:stone", &[]);
            }
            mark(&mut p, marks((1u8 << bit) as i8, &[], Vec::new()));
            p.s.upgrade_marked_chunks(&[CH]);
            let connected: Vec<P> = fences.into_iter().filter(|&f| connects_east(&p, f)).collect();
            assert_eq!(connected, [marked], "bit {bit}");
        }
        crate::tests_g3f13::finish(p, dir);
    }

    /// The update waits for the eight neighbours, whichever arrives last.
    #[test]
    fn marked_chunk_waits_for_its_neighbours() {
        let (mut p, dir) = crate::tests_g3f13::open("upgrade-waits");
        let fence = [82, Y, 2];
        raw(&mut p, fence, "minecraft:oak_fence", &[]);
        raw(&mut p, rel(fence, Dir::East), "minecraft:stone", &[]);
        mark(&mut p, marks(0, &[fence], Vec::new()));
        let last = (CH.0 + 1, CH.1 + 1);
        let neighbour = p.s.chunks.remove(&last);
        p.s.upgrade_marked_chunks(&[CH]);
        assert!(!connects_east(&p, fence) && still_marked(&p), "updated without its neighbours");
        p.s.chunks.extend(neighbour.map(|c| (last, c)));
        p.s.upgrade_marked_chunks(&[last]);
        assert!(connects_east(&p, fence) && !still_marked(&p), "not updated when the last neighbour arrived");
        crate::tests_g3f13::finish(p, dir);
    }

    /// Single chests side by side become the halves of a double one, across a chunk border too;
    /// facing north or east they exchange their stacks, facing south they keep them. A trapped chest
    /// does not pair with a plain one.
    #[test]
    fn marked_chests_pair_up() {
        let (mut p, dir) = crate::tests_g3f13::open("upgrade-chests");
        let [north, south, mixed, east, border] = [[82, Y, 2], [82, Y, 5], [82, Y, 8], [86, Y, 2], [95, Y, 11]];
        for (first, side, facing, second_kind) in [
            (north, Dir::East, "north", "minecraft:chest"),
            (south, Dir::East, "south", "minecraft:chest"),
            (mixed, Dir::East, "north", "minecraft:trapped_chest"),
            (east, Dir::South, "east", "minecraft:chest"),
            (border, Dir::East, "north", "minecraft:chest"),
        ] {
            raw(&mut p, first, "minecraft:chest", &[(PropKey::Facing, facing)]);
            raw(&mut p, rel(first, side), second_kind, &[(PropKey::Facing, facing)]);
            put(&mut p, first, "minecraft:diamond", 3);
        }
        mark(&mut p, marks(0, &[north, rel(north, Dir::East), south, mixed, east, border], Vec::new()));
        p.s.upgrade_marked_chunks(&[CH]);

        let half = |pos: P| p.s.view().get(p.s.get(pos), PropKey::Type).map(str::to_owned);
        let halves = |first: P, side: Dir| [first, rel(first, side)].map(|pos| half(pos).unwrap_or_default());
        let diamonds = |first: P, side: Dir| {
            [first, rel(first, side)].map(|pos| p.s.be_item_counts(pos).iter().map(|i| i.1).sum::<i32>())
        };
        for (first, side) in [(north, Dir::East), (east, Dir::South), (border, Dir::East)] {
            assert_eq!(halves(first, side), ["left", "right"], "{first:?}");
            assert_eq!(diamonds(first, side), [0, 3], "{first:?}: the stacks change sides");
        }
        assert_eq!(halves(south, Dir::East), ["right", "left"]);
        assert_eq!(diamonds(south, Dir::East), [3, 0], "facing south, the stacks stay");
        assert_eq!(halves(mixed, Dir::East), ["single", "single"]);
        crate::tests_g3f13::finish(p, dir);
    }

    /// A chest whose loot is still sealed gives no stacks (those written beside its table do not
    /// count) and loses the ones it receives once its chunk is read again.
    #[test]
    fn sealed_chest_loses_the_stacks_it_receives() {
        let (mut p, dir) = crate::tests_g3f13::open("upgrade-sealed");
        let sealed = [82, Y, 2];
        let full = rel(sealed, Dir::East);
        for chest in [sealed, full] {
            raw(&mut p, chest, "minecraft:chest", &[(PropKey::Facing, "north")]);
        }
        put(&mut p, sealed, "minecraft:emerald", 1);
        put(&mut p, full, "minecraft:diamond", 3);
        let table = Nbt::String("minecraft:chests/simple_dungeon".to_owned());
        set(p.s.be_get_mut(sealed).expect("chest"), "LootTable", table.clone());
        mark(&mut p, marks(0, &[sealed], Vec::new()));
        p.s.upgrade_marked_chunks(&[CH]);
        assert_eq!(p.s.be_item_counts(sealed), [("minecraft:diamond".to_owned(), 3)]);
        assert!(p.s.be_item_counts(full).is_empty(), "the sealed chest gave stacks");

        p.s.upgrade_marked_chunks(&[CH]);
        assert!(p.s.be_item_counts(sealed).is_empty(), "stacks kept beside the sealed loot");
        assert_eq!(p.s.be_get(sealed).and_then(|be| be.get("LootTable")), Some(&table));
        crate::tests_g3f13::finish(p, dir);
    }

    fn tick(name: &str, pos: P, priority: Option<i32>) -> Nbt {
        let mut fields = vec![
            ("i".to_owned(), Nbt::String(name.to_owned())),
            ("x".to_owned(), Nbt::Int(pos[0])),
            ("y".to_owned(), Nbt::Int(pos[1])),
            ("z".to_owned(), Nbt::Int(pos[2])),
            ("t".to_owned(), Nbt::Int(6)),
        ];
        fields.extend(priority.map(|p| ("p".to_owned(), Nbt::Int(p))));
        Nbt::Compound(fields)
    }

    /// Ticks kept for the neighbours are scheduled there, an unknown name for the block or fluid in
    /// place; an entry without its priority is left out.
    #[test]
    fn ticks_of_neighbouring_chunks_are_scheduled() {
        let (mut p, dir) = crate::tests_g3f13::open("upgrade-ticks");
        let [unknown, named, incomplete, water] = [[96, Y, 2], [96, Y, 4], [96, Y, 6], [96, Y, 8]];
        for pos in [unknown, named, incomplete] {
            raw(&mut p, pos, "minecraft:stone", &[]);
        }
        raw(&mut p, water, "minecraft:water", &[]);
        let blocks = vec![
            tick("minecraft:not_a_block", unknown, Some(9)),
            tick("minecraft:repeater", named, Some(0)),
            tick("minecraft:stone", incomplete, None),
        ];
        let ticks = vec![
            (BLOCK_TICKS.to_owned(), Nbt::List(blocks)),
            (FLUID_TICKS.to_owned(), Nbt::List(vec![tick("minecraft:empty", water, Some(0))])),
        ];
        mark(&mut p, marks(0, &[], ticks));
        p.s.upgrade_marked_chunks(&[CH]);

        let id = |name: &str| u32::from(p.s.table().block_id(name));
        let due = p.s.time + 6;
        let blocks: Vec<(P, u32, i64, i8)> =
            p.s.bs.block_ticks.chunk_ticks((6, 0)).iter().map(|t| (t.pos, t.kind, t.at, t.priority)).collect();
        assert_eq!(blocks, [(unknown, id("minecraft:stone"), due, 3), (named, id("minecraft:repeater"), due, 0)]);
        let fluids: Vec<(P, u32, i64)> =
            p.s.bs.fluid_ticks.chunk_ticks((6, 0)).iter().map(|t| (t.pos, t.kind, t.at)).collect();
        assert_eq!(fluids, [(water, 1, due)]);
        crate::tests_g3f13::finish(p, dir);
    }

    /// The signs the game leaves alone, and those it forgets.
    #[test]
    fn listed_signs_are_left_alone() {
        for name in
            ["oak_sign", "dark_oak_wall_sign", "pale_oak_hanging_sign", "poplar_wall_hanging_sign", "cherry_sign"]
        {
            assert!(Reaction::of(&format!("minecraft:{name}")) == Reaction::LeftAlone, "{name}");
        }
        for name in ["cherry_wall_sign", "mangrove_sign", "bamboo_hanging_sign", "crimson_wall_sign"] {
            assert!(Reaction::of(&format!("minecraft:{name}")) == Reaction::Usual, "{name}");
        }
    }

    /// Written while still waiting: only the lists of the world's own sections with something in
    /// them; nothing marked (an empty list still counts as a mark), no field, ticks lost.
    #[test]
    fn waiting_marks_are_written_like_the_game() {
        let saved = |fields: Vec<(&str, Nbt)>| {
            let tag = Nbt::Compound(fields.into_iter().map(|(k, v)| (k.to_owned(), v)).collect());
            let mut root = Nbt::Compound(vec![(FIELD.to_owned(), tag)]);
            to_disk(&mut root, 24);
            root.get(FIELD).cloned()
        };
        let lists = |l: &[(&str, &[i32])]| {
            Nbt::Compound(l.iter().map(|&(k, cells)| (k.to_owned(), Nbt::IntArray(cells.to_vec()))).collect())
        };
        let ticks = || Nbt::List(vec![tick("minecraft:water", [0, 0, 0], Some(0))]);

        let got = saved(vec![
            ("Sides", Nbt::Byte(-128)),
            ("Indices", lists(&[("4", &[]), ("5", &[7, 9]), ("24", &[1]), ("x", &[2])])),
            (BLOCK_TICKS, Nbt::List(Vec::new())),
            (FLUID_TICKS, ticks()),
        ])
        .expect("marks left");
        assert_eq!(got.get("Sides"), Some(&Nbt::Byte(-128)));
        assert_eq!(got.get("Indices"), Some(&lists(&[("5", &[7, 9])])));
        assert_eq!(got.get(BLOCK_TICKS), None);
        assert_eq!(got.get(FLUID_TICKS), Some(&ticks()));

        let empty_list = saved(vec![("Sides", Nbt::Byte(0)), ("Indices", lists(&[("4", &[])]))]);
        assert_eq!(empty_list, Some(Nbt::Compound(vec![("Sides".to_owned(), Nbt::Byte(0))])));
        let only_ticks = saved(vec![("Sides", Nbt::Byte(0)), ("Indices", lists(&[])), (FLUID_TICKS, ticks())]);
        assert_eq!(only_ticks, None);
    }
}
