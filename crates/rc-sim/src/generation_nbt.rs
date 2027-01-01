//! Generation chunks ↔ disk and server (`anvil-world.md` § 4, `generation-decoration.md` § 1):
//! decoration chunk (flat network states) → full server chunk or disk compound of a
//! proto-chunk (status `terrain` or decorated), and the reverse reading (the game's proto-chunks included).

use hashbrown::{HashMap, HashSet};

use rc_data::VersionData;
use rc_proto::nbt::Nbt;
use rc_world::{Container, LightLayer, SECTION_BIOMES, SECTION_BLOCKS, Section};
use rc_worldgen::biome::SectionBiomes;
use rc_worldgen::decor_blocks::{BlockId, Blocks};
use rc_worldgen::decor_region::{BeData, DecoChunk, FLUID_TICK_NAMES, Hm, OldStep};

use crate::blocks::ticks::{fluid_index, saved_ticks};
use crate::chunk::{self, Chunk, DATA_VERSION, HEIGHTMAPS, Height};
use crate::chunk_disk::{self, ContainerWriting, DiskKeeping, DiskSection, KeyOrder, RebuiltSection, SectionForm};
use crate::nbtio::{int, list};
use crate::states::States;

/// Disk status of a decorated proto-chunk (the game never writes `features`: it chains on).
pub const DECORATED: &str = "minecraft:initialize_light";
pub const TERRAIN: &str = "minecraft:terrain";

/// Disk statuses, in the official order.
const STATUSES: [&str; 11] = [
    "empty",
    "structure_starts",
    "structure_references",
    "noise_biomes",
    "biomes",
    "terrain",
    "features",
    "initialize_light",
    "light",
    "spawn",
    "full",
];

/// Disk status of rank `rank` (see [`status_rank`]).
pub(crate) fn status_name(rank: u8) -> String {
    format!("minecraft:{}", STATUSES[usize::from(rank)])
}

/// Rank of a disk status (official order), `None` if unknown.
pub fn status_rank(s: &str) -> Option<u8> {
    let s = s.strip_prefix("minecraft:").unwrap_or(s);
    STATUSES.iter().position(|o| *o == s).map(|i| i as u8)
}

/// Whether a saved chunk is at a known status under `terrain`: nothing is built in it yet.
pub(crate) fn before_terrain(root: &Nbt) -> bool {
    root.get("status").and_then(Nbt::as_str).and_then(status_rank).is_some_and(|rank| rank < RANK_TERRAIN)
}

/// Whether the part under y = 0 of a chunk from before 1.18 is still to be made (`retrogen`).
pub(crate) fn is_below_zero(root: &Nbt) -> bool {
    root.get("retrogen").and_then(|r| int(r, "has_below_zero_retrogen")).is_some_and(|below_zero| below_zero != 0)
}

/// How far the old version had taken a converted chunk (`target_status` of its
/// `retrogen`).
fn old_step(retrogen: &Nbt) -> OldStep {
    match retrogen.get("target_status").and_then(Nbt::as_str).and_then(status_rank) {
        Some(rank) if rank < RANK_TERRAIN => OldStep::NoTerrain,
        Some(RANK_TERRAIN) => OldStep::Terrain,
        Some(rank) if rank < RANK_SPAWN => OldStep::Decorated,
        _ => OldStep::Finished,
    }
}

/// Time players have spent around the chunk before it was read back (0 for a new one).
fn inhabited_time(dc: &DecoChunk) -> i64 {
    dc.keep.iter().find(|(k, _)| k == "InhabitedTime").and_then(|(_, v)| v.as_i64()).unwrap_or(0)
}

/// Proto-chunk at the "structure starts" status: its `structures`, nothing else generated.
pub(crate) fn structure_starts_proto((cx, cz): (i32, i32), min_section: i32, time: i64, structures: Nbt) -> Nbt {
    Nbt::Compound(vec![
        ("DataVersion".into(), Nbt::Int(chunk::DATA_VERSION)),
        ("xPos".into(), Nbt::Int(cx)),
        ("yPos".into(), Nbt::Int(min_section)),
        ("zPos".into(), Nbt::Int(cz)),
        ("LastUpdate".into(), Nbt::Long(time)),
        ("InhabitedTime".into(), Nbt::Long(0)),
        ("status".into(), Nbt::String("minecraft:structure_starts".into())),
        ("structures".into(), structures),
        ("sections".into(), Nbt::List(Vec::new())),
    ])
}

const RANK_NOISE_BIOMES: u8 = 3;
pub const RANK_TERRAIN: u8 = 5;
pub const RANK_FEATURES: u8 = 6;
const RANK_SPAWN: u8 = 9;
pub const RANK_FULL: u8 = 10;

/// 4×4×4 cells of a section: what the generator chooses biomes for.
const SECTION_CELLS: usize = 64;

fn bits_for(n: usize) -> u8 {
    (usize::BITS - (n.max(1) - 1).leading_zeros()) as u8
}

/// Values by block position.
type ByPosition<T> = HashMap<[i32; 3], T>;

/// `RUSTCRAFT_OPT_SKIP_SECTIONS_WITHOUT_BLOCK_ENTITIES=0`: the block entity list looks up every
/// block of the chunk, even in sections whose palette holds no block entity state.
fn skip_sections_without_block_entities() -> bool {
    rc_data::opt_switch!("RUSTCRAFT_OPT_SKIP_SECTIONS_WITHOUT_BLOCK_ENTITIES")
}

