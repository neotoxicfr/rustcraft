//! Structure data of a chunk in the disk format (`structures`: `References` and `starts`)
//! : chunk keys of the starts that intersect it, and starts born in the chunk with their
//! pieces (common fields `id`, `BB`, `O`, `GD`, plus those of templates and jigsaw pieces).

use std::sync::{Mutex, PoisonError};

use rc_proto::nbt::Nbt;

use crate::decor_blocks::{Blocks, Dir};
use crate::jigsaw::{Element, Projection};
use crate::structure::{Piece, References, Start, StructureGen, chunk_key};
use crate::structure_coded::CodedPiece;
use crate::structure_fortress::{FKind, FPiece};
use crate::structure_stronghold::{Door, ShKind, ShPiece};
use crate::structure_templ::{TKind, TemplPiece};
use crate::template::Mirror;
use crate::terrain::TerrainGenerator;

/// Compound fields of a piece, in writing order.
type Fields = Vec<(String, Nbt)>;

/// Boolean field as the game writes it (a byte).
fn flag(key: &str, value: bool) -> (String, Nbt) {
    (key.to_owned(), Nbt::Byte(i8::from(value)))
}

fn text(key: &str, value: &str) -> (String, Nbt) {
    (key.to_owned(), Nbt::String(value.to_owned()))
}

/// Current value of a piece flag that placement may change.
fn live(flag: &Mutex<bool>) -> bool {
    *flag.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The game's 2D value of a horizontal direction (south 0, west 1, north 2, east 3).
fn dir_2d(d: Dir) -> i32 {
    match d {
        Dir::South => 0,
        Dir::West => 1,
        Dir::North => 2,
        Dir::East => 3,
        _ => -1,
    }
}

fn mirror_name(m: Mirror) -> &'static str {
    match m {
        Mirror::None => "NONE",
        Mirror::LeftRight => "LEFT_RIGHT",
        Mirror::FrontBack => "FRONT_BACK",
    }
}

fn projection(p: Projection) -> Nbt {
    Nbt::String(if p == Projection::TerrainMatching { "terrain_matching" } else { "rigid" }.into())
}

fn element_nbt(e: &Element) -> Nbt {
    match e {
        Element::Single { location, processors, projection: p, legacy, liquid, .. } => {
            let mut f = vec![
                (
                    "element_type".into(),
                    Nbt::String(
                        if *legacy { "minecraft:legacy_single_pool_element" } else { "minecraft:single_pool_element" }
                            .into(),
                    ),
                ),
                ("location".into(), Nbt::String(location.clone())),
                (
                    "processors".into(),
                    match processors {
                        crate::json::Json::Null => Nbt::String("minecraft:empty".into()),
                        j => crate::structure_place::json_to_nbt(j),
                    },
                ),
                ("projection".into(), projection(*p)),
            ];
            // Liquid setting specific to the element, written only if given (optional field).
            if let Some(w) = liquid {
                let s = if *w { "apply_waterlogging" } else { "ignore_waterlogging" };
                f.push(("override_liquid_settings".into(), Nbt::String(s.into())));
            }
            Nbt::Compound(f)
        }
        Element::List { elements, projection: p } => Nbt::Compound(vec![
            ("element_type".into(), Nbt::String("minecraft:list_pool_element".into())),
            ("elements".into(), Nbt::List(elements.iter().map(|e| element_nbt(e)).collect())),
            ("projection".into(), projection(*p)),
        ]),
        Element::Feature { feature, projection: p } => Nbt::Compound(vec![
            ("element_type".into(), Nbt::String("minecraft:feature_pool_element".into())),
            ("feature".into(), Nbt::String(feature.clone())),
            ("projection".into(), projection(*p)),
        ]),
        Element::Empty => {
            Nbt::Compound(vec![("element_type".into(), Nbt::String("minecraft:empty_pool_element".into()))])
        }
    }
}

fn fortress_id(k: FKind) -> &'static str {
    match k {
        FKind::Start => "nestart",
        FKind::BridgeCrossing => "nebcr",
        FKind::BridgeStraight => "nebs",
        FKind::RoomCrossing => "nerc",
        FKind::StairsRoom => "nesr",
        FKind::Throne => "nemt",
        FKind::Entrance => "nece",
        FKind::SmallCorridor => "nesc",
        FKind::SmallCrossing => "nescsc",
        FKind::RightTurn => "nescrt",
        FKind::LeftTurn => "nesclt",
        FKind::CorridorStairs => "neccs",
        FKind::TBalcony => "nectb",
        FKind::StalkRoom => "necsr",
        FKind::EndFiller { .. } => "nebef",
    }
}

