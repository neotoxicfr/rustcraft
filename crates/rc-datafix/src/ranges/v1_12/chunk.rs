//! Rules 1451.1 and 1466 on chunks: numbered blocks become states in palettes, then the biomes,
//! the ticks and the status take the form of a chunk still in progress.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::iter::repeat;

use crate::ranges::packed::{bits_for, pack_straddling};
use crate::ranges::*;
use crate::tables::{Tables, tables};

pub(crate) const RULES: &[Rule] = &[
    fallible_rule(1451, 1, Kind::Chunk, numbers_to_palettes).layouts(&[Kind::Chunk]).whole(),
    // The first rule of the step adds a block entity to the map, and fails on one whose identifier
    // has left it (a flower pot or a note block without its block): so does writing the chunk out.
    fallible_rule(1466, 0, Kind::Chunk, into_progress).nth(1).layouts(&[Kind::Chunk]).whole(),
];

/// Blocks of a section.
const SIZE: usize = 4096;

/// The numbers of an array, or of a list of nothing else, cut to their low 8 bits; `None` for
/// anything else.
fn bytes(value: &Nbt) -> Option<Cow<'_, [u8]>> {
    match value {
        Nbt::ByteArray(bytes) => Some(Cow::Borrowed(bytes)),
        Nbt::IntArray(ints) => Some(ints.iter().map(|&number| number as u8).collect()),
        Nbt::LongArray(longs) => Some(longs.iter().map(|&number| number as u8).collect()),
        Nbt::List(items) => items.iter().map(|item| as_i32(item).map(|number| number as u8)).collect(),
        _ => None,
    }
}

/// The bit of the side, or corner, of the chunk where a block of a section is, clockwise from the
/// north side; 0 inside the chunk. The block's index is `y * 256 + z * 16 + x`.
pub(super) fn side_of(index: usize) -> u8 {
    match (index & 15, (index >> 4) & 15) {
        (0, 0) => 128,
        (15, 0) => 2,
        (_, 0) => 1,
        (0, 15) => 32,
        (15, 15) => 8,
        (_, 15) => 16,
        (0, _) => 64,
        (15, _) => 4,
        _ => 0,
    }
}

// ---- 1451.1: states and palettes ----

/// 1451.1: the blocks of each section, a number and 4 bits of data, become indices into a palette
/// of states. Some get their state from the block above or below, or from their block entity; the
/// ones that depend on their neighbours in another way are listed in `UpgradeData`, to be updated
/// in the game.
fn numbers_to_palettes(chunk: &mut Nbt, _: &Step<'_>) -> Fixed {
    let Some(level) = field_mut(chunk, "Level") else { return Ok(()) };
    let Some(sections) = field_mut(level, "Sections") else { return Ok(()) };
    array_to_list(sections);
    let Nbt::List(sections) = sections else { return Ok(()) };
    let old_sections = std::mem::take(sections);
    let block_entities = if let Some(Nbt::List(list)) = remove(level, "TileEntities") { list } else { Vec::new() };
    let mut blocks = ChunkBlocks {
        tables: tables().ok_or("no table of the old block states")?,
        sections: Default::default(),
        block_entities: BlockEntities::of(block_entities),
        from_alpha: bool_or(level, "convertedFromAlphaFormat", false),
    };
    let mut sides = 0;
    for old in old_sections {
        let y = usize::try_from(int_or(&old, "Y", 0)).unwrap_or(usize::MAX);
        let section = Section::read(old, blocks.tables, &mut sides)?;
        // Of two sections at the same height, the last one stays.
        *blocks.sections.get_mut(y).ok_or("a section out of the chunk")? = Some(section);
    }
    blocks.correct();

    let mut sections = Vec::new();
    let mut to_update = compound([]);
    for (y, section) in blocks.sections.into_iter().enumerate() {
        let Some(mut section) = section else { continue };
        set(&mut to_update, &y.to_string(), Nbt::IntArray(std::mem::take(&mut section.to_update)));
        sections.push(section.write(blocks.tables));
    }
    let block_entities: Vec<Nbt> = blocks.block_entities.list.into_iter().flatten().collect();
    if !block_entities.is_empty() {
        set(level, "TileEntities", Nbt::List(block_entities));
    }
    set(level, "Sections", Nbt::List(sections));
    set(level, "UpgradeData", compound([("Sides", Nbt::Byte(sides as i8)), ("Indices", to_update)]));
    Ok(())
}