/// Conversions of a dimension.
pub struct Conv<'a> {
    pub data: &'a VersionData,
    pub states: &'a States,
    pub blocks: &'a Blocks,
    pub height: Height,
    /// Generator biome index → world registry identifier.
    pub biome_to_reg: Vec<u32>,
    /// Inverse (reading of proto-chunks).
    pub reg_to_biome: HashMap<u32, u16>,
    /// Block entity identifiers of the registry (name validation), borrowed from the data.
    pub be_types: &'a [String],
}

impl<'a> Conv<'a> {
    pub fn new(
        data: &'a VersionData,
        states: &'a States,
        blocks: &'a Blocks,
        height: Height,
        biome_names: &[String],
    ) -> Self {
        let biome_to_reg: Vec<u32> =
            biome_names.iter().map(|n| states.biomes.get(n).copied().unwrap_or(states.default_biome)).collect();
        let reg_to_biome = biome_to_reg.iter().enumerate().map(|(i, &r)| (r, i as u16)).collect();
        let be_types = data.registry("minecraft:block_entity_type").map_or(&[][..], |r| &r.entries[..]);
        Conv { data, states, blocks, height, biome_to_reg, reg_to_biome, be_types }
    }

    fn hm_bits(&self) -> u8 {
        bits_for(self.height.sections * 16 + 1)
    }

    fn pack_heightmap(&self, v: &[i16; 256]) -> Vec<i64> {
        let bits = self.hm_bits() as usize;
        let vpl = 64 / bits;
        let mut out = vec![0i64; 256usize.div_ceil(vpl)];
        for (i, &h) in v.iter().enumerate() {
            let raw = (i32::from(h) - self.height.min_y).clamp(0, (1 << bits) - 1) as u64;
            out[i / vpl] |= (raw << ((i % vpl) * bits)) as i64;
        }
        out
    }

    fn unpack_heightmap(&self, longs: &[i64]) -> Option<[i16; 256]> {
        let bits = self.hm_bits() as usize;
        let vpl = 64 / bits;
        if longs.len() != 256usize.div_ceil(vpl) {
            return None;
        }
        let mut out = [0i16; 256];
        for (i, o) in out.iter_mut().enumerate() {
            let raw = (longs[i / vpl] as u64 >> ((i % vpl) * bits)) & ((1 << bits) - 1);
            *o = (raw as i32 + self.height.min_y) as i16;
        }
        Some(out)
    }

    fn section_blocks(&self, dc: &DecoChunk, s: usize) -> Container {
        let direct = self.data.state_bits() as u8;
        Container::pack(&dc.blocks[s * SECTION_BLOCKS..(s + 1) * SECTION_BLOCKS], 4, 8, direct)
    }

    fn biome_id(&self, b: u16) -> u32 {
        self.biome_to_reg.get(usize::from(b)).copied().unwrap_or(self.states.default_biome)
    }

    fn section_cells(&self, dc: &DecoChunk, s: usize) -> Vec<u32> {
        dc.biomes[s * SECTION_CELLS..(s + 1) * SECTION_CELLS].iter().map(|&b| self.biome_id(b)).collect()
    }

    /// Biome of every block of section `s` of the chunk.
    fn section_biomes(&self, dc: &DecoChunk, s: usize) -> Container {
        let direct = bits_for(self.states.biome_names.len());
        let pack = |values: Vec<u32>| Container::pack(&values, 1, 8, direct);
        match dc.block_biomes.get(s) {
            Some(Some(SectionBiomes::One(b))) => Container::Single(self.biome_id(*b)),
            Some(Some(SectionBiomes::Each(all))) => pack(all.iter().map(|&b| self.biome_id(b)).collect()),
            // Never chosen block by block: the same biome all over the chunk (flat worlds).
            Some(None) | None => {
                let cells = self.section_cells(dc, s);
                if cells.iter().all(|&b| b == cells[0]) {
                    return Container::Single(cells[0]);
                }
                pack((0..SECTION_BIOMES).map(|i| cells[cell_of(i)]).collect())
            }
        }
    }

    /// Generator biomes of a section container of the server.
    pub(crate) fn section_block_biomes(&self, c: &Container) -> SectionBiomes {
        let of = |reg: u32| self.reg_to_biome.get(&reg).copied().unwrap_or(0);
        if let Container::Single(b) = c {
            return SectionBiomes::One(of(*b));
        }
        let mut values = [0u32; SECTION_BIOMES];
        c.unpack_into(&mut values);
        SectionBiomes::Each(values.into_iter().map(of).collect())
    }

    /// Gives section `s` of the chunk the biomes of its blocks; each cell takes the one of its
    /// lowest corner, as the generator reads a chunk whose cells are no longer known.
    pub(crate) fn set_section_biomes(&self, dc: &mut DecoChunk, s: usize, biomes: SectionBiomes) {
        for (cell, b) in dc.biomes[s * SECTION_CELLS..(s + 1) * SECTION_CELLS].iter_mut().enumerate() {
            let (x, z, y) = ((cell & 3) << 2, ((cell >> 2) & 3) << 2, (cell >> 4) << 2);
            *b = biomes.get((((y << 4) | z) << 4) | x);
        }
        dc.block_biomes.resize(self.height.sections, None);
        dc.block_biomes[s] = Some(biomes);
    }

