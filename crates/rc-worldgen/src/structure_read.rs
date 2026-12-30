//! Structure starts recorded in a chunk's `structures` compound, read back as the pieces they were
//! saved with (`generation-terrain.md` § 11.6): a chunk keeps the structures it recorded, whatever
//! this version or the present data packs would draw there. The reverse of
//! [`crate::structure_nbt::piece_nbt`].
//!
//! What cannot be read is left out as the game does: a structure it does not know with its start, a
//! piece alone; a start without any piece left is none.

use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, OnceLock};

use rc_proto::nbt::Nbt;

use crate::data::full_id;
use crate::decor_blocks::{Blocks, Dir};
use crate::decor_rng::DecoRng;
use crate::jigsaw::{Element, JigsawPiece, Junction, Projection};
use crate::structure::{Kind, Piece, Start, StructureGen};
use crate::structure_coded::{CodedPiece, coded};
use crate::structure_fortress::{FKind, FPiece};
use crate::structure_scattered::{SKind, ScatPiece, ScatState};
use crate::structure_stronghold::{Door, ShKind, ShPiece};
use crate::structure_templ::{TKind, TemplPiece, VPlace, ignore};
use crate::template::{BBox, Mirror, Rot};

/// A recorded compound. A field that is missing or of another type has the game's default, or
/// (`None`) makes the piece unreadable.
#[derive(Clone, Copy)]
struct Saved<'a>(&'a Nbt);

impl<'a> Saved<'a> {
    fn number(self, key: &str) -> Option<i32> {
        self.0.get(key).and_then(Nbt::as_i64).map(|v| v as i32)
    }

    fn int(self, key: &str) -> i32 {
        self.number(key).unwrap_or(0)
    }

    fn flag(self, key: &str) -> bool {
        self.int(key) as i8 != 0
    }

    fn float(self, key: &str) -> Option<f32> {
        match self.0.get(key)? {
            Nbt::Float(v) => Some(*v),
            Nbt::Double(v) => Some(*v as f32),
            n => n.as_i64().map(|v| v as f32),
        }
    }

    fn text(self, key: &str) -> Option<&'a str> {
        self.0.get(key).and_then(Nbt::as_str)
    }

    fn list(self, key: &str) -> &'a [Nbt] {
        match self.0.get(key) {
            Some(Nbt::List(l)) => l,
            _ => &[],
        }
    }

    fn position(self, [x, y, z]: [&str; 3]) -> [i32; 3] {
        [self.int(x), self.int(y), self.int(z)]
    }

    fn rotation(self, key: &str) -> Option<Rot> {
        let name = self.text(key)?;
        Rot::ALL.into_iter().find(|r| r.name() == name)
    }

    fn mirror(self, key: &str) -> Option<Mirror> {
        match self.text(key)? {
            "NONE" => Some(Mirror::None),
            "LEFT_RIGHT" => Some(Mirror::LeftRight),
            "FRONT_BACK" => Some(Mirror::FrontBack),
            _ => None,
        }
    }

    fn projection(self, key: &str) -> Option<Projection> {
        match self.text(key)? {
            "rigid" => Some(Projection::Rigid),
            "terrain_matching" => Some(Projection::TerrainMatching),
            _ => None,
        }
    }

    fn bbox(self) -> Option<BBox> {
        box_of(self.0.get("BB")?)
    }

    /// Orientation of a piece (`O`), `None` for one that has none.
    fn facing(self) -> Option<Dir> {
        Some(self.int("O")).filter(|&o| o != -1).map(horizontal)
    }
}

fn box_of(n: &Nbt) -> Option<BBox> {
    let Nbt::IntArray(b) = n else { return None };
    let [x0, y0, z0, x1, y1, z1] = b[..] else { return None };
    Some(BBox::new([x0, y0, z0], [x1, y1, z1]))
}