fn stronghold_id(k: ShKind, depth: i32) -> &'static str {
    match k {
        ShKind::SpiralStairs { .. } if depth == 0 => "shstart",
        ShKind::StraightHall { .. } => "shs",
        ShKind::Cells => "shph",
        ShKind::BendLeft => "shlt",
        ShKind::BendRight => "shrt",
        ShKind::Crossroads(_) => "shrc",
        ShKind::StairFlight => "shssd",
        ShKind::SpiralStairs { .. } => "shsd",
        ShKind::FiveWay { .. } => "sh5c",
        ShKind::ChestHall => "shcc",
        ShKind::BookRoom { .. } => "shli",
        ShKind::PortalChamber => "shpr",
        ShKind::Filler { .. } => "shfc",
    }
}

fn door_name(d: Door) -> &'static str {
    match d {
        Door::Opening => "OPENING",
        Door::Wood => "WOOD_DOOR",
        Door::Grates => "GRATES",
        Door::Iron => "IRON_DOOR",
    }
}

/// Own fields of a stronghold piece: the entry door for every piece (the game rejects a piece
/// without it, and with it the whole start), then those of its type.
fn stronghold_fields(sp: &ShPiece, extra: &mut Fields) {
    extra.push(text("EntryDoor", door_name(sp.door)));
    match sp.kind {
        ShKind::StraightHall { left, right } => extra.extend([flag("Left", left), flag("Right", right)]),
        ShKind::Crossroads(kind) => extra.push(("Type".into(), Nbt::Int(kind))),
        ShKind::SpiralStairs { source } => extra.push(flag("Source", source)),
        ShKind::FiveWay { left_low, left_high, right_low, right_high } => extra.extend([
            flag("leftLow", left_low),
            flag("leftHigh", left_high),
            flag("rightLow", right_low),
            flag("rightHigh", right_high),
        ]),
        ShKind::ChestHall => extra.push(flag("Chest", live(&sp.placed))),
        ShKind::BookRoom { tall } => extra.push(flag("Tall", tall)),
        ShKind::PortalChamber => extra.push(flag("Mob", live(&sp.placed))),
        ShKind::Filler { steps } => extra.push(("Steps".into(), Nbt::Int(steps))),
        ShKind::Cells | ShKind::BendLeft | ShKind::BendRight | ShKind::StairFlight => {}
    }
}

/// Own fields of a Nether fortress piece: seed of an end filler, chest still to place in a
/// corridor turn, spawner already placed in the throne room.
fn fortress_fields(fp: &FPiece, extra: &mut Fields) {
    match fp.kind {
        FKind::EndFiller { seed } => extra.push(("Seed".into(), Nbt::Int(seed))),
        FKind::LeftTurn | FKind::RightTurn => extra.push(flag("Chest", live(&fp.flag))),
        FKind::Throne => extra.push(flag("Mob", live(&fp.flag))),
        _ => {}
    }
}

/// Own fields of a template piece: template and position, then what the game reads back for
/// its type (it rejects a ruin without its biome type and a portal without its placement or
/// properties). `pos` and `height_adjusted`: what the caller read of the piece, at one same
/// instant. Returns the piece type identifier.
fn template_fields(tp: &TemplPiece, pos: [i32; 3], height_adjusted: bool, extra: &mut Fields) -> &'static str {
    let (id, name) = match &tp.kind {
        TKind::Portal { .. } => ("rupo", tp.location.as_str()),
        TKind::Shipwreck { .. } => ("shipwreck", tp.location.as_str()),
        TKind::OceanRuin { .. } => ("orp", tp.location.as_str()),
        TKind::Igloo { .. } => ("iglu", tp.location.as_str()),
        TKind::NetherFossil => ("nefos", tp.location.as_str()),
        TKind::EndCity => ("ecp", tp.location.trim_start_matches("minecraft:end_city/")),
        TKind::Mansion => ("wmp", tp.location.trim_start_matches("minecraft:woodland_mansion/")),
    };
    extra.push(("TPX".into(), Nbt::Int(pos[0])));
    extra.push(("TPY".into(), Nbt::Int(pos[1])));
    extra.push(("TPZ".into(), Nbt::Int(pos[2])));
    extra.push(text("Template", name));
    let rotation = tp.rot.name();
    match &tp.kind {
        TKind::Portal { placement, cold, overgrown, vines, air_pocket, mossiness, blackstone } => {
            extra.push(text("Rotation", rotation));
            extra.push(text("Mirror", mirror_name(tp.mirror)));
            extra.push(text("VerticalPlacement", placement.name()));
            let properties = vec![
                flag("cold", *cold),
                ("mossiness".into(), Nbt::Float(*mossiness)),
                flag("air_pocket", *air_pocket),
                flag("overgrown", *overgrown),
                flag("vines", *vines),
                flag("replace_with_blackstone", *blackstone),
            ];
            extra.push(("Properties".into(), Nbt::Compound(properties)));
        }
        TKind::Shipwreck { beached, .. } => {
            extra.push(flag("isBeached", *beached));
            extra.push(text("Rot", rotation));
            extra.push(flag("height_adjusted", height_adjusted));
        }
        TKind::OceanRuin { large, warm, integrity } => {
            extra.push(text("Rot", rotation));
            extra.push(("Integrity".into(), Nbt::Float(*integrity)));
            extra.push(text("BiomeType", if *warm { "WARM" } else { "COLD" }));
            extra.push(flag("IsLarge", *large));
        }
        TKind::Igloo { .. } | TKind::NetherFossil => extra.push(text("Rot", rotation)),
        TKind::EndCity => {
            extra.push(text("Rot", rotation));
            let overwrite =
                !tp.procs.iter().any(|p| matches!(p, crate::structure_place::Proc::Ignore(v) if v.len() > 1));
            extra.push(flag("OW", overwrite));
        }
        TKind::Mansion => {
            extra.push(text("Rot", rotation));
            extra.push(text("Mi", mirror_name(tp.mirror)));
        }
    }
    id
}