    /// Disk container of the biomes of the cells of a section.
    fn cells_nbt(&self, v: &[u32]) -> Nbt {
        let mut palette: Vec<u32> = Vec::new();
        let raw: Vec<u64> = v
            .iter()
            .map(|x| match palette.iter().position(|p| p == x) {
                Some(i) => i as u64,
                None => {
                    palette.push(*x);
                    (palette.len() - 1) as u64
                }
            })
            .collect();
        let names = &self.states.biome_names;
        let pal = palette
            .iter()
            .map(|&b| Nbt::String(names.get(b as usize).cloned().unwrap_or_else(|| "minecraft:plains".into())))
            .collect();
        let mut out = vec![("palette".to_owned(), Nbt::List(pal))];
        if palette.len() > 1 {
            let b = bits_for(palette.len()) as usize;
            let vpl = 64 / b;
            let mut data = vec![0i64; v.len().div_ceil(vpl)];
            for (i, r) in raw.iter().enumerate() {
                data[i / vpl] |= (r << ((i % vpl) * b)) as i64;
            }
            out.push(("data".to_owned(), Nbt::LongArray(data)));
        }
        Nbt::Compound(out)
    }

    /// Block entities of the states that carry one, with the contents fixed by the decoration.
    /// `disk`: entities read with the chunk (kept as is where the state carries one). `blocks`:
    /// the section containers, to skip the sections whose palette holds no such state.
    fn block_entities(&self, dc: &DecoChunk, packed: bool, disk: &[Nbt], blocks: &[&Container]) -> Vec<Nbt> {
        self.block_entities_with(dc, packed, disk, blocks, skip_sections_without_block_entities())
    }

    /// [`Conv::block_entities`] with the switch given (`skip`: sections without block entity state
    /// passed over).
    pub(crate) fn block_entities_with(
        &self,
        dc: &DecoChunk,
        packed: bool,
        disk: &[Nbt],
        blocks: &[&Container],
        skip: bool,
    ) -> Vec<Nbt> {
        let mut extra: HashMap<[i32; 3], &BeData> = HashMap::new();
        for (p, d) in &dc.be_data {
            extra.insert(*p, d);
        }
        let mut kept: HashMap<[i32; 3], &Nbt> = HashMap::new();
        for b in disk {
            if let (Some(x), Some(y), Some(z)) = (int(b, "x"), int(b, "y"), int(b, "z")) {
                kept.insert([x as i32, y as i32, z as i32], b);
            }
        }
        let mut out = Vec::new();
        for (si, section) in dc.blocks.chunks(SECTION_BLOCKS).enumerate() {
            // A section whose palette holds no block entity state is passed over whole (most of
            // them: stone, air, water) instead of a lookup per block.
            if skip && blocks.get(si).is_some_and(|c| !c.may_contain(|v| self.blocks.facts(v).block_entity)) {
                continue;
            }
            for (j, &s) in section.iter().enumerate() {
                out.extend(self.block_entity_at(dc, si * SECTION_BLOCKS + j, s, packed, (&kept, &extra)));
            }
        }
        out
    }

    /// Block entity of the block at index `i` of the chunk (state `s`), when its state carries one:
    /// the one read with the chunk at that place (`kept`), or a new one with what the decoration
    /// fixed (`extra`).
    fn block_entity_at(
        &self,
        dc: &DecoChunk,
        i: usize,
        s: u32,
        packed: bool,
        (kept, extra): (&ByPosition<&Nbt>, &ByPosition<&BeData>),
    ) -> Option<Nbt> {
        if !self.blocks.facts(s).block_entity {
            return None;
        }
        let name = self.blocks.block_name(self.blocks.block(s));
        let id = be_type(name)?;
        if !self.be_types.contains(&id) {
            return None;
        }
        let (x, z, y) = ((i & 15) as i32, ((i >> 4) & 15) as i32, (i >> 8) as i32 + dc.min_y);
        let p = [dc.cx * 16 + x, y, dc.cz * 16 + z];
        if let Some(b) = kept.get(&p) {
            let mut b = (*b).clone();
            crate::nbtio::set(&mut b, "keepPacked", Nbt::Byte(i8::from(packed)));
            return Some(b);
        }
        let mut f = vec![
            ("id".to_owned(), Nbt::String(id)),
            ("x".to_owned(), Nbt::Int(p[0])),
            ("y".to_owned(), Nbt::Int(p[1])),
            ("z".to_owned(), Nbt::Int(p[2])),
            ("keepPacked".to_owned(), Nbt::Byte(i8::from(packed))),
        ];
        if let Some(d) = extra.get(&p) {
            be_extra_fields(d, &mut f);
        }
        Some(Nbt::Compound(f))
    }

    fn post_processing(&self, dc: &DecoChunk) -> Nbt {
        let n = self.height.sections;
        let mut lists: Vec<Vec<Nbt>> = vec![Vec::new(); n];
        for p in &dc.post_process {
            let ly = p[1] - self.height.min_y;
            if !(0..n as i32 * 16).contains(&ly) {
                continue;
            }
            lists[(ly >> 4) as usize].push(Nbt::Short(pack_post(*p, ly)));
        }
        Nbt::List(lists.into_iter().map(Nbt::List).collect())
    }

    fn block_ticks(&self, dc: &DecoChunk) -> Nbt {
        let b = self.blocks;
        gen_ticks(dc, dc.block_ticks.iter().map(|&(p, k, _)| (p, k)), |k| {
            let name = b.block_name(k);
            Some(if name.contains(':') { name.to_owned() } else { format!("minecraft:{name}") })
        })
    }