/// Horizontal direction of the game's 2D value.
fn horizontal(value: i32) -> Dir {
    [Dir::South, Dir::West, Dir::North, Dir::East][(value % 4).unsigned_abs() as usize]
}

/// The valid starts recorded in the `structures` compound of the chunk `chunk`.
pub(crate) fn recorded_starts(sg: &StructureGen, b: &Blocks, chunk: (i32, i32), structures: &Nbt) -> Vec<Start> {
    let Some(Nbt::Compound(starts)) = structures.get("starts") else { return Vec::new() };
    let mut out: Vec<Start> = Vec::new();
    for (name, saved) in starts {
        if let Some(start) = start(sg, b, chunk, name, Saved(saved))
            && out.iter().all(|s| s.structure != start.structure)
        {
            out.push(start);
        }
    }
    out
}

fn start(sg: &StructureGen, b: &Blocks, (cx, cz): (i32, i32), name: &str, saved: Saved) -> Option<Start> {
    let known = |id: &str| {
        let id = full_id(id);
        sg.defs.iter().position(|d| d.id == id)
    };
    let structure = known(name)?;
    let born = (saved.int("ChunkX"), saved.int("ChunkZ"));
    let (mut pieces, mut unread) = (Vec::new(), Vec::new());
    for (i, piece) in saved.list("Children").iter().enumerate() {
        match read_piece(sg, b, born, Saved(piece)) {
            Some(p) => pieces.push(p),
            None => unread.push(i),
        }
    }
    if matches!(sg.defs[structure].kind, Kind::Monument(_)) {
        // The building alone carries the rest.
        pieces.truncate(1);
    }
    let bbox = pieces.iter().map(Piece::bbox).reduce(|mut all, bb| {
        all.encapsulate(&bb);
        all
    })?;
    Some(Start { structure, cx, cz, pieces, unread, bbox })
}