/// Compound of a piece: type identifier, box, orientation, depth and own fields.
pub(crate) fn piece_nbt(p: &Piece) -> Nbt {
    let mut bb = p.bbox();
    let mut f: Fields = Vec::new();
    let mut extra: Fields = Vec::new();
    let (id, o, gd): (String, i32, i32) = match p {
        Piece::Jigsaw(j) => {
            extra.push(("PosX".into(), Nbt::Int(j.pos[0])));
            extra.push(("PosY".into(), Nbt::Int(j.pos[1])));
            extra.push(("PosZ".into(), Nbt::Int(j.pos[2])));
            extra.push(("ground_level_delta".into(), Nbt::Int(j.ground_delta)));
            extra.push(("pool_element".into(), element_nbt(&j.element)));
            extra.push(("rotation".into(), Nbt::String(j.rot.name().into())));
            let junctions = j
                .junctions
                .iter()
                .map(|k| {
                    Nbt::Compound(vec![
                        ("source_x".into(), Nbt::Int(k.x)),
                        ("source_ground_y".into(), Nbt::Int(k.ground_y)),
                        ("source_z".into(), Nbt::Int(k.z)),
                        ("delta_y".into(), Nbt::Int(k.dy)),
                        ("dest_proj".into(), projection(k.projection)),
                    ])
                })
                .collect();
            extra.push(("junctions".into(), Nbt::List(junctions)));
            let liquid = if j.waterlog { "apply_waterlogging" } else { "ignore_waterlogging" };
            extra.push(("liquid_settings".into(), Nbt::String(liquid.into())));
            ("jigsaw".into(), -1, 0)
        }
        Piece::Coded { data, .. } => match &**data {
            CodedPiece::BuriedTreasure { chest } => {
                // Once the chest is placed, the piece is its block.
                if let Some(&p) = chest.get() {
                    bb = crate::template::BBox::new(p, p);
                }
                ("btp".into(), -1, 0)
            }
            // Mineshaft: type (0 normal, 1 badlands) and own fields, read back by the game
            // when it generates the continuation of a singleplayer world.
            CodedPiece::MsRoom { mesa, entrances } => {
                extra.push(("MST".into(), Nbt::Int(i32::from(*mesa))));
                let boxes = entrances
                    .iter()
                    .map(|b| Nbt::IntArray(vec![b.min[0], b.min[1], b.min[2], b.max[0], b.max[1], b.max[2]]))
                    .collect();
                extra.push(("Entrances".into(), Nbt::List(boxes)));
                ("msroom".into(), -1, 0)
            }
            CodedPiece::MsCorridor { mesa, dir, rails, spider, sections, spider_placed } => {
                extra.push(("MST".into(), Nbt::Int(i32::from(*mesa))));
                extra.push(("hr".into(), Nbt::Byte(i8::from(*rails))));
                extra.push(("sc".into(), Nbt::Byte(i8::from(*spider))));
                let hps = spider_placed.load(std::sync::atomic::Ordering::Relaxed);
                extra.push(("hps".into(), Nbt::Byte(i8::from(hps))));
                extra.push(("Num".into(), Nbt::Int(*sections)));
                ("mscorridor".into(), dir_2d(*dir), 0)
            }
            CodedPiece::MsCrossing { mesa, dir, two_floors } => {
                extra.push(("MST".into(), Nbt::Int(i32::from(*mesa))));
                extra.push(("tf".into(), Nbt::Byte(i8::from(*two_floors))));
                extra.push(("D".into(), Nbt::Int(dir_2d(*dir))));
                ("mscrossing".into(), -1, 0)
            }
            CodedPiece::MsStairs { mesa, dir } => {
                extra.push(("MST".into(), Nbt::Int(i32::from(*mesa))));
                ("msstairs".into(), dir_2d(*dir), 0)
            }
            CodedPiece::Stronghold(sp) => {
                stronghold_fields(sp, &mut extra);
                (stronghold_id(sp.kind, sp.depth).into(), dir_2d(sp.orient), sp.depth)
            }
            CodedPiece::Fortress(fp) => {
                fortress_fields(fp, &mut extra);
                (fortress_id(fp.kind).into(), dir_2d(fp.orient), fp.depth)
            }
            CodedPiece::Monument(m) => ("omb".into(), dir_2d(m.orient), 0),
            // Scattered piece: box moved at first placement, dimensions, kept height (−1:
            // not yet placed) and placement flags, read back at load (`restore_placement_state`).
            CodedPiece::Scattered(sp) => {
                use crate::structure_scattered::SKind;
                let st = sp.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                bb = st.bbox;
                extra.push(("Width".into(), Nbt::Int(sp.width)));
                extra.push(("Height".into(), Nbt::Int(sp.height)));
                extra.push(("Depth".into(), Nbt::Int(sp.depth)));
                extra.push(("HPos".into(), Nbt::Int(st.hpos)));
                let id = match &st.kind {
                    SKind::Pyramid { chests, .. } => {
                        for (i, c) in chests.iter().enumerate() {
                            extra.push(flag(&format!("hasPlacedChest{i}"), *c));
                        }
                        "tedp"
                    }
                    SKind::Jungle { trap1, trap2, main, hidden } => {
                        extra.push(flag("placedMainChest", *main));
                        extra.push(flag("placedHiddenChest", *hidden));
                        extra.push(flag("placedTrap1", *trap1));
                        extra.push(flag("placedTrap2", *trap2));
                        "tejp"
                    }
                    SKind::SwampHut { witch, cat } => {
                        extra.push(flag("Witch", *witch));
                        extra.push(flag("Cat", *cat));
                        "tesh"
                    }
                };
                (id.into(), dir_2d(sp.orient), 0)
            }
            CodedPiece::Template(tp) => {
                // The game computes a template piece's box again from its position when it places
                // it: a shipwreck whose height was adjusted saves its box at that height. The box
                // spans the position's Y up (rotations and mirrors stay horizontal).
                let (pos, height_adjusted) = tp.position_and_adjusted();
                let dy = pos[1] - bb.min[1];
                bb = crate::template::BBox::new(
                    [bb.min[0], bb.min[1] + dy, bb.min[2]],
                    [bb.max[0], bb.max[1] + dy, bb.max[2]],
                );
                (template_fields(tp, pos, height_adjusted, &mut extra).into(), -1, 0)
            }
        },
    };
    f.push(("id".into(), Nbt::String(format!("minecraft:{id}"))));
    f.push(("BB".into(), Nbt::IntArray(vec![bb.min[0], bb.min[1], bb.min[2], bb.max[0], bb.max[1], bb.max[2]])));
    f.push(("O".into(), Nbt::Int(o)));
    f.push(("GD".into(), Nbt::Int(gd)));
    f.extend(extra);
    Nbt::Compound(f)
}

