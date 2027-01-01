//! Command tree (`docs/specs/commands.md` § 1): `commands` packet and the 63 argument types
//! with their properties.

use rc_proto::varint::read_varint;
use rc_proto::{Decode, Error, Reader, Result, read_count, read_str};

/// Kind of a node (`flags & 0x03`, 3 treated as root).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Root,
    Literal,
    Argument,
}

/// Bounds of a numeric argument (absent = type defaults).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bounds<T> {
    pub min: Option<T>,
    pub max: Option<T>,
}

/// Argument type and its properties (§ 1.3).
#[derive(Debug, Clone, PartialEq)]
pub enum ArgType {
    Bool,
    Float(Bounds<f32>),
    Double(Bounds<f64>),
    Integer(Bounds<i32>),
    Long(Bounds<i64>),
    /// 0 single word, 1 phrase, 2 greedy.
    String(u8),
    /// (a single entity, players only).
    Entity {
        single: bool,
        players: bool,
    },
    GameProfile,
    BlockPos,
    ColumnPos,
    Vec3,
    Vec2,
    BlockState,
    BlockPredicate,
    ItemStack,
    ItemPredicate,
    TeamColor,
    HexColor,
    Component,
    Style,
    Message,
    NbtCompoundTag,
    NbtTag,
    NbtPath,
    Objective,
    ObjectiveCriteria,
    Operation,
    Particle,
    Angle,
    Rotation,
    ScoreboardSlot,
    ScoreHolder {
        multiple: bool,
    },
    Swizzle,
    Team,
    ItemSlot,
    ItemSlots,
    ResourceLocation,
    Function,
    EntityAnchor,
    IntRange,
    FloatRange,
    Dimension,
    Gamemode,
    /// In ticks.
    Time(Bounds<i32>),
    /// Regular expression to match from the cursor on (its refusal text is dropped).
    Pattern(String),
    ResourceOrTag(String),
    Resource(String),
    ResourceSelector(String),
    TemplateMirror,
    TemplateRotation,
    Heightmap,
    LootTable,
    LootPredicate,
    LootModifier,
    ContextFloatProvider,
    ContextIntProvider,
    SlotSource,
    Dialog,
    Feature,
    SwingAnimation,
    Uuid,
}

/// Identifiers of the `command_argument_type` registry, in index order.
pub const ARG_TYPE_NAMES: [&str; 63] = [
    "angle",
    "block_pos",
    "block_predicate",
    "block_state",
    "bool",
    "column_pos",
    "component",
    "context_float_provider",
    "context_int_provider",
    "dialog",
    "dimension",
    "double",
    "entity",
    "entity_anchor",
    "feature",
    "float",
    "float_range",
    "function",
    "game_profile",
    "gamemode",
    "greedy_string",
    "heightmap",
    "hex_color",
    "int_range",
    "integer",
    "item_predicate",
    "item_slot",
    "item_slots",
    "item_stack",
    "long",
    "loot_modifier",
    "loot_predicate",
    "loot_table",
    "message",
    "nbt_compound_tag",
    "nbt_path",
    "nbt_tag",
    "objective",
    "objective_criteria",
    "operation",
    "particle",
    "pattern",
    "quoted_string",
    "resource",
    "resource_location",
    "resource_or_tag",
    "resource_selector",
    "rotation",
    "score_holder",
    "scoreboard_slot",
    "slot_source",
    "style",
    "swing_animation",
    "swizzle",
    "team",
    "team_color",
    "template_mirror",
    "template_rotation",
    "time",
    "uuid",
    "vec2",
    "vec3",
    "word",
];

fn bounds<'a, T>(r: &mut Reader<'a>, read: impl Fn(&mut Reader<'a>) -> Result<T>) -> Result<Bounds<T>> {
    let flags = r.u8()?;
    let min = if flags & 1 != 0 { Some(read(r)?) } else { None };
    let max = if flags & 2 != 0 { Some(read(r)?) } else { None };
    Ok(Bounds { min, max })
}

fn ident(r: &mut Reader<'_>) -> Result<String> {
    Ok(read_str(r, rc_proto::STRING_MAX_DEFAULT)?.to_owned())
}