/// Piece `p` of a start born in the chunk `born`.
fn read_piece(sg: &StructureGen, b: &Blocks, born: (i32, i32), p: Saved) -> Option<Piece> {
    let bbox = p.bbox()?;
    let id = full_id(&p.text("id")?.to_lowercase());
    let id = id.strip_prefix("minecraft:")?;
    if let Some(kind) = fortress_kind(id, p) {
        // Turns: chest still to place; throne: spawner already placed.
        let flag = Mutex::new(p.flag(if matches!(kind, FKind::Throne) { "Mob" } else { "Chest" }));
        let piece = FPiece { kind, orient: p.facing()?, depth: p.int("GD"), flag };
        return Some(coded("nether_fortress", bbox, CodedPiece::Fortress(Arc::new(piece))));
    }
    if let Some(kind) = stronghold_kind(id, p) {
        let door = match p.text("EntryDoor")? {
            "OPENING" => Door::Opening,
            "WOOD_DOOR" => Door::Wood,
            "GRATES" => Door::Grates,
            "IRON_DOOR" => Door::Iron,
            _ => return None,
        };
        let placed = Mutex::new(match kind {
            ShKind::ChestHall => p.flag("Chest"),
            ShKind::PortalChamber => p.flag("Mob"),
            _ => false,
        });
        let piece = ShPiece { kind, orient: p.facing()?, door, depth: p.int("GD"), placed };
        return Some(coded("stronghold", bbox, CodedPiece::Stronghold(Arc::new(piece))));
    }
    let mesa = p.int("MST") == 1;
    Some(match id {
        // Four names of older versions for the pieces assembled from pools.
        "jigsaw" | "nvi" | "pcp" | "bastionremnant" | "runtime" => Piece::Jigsaw(Box::new(jigsaw(sg, b, p)?)),
        "btp" => coded("buried_treasure", bbox, CodedPiece::BuriedTreasure { chest: OnceLock::new() }),
        "msroom" => {
            let boxes: Option<Vec<BBox>> = p.list("Entrances").iter().map(box_of).collect();
            coded("mineshaft_room", bbox, CodedPiece::MsRoom { mesa, entrances: boxes.unwrap_or_default() })
        }
        "mscorridor" => {
            let corridor = CodedPiece::MsCorridor {
                mesa,
                dir: p.facing()?,
                rails: p.flag("hr"),
                spider: p.flag("sc"),
                sections: p.int("Num"),
                spider_placed: Arc::new(AtomicBool::new(p.flag("hps"))),
                depth: p.int("GD"),
            };
            coded("mineshaft_corridor", bbox, corridor)
        }
        "mscrossing" => {
            let (dir, two_floors) = (horizontal(p.int("D")), p.flag("tf"));
            let crossing = CodedPiece::MsCrossing { mesa, dir, two_floors, depth: p.int("GD") };
            coded("mineshaft_crossing", bbox, crossing)
        }
        "msstairs" => {
            coded("mineshaft_stairs", bbox, CodedPiece::MsStairs { mesa, dir: p.facing()?, depth: p.int("GD") })
        }
        "tedp" => {
            let chests =
                ["hasPlacedChest0", "hasPlacedChest1", "hasPlacedChest2", "hasPlacedChest3"].map(|k| p.flag(k));
            scattered("desert_pyramid", bbox, p, SKind::Pyramid { chests, sand: Vec::new(), roof: [0; 3] })?
        }
        "tejp" => {
            let kind = SKind::Jungle {
                trap1: p.flag("placedTrap1"),
                trap2: p.flag("placedTrap2"),
                main: p.flag("placedMainChest"),
                hidden: p.flag("placedHiddenChest"),
            };
            scattered("jungle_temple", bbox, p, kind)?
        }
        "tesh" => scattered("swamp_hut", bbox, p, SKind::SwampHut { witch: p.flag("Witch"), cat: p.flag("Cat") })?,
        "omb" => {
            // Only its place and orientation are recorded: its rooms are drawn again.
            let mut rng = DecoRng::legacy(0);
            rng.set_large_feature_seed(sg.seed, born.0, born.1);
            let drawn = crate::structure_monument::orientation(&mut rng);
            crate::structure_monument::building_at(&mut rng, p.facing().unwrap_or(drawn), bbox.min[0], bbox.min[2])
        }
        _ => template_piece(sg, b, id, p)?,
    })
}

fn fortress_kind(id: &str, p: Saved) -> Option<FKind> {
    Some(match id {
        // Saved as any other crossing; the only piece at no depth.
        "nestart" => FKind::Start,
        "nebcr" if p.int("GD") == 0 => FKind::Start,
        "nebcr" => FKind::BridgeCrossing,
        "nebs" => FKind::BridgeStraight,
        "nerc" => FKind::RoomCrossing,
        "nesr" => FKind::StairsRoom,
        "nemt" => FKind::Throne,
        "nece" => FKind::Entrance,
        "nesc" => FKind::SmallCorridor,
        "nescsc" => FKind::SmallCrossing,
        "nescrt" => FKind::RightTurn,
        "nesclt" => FKind::LeftTurn,
        "neccs" => FKind::CorridorStairs,
        "nectb" => FKind::TBalcony,
        "necsr" => FKind::StalkRoom,
        "nebef" => FKind::EndFiller { seed: p.int("Seed") },
        _ => return None,
    })
}

fn stronghold_kind(id: &str, p: Saved) -> Option<ShKind> {
    Some(match id {
        "shstart" | "shsd" => ShKind::SpiralStairs { source: p.flag("Source") },
        "shs" => ShKind::StraightHall { left: p.flag("Left"), right: p.flag("Right") },
        "shph" => ShKind::Cells,
        "shlt" => ShKind::BendLeft,
        "shrt" => ShKind::BendRight,
        "shrc" => ShKind::Crossroads(p.int("Type")),
        "shssd" => ShKind::StairFlight,
        "sh5c" => ShKind::FiveWay {
            left_low: p.flag("leftLow"),
            left_high: p.flag("leftHigh"),
            right_low: p.flag("rightLow"),
            right_high: p.flag("rightHigh"),
        },
        "shcc" => ShKind::ChestHall,
        "shli" => ShKind::BookRoom { tall: p.flag("Tall") },
        "shpr" => ShKind::PortalChamber,
        "shfc" => ShKind::Filler { steps: p.int("Steps") },
        _ => return None,
    })
}