fn start_nbt(sg: &StructureGen, s: &Start) -> Nbt {
    Nbt::Compound(vec![
        ("id".into(), Nbt::String(sg.defs[s.structure].id.clone())),
        ("ChunkX".into(), Nbt::Int(s.cx)),
        ("ChunkZ".into(), Nbt::Int(s.cz)),
        ("references".into(), Nbt::Int(0)),
        ("Children".into(), Nbt::List(s.pieces.iter().map(piece_nbt).collect())),
    ])
}

/// `structures` compound of the chunk (starts born here, references of the neighbouring starts).
pub fn chunk_structures(sg: &StructureGen, cx: i32, cz: i32, t: &TerrainGenerator, b: &Blocks) -> Nbt {
    chunk_structures_in(sg, cx, cz, t, b, None)
}

/// Same, with a height band (bottom, top excluded) outside which the starts born here are
/// rejected: converted chunk of an old world, regenerated below y = 0.
pub fn chunk_structures_in(
    sg: &StructureGen,
    cx: i32,
    cz: i32,
    t: &TerrainGenerator,
    b: &Blocks,
    band: Option<(i32, i32)>,
) -> Nbt {
    chunk_structures_from(sg, cx, cz, t, b, band, &sg.references(cx, cz, t, b))
}

/// [`chunk_structures_in`] from references of the chunk already walked (the caller also needs
/// them for the terrain: one walk for both).
pub fn chunk_structures_from(
    sg: &StructureGen,
    cx: i32,
    cz: i32,
    t: &TerrainGenerator,
    b: &Blocks,
    band: Option<(i32, i32)>,
    references: &References,
) -> Nbt {
    let starts = chunk_starts(sg, cx, cz, t, b, band);
    let refs: Vec<(String, Nbt)> = references
        .iter()
        .map(|(&s, lists)| {
            let keys: Vec<i64> = lists
                .iter()
                .filter_map(|l| l.iter().find(|st| st.structure == s).map(|st| chunk_key(st.cx, st.cz)))
                .collect();
            (sg.defs[s].id.clone(), Nbt::LongArray(keys))
        })
        .collect();
    Nbt::Compound(vec![("References".into(), Nbt::Compound(refs)), ("starts".into(), starts)])
}