/// Numbers of the blocks corrected by the block above or below, or by their block entity.
const CORRECTED: [i32; 18] = [2, 3, 25, 26, 64, 71, 86, 110, 140, 144, 175, 176, 177, 193, 194, 195, 196, 197];

/// Numbers of the blocks to update in the game: note block, bed, fire, stairs, chests, redstone
/// wire, fences and their gates, repeaters, bars and panes, vine, tripwire, wall, chorus plant.
const UPDATED: [i32; 42] = [
    25, 26, 51, 53, 54, 55, 67, 85, 93, 94, 101, 102, 106, 107, 108, 109, 113, 114, 128, 132, 134, 135, 136, 139, 146,
    156, 160, 163, 164, 180, 183, 184, 185, 186, 187, 188, 189, 190, 191, 192, 199, 203,
];

const AIR: &str = "minecraft:air";

/// What the table names a head, until its block entity says which one it is.
const UNKNOWN_HEAD: &str = "%%FILTER_ME%%";

/// The colors, by the `color` of a bed.
const COLORS: &[&str] = &[
    "white",
    "orange",
    "magenta",
    "light_blue",
    "yellow",
    "lime",
    "pink",
    "gray",
    "light_gray",
    "cyan",
    "purple",
    "blue",
    "brown",
    "green",
    "red",
    "black",
];

/// The heads, by their `SkullType`: whose, and the word for it.
const HEADS: &[(&str, &str)] = &[
    ("skeleton", "skull"),
    ("wither_skeleton", "skull"),
    ("zombie", "head"),
    ("player", "head"),
    ("creeper", "head"),
    ("dragon", "head"),
];

fn block_state(name: impl Into<String>, properties: &[(&'static str, &str)]) -> Nbt {
    let mut state = compound([("Name", text(name))]);
    if !properties.is_empty() {
        set(&mut state, "Properties", compound(properties.iter().map(|&(property, value)| (property, text(value)))));
    }
    state
}

fn name_of(state: &Nbt) -> &str {
    text_or(state, "Name", "")
}

fn property<'a>(state: &'a Nbt, name: &str) -> &'a str {
    state.get("Properties").map_or("", |properties| text_or(properties, name, ""))
}

/// A state of a palette, by where it comes from: a palette has one entry per source met, even when
/// two of them give the same state.
#[derive(PartialEq)]
enum Source {
    /// An entry of the table of the old blocks.
    Table(u16),
    Corrected(Nbt),
}

impl Source {
    fn state<'a>(&'a self, tables: &'a Tables) -> &'a Nbt {
        match self {
            Source::Table(entry) => tables.state(*entry),
            Source::Corrected(state) => state,
        }
    }
}

struct Section {
    /// Its other fields; all of them when it had no blocks.
    fields: Nbt,
    /// Empty when it had no blocks.
    palette: Vec<Source>,
    /// Where the state of each block is in the palette; empty when it had no blocks.
    blocks: Vec<u32>,
    /// The indices of the blocks to correct by block number, in the order they were met.
    to_correct: Vec<(i32, Vec<usize>)>,
    to_update: Vec<i32>,
}

impl Section {
    /// Finds the state of each block by its number. A block to update on a side of the chunk sets
    /// the bit of this side in `sides`, the others are listed.
    fn read(fields: Nbt, tables: &Tables, sides: &mut u8) -> Result<Section, &'static str> {
        let mut section = Section {
            fields,
            palette: Vec::new(),
            blocks: Vec::with_capacity(SIZE),
            to_correct: Vec::new(),
            to_update: Vec::new(),
        };
        let Some(numbers) = remove(&mut section.fields, "Blocks") else { return Ok(section) };
        let numbers = bytes(&numbers).filter(|numbers| numbers.len() >= SIZE).ok_or("a section without its blocks")?;
        let data = half_bytes(remove(&mut section.fields, "Data"))?;
        let extension = half_bytes(remove(&mut section.fields, "Add"))?;
        // The game's palettes start with an air of their own, that no block uses.
        section.palette.push(Source::Corrected(block_state(AIR, &[])));
        for (index, &number) in numbers.iter().take(SIZE).enumerate() {
            let block = (half_byte(&extension, index) << 8) | i32::from(number);
            if CORRECTED.contains(&block) {
                match section.to_correct.iter_mut().find(|(known, _)| *known == block) {
                    Some((_, indices)) => indices.push(index),
                    None => section.to_correct.push((block, vec![index])),
                }
            }
            if UPDATED.contains(&block) {
                match side_of(index) {
                    0 => section.to_update.push(index as i32),
                    side => *sides |= side,
                }
            }
            section.put(index, Source::Table(tables.entry((block << 4) | half_byte(&data, index))));
        }
        Ok(section)
    }

    /// Gives the block at `index`, or the next one while they are read, its state.
    fn put(&mut self, index: usize, source: Source) {
        let entry = self.palette.iter().position(|known| *known == source).unwrap_or_else(|| {
            self.palette.push(source);
            self.palette.len() - 1
        }) as u32;
        match self.blocks.get_mut(index) {
            Some(block) => *block = entry,
            None => self.blocks.push(entry),
        }
    }

    fn write(self, tables: &Tables) -> Nbt {
        let mut section = self.fields;
        if self.palette.is_empty() {
            return section;
        }
        let written = |source: &Source| {
            let state = source.state(tables);
            if name_of(state) == UNKNOWN_HEAD { block_state(AIR, &[]) } else { state.clone() }
        };
        set(&mut section, "Palette", Nbt::List(self.palette.iter().map(written).collect()));
        let words = pack_straddling(&self.blocks, bits_for(self.palette.len(), 4));
        set(&mut section, "BlockStates", Nbt::LongArray(words));
        section
    }
}