fn scattered(name: &'static str, bbox: BBox, p: Saved, kind: SKind) -> Option<Piece> {
    let piece = ScatPiece {
        orient: p.facing()?,
        width: p.int("Width"),
        height: p.int("Height"),
        depth: p.int("Depth"),
        state: Mutex::new(ScatState { bbox, hpos: p.int("HPos"), kind }),
    };
    Some(coded(name, bbox, CodedPiece::Scattered(Arc::new(piece))))
}

/// Piece made of one template: its box follows from the template at the recorded position.
fn template_piece(sg: &StructureGen, b: &Blocks, id: &str, p: Saved) -> Option<Piece> {
    let name = p.text("Template").unwrap_or("");
    let pos = p.position(["TPX", "TPY", "TPZ"]);
    let piece = |location: String, mirror: Mirror, rot: Rot, pivot: [i32; 3], procs, kind: TKind| TemplPiece {
        location,
        pos: Mutex::new(pos),
        mirror,
        rot,
        pivot,
        procs: Arc::new(procs),
        kind,
    };
    let (name, piece) = match id {
        "rupo" => {
            let location = full_id(name);
            let size = sg.templates.get(&location, b).map_or([0; 3], |t| t.size);
            let properties = Saved(p.0.get("Properties")?);
            let property = |key: &str| properties.number(key).map(|v| v as i8 != 0);
            let kind = TKind::Portal {
                placement: VPlace::known(p.text("VerticalPlacement")?)?,
                cold: property("cold")?,
                overgrown: property("overgrown")?,
                vines: property("vines")?,
                air_pocket: property("air_pocket")?,
                mossiness: properties.float("mossiness")?,
                blackstone: property("replace_with_blackstone")?,
            };
            let procs = crate::structure_templ::portal_procs(b, &kind)?;
            let pivot = [size[0] / 2, 0, size[2] / 2];
            ("ruined_portal", piece(location, p.mirror("Mirror")?, p.rotation("Rotation")?, pivot, procs, kind))
        }
        "shipwreck" => {
            let kind =
                TKind::Shipwreck { beached: p.flag("isBeached"), adjusted: Mutex::new(p.flag("height_adjusted")) };
            (
                "shipwreck",
                piece(full_id(name), Mirror::None, p.rotation("Rot")?, [4, 0, 15], vec![ignore(b, true)], kind),
            )
        }
        "orp" => {
            let integrity = p.float("Integrity").unwrap_or(0.0);
            let warm = match p.text("BiomeType")? {
                "WARM" => true,
                "COLD" => false,
                _ => return None,
            };
            let procs = crate::structure_templ::ruin_procs(b, warm, integrity)?;
            let kind = TKind::OceanRuin { large: p.flag("IsLarge"), warm, integrity };
            ("ocean_ruin", piece(full_id(name), Mirror::None, p.rotation("Rot")?, [0; 3], procs, kind))
        }
        "iglu" => {
            let location = full_id(name);
            let (pivot, offset) = crate::structure_scattered::known_igloo_part(&location)?;
            let kind = TKind::Igloo { top: location == crate::structure_scattered::IGLOO_TOP, offset, rise: Default::default() };
            ("igloo", piece(location, Mirror::None, p.rotation("Rot")?, pivot, vec![ignore(b, false)], kind))
        }
        "nefos" => {
            let procs = vec![ignore(b, true)];
            (
                "nether_fossil",
                piece(full_id(name), Mirror::None, p.rotation("Rot")?, [0; 3], procs, TKind::NetherFossil),
            )
        }
        "ecp" => {
            let procs = vec![ignore(b, !p.flag("OW"))];
            let location = format!("minecraft:end_city/{name}");
            let kind = TKind::EndCity { depth: p.int("GD") };
            ("end_city", piece(location, Mirror::None, p.rotation("Rot")?, [0; 3], procs, kind))
        }
        "wmp" => {
            let procs = vec![ignore(b, false)];
            let location = format!("minecraft:woodland_mansion/{name}");
            ("mansion", piece(location, p.mirror("Mi")?, p.rotation("Rot")?, [0; 3], procs, TKind::Mansion))
        }
        _ => return None,
    };
    let template = sg.templates.get(&piece.location, b);
    let bbox = template.map_or_else(|| BBox::new(pos, pos), |t| t.bbox(pos, &piece.settings()));
    Some(coded(name, bbox, CodedPiece::Template(Arc::new(piece))))
}