/// The `starts` compound of [`chunk_structures_in`] alone, without walking the references.
pub fn chunk_starts(
    sg: &StructureGen,
    cx: i32,
    cz: i32,
    t: &TerrainGenerator,
    b: &Blocks,
    band: Option<(i32, i32)>,
) -> Nbt {
    let starts = sg.starts(cx, cz, t, b);
    let kept = starts.iter().filter(|s| band.is_none_or(|(lo, hi)| s.bbox.min[1] >= lo && s.bbox.max[1] < hi));
    Nbt::Compound(kept.map(|s| (sg.defs[s.structure].id.clone(), start_nbt(sg, s))).collect())
}

/// Piece whose saved fields change when it is placed: kept height and moved box (pyramid,
/// temple, hut, shipwreck, buried treasure), chest or spawner placed (stronghold, Nether
/// fortress, mineshaft).
fn has_placement_state(piece: &Nbt) -> bool {
    matches!(
        piece.get("id").and_then(Nbt::as_str),
        Some(
            "minecraft:tedp"
                | "minecraft:tejp"
                | "minecraft:tesh"
                | "minecraft:shipwreck"
                | "minecraft:shcc"
                | "minecraft:shpr"
                | "minecraft:nescrt"
                | "minecraft:nesclt"
                | "minecraft:nemt"
                | "minecraft:mscorridor"
                | "minecraft:btp"
        )
    )
}

/// Pieces with a placement state of the starts born in the chunk and recorded in
/// `structures`: `f(start name, piece index, live piece, recorded compound)`. Nothing is read
/// from the generator as long as the compound holds no such piece (common case).
fn each_piece_with_placement_state(
    sg: &StructureGen,
    cx: i32,
    cz: i32,
    t: &TerrainGenerator,
    b: &Blocks,
    structures: &Nbt,
    f: impl FnMut(&str, usize, &Piece, &Nbt),
) {
    if let Some(live) = placement_state_starts(sg, cx, cz, t, b, structures) {
        each_piece_in(sg, &live, structures, f);
    }
}

/// The start list of chunk (cx, cz) when its `structures` compound records pieces with a
/// placement state, `None` otherwise (nothing read from the generator then): the list a caller
/// holds to restore, place and rewrite on the same pieces.
pub fn placement_state_starts(
    sg: &StructureGen,
    cx: i32,
    cz: i32,
    t: &TerrainGenerator,
    b: &Blocks,
    structures: &Nbt,
) -> Option<std::sync::Arc<Vec<Start>>> {
    let Some(Nbt::Compound(starts)) = structures.get("starts") else { return None };
    let has = |s: &Nbt| matches!(s.get("Children"), Some(Nbt::List(ch)) if ch.iter().any(has_placement_state));
    starts.iter().any(|(_, s)| has(s)).then(|| sg.starts(cx, cz, t, b))
}

/// [`each_piece_with_placement_state`] on the given start list of the chunk.
fn each_piece_in(sg: &StructureGen, live: &[Start], structures: &Nbt, mut f: impl FnMut(&str, usize, &Piece, &Nbt)) {
    let Some(Nbt::Compound(starts)) = structures.get("starts") else { return };
    for (name, saved) in starts {
        let Some(Nbt::List(children)) = saved.get("Children") else { continue };
        let Some(st) = live.iter().find(|s| sg.defs[s.structure].id == *name) else { continue };
        for (i, child) in children.iter().enumerate() {
            if has_placement_state(child)
                && let Some(p) = st.pieces.get(i)
            {
                f(name, i, p, child);
            }
        }
    }
}