impl ArgType {
    /// Index in the registry then properties.
    pub fn read(id: i32, r: &mut Reader<'_>) -> Result<Self> {
        use ArgType as A;
        Ok(match id {
            0 => A::Angle,
            1 => A::BlockPos,
            2 => A::BlockPredicate,
            3 => A::BlockState,
            4 => A::Bool,
            5 => A::ColumnPos,
            6 => A::Component,
            7 => {
                // What the value may refer to (`context_key_set`): checked by the server.
                read_varint(r)?;
                A::ContextFloatProvider
            }
            8 => {
                // What the value may refer to (`context_key_set`): checked by the server.
                read_varint(r)?;
                A::ContextIntProvider
            }
            9 => A::Dialog,
            10 => A::Dimension,
            11 => A::Double(bounds(r, f64::decode)?),
            12 => {
                let f = r.u8()?;
                A::Entity { single: f & 1 != 0, players: f & 2 != 0 }
            }
            13 => A::EntityAnchor,
            14 => A::Feature,
            15 => A::Float(bounds(r, f32::decode)?),
            16 => A::FloatRange,
            17 => A::Function,
            18 => A::GameProfile,
            19 => A::Gamemode,
            20 => A::String(2),
            21 => A::Heightmap,
            22 => A::HexColor,
            23 => A::IntRange,
            24 => A::Integer(bounds(r, i32::decode)?),
            25 => A::ItemPredicate,
            26 => A::ItemSlot,
            27 => A::ItemSlots,
            28 => A::ItemStack,
            29 => A::Long(bounds(r, i64::decode)?),
            30 => {
                // What the value may refer to (`context_key_set`): checked by the server.
                read_varint(r)?;
                A::LootModifier
            }
            31 => {
                // What the value may refer to (`context_key_set`): checked by the server.
                read_varint(r)?;
                A::LootPredicate
            }
            32 => {
                // What the value may refer to (`context_key_set`): checked by the server.
                read_varint(r)?;
                A::LootTable
            }
            33 => A::Message,
            34 => A::NbtCompoundTag,
            35 => A::NbtPath,
            36 => A::NbtTag,
            37 => A::Objective,
            38 => A::ObjectiveCriteria,
            39 => A::Operation,
            40 => A::Particle,
            41 => {
                let pattern = ident(r)?;
                if bool::decode(r)? {
                    rc_proto::nbt::read(r)?;
                }
                A::Pattern(pattern)
            }
            42 => A::String(1),
            43 => A::Resource(ident(r)?),
            44 => A::ResourceLocation,
            45 => A::ResourceOrTag(ident(r)?),
            46 => A::ResourceSelector(ident(r)?),
            47 => A::Rotation,
            48 => A::ScoreHolder { multiple: bool::decode(r)? },
            49 => A::ScoreboardSlot,
            50 => {
                // What the value may refer to (`context_key_set`): checked by the server.
                read_varint(r)?;
                A::SlotSource
            }
            51 => A::Style,
            52 => A::SwingAnimation,
            53 => A::Swizzle,
            54 => A::Team,
            55 => A::TeamColor,
            56 => A::TemplateMirror,
            57 => A::TemplateRotation,
            58 => A::Time(bounds(r, i32::decode)?),
            59 => A::Uuid,
            60 => {
                // Whether whole numbers aim at the middle of the block: the server's business.
                bool::decode(r)?;
                A::Vec2
            }
            61 => {
                // Whether whole numbers aim at the middle of the block: the server's business.
                bool::decode(r)?;
                A::Vec3
            }
            62 => A::String(0),
            _ => return Err(Error::InvalidValue { what: "command argument type", value: id.into() }),
        })
    }

