//! Rule 1496: the distance of every leaf block to the nearest log.

use std::borrow::Cow;

use super::chunk::side_of;
use crate::ranges::packed::{bits_for, pack_straddling, unpack_straddling};
use crate::ranges::*;

pub(crate) const RULES: &[Rule] = &[fallible_rule(1496, 0, Kind::Chunk, distances_of_leaves)];

/// Blocks of a section.
const SIZE: usize = 4096;

const WOODS: [&str; 6] = ["acacia", "birch", "dark_oak", "jungle", "oak", "spruce"];

/// What the rule sees of a block state.
#[derive(Clone, Copy, PartialEq)]
enum Block {
    Leaves { wood: usize, persistent: bool, distance: u8 },
    Log,
    Other,
}

impl Block {
    fn of(state: &Nbt) -> Block {
        let name = text_or(state, "Name", "").strip_prefix("minecraft:").unwrap_or_default();
        let wood = |name: &str, kind: &str| {
            let wood = name.strip_suffix(kind)?;
            WOODS.iter().position(|known| *known == wood)
        };
        if let Some(wood) = wood(name, "_leaves") {
            let decayable = state.get("Properties").map_or("", |properties| text_or(properties, "decayable", ""));
            return Block::Leaves { wood, persistent: decayable == "false", distance: 7 };
        }
        // Not `stripped_oak_bark`, which the game forgets.
        let log = wood(name.strip_prefix("stripped_").unwrap_or(name), "_log").or_else(|| wood(name, "_bark"));
        if log.is_some() { Block::Log } else { Block::Other }
    }

    /// The new state of leaves.
    fn state(self) -> Option<Nbt> {
        let Block::Leaves { wood, persistent, distance } = self else { return None };
        let persistent = if persistent { "true" } else { "false" };
        let properties = [("persistent", text(persistent)), ("distance", text(distance.to_string()))];
        let name = text(format!("minecraft:{}_leaves", WOODS[wood]));
        Some(compound([("Name", name), ("Properties", compound(properties))]))
    }
}

/// A section with leaves or logs in its palette.
struct Section {
    /// Its number, and its place in the list of the chunk.
    y: i32,
    place: usize,
    palette: Vec<Block>,
    /// The index in the palette of each block.
    blocks: Vec<u32>,
}

impl Section {
    /// `None` when there is neither in its palette.
    fn read(section: &Nbt, place: usize) -> Result<Option<Section>, &'static str> {
        let Some(Nbt::List(states)) = section.get("Palette") else { return Ok(None) };
        let palette: Vec<Block> = states.iter().map(Block::of).collect();
        if palette.iter().all(|block| *block == Block::Other) {
            return Ok(None);
        }
        let words = section.get("BlockStates").and_then(longs).unwrap_or_default();
        let bits = bits_for(palette.len(), 4);
        if words.len() != 64 * bits as usize {
            return Err("block states of another length than the section");
        }
        Ok(Some(Section { y: section_number(section), place, palette, blocks: unpack_straddling(&words, bits, SIZE) }))
    }

    /// The block at `index`; `None` when its index is out of the palette.
    fn block(&self, index: usize) -> Option<Block> {
        self.palette.get(self.blocks[index] as usize).copied()
    }

    /// Brings leaves at `distance` of a log, `false` when they were as near, or are no leaves.
    fn bring_nearer(&mut self, index: usize, distance: u8) -> bool {
        let Some(Block::Leaves { wood, persistent, distance: known }) = self.block(index) else { return false };
        if known <= distance {
            return false;
        }
        let leaves = Block::Leaves { wood, persistent, distance };
        let entry = self.palette.iter().position(|block| *block == leaves).unwrap_or_else(|| {
            self.palette.push(leaves);
            self.palette.len() - 1
        });
        self.blocks[index] = entry as u32;
        true
    }

    fn write(self, section: &mut Nbt) {
        let words = pack_straddling(&self.blocks, bits_for(self.palette.len(), 4));
        set(section, "BlockStates", Nbt::LongArray(words));
        let Some(states) = list_mut(section, "Palette") else { return };
        for (entry, block) in self.palette.into_iter().enumerate() {
            let Some(leaves) = block.state() else { continue };
            match states.get_mut(entry) {
                Some(old) => *old = leaves,
                None => states.push(leaves),
            }
        }
    }
}

fn section_number(section: &Nbt) -> i32 {
    int_or(section, "Y", 0)
}