    fn base_root(&self, dc: &DecoChunk, status: &str, time: i64) -> Vec<(String, Nbt)> {
        let empty = || Nbt::Compound(Vec::new());
        let structures = dc
            .structures
            .clone()
            .unwrap_or_else(|| Nbt::Compound(vec![("References".into(), empty()), ("starts".into(), empty())]));
        vec![
            ("DataVersion".into(), Nbt::Int(DATA_VERSION)),
            ("xPos".into(), Nbt::Int(dc.cx)),
            ("yPos".into(), Nbt::Int(self.height.min_section())),
            ("zPos".into(), Nbt::Int(dc.cz)),
            ("LastUpdate".into(), Nbt::Long(time)),
            ("InhabitedTime".into(), Nbt::Long(inhabited_time(dc))),
            ("status".into(), Nbt::String(status.into())),
            ("structures".into(), structures),
            ("fluid_ticks".into(), fluid_ticks(dc)),
            ("block_ticks".into(), self.block_ticks(dc)),
            ("PostProcessing".into(), self.post_processing(dc)),
        ]
    }

    fn heightmaps_nbt(&self, dc: &DecoChunk, maps: &[Hm]) -> Nbt {
        Nbt::Compound(
            maps.iter()
                .map(|&h| {
                    (HEIGHTMAPS[h as usize].0.to_owned(), Nbt::LongArray(self.pack_heightmap(&dc.heights[h as usize])))
                })
                .collect(),
        )
    }

    /// Disk compound of a proto-chunk (status `terrain` or decorated).
    pub fn proto_nbt(&self, dc: &DecoChunk, status: &str, time: i64, disk: &[Nbt]) -> Nbt {
        let mut root = self.base_root(dc, status, time);
        let blocks: Vec<Container> = (0..self.height.sections).map(|s| self.section_blocks(dc, s)).collect();
        let sections = blocks
            .iter()
            .enumerate()
            .map(|(s, c)| {
                let mut section = vec![
                    ("Y".into(), Nbt::Byte((self.height.min_section() + s as i32) as i8)),
                    ("block_states".into(), chunk::encode_blocks(c, self.data, self.states)),
                    ("biomes".into(), chunk::encode_biomes(&self.section_biomes(dc, s), self.states)),
                ];
                // The cells serve the neighbours up to the decoration.
                if status == TERRAIN {
                    section.push(("noise_biomes".into(), self.cells_nbt(&self.section_cells(dc, s))));
                }
                Nbt::Compound(section)
            })
            .collect();
        root.push(("sections".into(), Nbt::List(sections)));
        let block_containers: Vec<&Container> = blocks.iter().collect();
        root.push(("block_entities".into(), Nbt::List(self.block_entities(dc, true, disk, &block_containers))));
        let all = [
            Hm::OceanFloor,
            Hm::MotionBlockingNoLeaves,
            Hm::MotionBlocking,
            Hm::WorldSurface,
            Hm::OceanFloorWg,
            Hm::WorldSurfaceWg,
        ];
        root.push(("Heightmaps".into(), self.heightmaps_nbt(dc, &all)));
        root.push(("entities".into(), Nbt::List(dc.entities.clone())));
        // Converted old chunk: blending and regeneration kept up to the full chunk.
        root.extend(dc.keep.iter().filter(|(k, _)| k != "InhabitedTime").cloned());
        let mut root = Nbt::Compound(root);
        crate::upgrade_data::to_disk(&mut root, self.height.sections);
        root
    }

    /// Full server chunk (status `full`), light given; to save.
    pub fn full_chunk(
        &self,
        dc: &DecoChunk,
        sky: Vec<LightLayer>,
        block: Vec<LightLayer>,
        time: i64,
        disk: &[Nbt],
    ) -> Chunk {
        self.full_chunk_with(dc, (sky, block), time, disk, DiskKeeping::from_switches())
    }