    /// Index in the registry.
    pub fn id(&self) -> usize {
        use ArgType as A;
        match self {
            A::Angle => 0,
            A::BlockPos => 1,
            A::BlockPredicate => 2,
            A::BlockState => 3,
            A::Bool => 4,
            A::ColumnPos => 5,
            A::Component => 6,
            A::ContextFloatProvider => 7,
            A::ContextIntProvider => 8,
            A::Dialog => 9,
            A::Dimension => 10,
            A::Double(_) => 11,
            A::Entity { .. } => 12,
            A::EntityAnchor => 13,
            A::Feature => 14,
            A::Float(_) => 15,
            A::FloatRange => 16,
            A::Function => 17,
            A::GameProfile => 18,
            A::Gamemode => 19,
            A::Heightmap => 21,
            A::HexColor => 22,
            A::IntRange => 23,
            A::Integer(_) => 24,
            A::ItemPredicate => 25,
            A::ItemSlot => 26,
            A::ItemSlots => 27,
            A::ItemStack => 28,
            A::Long(_) => 29,
            A::LootModifier => 30,
            A::LootPredicate => 31,
            A::LootTable => 32,
            A::Message => 33,
            A::NbtCompoundTag => 34,
            A::NbtPath => 35,
            A::NbtTag => 36,
            A::Objective => 37,
            A::ObjectiveCriteria => 38,
            A::Operation => 39,
            A::Particle => 40,
            A::Pattern(_) => 41,
            A::String(1) => 42,
            A::Resource(_) => 43,
            A::ResourceLocation => 44,
            A::ResourceOrTag(_) => 45,
            A::ResourceSelector(_) => 46,
            A::Rotation => 47,
            A::ScoreHolder { .. } => 48,
            A::ScoreboardSlot => 49,
            A::SlotSource => 50,
            A::Style => 51,
            A::SwingAnimation => 52,
            A::Swizzle => 53,
            A::Team => 54,
            A::TeamColor => 55,
            A::TemplateMirror => 56,
            A::TemplateRotation => 57,
            A::Time(_) => 58,
            A::Uuid => 59,
            A::Vec2 => 60,
            A::Vec3 => 61,
            A::String(0) => 62,
            A::String(_) => 20,
        }
    }

    pub fn name(&self) -> &'static str {
        ARG_TYPE_NAMES[self.id()]
    }
}

/// Suggestions that replace those of the argument's type (flag 0x10).
#[derive(Debug, Clone, PartialEq)]
pub enum CustomSuggestions {
    /// The server is asked.
    FromServer,
    AvailableSounds,
    SummonableEntities,
    PostEffects,
    /// These words.
    Literal(Vec<String>),
}

impl CustomSuggestions {
    fn read(r: &mut Reader<'_>) -> Result<Self> {
        Ok(match read_varint(r)? {
            0 => Self::FromServer,
            1 => Self::AvailableSounds,
            2 => Self::SummonableEntities,
            3 => Self::PostEffects,
            4 => {
                let n = read_count(r, 1)?;
                let mut words = Vec::with_capacity(n);
                for _ in 0..n {
                    words.push(ident(r)?);
                }
                Self::Literal(words)
            }
            id => return Err(Error::InvalidValue { what: "suggestion type", value: id.into() }),
        })
    }
}

/// Node as received (indices into the packet's list).
#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    pub kind: Kind,
    pub executable: bool,
    /// Flag 0x20: requires a permission (§ 4.5).
    pub restricted: bool,
    pub children: Vec<u32>,
    pub redirect: Option<u32>,
    /// Empty for the root.
    pub name: String,
    pub arg: Option<ArgType>,
    pub suggestions: Option<CustomSuggestions>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Commands {
    pub nodes: Vec<Node>,
    pub root: u32,
}

fn read_node(r: &mut Reader<'_>) -> Result<Node> {
    let flags = r.u8()?;
    let n = read_count(r, 1)?;
    let mut children = Vec::with_capacity(n);
    for _ in 0..n {
        children.push(read_varint(r)? as u32);
    }
    let redirect = if flags & 0x08 != 0 { Some(read_varint(r)? as u32) } else { None };
    let kind = match flags & 3 {
        1 => Kind::Literal,
        2 => Kind::Argument,
        _ => Kind::Root,
    };
    let mut node = Node {
        kind,
        executable: flags & 0x04 != 0,
        restricted: flags & 0x20 != 0,
        children,
        redirect,
        name: String::new(),
        arg: None,
        suggestions: None,
    };
    match kind {
        Kind::Root => {}
        Kind::Literal => node.name = ident(r)?,
        Kind::Argument => {
            node.name = ident(r)?;
            let id = read_varint(r)?;
            node.arg = Some(ArgType::read(id, r)?);
            if flags & 0x10 != 0 {
                node.suggestions = Some(CustomSuggestions::read(r)?);
            }
        }
    }
    Ok(node)
}