/// The live piece has gone past its generation state (height kept, chest or spawner placed):
/// its compound must be written again. A piece of a start computed again after a restart or a
/// clear of the start cache has not, and must not overwrite the recorded state.
fn placement_changed(p: &Piece) -> bool {
    let Piece::Coded { data, .. } = p else { return false };
    match &**data {
        CodedPiece::Scattered(sp) => sp.state.lock().unwrap_or_else(PoisonError::into_inner).hpos >= 0,
        CodedPiece::Template(tp) => matches!(&tp.kind, TKind::Shipwreck { adjusted, .. } if live(adjusted)),
        CodedPiece::Stronghold(sp) => live(&sp.placed),
        // Turns: the flag is the chest still to place; throne: the spawner already placed. The
        // other fortress pieces place nothing (their flag stays unset).
        CodedPiece::Fortress(fp) => match fp.kind {
            FKind::Throne => live(&fp.flag),
            FKind::RightTurn | FKind::LeftTurn => !live(&fp.flag),
            _ => false,
        },
        CodedPiece::MsCorridor { spider_placed, .. } => spider_placed.load(std::sync::atomic::Ordering::Relaxed),
        CodedPiece::BuriedTreasure { chest } => chest.get().is_some(),
        _ => false,
    }
}

/// Reads back the placement state recorded in the `structures` compound of the chunk into the
/// generator's pieces never yet placed: after a restart or a clear of the start cache, the rest
/// of a pyramid or a shipwreck is placed at the height of its first part instead of being
/// measured again, and a spider corridor whose spawner is placed gets no second one in the next
/// chunk it crosses (the game reads the same fields back). The other chest and spawner flags are
/// not read back: each sits in one chunk, decorated once.
///
/// It only reads the compound it is given. A decoration gives those of its 3 × 3 chunks; the
/// starting chunk of a corridor that comes from farther is up to whoever holds the chunks, before
/// the decoration ([`spider_corridor_over`]).
pub fn restore_placement_state(sg: &StructureGen, cx: i32, cz: i32, t: &TerrainGenerator, b: &Blocks, structures: &Nbt) {
    each_piece_with_placement_state(sg, cx, cz, t, b, structures, restore_piece);
}

/// [`restore_placement_state`] into the given start list of the chunk
/// ([`placement_state_starts`]).
pub fn restore_placement_state_in(sg: &StructureGen, live: &[Start], structures: &Nbt) {
    each_piece_in(sg, live, structures, restore_piece);
}