/// The 4 bits each block has in a field of its section; zeros when it is not a list of numbers.
fn half_bytes(field: Option<Nbt>) -> Result<Vec<u8>, &'static str> {
    match field.as_ref().and_then(bytes) {
        None => Ok(vec![0; SIZE / 2]),
        Some(bytes) if bytes.len() == SIZE / 2 => Ok(bytes.into_owned()),
        Some(_) => Err("4 bits per block of another length than the section"),
    }
}

/// The even index comes in the low half of the byte.
fn half_byte(bytes: &[u8], index: usize) -> i32 {
    i32::from((bytes[index / 2] >> (index % 2 * 4)) & 15)
}

/// The block entities of a chunk, in the order they are written back in.
#[derive(Default)]
struct BlockEntities {
    list: Vec<Option<Nbt>>,
    /// Where the one at each position is in the list.
    places: BTreeMap<i32, usize>,
}

impl BlockEntities {
    /// Of two at the same position, the last one stays, in the place of the first.
    fn of(list: Vec<Nbt>) -> BlockEntities {
        let mut kept = BlockEntities::default();
        for entity in list {
            let axis = |name: &str| int_or(&entity, name, 0);
            let position = (axis("y") << 8) | ((axis("z") & 15) << 4) | (axis("x") & 15);
            let place = *kept.places.entry(position).or_insert(kept.list.len());
            match kept.list.get_mut(place) {
                Some(first) => *first = Some(entity),
                None => kept.list.push(Some(entity)),
            }
        }
        kept
    }

    fn get(&self, position: i32) -> Option<&Nbt> {
        self.list.get(*self.places.get(&position)?)?.as_ref()
    }

    /// Takes one out of the chunk.
    fn take(&mut self, position: i32) -> Option<Nbt> {
        let place = *self.places.get(&position)?;
        self.list.get_mut(place)?.take()
    }
}

/// From a block to the one above.
const ABOVE: i32 = 256;

/// The blocks of a chunk, once each has the state its number gives. A position is `y * 256 +
/// z * 16 + x`, `y` from 0 to 255.
struct ChunkBlocks<'a> {
    tables: &'a Tables,
    sections: [Option<Section>; 16],
    block_entities: BlockEntities,
    /// The chunk comes from the format before the regions: the upper halves of its doors say
    /// nothing.
    from_alpha: bool,
}