/// Reads the packet and validates the tree (§ 1.2): indices within bounds, redirects resolvable.
pub fn read_commands(r: &mut Reader<'_>) -> Result<Commands> {
    let n = read_count(r, 3)?;
    let mut nodes = Vec::with_capacity(n);
    for _ in 0..n {
        nodes.push(read_node(r)?);
    }
    let root = read_varint(r)? as u32;
    let len = nodes.len() as u32;
    if root >= len || nodes.iter().any(|n| n.children.iter().any(|&c| c >= len) || n.redirect.is_some_and(|t| t >= len))
    {
        return Err(Error::InvalidValue { what: "command node index", value: i64::from(len) });
    }
    // Like the game, a tree that cannot be put together is refused: every node must be buildable
    // after the target of its redirect, then resolvable after its children, so neither redirects
    // nor children may loop back (a loop through a redirect and children, `execute run`, is
    // allowed).
    if !acyclic(&nodes, |n| n.redirect.as_slice()) || !acyclic(&nodes, |n| n.children.as_slice()) {
        return Err(Error::InvalidValue { what: "command tree with a loop", value: i64::from(len) });
    }
    Ok(Commands { nodes, root })
}

/// `true` when following `next` from any node never comes back to a node still being followed
/// (depth first, without recursion: a hostile tree may be deep).
fn acyclic<'a>(nodes: &'a [Node], next: impl Fn(&'a Node) -> &'a [u32]) -> bool {
    const NEW: u8 = 0;
    const OPEN: u8 = 1;
    const DONE: u8 = 2;
    let mut state = vec![NEW; nodes.len()];
    let mut path: Vec<(usize, usize)> = Vec::new();
    for start in 0..nodes.len() {
        if state[start] != NEW {
            continue;
        }
        state[start] = OPEN;
        path.push((start, 0));
        while let Some(&(node, k)) = path.last() {
            let Some(&c) = next(&nodes[node]).get(k) else {
                state[node] = DONE;
                path.pop();
                continue;
            };
            if let Some(top) = path.last_mut() {
                top.1 += 1;
            }
            let c = c as usize;
            match state[c] {
                OPEN => return false,
                NEW => {
                    state[c] = OPEN;
                    path.push((c, 0));
                }
                _ => {}
            }
        }
    }
    true
}

/// `command_suggestions` response (§ 3.2): range in the sent text, `/` included.
#[derive(Debug, Clone, PartialEq)]
pub struct ServerSuggestions {
    pub id: i32,
    /// In UTF-16 units, like `length`.
    pub start: i32,
    pub length: i32,
    /// Text and tooltip (NBT Component).
    pub list: Vec<(String, Option<rc_proto::nbt::Nbt>)>,
}

pub fn read_command_suggestions(r: &mut Reader<'_>) -> Result<ServerSuggestions> {
    let id = read_varint(r)?;
    let start = read_varint(r)?;
    let length = read_varint(r)?;
    let n = read_count(r, 2)?;
    let mut list = Vec::with_capacity(n);
    for _ in 0..n {
        let text = ident(r)?;
        let tip = if bool::decode(r)? { rc_proto::nbt::read(r)? } else { None };
        list.push((text, tip));
    }
    Ok(ServerSuggestions { id, start, length, list })
}

/// `custom_chat_completions` (§ 3.5): action (0 add, 1 remove, 2 set) and entries.
pub fn read_chat_completions(r: &mut Reader<'_>) -> Result<(i32, Vec<String>)> {
    let action = rc_proto::check_enum("completions action", read_varint(r)?, 3)?;
    let n = read_count(r, 1)?;
    let mut v = Vec::with_capacity(n);
    for _ in 0..n {
        v.push(ident(r)?);
    }
    Ok((action, v))
}