    /// [`Conv::full_chunk`] with what the chunk leaves to memory given (`keeping`).
    pub(crate) fn full_chunk_with(
        &self,
        dc: &DecoChunk,
        (sky, block): (Vec<LightLayer>, Vec<LightLayer>),
        time: i64,
        disk: &[Nbt],
        keeping: DiskKeeping,
    ) -> Chunk {
        let n = self.height.sections;
        // Lazy: the save writes the sections from memory, nothing encoded here.
        let lazy = keeping.slim && keeping.lazy_generated_sections;
        let mut sections = Vec::with_capacity(n);
        let mut nbt_sections = Vec::with_capacity(if lazy { 0 } else { n });
        for s in 0..n {
            let blocks = self.section_blocks(dc, s);
            let biomes = self.section_biomes(dc, s);
            let non_empty = chunk::count_non_empty(&blocks, self.states);
            if !lazy {
                nbt_sections.push(Nbt::Compound(vec![
                    ("Y".into(), Nbt::Byte((self.height.min_section() + s as i32) as i8)),
                    ("block_states".into(), chunk::encode_blocks(&blocks, self.data, self.states)),
                    ("biomes".into(), chunk::encode_biomes(&biomes, self.states)),
                ]));
            }
            sections.push(Section { non_empty, blocks, biomes });
        }
        let finals = [Hm::OceanFloor, Hm::MotionBlockingNoLeaves, Hm::MotionBlocking, Hm::WorldSurface];
        let block_containers: Vec<&Container> = sections.iter().map(|s| &s.blocks).collect();
        let mut block_entities = self.block_entities(dc, false, disk, &block_containers);
        block_entities.iter_mut().for_each(crate::loot::be::settle_read);
        let (root_sections, disk_sections) = if keeping.slim {
            (Vec::new(), self.generated_disk_sections(nbt_sections, &sections, lazy, keeping))
        } else {
            (nbt_sections, Vec::new())
        };
        let mut root = self.base_root(dc, "minecraft:full", time);
        // Left empty when the sections or the block entities are kept apart: same key order.
        root.push(("sections".into(), Nbt::List(root_sections)));
        root.push(("block_entities".into(), Nbt::List(if keeping.no_duplicate_block_entities { Vec::new() } else { block_entities.clone() })));
        root.push(("Heightmaps".into(), self.heightmaps_nbt(dc, &finals)));
        root.push(("isLightOn".into(), Nbt::Byte(1)));
        // The full chunk keeps its old-terrain blending, plus the regeneration (finished).
        let written = ["retrogen", "InhabitedTime"];
        root.extend(dc.keep.iter().filter(|(k, _)| !written.contains(&k.as_str())).cloned());
        let heightmaps = finals
            .iter()
            .map(|&h| (HEIGHTMAPS[h as usize].1, self.pack_heightmap(&dc.heights[h as usize]).into_boxed_slice()))
            .collect();
        let mut c = Chunk {
            x: dc.cx,
            z: dc.cz,
            sections,
            sky,
            block,
            light_on: true,
            light_read: false,
            light_before: None,
            heightmaps,
            block_entities,
            inhabited_time: inhabited_time(dc),
            root: Nbt::Compound(root),
            disk_sections,
            lossy: false,
            changed: vec![false; n],
            biomes_changed: vec![false; n],
            dirty: true,
        };
        if keeping.slim && c.live_heightmaps(self.height) {
            chunk_disk::empty_compound(&mut c.root, "Heightmaps");
        }
        c
    }

    /// What a generated chunk keeps per height for its save: nothing below and above the world;
    /// each section rebuilt from memory (`lazy`), or its encoded compound when memory does not
    /// give it back exactly.
    fn generated_disk_sections(&self, nbt_sections: Vec<Nbt>, sections: &[Section], lazy: bool, keeping: DiskKeeping) -> Vec<DiskSection> {
        let min = self.height.min_section();
        let mut disk = vec![DiskSection::default(); sections.len() + 2];
        if lazy {
            for (d, s) in disk[1..].iter_mut().zip(sections) {
                // A fresh pack is its disk encoding unless it went direct (then re-encoded like the
                // encoded compound was).
                let writing = |c: &Container, blocks: bool| {
                    if chunk::fresh_pack_is_disk_encoding(c, blocks) {
                        ContainerWriting::AsInMemory(KeyOrder::Ours)
                    } else {
                        ContainerWriting::Reencoded
                    }
                };
                d.form = SectionForm::Rebuilt(RebuiltSection::ours(writing(&s.blocks, true), writing(&s.biomes, false)));
            }
        } else {
            for (i, (nbt, s)) in nbt_sections.into_iter().zip(sections).enumerate() {
                let y = min + i as i32;
                disk[i + 1].form = chunk_disk::read_section_form(nbt, y, Some(s), keeping.drop_rebuildable, self.data, self.states);
            }
        }
        disk
    }

    /// Reads a disk chunk at status `terrain` or higher (full ones included): decoration
    /// chunk and status rank. `None`: lower status, unreadable, or unknown identifier.
    pub fn from_nbt(&self, root: &Nbt) -> Option<(DecoChunk, u8, Vec<Nbt>)> {
        self.decoration_chunk_with(root, fill_only_absent_sections())
    }

    /// Biomes of the cells of a disk chunk left once they were chosen, before its terrain. `None`: another
    /// status, or unreadable.
    pub(crate) fn biomes_before_terrain(&self, root: &Nbt) -> Option<Vec<u16>> {
        let rank = status_rank(root.get("status")?.as_str()?)?;
        if !(RANK_NOISE_BIOMES..RANK_TERRAIN).contains(&rank) {
            return None;
        }
        Some(self.decoration_chunk_from(root, fill_only_absent_sections(), rank)?.0.biomes)
    }

    /// [`Conv::from_nbt`] with the switch given (`fill_absent_only`: only the sections the compound
    /// lacks are filled with air and plains).
    pub(crate) fn decoration_chunk_with(&self, root: &Nbt, fill_absent_only: bool) -> Option<(DecoChunk, u8, Vec<Nbt>)> {
        self.decoration_chunk_from(root, fill_absent_only, RANK_TERRAIN)
    }