fn jigsaw(sg: &StructureGen, b: &Blocks, p: Saved) -> Option<JigsawPiece> {
    let element = element(sg, b, Saved(p.0.get("pool_element")?), None)?;
    let nowhere = match &element {
        Element::Empty => true,
        Element::List { elements, .. } => elements.iter().all(|e| matches!(**e, Element::Empty)),
        _ => false,
    };
    if nowhere {
        return None;
    }
    let (pos, rot) = (p.position(["PosX", "PosY", "PosZ"]), p.rotation("rotation")?);
    let junction = |j: &Nbt| {
        let j = Saved(j);
        Junction {
            x: j.int("source_x"),
            ground_y: j.int("source_ground_y"),
            z: j.int("source_z"),
            dy: j.int("delta_y"),
            projection: j.projection("dest_proj").unwrap_or(Projection::Rigid),
        }
    };
    Some(JigsawPiece {
        bbox: element.bbox(&sg.templates, b, pos, rot),
        element: Arc::new(element),
        pos,
        ground_delta: p.int("ground_level_delta"),
        rot,
        junctions: p.list("junctions").iter().map(junction).collect(),
        waterlog: p.text("liquid_settings") != Some("ignore_waterlogging"),
    })
}

/// Pool element; `list`: projection of the list that holds it, which replaces its own.
fn element(sg: &StructureGen, b: &Blocks, e: Saved, list: Option<Projection>) -> Option<Element> {
    let kind = full_id(e.text("element_type")?);
    if kind == "minecraft:empty_pool_element" {
        return Some(Element::Empty);
    }
    let own = e.projection("projection")?;
    let projection = list.unwrap_or(own);
    Some(match kind.as_str() {
        "minecraft:single_pool_element" | "minecraft:legacy_single_pool_element" => Element::Single {
            location: full_id(e.text("location")?),
            processors: crate::json::from_command(e.0.get("processors")?).ok().filter(|p| sg.procs.reads(p, b))?,
            projection,
            legacy: kind == "minecraft:legacy_single_pool_element",
            liquid: match e.text("override_liquid_settings") {
                None => None,
                Some("apply_waterlogging") => Some(true),
                Some("ignore_waterlogging") => Some(false),
                Some(_) => return None,
            },
            tpl: OnceLock::new(),
            pre: OnceLock::new(),
            procs: OnceLock::new(),
        },
        "minecraft:list_pool_element" => {
            let elements = e.list("elements").iter().map(|e| element(sg, b, Saved(e), Some(projection)).map(Arc::new));
            Element::List { elements: elements.collect::<Option<Vec<_>>>().filter(|l| !l.is_empty())?, projection }
        }
        "minecraft:feature_pool_element" => Element::Feature { feature: full_id(e.text("feature")?), projection },
        _ => return None,
    })
}