/// `command_suggestion` (sent): transaction identifier and input truncated at the cursor.
pub fn write_command_suggestion(w: &mut Vec<u8>, id: i32, text: &str) {
    rc_proto::varint::write_varint(w, id);
    rc_proto::write_str(w, text);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode(body: &[u8]) -> Commands {
        let mut r = Reader::new(body);
        let t = read_commands(&mut r).expect("tree decoding");
        assert!(r.is_empty(), "extra bytes: {}", r.remaining());
        t
    }

    /// Tree of an operator on the test server, recorded by `RUSTCRAFT_CMDDUMP` (outside the repository).
    fn tree() -> Option<Commands> {
        let dir = std::path::PathBuf::from(rc_data::env_os!("LOCALAPPDATA")?).join("rustcraft-re").join("captures");
        Some(decode(&std::fs::read(dir.join(format!("commands-op-{}.bin", rc_data::game::VERSION))).ok()?))
    }

    #[test]
    fn official_capture_tree() {
        // Official client session (non-operator player): reduced tree, decoded in full.
        let Some(data) = rc_testdata::version_data() else { return };
        let Some(cap) = rc_testdata::reference_capture() else { return };
        for body in rc_testdata::play_packets(&cap, &data, "minecraft:commands") {
            let t = decode(&body);
            assert_eq!(t.nodes[t.root as usize].kind, Kind::Root);
            assert!(!t.nodes[t.root as usize].children.is_empty());
        }
    }

    /// Packet of literal nodes after a root: (children, redirect) per node, the root first.
    fn tree_bytes(nodes: &[(&[i32], Option<i32>)]) -> Vec<u8> {
        let mut w = Vec::new();
        rc_proto::varint::write_varint(&mut w, nodes.len() as i32);
        for (i, (children, redirect)) in nodes.iter().enumerate() {
            let kind = if i == 0 { 0 } else { 1 };
            w.push(kind | if redirect.is_some() { 0x08 } else { 0 });
            rc_proto::varint::write_varint(&mut w, children.len() as i32);
            children.iter().for_each(|&c| rc_proto::varint::write_varint(&mut w, c));
            redirect.iter().for_each(|&t| rc_proto::varint::write_varint(&mut w, t));
            if i > 0 {
                rc_proto::write_str(&mut w, &format!("n{i}"));
            }
        }
        rc_proto::varint::write_varint(&mut w, 0);
        w
    }

    /// The game refuses a tree whose children or whose redirects loop back (decoding error, so
    /// a disconnect): a literal that is its own child used to be kept, and the usage shown at
    /// `/` then recursed without end. A loop through a redirect and children (`execute run` back
    /// to the root) and a node shared by two parents stay accepted.
    #[test]
    fn looping_trees_are_refused() {
        let read = |nodes: &[(&[i32], Option<i32>)]| read_commands(&mut Reader::new(&tree_bytes(nodes))).is_ok();
        // Child loops: a node its own child, two nodes each other's child, a child that is the root.
        assert!(!read(&[(&[1], None), (&[1], None)]));
        assert!(!read(&[(&[1], None), (&[2], None), (&[1], None)]));
        assert!(!read(&[(&[1], None), (&[0], None)]));
        // Redirect loops.
        assert!(!read(&[(&[1, 2], None), (&[], Some(2)), (&[], Some(1))]));
        assert!(!read(&[(&[1], None), (&[], Some(1))]));
        // `execute run` back to the root, a shared child, a redirect chain.
        assert!(read(&[(&[1], None), (&[2], None), (&[], Some(0))]));
        assert!(read(&[(&[1, 2], None), (&[2], None), (&[], None)]));
        assert!(read(&[(&[1, 2], None), (&[], Some(2)), (&[], Some(0))]));
    }

    fn child<'a>(t: &'a Commands, of: u32, name: &str) -> &'a Node {
        let n = &t.nodes[of as usize];
        let i = n.children.iter().find(|&&c| t.nodes[c as usize].name == name).expect(name);
        &t.nodes[*i as usize]
    }

    #[test]
    fn full_registry() {
        // Each re-read index gives the same index (63 types, no gaps).
        for (i, name) in ARG_TYPE_NAMES.iter().enumerate() {
            let props: &[u8] = match *name {
                "float" | "double" | "integer" | "long" | "time" | "entity" | "score_holder" | "vec2" | "vec3" => &[0],
                "context_float_provider" | "context_int_provider" | "slot_source" => &[0],
                "loot_table" | "loot_predicate" | "loot_modifier" => &[0],
                "resource" | "resource_or_tag" | "resource_selector" => &[1, b'x'],
                "pattern" => &[1, b'x', 0],
                _ => &[],
            };
            let t = ArgType::read(i as i32, &mut Reader::new(props)).expect(name);
            assert_eq!(t.id(), i);
            assert_eq!(t.name(), *name);
        }
        assert!(ArgType::read(63, &mut Reader::new(&[])).is_err());
    }

    /// The registry of the game gives the numbers: it is in the order of the names.
    #[test]
    fn numbers_are_those_of_the_game() {
        let Some(data) = rc_testdata::version_data() else { return };
        for (i, name) in ARG_TYPE_NAMES.iter().enumerate() {
            assert_eq!(data.registry_id("minecraft:command_argument_type", &format!("minecraft:{name}")), Some(i as u32));
        }
    }

    #[test]
    fn suggestions_of_an_argument() {
        let read = |body: &[u8]| CustomSuggestions::read(&mut Reader::new(body)).ok();
        assert_eq!(read(&[0]), Some(CustomSuggestions::FromServer));
        assert_eq!(read(&[4, 2, 1, b'a', 1, b'b']), Some(CustomSuggestions::Literal(vec!["a".into(), "b".into()])));
        // A count larger than what follows, and an unknown type.
        assert_eq!(read(&[4, 0xFF, 0xFF, 0xFF, 0xFF, 7]), None);
        assert_eq!(read(&[5]), None);
    }

    #[test]
    fn numeric_bounds() {
        let mut b = vec![3u8];
        b.extend_from_slice(&1i32.to_be_bytes());
        b.extend_from_slice(&64i32.to_be_bytes());
        let t = ArgType::read(24, &mut Reader::new(&b)).unwrap();
        assert_eq!(t, ArgType::Integer(Bounds { min: Some(1), max: Some(64) }));
        let mut b = vec![2u8];
        b.extend_from_slice(&1.5f64.to_be_bytes());
        assert_eq!(
            ArgType::read(11, &mut Reader::new(&b)).unwrap(),
            ArgType::Double(Bounds { min: None, max: Some(1.5) })
        );
    }

    #[test]
    fn real_tree() {
        let Some(t) = tree() else { return };
        let root = &t.nodes[t.root as usize];
        assert_eq!(root.kind, Kind::Root);
        // Basic commands of an operator.
        let give = child(&t, t.root, "give");
        assert_eq!(give.kind, Kind::Literal);
        let tgt = &t.nodes[give.children[0] as usize];
        assert_eq!(tgt.arg, Some(ArgType::Entity { single: false, players: true }));
        let item = &t.nodes[tgt.children[0] as usize];
        assert_eq!(item.arg, Some(ArgType::ItemStack));
        assert!(item.executable);
        // `execute run` redirects to the root.
        let execute = t.nodes[t.root as usize]
            .children
            .iter()
            .map(|&c| c as usize)
            .find(|&c| t.nodes[c].name == "execute")
            .unwrap();
        let run = child(&t, execute as u32, "run");
        assert_eq!(run.redirect, Some(t.root));
        // `message` arguments (say) and various types present.
        let say = child(&t, t.root, "say");
        assert_eq!(t.nodes[say.children[0] as usize].arg, Some(ArgType::Message));
        let used: std::collections::BTreeSet<usize> =
            t.nodes.iter().filter_map(|n| n.arg.as_ref()).map(ArgType::id).collect();
        assert!(used.len() > 40, "{} types used", used.len());
    }
}