impl ChunkBlocks<'_> {
    /// The state of a block, `None` out of the chunk and in a section without blocks.
    fn state(&self, position: i32) -> Option<&Nbt> {
        let section = self.sections.get(usize::try_from(position >> 12).ok()?)?.as_ref()?;
        let entry = *section.blocks.get((position & 4095) as usize)?;
        Some(section.palette.get(entry as usize)?.state(self.tables))
    }

    fn name(&self, position: i32) -> &str {
        self.state(position).map_or("", name_of)
    }

    fn put(&mut self, position: i32, state: Nbt) {
        let Ok(y) = usize::try_from(position >> 12) else { return };
        if let Some(Some(section)) = self.sections.get_mut(y) {
            section.put((position & 4095) as usize, Source::Corrected(state));
        }
    }

    /// Corrects the blocks to correct, from the lowest section up. Each correction sees the
    /// results of the ones before.
    fn correct(&mut self) {
        for y in 0..self.sections.len() {
            let Some(section) = &mut self.sections[y] else { continue };
            for (block, indices) in std::mem::take(&mut section.to_correct) {
                for index in indices {
                    let position = ((y << 12) | index) as i32;
                    let state = match block {
                        2 | 3 | 110 => self.ground(position),
                        25 => self.block_entities.take(position).map(|entity| note_block(&entity)),
                        26 => self.bed(position),
                        86 => self.pumpkin(position),
                        140 => self.block_entities.take(position).map(|entity| flower_pot(&entity)),
                        144 => self.head(position),
                        175 => self.double_plant(position),
                        176 | 177 => self.banner(position),
                        _ => {
                            self.door(position);
                            None
                        }
                    };
                    if let Some(state) = state {
                        self.put(position, state);
                    }
                }
            }
        }
    }

    /// Grass, podzol and mycelium under a layer of snow.
    fn ground(&self, position: i32) -> Option<Nbt> {
        let name = self.name(position);
        let covered = matches!(name, "minecraft:grass_block" | "minecraft:podzol" | "minecraft:mycelium")
            && self.name(position + ABOVE) == "minecraft:snow";
        covered.then(|| block_state(name, &[("snowy", "true")]))
    }

    fn bed(&self, position: i32) -> Option<Nbt> {
        let color = int_or(self.block_entities.get(position)?, "color", 0);
        let color = COLORS.get(usize::try_from(color).ok()?).filter(|color| **color != "red")?;
        let state = self.state(position)?;
        let same = ["facing", "occupied", "part"].map(|name| (name, property(state, name)));
        Some(block_state(format!("minecraft:{color}_bed"), &same))
    }

    /// A pumpkin on the ground it grows on has no face.
    fn pumpkin(&self, position: i32) -> Option<Nbt> {
        let grown = matches!(self.name(position - ABOVE), "minecraft:grass_block" | "minecraft:dirt");
        grown.then(|| block_state("minecraft:pumpkin", &[]))
    }

    /// The upper half of a double plant is of the kind of the block below.
    fn double_plant(&self, position: i32) -> Option<Nbt> {
        let below = self.name(position - ABOVE);
        let of_plant = property(self.state(position)?, "half") == "upper"
            && matches!(
                below,
                "minecraft:sunflower"
                    | "minecraft:lilac"
                    | "minecraft:tall_grass"
                    | "minecraft:large_fern"
                    | "minecraft:rose_bush"
                    | "minecraft:peony"
            );
        of_plant.then(|| block_state(below, &[("half", "upper")]))
    }

    /// A head on a wall is turned as its block was, one on the floor as its block entity says.
    fn head(&self, position: i32) -> Option<Nbt> {
        let entity = self.block_entities.get(position)?;
        let facing = property(self.state(position)?, "facing");
        let kind = int_or(entity, "SkullType", 0);
        let known = if matches!(facing, "up" | "down") {
            // The game looks for both numbers written one after the other: kind 11 turned by 2 is
            // also kind 1 turned by 12.
            let numbers = format!("{kind}{}", int_or(entity, "Rot", 0));
            let (kind, turned) = numbers.split_at(1);
            let head = kind.parse::<usize>().ok().and_then(|kind| HEADS.get(kind));
            head.filter(|_| (0..16).any(|rotation: i32| rotation.to_string() == turned))
                .map(|(whose, head)| block_state(format!("minecraft:{whose}_{head}"), &[("rotation", turned)]))
        } else {
            let head = usize::try_from(kind).ok().and_then(|kind| HEADS.get(kind));
            head.map(|(whose, head)| block_state(format!("minecraft:{whose}_wall_{head}"), &[("facing", facing)]))
        };
        Some(known.unwrap_or_else(|| block_state("minecraft:skeleton_wall_skull", &[("facing", "north")])))
    }

    fn banner(&self, position: i32) -> Option<Nbt> {
        // Numbered the other way round. A white one is as the table says.
        let base = int_or(self.block_entities.get(position)?, "Base", 0);
        let color = COLORS.iter().skip(1).rev().nth(usize::try_from(base).ok()?)?;
        let state = self.state(position)?;
        Some(match property(state, "rotation") {
            "" => block_state(format!("minecraft:{color}_wall_banner"), &[("facing", property(state, "facing"))]),
            rotation => block_state(format!("minecraft:{color}_banner"), &[("rotation", rotation)]),
        })
    }

    /// Each half of a door held a part of the state both have from now on.
    fn door(&mut self, position: i32) {
        let (Some(lower), Some(upper)) = (self.state(position), self.state(position + ABOVE)) else { return };
        if property(lower, "half") != "lower" || name_of(lower) != name_of(upper) {
            return;
        }
        let (hinge, powered) =
            if self.from_alpha { ("left", "false") } else { (property(upper, "hinge"), property(upper, "powered")) };
        let (facing, open) = (property(lower, "facing"), property(lower, "open"));
        let half = |half: &str| {
            let state = [("facing", facing), ("half", half), ("hinge", hinge), ("open", open), ("powered", powered)];
            block_state(name_of(lower), &state)
        };
        let (lower, upper) = (half("lower"), half("upper"));
        self.put(position, lower);
        self.put(position + ABOVE, upper);
    }
}