/// The numbers of an array, or of a list of nothing else; `None` for anything else.
fn longs(value: &Nbt) -> Option<Cow<'_, [i64]>> {
    match value {
        Nbt::LongArray(longs) => Some(Cow::Borrowed(longs)),
        Nbt::IntArray(ints) => Some(ints.iter().map(|&number| i64::from(number)).collect()),
        Nbt::ByteArray(bytes) => Some(bytes.iter().map(|&number| i64::from(number as i8)).collect()),
        Nbt::List(items) => items.iter().map(as_i64).collect(),
        _ => None,
    }
}

/// The blocks around one: x, y, z.
const AROUND: [[i32; 3]; 6] = [[-1, 0, 0], [1, 0, 0], [0, -1, 0], [0, 1, 0], [0, 0, -1], [0, 0, 1]];

/// 1496: leaves get their distance to the nearest log, through other leaves and within the chunk, 7
/// from 7 blocks on, and say whether they stay without one. Those on a side of the chunk are left
/// for the game to update, with the blocks of the next one.
fn distances_of_leaves(chunk: &mut Nbt, _: &Step<'_>) -> Fixed {
    let Some(level) = field_mut(chunk, "Level") else { return Ok(()) };
    let Some(list) = list_mut(level, "Sections") else { return Ok(()) };
    let mut numbers: Vec<i32> = list.iter().map(section_number).collect();
    numbers.sort_unstable();
    if numbers.windows(2).any(|pair| pair[0] == pair[1]) {
        return Err("two sections at the same height");
    }
    let mut sections = Vec::new();
    for (place, section) in list.iter().enumerate() {
        sections.extend(Section::read(section, place)?);
    }

    let mut sides = 0;
    // Positions in the chunk (`y * 256 + z * 16 + x`), first those of the logs.
    let mut reached: Vec<i32> = Vec::new();
    for number in in_table_order(&numbers, (numbers.len() * 4).div_ceil(3).next_power_of_two().max(2)) {
        let Some(section) = sections.iter().find(|section| section.y == number) else { continue };
        for index in 0..SIZE {
            match section.block(index) {
                Some(Block::Log) => reached.push((number << 12) | index as i32),
                Some(Block::Leaves { .. }) => sides |= side_of(index),
                _ => {}
            }
        }
    }
    for distance in 1..7 {
        let mut next = Vec::new();
        for position in in_table_order(&reached, 32) {
            let block = [position & 15, (position >> 8) & 255, (position >> 4) & 15];
            for step in AROUND {
                let [x, y, z] = [0, 1, 2].map(|axis: usize| block[axis] + step[axis]);
                if !(0..16).contains(&x) || !(0..256).contains(&y) || !(0..16).contains(&z) {
                    continue;
                }
                let position = (y << 8) | (z << 4) | x;
                let section = sections.iter_mut().find(|section| section.y == y >> 4);
                if section.is_some_and(|section| section.bring_nearer((position & 4095) as usize, distance)) {
                    next.push(position);
                }
            }
        }
        reached = next;
    }

    for section in sections {
        if let Some(saved) = list.get_mut(section.place) {
            section.write(saved);
        }
    }
    if sides != 0
        && let Some(upgrade) = child_mut(level, "UpgradeData")
    {
        let sides = int_or(upgrade, "Sides", 0) as u8 | sides;
        set(upgrade, "Sides", Nbt::Byte(sides as i8));
    }
    Ok(())
}

/// The order the game walks these numbers in, each there once: the one of its hash table, with
/// `places` places at first and doubled past three quarters full. 0 comes first, then the table
/// from its end. The palettes get their new entries in this order.
fn in_table_order(numbers: &[i32], places: usize) -> Vec<i32> {
    let mut table = vec![0; places];
    for (before, &number) in numbers.iter().enumerate() {
        put_in_table(&mut table, number);
        if before * 4 >= table.len() * 3 {
            let full = std::mem::take(&mut table);
            table = vec![0; full.len() * 2];
            full.iter().rev().for_each(|&number| put_in_table(&mut table, number));
        }
    }
    let zero = numbers.iter().filter(|number| **number == 0);
    zero.chain(table.iter().rev().filter(|number| **number != 0)).copied().collect()
}

/// Puts a number in the first free place from the one its hash gives; 0 is a free place.
fn put_in_table(table: &mut [i32], number: i32) {
    let last = table.len() - 1;
    let hash = (number as u32).wrapping_mul(0x9E37_79B9);
    let mut place = (hash ^ (hash >> 16)) as usize & last;
    while table[place] != 0 {
        place = (place + 1) & last;
    }
    table[place] = number;
}