    /// `lowest`: rank of the lowest status read.
    fn decoration_chunk_from(&self, root: &Nbt, fill_absent_only: bool, lowest: u8) -> Option<(DecoChunk, u8, Vec<Nbt>)> {
        let rank = status_rank(root.get("status")?.as_str()?)?;
        // Old chunk converted by the game (`retrogen` under y = 0): read at any status, its blocks
        // are kept and the band under y = 0 regenerated (never regenerated entirely over it).
        let retro = root.get("retrogen").filter(|_| is_below_zero(root)).map(|r| rc_worldgen::decor_region::Retro {
            reached: old_step(r),
            missing_bedrock: match r.get("missing_bedrock") {
                Some(Nbt::LongArray(l)) => l.iter().map(|&v| v as u64).collect(),
                Some(Nbt::List(l)) => l.iter().filter_map(|v| v.as_i64()).map(|v| v as u64).collect(),
                _ => Vec::new(),
            },
        });
        if (rank < lowest && retro.is_none()) || int(root, "DataVersion")? < i64::from(DATA_VERSION) {
            return None;
        }
        let (cx, cz) = (int(root, "xPos")? as i32, int(root, "zPos")? as i32);
        let h = self.height;
        let mut dc = DecoChunk::new(cx, cz, h.min_y, h.sections as i32 * 16);
        let min = h.min_section();
        let air = self.states.air_state;
        // Section absent: game default biome (plains), like a new section.
        let plains = self.states.biomes.get("minecraft:plains").and_then(|r| self.reg_to_biome.get(r)).copied();
        // Like the game, an unknown block is read as air and an unknown biome as the default one: the
        // rest of the chunk is kept. So is a biome this dimension does not generate (`/fillbiome`):
        // only the server writes finished chunks, with the biomes it read.
        let default_biome = u32::from(plains.unwrap_or(0));
        if !fill_absent_only {
            dc.blocks.fill(air);
            if let Some(p) = plains {
                dc.biomes.fill(p);
            }
        }
        let mut read = vec![(false, false); h.sections];
        for s in list(root.get("sections")) {
            let i = int(s, "Y")? as i32 - min;
            if !(0..h.sections as i32).contains(&i) {
                continue;
            }
            let i = i as usize;
            if let Some(bs) = s.get("block_states") {
                let pal: Vec<u32> =
                    list(bs.get("palette")).iter().map(|e| self.states.state_of(self.data, e).unwrap_or(air)).collect();
                let dst = &mut dc.blocks[i * SECTION_BLOCKS..(i + 1) * SECTION_BLOCKS];
                unpack(bs.get("data"), &pal, bits_for(pal.len()).max(4), dst)?;
                read[i].0 = true;
            }
            let biome_palette = |container: &Nbt| -> Vec<u32> {
                list(container.get("palette"))
                    .iter()
                    .map(|e| {
                        let reg = e.as_str().and_then(|n| self.states.biomes.get(n));
                        reg.and_then(|r| self.reg_to_biome.get(r)).map_or(default_biome, |&b| u32::from(b))
                    })
                    .collect()
            };
            if let Some(bi) = s.get("biomes") {
                let pal = biome_palette(bi);
                let biomes = if let [only] = pal[..] {
                    SectionBiomes::One(only as u16)
                } else {
                    let mut v = [0u32; SECTION_BIOMES];
                    unpack(bi.get("data"), &pal, bits_for(pal.len()), &mut v)?;
                    SectionBiomes::Each(v.into_iter().map(|b| b as u16).collect())
                };
                self.set_section_biomes(&mut dc, i, biomes);
                read[i].1 = true;
            }
            if let Some(cells) = s.get("noise_biomes") {
                let pal = biome_palette(cells);
                let mut v = [0u32; SECTION_CELLS];
                unpack(cells.get("data"), &pal, bits_for(pal.len()), &mut v)?;
                for (d, s) in dc.biomes[i * SECTION_CELLS..(i + 1) * SECTION_CELLS].iter_mut().zip(v) {
                    *d = s as u16;
                }
                read[i].1 = true;
            }
        }
        if fill_absent_only {
            fill_absent_sections(&mut dc, &read, air, plains);
        }
        let maps = root.get("Heightmaps");
        for (k, (name, _)) in HEIGHTMAPS.iter().enumerate() {
            let hm = [
                Hm::WorldSurfaceWg,
                Hm::WorldSurface,
                Hm::OceanFloorWg,
                Hm::OceanFloor,
                Hm::MotionBlocking,
                Hm::MotionBlockingNoLeaves,
            ][k];
            match maps.and_then(|m| m.get(name)) {
                Some(Nbt::LongArray(l)) => match self.unpack_heightmap(l) {
                    Some(v) => dc.heights[hm as usize] = v,
                    None => dc.prime(self.blocks, hm),
                },
                _ => dc.prime(self.blocks, hm),
            }
        }
        dc.without_generation_surface = rank >= RANK_TERRAIN && maps.is_none_or(|m| m.get(HEIGHTMAPS[0].0).is_none());
        for (si, l) in list(root.get("PostProcessing")).iter().enumerate() {
            let Nbt::List(l) = l else { continue };
            for v in l {
                let packed = crate::loot::tag_int(v).unwrap_or(0) as i16;
                dc.post_process.push(unpack_post(packed, cx, cz, h.min_y + si as i32 * 16));
            }
        }
        // Structures, fluid ticks and entities of the proto-chunks: kept as is.
        dc.structures = root.get("structures").cloned();
        let fluids = saved_ticks(root.get("fluid_ticks"), (cx, cz), |n| fluid_index(&FLUID_TICK_NAMES, n));
        dc.fluid_ticks.extend(fluids.iter().map(|t| (t.pos, t.kind as u8, false)));
        let blocks = saved_ticks(root.get("block_ticks"), (cx, cz), |n| self.blocks.block_id(n).map(u32::from));
        dc.block_ticks.extend(blocks.iter().map(|t| (t.pos, t.kind as BlockId, 0)));
        dc.entities = list(root.get("entities")).to_vec();
        dc.retro = retro;
        for k in ["blending_data", "retrogen", "InhabitedTime", crate::upgrade_data::FIELD] {
            if let Some(v) = root.get(k) {
                dc.keep.push((k.to_owned(), v.clone()));
            }
        }
        Some((dc, rank, list(root.get("block_entities")).to_vec()))
    }
}