fn note_block(entity: &Nbt) -> Nbt {
    let powered = if bool_or(entity, "powered", false) { "true" } else { "false" };
    let note = int_or(entity, "note", 0).clamp(0, 24).to_string();
    block_state("minecraft:note_block", &[("powered", powered), ("note", note.as_str())])
}

fn flower_pot(entity: &Nbt) -> Nbt {
    let plant = potted(text_or(entity, "Item", ""), int_or(entity, "Data", 0));
    block_state(plant.map_or("minecraft:flower_pot".to_owned(), |plant| format!("minecraft:potted_{plant}")), &[])
}

/// The name in a pot of an old item and its data.
fn potted(item: &str, data: i32) -> Option<&'static str> {
    let plants: &[&str] = match item {
        "minecraft:red_flower" => &[
            "poppy",
            "blue_orchid",
            "allium",
            "azure_bluet",
            "red_tulip",
            "orange_tulip",
            "white_tulip",
            "pink_tulip",
            "oxeye_daisy",
        ],
        "minecraft:sapling" => {
            &["oak_sapling", "spruce_sapling", "birch_sapling", "jungle_sapling", "acacia_sapling", "dark_oak_sapling"]
        }
        "minecraft:yellow_flower" => &["dandelion"],
        "minecraft:red_mushroom" => &["red_mushroom"],
        "minecraft:brown_mushroom" => &["brown_mushroom"],
        "minecraft:deadbush" => &["dead_bush"],
        "minecraft:cactus" => &["cactus"],
        "minecraft:tallgrass" if data == 2 => return Some("fern"),
        _ => &[],
    };
    plants.get(usize::try_from(data).ok()?).copied()
}

// ---- 1466: a chunk in progress ----

/// 1466: biomes become ints, 256 of them; the ticks of blocks, lists of positions by section; and
/// the two flags of the old generation, a status.
fn into_progress(chunk: &mut Nbt, _: &Step<'_>) -> Fixed {
    let Some(level) = field_mut(chunk, "Level") else { return Ok(()) };
    let biomes: Option<Vec<i32>> = level
        .get("Biomes")
        .and_then(bytes)
        .map(|biomes| biomes.iter().map(|&biome| i32::from(biome)).chain(repeat(0)).take(256).collect());
    if let Some(biomes) = biomes {
        set(level, "Biomes", Nbt::IntArray(biomes));
    }
    if let Some(ticks) = field_mut(level, "TileTicks") {
        array_to_list(ticks);
        if let Nbt::List(ticks) = ticks {
            let ticks = ticks_by_section(ticks)?;
            remove(level, "TileTicks");
            set(level, "ToBeTicked", ticks);
        }
    }
    let status = if !bool_or(level, "TerrainPopulated", false) {
        "carved"
    } else if bool_or(level, "LightPopulated", true) {
        "mobs_spawned"
    } else {
        "decorated"
    };
    set(level, "Status", text(status));
    set(level, "hasLegacyStructureData", Nbt::Byte(1));
    Ok(())
}

/// The position of each tick in its section, for the 16 sections. What the tick was for is lost.
fn ticks_by_section(ticks: &[Nbt]) -> Result<Nbt, &'static str> {
    let mut sections = vec![Vec::new(); 16];
    for tick in ticks {
        let [x, y, z] = ["x", "y", "z"].map(|axis| int_or(tick, axis, 0));
        let section = usize::try_from(y >> 4).ok().and_then(|y| sections.get_mut(y));
        let section = section.ok_or("a tick out of the chunk")?;
        section.push(Nbt::Short(((x & 15) | ((y & 15) << 4) | ((z & 15) << 8)) as i16));
    }
    Ok(Nbt::List(sections.into_iter().map(Nbt::List).collect()))
}