fn restore_piece(_: &str, _: usize, p: &Piece, child: &Nbt) {
    let Piece::Coded { data, .. } = p else { return };
    match &**data {
        CodedPiece::Scattered(sp) => restore_scattered(sp, child),
        CodedPiece::Template(tp) => restore_shipwreck_height(tp, child),
        CodedPiece::MsCorridor { spider_placed, .. }
            if child.get("hps").and_then(Nbt::as_i64).is_some_and(|v| v != 0) =>
        {
            spider_placed.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        _ => {}
    }
}

/// Shipwreck whose recorded height was adjusted: position and flag taken back (the box follows
/// the position when it is written).
fn restore_shipwreck_height(tp: &TemplPiece, child: &Nbt) {
    let TKind::Shipwreck { adjusted, .. } = &tp.kind else { return };
    let int = |k: &str| child.get(k).and_then(Nbt::as_i64).and_then(|v| i32::try_from(v).ok());
    if int("height_adjusted") != Some(1) {
        return;
    }
    let (Some(x), Some(y), Some(z)) = (int("TPX"), int("TPY"), int("TPZ")) else { return };
    let mut adjusted = adjusted.lock().unwrap_or_else(PoisonError::into_inner);
    if !*adjusted {
        *tp.pos.lock().unwrap_or_else(PoisonError::into_inner) = [x, y, z];
        *adjusted = true;
    }
}

/// Scattered piece (kept height, moved box, flags). A compound without `HPos` (old Rustcraft
/// save) or with a negative `HPos` leaves the piece as it is.
fn restore_scattered(sp: &crate::structure_scattered::ScatPiece, child: &Nbt) {
    use crate::structure_scattered::SKind;
    let Some(hpos) = child.get("HPos").and_then(Nbt::as_i64).and_then(|h| i32::try_from(h).ok()).filter(|h| *h >= 0) else { return };
    let Some(Nbt::IntArray(bb)) = child.get("BB") else { return };
    let [x0, y0, z0, x1, y1, z1] = bb[..] else { return };
    let mut st = sp.state.lock().unwrap_or_else(PoisonError::into_inner);
    if st.hpos >= 0 {
        return;
    }
    st.hpos = hpos;
    st.bbox = crate::template::BBox::new([x0, y0, z0], [x1, y1, z1]);
    let flag = |k: &str| child.get(k).and_then(Nbt::as_i64).is_some_and(|v| v != 0);
    match &mut st.kind {
        SKind::Pyramid { chests, .. } => {
            for (i, c) in chests.iter_mut().enumerate() {
                *c = flag(&format!("hasPlacedChest{i}"));
            }
        }
        SKind::Jungle { trap1, trap2, main, hidden } => {
            *main = flag("placedMainChest");
            *hidden = flag("placedHiddenChest");
            *trap1 = flag("placedTrap1");
            *trap2 = flag("placedTrap2");
        }
        SKind::SwampHut { witch, cat } => {
            *witch = flag("Witch");
            *cat = flag("Cat");
        }
    }
}

/// Rewrites into the `structures` compound of the chunk the pieces whose placement changed them
/// (height, moved box, chest or spawner placed), as the game writes the current state of its
/// pieces: the spawns of the hut (witch, black cat) read this box, and the official reader takes
/// back a shipwreck's adjusted height instead of measuring it again. Returns whether anything changed.
pub fn refresh_placement_state(
    sg: &StructureGen,
    cx: i32,
    cz: i32,
    t: &TerrainGenerator,
    b: &Blocks,
    structures: &mut Nbt,
) -> bool {
    placement_state_starts(sg, cx, cz, t, b, structures)
        .is_some_and(|live| refresh_placement_state_in(sg, &live, structures))
}

/// [`refresh_placement_state`] from the given start list of the chunk (the one the placement
/// used).
pub fn refresh_placement_state_in(sg: &StructureGen, live: &[Start], structures: &mut Nbt) -> bool {
    let mut fresh: Vec<PlacedPiece> = Vec::new();
    each_piece_in(sg, live, structures, |name, i, p, _| {
        if placement_changed(p) {
            fresh.push((name.to_owned(), i, piece_nbt(p)));
        }
    });
    write_placed_pieces(structures, &fresh)
}

/// A start born in chunk `start` has a spider corridor that crosses chunk `over` and whose spawner
/// is placed, or not yet (`placed`). The only piece placed over several chunks whose flag counts in
/// the next one, and a mineshaft reaches about 6 chunks from its starting chunk: well outside the
/// 3 × 3 chunks of a decoration.
pub fn spider_corridor_over(
    sg: &StructureGen,
    start: (i32, i32),
    over: (i32, i32),
    placed: bool,
    t: &TerrainGenerator,
    b: &Blocks,
) -> bool {
    let crosses = |p: &Piece| {
        let (bb, (x, z)) = (p.bbox(), (over.0 * 16, over.1 * 16));
        bb.min[0] <= x + 15 && bb.max[0] >= x && bb.min[2] <= z + 15 && bb.max[2] >= z
    };
    sg.starts(start.0, start.1, t, b).iter().flat_map(|s| &s.pieces).any(|p| {
        let Piece::Coded { data, .. } = p else { return false };
        matches!(&**data, CodedPiece::MsCorridor { spider: true, spider_placed, .. }
            if spider_placed.load(std::sync::atomic::Ordering::Relaxed) == placed)
            && crosses(p)
    })
}

/// One of `starts` has a spider corridor whose spawner is placed.
pub fn spider_spawner_placed(starts: &[Start]) -> bool {
    starts.iter().flat_map(|s| &s.pieces).any(|p| {
        let Piece::Coded { data, .. } = p else { return false };
        matches!(&**data, CodedPiece::MsCorridor { spider: true, spider_placed, .. }
            if spider_placed.load(std::sync::atomic::Ordering::Relaxed))
    })
}

/// A piece whose placement changed it: (start name, index among the start's pieces, compound).
pub type PlacedPiece = (String, usize, Nbt);

/// Pieces of the starts born in chunk (cx, cz) whose placement changed them, read on the live
/// starts: what the chunk's `structures` compound must take again when it was written before
/// those placements (a stronghold corridor placed far from its starting chunk, once that chunk
/// left the generator).
pub fn placed_pieces(sg: &StructureGen, cx: i32, cz: i32, t: &TerrainGenerator, b: &Blocks) -> Vec<PlacedPiece> {
    let mut out = Vec::new();
    for st in sg.starts(cx, cz, t, b).iter() {
        let name = &sg.defs[st.structure].id;
        for (i, p) in st.pieces.iter().enumerate().filter(|(_, p)| placement_changed(p)) {
            out.push((name.clone(), i, piece_nbt(p)));
        }
    }
    out
}

/// Writes `pieces` into a chunk's `structures` compound, each over the recorded piece of the same
/// start and index when that one has a placement state (a start recorded otherwise is left as it
/// is). Returns whether anything changed.
pub fn write_placed_pieces(structures: &mut Nbt, pieces: &[PlacedPiece]) -> bool {
    let Nbt::Compound(root) = structures else { return false };
    let Some((_, Nbt::Compound(starts))) = root.iter_mut().find(|(k, _)| k == "starts") else { return false };
    let mut changed = false;
    for (name, i, n) in pieces {
        if let Some((_, Nbt::Compound(s))) = starts.iter_mut().find(|(k, _)| k == name)
            && let Some((_, Nbt::List(ch))) = s.iter_mut().find(|(k, _)| k == "Children")
            && let Some(slot) = ch.get_mut(*i)
            && has_placement_state(slot)
            && slot != n
        {
            *slot = n.clone();
            changed = true;
        }
    }
    changed
}

/// Starting chunks of the starts a chunk's `structures` compound references (its `References`
/// lists), each once.
pub fn referenced_start_chunks(structures: &Nbt) -> Vec<(i32, i32)> {
    let Some(Nbt::Compound(refs)) = structures.get("References") else { return Vec::new() };
    let mut out: Vec<(i32, i32)> = Vec::new();
    for (_, keys) in refs {
        let Nbt::LongArray(keys) = keys else { continue };
        for &k in keys {
            let q = (k as i32, (k >> 32) as i32);
            if !out.contains(&q) {
                out.push(q);
            }
        }
    }
    out
}

/// The `structures` compound `saved` of an old chunk with what `fresh` adds: a valid recorded start
/// stays, the references to a structure are the ones of both.
pub fn added_to_recorded(saved: Nbt, fresh: Nbt) -> Nbt {
    let Nbt::Compound(mut saved) = saved else { return fresh };
    let Nbt::Compound(fresh) = fresh else { return Nbt::Compound(saved) };
    for (part, added) in fresh {
        let Some((_, Nbt::Compound(held))) = saved.iter_mut().find(|(k, _)| *k == part) else {
            saved.retain(|(k, _)| *k != part);
            saved.push((part, added));
            continue;
        };
        let Nbt::Compound(added) = added else { continue };
        for (structure, value) in added {
            match (held.iter_mut().find(|(k, _)| *k == structure).map(|(_, v)| v), value) {
                (None, value) => held.push((structure, value)),
                (Some(Nbt::LongArray(old)), Nbt::LongArray(new)) => {
                    for chunk in new {
                        if !old.contains(&chunk) {
                            old.push(chunk);
                        }
                    }
                }
                (Some(old), new) if old.get("id").and_then(Nbt::as_str) == Some("INVALID") => *old = new,
                (Some(_), _) => {}
            }
        }
    }
    Nbt::Compound(saved)
}

/// The valid starts recorded in a chunk's `structures` compound: structure and box (x and z) of all
/// the pieces.
pub fn recorded_starts(structures: &Nbt) -> Vec<(String, [i32; 4])> {
    let Some(Nbt::Compound(starts)) = structures.get("starts") else { return Vec::new() };
    let valid = starts.iter().filter(|(_, start)| start.get("id").and_then(Nbt::as_str) != Some("INVALID"));
    let area = |start: &Nbt| {
        let Some(Nbt::List(pieces)) = start.get("Children") else { return None };
        let of_piece = |piece: &Nbt| match piece.get("BB") {
            Some(Nbt::IntArray(b)) if b.len() == 6 => Some([b[0], b[2], b[3], b[5]]),
            _ => None,
        };
        let join = |a: [i32; 4], b: [i32; 4]| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])];
        pieces.iter().filter_map(of_piece).reduce(join)
    };
    valid.filter_map(|(name, start)| Some((name.clone(), area(start)?))).collect()
}

/// Structures born in a chunk from its disk compound (`None`: nothing recorded).
pub fn saved_starts(structures: &Nbt) -> Option<Vec<String>> {
    match structures.get("starts") {
        Some(Nbt::Compound(f)) => Some(
            f.iter()
                .filter(|(_, v)| v.get("id").and_then(Nbt::as_str) != Some("INVALID"))
                .map(|(k, _)| k.clone())
                .collect(),
        ),
        _ => None,
    }
}

#[cfg(test)]
#[path = "structure_save_tests.rs"]
mod save_tests;

#[cfg(test)]
#[path = "structure_placement_tests.rs"]
mod placement_tests;