/// `RUSTCRAFT_OPT_FILL_ONLY_ABSENT_SECTIONS=0`: a chunk read back fills all its blocks with air and
/// its biomes with plains before writing the sections read over them.
fn fill_only_absent_sections() -> bool {
    rc_data::opt_switch!("RUSTCRAFT_OPT_FILL_ONLY_ABSENT_SECTIONS")
}

/// Sections a chunk read back has no blocks (`read[i].0`) or biomes (`read[i].1`) for: air and
/// plains, like a new section. The chunk starts zeroed: a zero value needs no writing.
fn fill_absent_sections(dc: &mut DecoChunk, read: &[(bool, bool)], air: u32, plains: Option<u16>) {
    for (i, &(blocks, biomes)) in read.iter().enumerate() {
        if !blocks && air != 0 {
            dc.blocks[i * SECTION_BLOCKS..(i + 1) * SECTION_BLOCKS].fill(air);
        }
        if let Some(p) = plains.filter(|&p| !biomes && p != 0) {
            dc.biomes[i * SECTION_CELLS..(i + 1) * SECTION_CELLS].fill(p);
        }
    }
}

/// Cell of block `i` of a section.
fn cell_of(i: usize) -> usize {
    ((i >> 10) << 4) | (((i >> 6) & 3) << 2) | ((i >> 2) & 3)
}

/// Values of a disk palette container (`data` absent: single value). An empty palette is
/// unreadable (with or without `data`), like several entries without `data`.
fn unpack(data: Option<&Nbt>, pal: &[u32], bits: u8, out: &mut [u32]) -> Option<()> {
    let first = *pal.first()?;
    if pal.len() == 1 {
        out.fill(first);
        return Some(());
    }
    let Some(Nbt::LongArray(d)) = data else { return None };
    let b = bits as usize;
    let vpl = 64 / b;
    if d.len() != out.len().div_ceil(vpl) {
        return None;
    }
    let mask = (1u64 << b) - 1;
    for (i, o) in out.iter_mut().enumerate() {
        let r = ((d[i / vpl] as u64) >> ((i % vpl) * b)) & mask;
        *o = *pal.get(r as usize)?;
    }
    Some(())
}

/// Block entity type of a block (game registry names).
fn be_type(block: &str) -> Option<String> {
    let n = block.strip_prefix("minecraft:").unwrap_or(block);
    let t = match n {
        "spawner" => "mob_spawner",
        "suspicious_sand" | "suspicious_gravel" => "brushable_block",
        "bee_nest" => "beehive",
        "soul_campfire" => "campfire",
        "trapped_chest" => "trapped_chest",
        n if n.ends_with("copper_chest") => "chest",
        n if n.ends_with("shulker_box") => "shulker_box",
        n if n.ends_with("_hanging_sign") => "hanging_sign",
        n if n.ends_with("_sign") => "sign",
        n if n.ends_with("_banner") => "banner",
        n if n.ends_with("_skull") || n.ends_with("_head") => "skull",
        n if n.ends_with("_bed") => "bed",
        n if n.ends_with("_shelf") => "shelf",
        n if n.ends_with("copper_golem_statue") => "copper_golem_statue",
        "chain_command_block" | "repeating_command_block" => "command_block",
        "moving_piston" => "piston",
        n => n,
    };
    Some(format!("minecraft:{t}"))
}

/// Ticks scheduled by generation (`block_ticks` / `fluid_ticks`): delay 0 and normal priority
/// like any proto-chunk tick of the game (the requested delay is not kept), only one
/// per (type, position), in scheduling order; only those of the chunk.
fn gen_ticks<K: Copy + Eq + std::hash::Hash>(
    dc: &DecoChunk,
    ticks: impl Iterator<Item = ([i32; 3], K)>,
    name: impl Fn(K) -> Option<String>,
) -> Nbt {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for (p, k) in ticks {
        if p[0] >> 4 != dc.cx || p[2] >> 4 != dc.cz || p[1] < dc.min_y || p[1] >= dc.min_y + dc.height {
            continue;
        }
        if !seen.insert((p, k)) {
            continue;
        }
        let Some(name) = name(k) else { continue };
        out.push(Nbt::Compound(vec![
            ("i".into(), Nbt::String(name)),
            ("x".into(), Nbt::Int(p[0])),
            ("y".into(), Nbt::Int(p[1])),
            ("z".into(), Nbt::Int(p[2])),
            ("t".into(), Nbt::Int(0)),
            ("p".into(), Nbt::Int(0)),
        ]));
    }
    Nbt::List(out)
}

fn fluid_ticks(dc: &DecoChunk) -> Nbt {
    gen_ticks(dc, dc.fluid_ticks.iter().map(|&(p, k, _)| (p, k)), |k| {
        FLUID_TICK_NAMES.get(usize::from(k)).map(|n| (*n).to_owned())
    })
}

/// Position to post-process, game format: x | y << 4 | z << 8, local to the section (`ly`:
/// height from the bottom of the world).
fn pack_post(p: [i32; 3], ly: i32) -> i16 {
    ((p[0] & 15) | ((ly & 15) << 4) | ((p[2] & 15) << 8)) as i16
}

/// Inverse of [`pack_post`] (`y0`: bottom of the section).
pub(crate) fn unpack_post(v: i16, cx: i32, cz: i32, y0: i32) -> [i32; 3] {
    let v = i32::from(v);
    [cx * 16 + (v & 15), y0 + ((v >> 4) & 15), cz * 16 + ((v >> 8) & 15)]
}

/// Fields that generation gives a block entity (loot table, spawner, bees, template data),
/// added to `f` (identifier and position already there); shared by the chunk conversion and
/// the live placement of structures.
pub(crate) fn be_extra_fields(d: &BeData, f: &mut Vec<(String, Nbt)>) {
    match d {
        BeData::Loot { table, seed } => {
            f.push(("LootTable".into(), Nbt::String((*table).into())));
            f.push(("LootTableSeed".into(), Nbt::Long(*seed)));
        }
        BeData::Spawner { entity } => {
            for (k, v) in [
                ("Delay", 20),
                ("MinSpawnDelay", 200),
                ("MaxSpawnDelay", 800),
                ("SpawnCount", 4),
                ("MaxNearbyEntities", 6),
                ("RequiredPlayerRange", 16),
                ("SpawnRange", 4),
            ] {
                f.push((k.into(), Nbt::Short(v)));
            }
            let ent = Nbt::Compound(vec![("id".into(), Nbt::String((*entity).into()))]);
            f.push(("SpawnData".into(), Nbt::Compound(vec![("entity".into(), ent)])));
            f.push(("SpawnPotentials".into(), Nbt::List(Vec::new())));
        }
        BeData::Bees(ticks) => {
            let bees = ticks
                .iter()
                .map(|&t| {
                    let ent = Nbt::Compound(vec![("id".into(), Nbt::String("minecraft:bee".into()))]);
                    Nbt::Compound(vec![
                        ("entity_data".into(), ent),
                        ("ticks_in_hive".into(), Nbt::Int(t)),
                        ("min_ticks_in_hive".into(), Nbt::Int(600)),
                    ])
                })
                .collect();
            f.push(("bees".into(), Nbt::List(bees)));
        }
        BeData::Raw(Nbt::Compound(fields)) => {
            for (k, v) in fields {
                if !matches!(k.as_str(), "id" | "x" | "y" | "z" | "keepPacked") {
                    f.retain(|(kk, _)| kk != k);
                    f.push((k.clone(), v.clone()));
                }
            }
        }
        BeData::Raw(_) => {}
    }
}

#[cfg(test)]
mod post_tests {
    /// An empty palette with a `data` array (a damaged biome container: zero bits per value) is
    /// unreadable, never a division by zero. Panicked on the code before.
    #[test]
    fn an_empty_palette_is_unreadable() {
        use rc_proto::nbt::Nbt;
        let mut out = [0u32; 64];
        let data = Nbt::LongArray(Vec::new());
        assert_eq!(super::unpack(Some(&data), &[], super::bits_for(0), &mut out), None);
        assert_eq!(super::unpack(None, &[], super::bits_for(0), &mut out), None);
        assert_eq!(super::unpack(None, &[7], super::bits_for(1), &mut out), Some(()), "a single value without data");
        assert!(out.iter().all(|&v| v == 7));
    }

    /// Value read in an official server world: (4, 44, 6) of chunk (1, 17), section 6
    /// of a world whose bottom is -64 → 1732.
    #[test]
    fn post_processing_offsets_use_game_layout() {
        let p = [20, 44, 278];
        assert_eq!(super::pack_post(p, 44 + 64), 1732);
        assert_eq!(super::unpack_post(1732, 1, 17, -64 + 6 * 16), p);
    }

    /// Generation ticks saved like a game proto-chunk: delay 0, priority 0, duplicates
    /// (same type, same position) discarded keeping the first, out-of-chunk ones discarded, type kept
    /// as scheduled (not read back from the final state).
    #[test]
    fn generation_fluid_ticks_saved_like_proto_chunk() {
        use rc_proto::nbt::Nbt;
        let mut dc = rc_worldgen::decor_region::DecoChunk::new(1, 2, -64, 384);
        // Blocks all at state 0 (no fluid): the old code read back the final state and
        // saved nothing.
        dc.fluid_ticks = vec![
            ([20, 70, 40], 0, false),  // water
            ([20, 70, 40], 0, true),   // duplicate
            ([20, 70, 40], 1, true),   // lava, same position: kept
            ([0, 70, 40], 0, false),   // neighbouring chunk
            ([21, 400, 41], 1, false), // out of height
            ([17, -64, 33], 1, false),
        ];
        let Nbt::List(l) = super::fluid_ticks(&dc) else { panic!("list expected") };
        let got: Vec<(String, i64, i64, i64, i64, i64)> = l
            .iter()
            .map(|t| {
                let i = |k: &str| t.get(k).and_then(Nbt::as_i64).expect(k);
                (t.get("i").and_then(Nbt::as_str).unwrap().to_owned(), i("x"), i("y"), i("z"), i("t"), i("p"))
            })
            .collect();
        let want =
            [("minecraft:water", 20, 70, 40), ("minecraft:lava", 20, 70, 40), ("minecraft:lava", 17, -64, 33)];
        assert_eq!(got, want.map(|(n, x, y, z)| (n.to_owned(), x, y, z, 0, 0)));
    }
}
