//! Saved hotbars (`docs/specs/creative-inventory.md` § 8): `hotbar.nbt` file of the game folder,
//! uncompressed NBT, stacks in persistent form (`{id, count, components}`).
//!
//! Components are converted between the client's network form of stacks and the persistent
//! form for the common types (enchantments, potions, variants, block states, names…).
//! An unsupported component is kept under a Rustcraft-specific key
//! (`rustcraft:network/<type>`, network bytes): read back identically by Rustcraft, unreadable
//! by the official game (the stack would become empty there, like any invalid stack).
//!
//! The items of the texts and of the server dialogs come in the same form ([`shown_stack`]).
//! Every component with lines of its own in a tooltip is read from it. Known: the others
//! (`tool`, `equippable`, `food`, most animal variants…) are not, which only shows in the number of
//! components of the advanced tooltips; nor is a song, instrument, trim, painting or banner pattern
//! written whole in the stack instead of named.

use std::path::PathBuf;

use rc_data::{Registry, VersionData};
use rc_proto::Reader;
use rc_proto::nbt::Nbt;
use rc_proto::varint::{read_varint, write_varint};
use rc_packets::item::ItemStack;

/// Data version of 26.3.
use rc_data::game::DATA_VERSION;
pub(crate) const RAW: &str = "rustcraft:network/";

pub type Row = [Option<ItemStack>; 9];

/// Names of the registries useful for the conversion.
pub struct Names<'a> {
    pub items: &'a Registry,
    pub components: &'a Registry,
    pub potions: &'a Registry,
    pub effects: &'a Registry,
    pub attributes: &'a Registry,
    pub entities: &'a Registry,
    pub block_entities: &'a Registry,
    pub blocks: &'a Registry,
    pub component_predicates: &'a Registry,
    /// Dynamic registries received from the server (a few dozen names each).
    pub paintings: &'a [String],
    pub instruments: &'a [String],
    pub enchantments: &'a [String],
    pub banner_patterns: &'a [String],
    pub trim_materials: &'a [String],
    pub trim_patterns: &'a [String],
    pub songs: &'a [String],
    /// Ids in the built-in registries above found through their name index
    /// (`RUSTCRAFT_OPT_INDEXED_NAME_LOOKUPS`), otherwise by a walk over the names.
    pub indexed: bool,
}

impl<'a> Names<'a> {
    /// The names the version data and the received registries give.
    pub fn of(data: &'a VersionData, received: &'a crate::creative::Received, indexed: bool) -> Names<'a> {
        let or_empty = |r: Option<&'a Registry>| r.unwrap_or_else(|| empty_registry());
        Names {
            items: or_empty(data.items()),
            components: or_empty(data.data_component_types()),
            potions: or_empty(data.potion_registry()),
            effects: or_empty(data.mob_effects()),
            attributes: or_empty(data.registry("minecraft:attribute")),
            entities: or_empty(data.registry("minecraft:entity_type")),
            block_entities: or_empty(data.registry("minecraft:block_entity_type")),
            blocks: or_empty(data.registry("minecraft:block")),
            component_predicates: or_empty(data.registry("minecraft:data_component_predicate_type")),
            paintings: received.names("minecraft:painting_variant"),
            instruments: received.names("minecraft:instrument"),
            enchantments: received.names("minecraft:enchantment"),
            banner_patterns: received.names("minecraft:banner_pattern"),
            trim_materials: received.names("minecraft:trim_material"),
            trim_patterns: received.names("minecraft:trim_pattern"),
            songs: received.names("minecraft:jukebox_song"),
            indexed,
        }
    }
}

/// Stand-in for a registry the version data lack (tests on partial data).
fn empty_registry() -> &'static Registry {
    static EMPTY: std::sync::OnceLock<Registry> = std::sync::OnceLock::new();
    EMPTY.get_or_init(|| Registry::new("", Vec::new()))
}

const DYES: [&str; 16] = [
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
/// Tropical fish patterns, in the order of their network ids: small bodies, then large ones.
const FISH_PATTERNS: [&str; 12] = [
    "kob",
    "sunstreak",
    "snooper",
    "dasher",
    "brinely",
    "spotty",
    "flopper",
    "stripey",
    "glitter",
    "blockfish",
    "betty",
    "clayfish",
];
const RARITIES: [&str; 4] = ["common", "uncommon", "rare", "epic"];
/// Slots of an attribute modifier, in the order of their network ids.
const SLOT_GROUPS: [&str; 11] =
    ["any", "mainhand", "offhand", "hand", "feet", "legs", "chest", "head", "armor", "body", "saddle"];
/// Stacks nested in one another that are read, more than any item of the game holds.
const MAX_NESTING: u32 = 8;

fn full_id(name: &str) -> String {
    if name.contains(':') { name.to_owned() } else { format!("minecraft:{name}") }
}

fn id_of(list: &[String], name: &str) -> Option<i32> {
    let full = full_id(name);
    list.iter().position(|n| *n == full).map(|i| i as i32)
}

/// [`id_of`] in a built-in registry: through its name index when `indexed`.
fn registry_id_of(registry: &Registry, name: &str, indexed: bool) -> Option<i32> {
    if !indexed {
        return id_of(&registry.entries, name);
    }
    rc_data::ids::with_full_id(name, |full| registry.id(full)).map(|i| i as i32)
}

fn name_of(list: &[String], id: i32) -> Option<Nbt> {
    usize::try_from(id).ok().and_then(|i| list.get(i)).map(|n| Nbt::String(n.clone()))
}

fn vi(r: &mut Reader<'_>) -> Option<i32> {
    read_varint(r).ok()
}

fn bool_(r: &mut Reader<'_>) -> Option<bool> {
    Some(r.u8().ok()? != 0)
}

/// Persistent value of a component (network → NBT); `None`: not supported.
fn to_persistent(ty: &str, b: &[u8], n: &Names<'_>) -> Option<Nbt> {
    let mut r = Reader::new(b);
    let r = &mut r;
    let v = match ty.strip_prefix("minecraft:")? {
        "damage" | "repair_cost" | "ominous_bottle_amplifier" | "max_damage" | "max_stack_size" => Nbt::Int(vi(r)?),
        "dyed_color" => Nbt::Int(i32::from_be_bytes(r.take(4).ok()?.try_into().ok()?)),
        "rarity" => Nbt::String(RARITIES.get(vi(r)? as usize)?.to_string()),
        "enchantment_glint_override" => Nbt::Byte(i8::from(bool_(r)?)),
        "creative_slot_lock" | "unbreakable" | "glider" | "intangible_projectile" => Nbt::Compound(Vec::new()),
        "custom_name" | "item_name" => rc_proto::nbt::read(r).ok()??,
        "enchantments" | "stored_enchantments" => {
            let k = vi(r)?;
            let mut m = Vec::new();
            for _ in 0..k {
                let (e, l) = (vi(r)?, vi(r)?);
                m.push((n.enchantments.get(e as usize)?.clone(), Nbt::Int(l)));
            }
            Nbt::Compound(m)
        }
        "potion_contents" => {
            let potion = if bool_(r)? { Some(vi(r)?) } else { None };
            if bool_(r)? || vi(r)? != 0 || bool_(r)? {
                return None;
            }
            let mut m = Vec::new();
            if let Some(p) = potion {
                m.push(("potion".into(), name_of(&n.potions.entries, p)?));
            }
            Nbt::Compound(m)
        }
        "painting/variant" => name_of(n.paintings, vi(r)? - 1)?,
        "instrument" => name_of(n.instruments, vi(r)? - 1)?,
        "fireworks" => {
            let d = vi(r)?;
            if vi(r)? != 0 {
                return None;
            }
            Nbt::Compound(vec![
                ("flight_duration".into(), Nbt::Byte(d as i8)),
                ("explosions".into(), Nbt::List(vec![])),
            ])
        }
        "block_state" => {
            let k = vi(r)?;
            let mut m = Vec::new();
            for _ in 0..k {
                let key = rc_proto::read_str(r, 32767).ok()?.to_owned();
                let val = rc_proto::read_str(r, 32767).ok()?.to_owned();
                m.push((key, Nbt::String(val)));
            }
            Nbt::Compound(m)
        }
        "tooltip_display" => {
            let split = bool_(r)?;
            let hide = bool_(r)?;
            let k = vi(r)?;
            let mut l = Vec::new();
            for _ in 0..k {
                l.push(name_of(&n.components.entries, vi(r)?)?);
            }
            Nbt::Compound(vec![
                ("split_lines".into(), Nbt::Byte(i8::from(split))),
                ("hide_tooltip".into(), Nbt::Byte(i8::from(hide))),
                ("hidden_components".into(), Nbt::List(l)),
            ])
        }
        "banner_patterns" => {
            let k = vi(r)?;
            let mut l = Vec::new();
            for _ in 0..k {
                let p = vi(r)? - 1;
                let c = vi(r)?;
                l.push(Nbt::Compound(vec![
                    ("pattern".into(), name_of(n.banner_patterns, p)?),
                    ("color".into(), Nbt::String(DYES.get(c as usize)?.to_string())),
                ]));
            }
            Nbt::List(l)
        }
        "suspicious_stew_effects" => {
            let k = vi(r)?;
            let mut l = Vec::new();
            for _ in 0..k {
                let e = vi(r)?;
                let d = vi(r)?;
                l.push(Nbt::Compound(vec![
                    ("id".into(), name_of(&n.effects.entries, e)?),
                    ("duration".into(), Nbt::Int(d)),
                ]));
            }
            Nbt::List(l)
        }
        _ => return None,
    };
    (r.rest().is_empty()).then_some(v)
}

fn str_of(v: &Nbt) -> Option<&str> {
    v.as_str()
}

fn int(v: &Nbt) -> Option<i32> {
    v.as_i64().map(|x| x as i32)
}

fn number(v: &Nbt) -> Option<f64> {
    match v {
        Nbt::Float(f) => Some(f64::from(*f)),
        Nbt::Double(d) => Some(*d),
        other => other.as_i64().map(|i| i as f64),
    }
}

/// Elements of an optional list, whatever its form; `None`: not a list.
fn elements(v: Option<&Nbt>) -> Option<Vec<Nbt>> {
    match v {
        None => Some(Vec::new()),
        Some(Nbt::List(l)) => Some(l.clone()),
        Some(Nbt::IntArray(a)) => Some(a.iter().map(|&i| Nbt::Int(i)).collect()),
        Some(Nbt::ByteArray(a)) => Some(a.iter().map(|&b| Nbt::Byte(b as i8)).collect()),
        Some(_) => None,
    }
}

/// Boolean field, `default` if absent.
fn flag(v: &Nbt, key: &str, default: bool) -> bool {
    v.get(key).and_then(Nbt::as_i64).map_or(default, |x| x != 0)
}

/// Colour: an integer, or red, green and blue from 0 to 1 (opaque then).
fn color(v: &Nbt) -> Option<i32> {
    let Nbt::List(l) = v else { return int(v) };
    let [r, g, b] = &l[..] else { return None };
    let channel = |v: &Nbt| number(v).map(|x| (x as f32 * 255.0).floor() as i32);
    Some(-0x100_0000 | (channel(r)? & 0xff) << 16 | (channel(g)? & 0xff) << 8 | channel(b)? & 0xff)
}

/// Optional value: a presence marker, then the value.
fn write_option<T>(w: &mut Vec<u8>, v: Option<T>, write: impl FnOnce(&mut Vec<u8>, T)) {
    w.push(u8::from(v.is_some()));
    if let Some(v) = v {
        write(w, v);
    }
}

/// Text or page of a book: the text itself, or `raw` and its `filtered` form.
fn write_filterable(w: &mut Vec<u8>, v: &Nbt, write: impl Fn(&mut Vec<u8>, &Nbt)) {
    write(w, v.get("raw").unwrap_or(v));
    write_option(w, v.get("filtered"), &write);
}

/// Status effect without its type.
fn write_effect(w: &mut Vec<u8>, v: &Nbt, depth: u32) -> Option<()> {
    // Saved in one byte, read without its sign.
    write_varint(w, v.get("amplifier").and_then(int).unwrap_or(0) & 0xff);
    write_varint(w, v.get("duration").and_then(int).unwrap_or(0));
    let particles = flag(v, "show_particles", true);
    w.extend([flag(v, "ambient", false), particles, flag(v, "show_icon", particles)].map(u8::from));
    match v.get("hidden_effect") {
        Some(_) if depth == MAX_NESTING => None,
        Some(hidden) => {
            w.push(1);
            write_effect(w, hidden, depth + 1)
        }
        None => {
            w.push(0);
            Some(())
        }
    }
}

fn write_explosion(w: &mut Vec<u8>, v: &Nbt) -> Option<()> {
    const SHAPES: [&str; 5] = ["small_ball", "large_ball", "star", "creeper", "burst"];
    write_varint(w, SHAPES.iter().position(|s| Some(*s) == v.get("shape").and_then(Nbt::as_str))? as i32);
    for key in ["colors", "fade_colors"] {
        let colors = elements(v.get(key))?;
        write_varint(w, colors.len() as i32);
        for c in &colors {
            w.extend_from_slice(&int(c)?.to_be_bytes());
        }
    }
    w.extend([flag(v, "has_trail", false), flag(v, "has_twinkle", false)].map(u8::from));
    Some(())
}

/// Attribute modifier of an item.
fn write_modifier(w: &mut Vec<u8>, v: &Nbt, n: &Names<'_>) -> Option<()> {
    const OPERATIONS: [&str; 3] = ["add_value", "add_multiplied_base", "add_multiplied_total"];
    let index = |names: &[&str], name: &str| names.iter().position(|x| *x == name).map(|i| i as i32);
    write_varint(w, registry_id_of(n.attributes, v.get("type")?.as_str()?, n.indexed)?);
    rc_proto::write_str(w, &full_id(v.get("id")?.as_str()?));
    w.extend_from_slice(&number(v.get("amount")?)?.to_be_bytes());
    write_varint(w, index(&OPERATIONS, v.get("operation")?.as_str()?)?);
    write_varint(w, index(&SLOT_GROUPS, v.get("slot").map_or(Some("any"), Nbt::as_str)?)?);
    let display = v.get("display");
    match display.map_or(Some("default"), |d| d.get("type")?.as_str())? {
        "default" => write_varint(w, 0),
        "hidden" => write_varint(w, 1),
        "override" => {
            write_varint(w, 2);
            rc_proto::nbt::write(w, Some(display?.get("value")?));
        }
        _ => return None,
    }
    Some(())
}

/// Profile of a player head: its name alone, or a name, an id, properties (list, or map of the values
/// by name) and the textures and model that replace those of the skin.
fn write_profile(w: &mut Vec<u8>, v: &Nbt) -> Option<()> {
    let name = v.as_str().or_else(|| v.get("name").and_then(Nbt::as_str));
    let id = match v.get("id") {
        Some(id) => Some(crate::block_entities::uuid_of(id)?),
        None => None,
    };
    match (name, id) {
        (Some(name), Some(id)) => {
            w.push(1);
            w.extend_from_slice(&id.to_be_bytes());
            rc_proto::write_str(w, name);
        }
        _ => {
            w.push(0);
            write_option(w, name, rc_proto::write_str);
            write_option(w, id, |w, id: u128| w.extend_from_slice(&id.to_be_bytes()));
        }
    }
    let mut properties: Vec<(String, String, Option<String>)> = Vec::new();
    match v.get("properties") {
        Some(Nbt::Compound(m)) => {
            for (name, values) in m {
                for value in elements(Some(values))? {
                    properties.push((name.clone(), value.as_str()?.to_owned(), None));
                }
            }
        }
        list => {
            for p in elements(list)? {
                let text = |key: &str| p.get(key).and_then(Nbt::as_str).map(str::to_owned);
                properties.push((text("name")?, text("value")?, text("signature")));
            }
        }
    }
    write_varint(w, properties.len() as i32);
    for (name, value, signature) in properties {
        rc_proto::write_str(w, &name);
        rc_proto::write_str(w, &value);
        write_option(w, signature, |w, s| rc_proto::write_str(w, &s));
    }
    for key in ["texture", "cape", "elytra"] {
        write_option(w, v.get(key).and_then(Nbt::as_str), |w, t| rc_proto::write_str(w, &full_id(t)));
    }
    write_option(w, v.get("model").and_then(Nbt::as_str), |w, m| w.push(u8::from(m == "slim")));
    Some(())
}

/// Entity or block entity data: type, then the rest of the compound.
fn write_typed(w: &mut Vec<u8>, v: &Nbt, types: &Registry, indexed: bool) -> Option<()> {
    let Nbt::Compound(m) = v else { return None };
    write_varint(w, registry_id_of(types, v.get("id")?.as_str()?, indexed)?);
    let rest = m.iter().filter(|(k, _)| k != "id").cloned().collect();
    rc_proto::nbt::write(w, Some(&Nbt::Compound(rest)));
    Some(())
}

/// Stack held by another (`{id, count, components}`).
fn write_nested(w: &mut Vec<u8>, v: &Nbt, n: &Names<'_>, how: Reading) -> Option<()> {
    let how = Reading { depth: how.depth + 1, ..how };
    if how.depth > MAX_NESTING {
        return None;
    }
    let count = v.get("count").map_or(Some(1), int)?;
    let s = read_stack(v.get("id")?.as_str()?, count, v.get("components"), n, how)?;
    write_varint(w, s.item);
    write_varint(w, s.count);
    write_varint(w, s.added.len() as i32);
    write_varint(w, s.removed.len() as i32);
    for (ty, b) in &s.added {
        write_varint(w, i32::from(*ty));
        w.extend_from_slice(b);
    }
    for ty in s.removed {
        write_varint(w, i32::from(ty));
    }
    Some(())
}

/// Blocks of a predicate: a tag, a block, or a list of blocks.
fn write_blocks(w: &mut Vec<u8>, v: &Nbt, n: &Names<'_>) -> Option<()> {
    if let Some(tag) = v.as_str().and_then(|s| s.strip_prefix('#')) {
        write_varint(w, 0);
        rc_proto::write_str(w, &full_id(tag));
        return Some(());
    }
    let list = if v.as_str().is_some() { vec![v.clone()] } else { elements(Some(v))? };
    write_varint(w, list.len() as i32 + 1);
    for block in &list {
        write_varint(w, registry_id_of(n.blocks, str_of(block)?, n.indexed)?);
    }
    Some(())
}

/// One entry of `can_break` and `can_place_on`: blocks, block state, block data, components.
fn write_block_predicate(w: &mut Vec<u8>, v: &Nbt, n: &Names<'_>, how: Reading) -> Option<()> {
    let how = Reading { depth: how.depth + 1, ..how };
    if how.depth > MAX_NESTING || !matches!(v, Nbt::Compound(_)) {
        return None;
    }
    let map = |key: &str| match v.get(key) {
        Some(Nbt::Compound(m)) => Some(&m[..]),
        None => Some(&[][..]),
        Some(_) => None,
    };
    let blocks = v.get("blocks");
    w.push(u8::from(blocks.is_some()));
    if let Some(blocks) = blocks {
        write_blocks(w, blocks, n)?;
    }
    let state = map("state")?;
    w.push(u8::from(v.get("state").is_some()));
    if v.get("state").is_some() {
        write_varint(w, state.len() as i32);
        for (property, value) in state {
            rc_proto::write_str(w, property);
            // An exact value, or its bounds.
            w.push(u8::from(value.as_str().is_some()));
            match value.as_str() {
                Some(exact) => rc_proto::write_str(w, exact),
                None => {
                    for bound in ["min", "max"] {
                        write_option(w, value.get(bound).and_then(Nbt::as_str), rc_proto::write_str);
                    }
                }
            }
        }
    }
    let data = match v.get("nbt") {
        // Written as text by the game. No tooltip shows it: left empty in a stack that is only shown.
        Some(Nbt::String(_)) if !how.strict => Some(Nbt::Compound(Vec::new())),
        Some(Nbt::Compound(m)) => Some(Nbt::Compound(m.clone())),
        Some(_) => return None,
        None => None,
    };
    write_option(w, data, |w, data| rc_proto::nbt::write(w, Some(&data)));
    let exact = map("components")?;
    write_varint(w, exact.len() as i32);
    for (component, value) in exact {
        write_varint(w, registry_id_of(n.components, component, n.indexed)?);
        w.extend(to_network(component, value, n, how)?);
    }
    let partial = map("predicates")?;
    write_varint(w, partial.len() as i32);
    for (kind, value) in partial {
        // A kind of predicate, otherwise the mere presence of a component.
        let own = registry_id_of(n.component_predicates, kind, n.indexed);
        w.push(u8::from(own.is_some()));
        write_varint(w, own.or_else(|| registry_id_of(n.components, kind, n.indexed))?);
        rc_proto::nbt::write(w, Some(value));
    }
    Some(())
}

/// Text of one side of a sign.
fn write_sign_text(w: &mut Vec<u8>, v: &Nbt) -> Option<()> {
    let four = |key: &str| elements(v.get(key)).filter(|lines| lines.len() == 4);
    let lines = |w: &mut Vec<u8>, lines: Vec<Nbt>| {
        for line in &lines {
            rc_proto::nbt::write(w, Some(line));
        }
    };
    lines(w, four("messages")?);
    write_option(w, four("filtered_messages"), lines);
    let color = v.get("color").map_or(Some("black"), Nbt::as_str)?;
    write_varint(w, DYES.iter().position(|d| *d == color)? as i32);
    w.push(u8::from(flag(v, "has_glowing_text", false)));
    Some(())
}

/// Network value of a component (NBT → network); `None`: unreadable.
fn to_network(ty: &str, v: &Nbt, n: &Names<'_>, how: Reading) -> Option<Vec<u8>> {
    let mut w = Vec::new();
    match ty.strip_prefix("minecraft:").unwrap_or(ty) {
        "damage" | "repair_cost" | "ominous_bottle_amplifier" | "max_damage" | "max_stack_size" | "map_id" => {
            write_varint(&mut w, int(v)?);
        }
        "dyed_color" => w.extend_from_slice(&color(v)?.to_be_bytes()),
        "map_color" => w.extend_from_slice(&int(v)?.to_be_bytes()),
        "potion_duration_scale" | "minimum_attack_charge" => w.extend_from_slice(&(number(v)? as f32).to_be_bytes()),
        "rarity" => write_varint(&mut w, RARITIES.iter().position(|x| Some(*x) == str_of(v))? as i32),
        "base_color"
        | "dye"
        | "tropical_fish/base_color"
        | "tropical_fish/pattern_color"
        | "wolf/collar"
        | "cat/collar"
        | "sheep/color"
        | "shulker/color"
        | "cushion/color" => write_varint(&mut w, DYES.iter().position(|x| Some(*x) == str_of(v))? as i32),
        // Six patterns a body: the body, and the pattern above it.
        "tropical_fish/pattern" => {
            let k = FISH_PATTERNS.iter().position(|x| Some(*x) == str_of(v))? as i32;
            write_varint(&mut w, (k / 6) | ((k % 6) << 8));
        }
        "enchantment_glint_override" => w.push(u8::from(int(v)? != 0)),
        "creative_slot_lock" | "unbreakable" | "glider" | "waxed" => {}
        // Without a network form of their own: their saved form.
        "intangible_projectile"
        | "custom_data"
        | "map_decorations"
        | "container_loot"
        | "lock"
        | "bucket_entity_data"
        | "debug_stick_state"
        | "recipes" => rc_proto::nbt::write(&mut w, Some(v)),
        "can_break" | "can_place_on" => {
            // One predicate, or a list that is not empty.
            let list = if let Nbt::List(l) = v { &l[..] } else { std::slice::from_ref(v) };
            if list.is_empty() {
                return None;
            }
            write_varint(&mut w, list.len() as i32);
            for predicate in list {
                write_block_predicate(&mut w, predicate, n, how)?;
            }
        }
        "jukebox_playable" => write_varint(&mut w, id_of(n.songs, str_of(v)?)? + 1),
        "sulfur_cube_content" => write_nested(&mut w, v, n, how)?,
        "sign_text_front" | "sign_text_back" => write_sign_text(&mut w, v)?,
        "writable_book_content" => {
            let pages = elements(v.get("pages"))?;
            write_varint(&mut w, pages.len() as i32);
            for p in &pages {
                write_filterable(&mut w, p, |w, t| rc_proto::write_str(w, t.as_str().unwrap_or_default()));
            }
        }
        "custom_name" | "item_name" => rc_proto::nbt::write(&mut w, Some(v)),
        "item_model" | "tooltip_style" | "note_block_sound" => rc_proto::write_str(&mut w, &full_id(str_of(v)?)),
        "lore" => {
            let Nbt::List(l) = v else { return None };
            write_varint(&mut w, l.len() as i32);
            for line in l {
                rc_proto::nbt::write(&mut w, Some(line));
            }
        }
        "custom_model_data" => {
            let (floats, flags) = (elements(v.get("floats"))?, elements(v.get("flags"))?);
            let (strings, colors) = (elements(v.get("strings"))?, elements(v.get("colors"))?);
            write_varint(&mut w, floats.len() as i32);
            for f in &floats {
                w.extend_from_slice(&(number(f)? as f32).to_be_bytes());
            }
            write_varint(&mut w, flags.len() as i32);
            for f in &flags {
                w.push(u8::from(int(f)? != 0));
            }
            write_varint(&mut w, strings.len() as i32);
            for s in &strings {
                rc_proto::write_str(&mut w, str_of(s)?);
            }
            write_varint(&mut w, colors.len() as i32);
            for c in &colors {
                w.extend_from_slice(&color(c)?.to_be_bytes());
            }
        }
        "attribute_modifiers" => {
            let Nbt::List(l) = v else { return None };
            write_varint(&mut w, l.len() as i32);
            for m in l {
                write_modifier(&mut w, m, n)?;
            }
        }
        "trim" => {
            write_varint(&mut w, id_of(n.trim_materials, str_of(v.get("material")?)?)? + 1);
            write_varint(&mut w, id_of(n.trim_patterns, str_of(v.get("pattern")?)?)? + 1);
        }
        "profile" => write_profile(&mut w, v)?,
        "entity_data" => write_typed(&mut w, v, n.entities, n.indexed)?,
        "block_entity_data" => write_typed(&mut w, v, n.block_entities, n.indexed)?,
        "bees" => {
            let Nbt::List(l) = v else { return None };
            write_varint(&mut w, l.len() as i32);
            for bee in l {
                write_typed(&mut w, bee.get("entity_data")?, n.entities, n.indexed)?;
                write_varint(&mut w, int(bee.get("ticks_in_hive")?)?);
                write_varint(&mut w, int(bee.get("min_ticks_in_hive")?)?);
            }
        }
        "written_book_content" => {
            write_filterable(&mut w, v.get("title")?, |w, t| rc_proto::write_str(w, t.as_str().unwrap_or_default()));
            rc_proto::write_str(&mut w, str_of(v.get("author")?)?);
            write_varint(&mut w, v.get("generation").and_then(int).unwrap_or(0));
            let pages = elements(v.get("pages"))?;
            write_varint(&mut w, pages.len() as i32);
            for p in &pages {
                write_filterable(&mut w, p, |w, t| rc_proto::nbt::write(w, Some(t)));
            }
            w.push(u8::from(flag(v, "resolved", false)));
        }
        "lodestone_tracker" => {
            let target = match v.get("target") {
                Some(t) => {
                    let pos = elements(t.get("pos"))?;
                    let [x, y, z] = &pos[..] else { return None };
                    let (x, y, z) = (x.as_i64()? & 0x3FF_FFFF, y.as_i64()? & 0xFFF, z.as_i64()? & 0x3FF_FFFF);
                    Some((full_id(t.get("dimension")?.as_str()?), x << 38 | z << 12 | y))
                }
                None => None,
            };
            write_option(&mut w, target, |w, (dimension, place)| {
                rc_proto::write_str(w, &dimension);
                w.extend_from_slice(&place.to_be_bytes());
            });
            w.push(u8::from(flag(v, "tracked", true)));
        }
        "bundle_contents" | "charged_projectiles" => {
            let Nbt::List(l) = v else { return None };
            write_varint(&mut w, l.len() as i32);
            for s in l {
                write_nested(&mut w, s, n, how)?;
            }
        }
        "container" => {
            let Nbt::List(l) = v else { return None };
            let mut slots: Vec<Option<&Nbt>> = Vec::new();
            for e in l {
                let slot = usize::try_from(int(e.get("slot")?)?).ok().filter(|s| *s < 256)?;
                slots.resize(slots.len().max(slot + 1), None);
                slots[slot] = Some(e.get("item")?);
            }
            write_varint(&mut w, slots.len() as i32);
            for s in slots {
                w.push(u8::from(s.is_some()));
                if let Some(s) = s {
                    write_nested(&mut w, s, n, how)?;
                }
            }
        }
        "pot_decorations" => {
            for side in ["back", "left", "right", "front"] {
                // An item name, or a whole stack.
                let item = match v.get(side) {
                    Some(Nbt::String(id)) => Some(Nbt::Compound(vec![("id".to_owned(), Nbt::String(id.clone()))])),
                    other => other.cloned(),
                };
                w.push(u8::from(item.is_some()));
                if let Some(item) = &item {
                    write_nested(&mut w, item, n, how)?;
                }
            }
        }
        "firework_explosion" => write_explosion(&mut w, v)?,
        "enchantments" | "stored_enchantments" => {
            let Nbt::Compound(m) = v else { return None };
            write_varint(&mut w, m.len() as i32);
            for (e, l) in m {
                write_varint(&mut w, id_of(n.enchantments, e)?);
                write_varint(&mut w, int(l)?);
            }
        }
        "potion_contents" => {
            let potion = match v {
                Nbt::String(s) => Some(s.as_str()),
                Nbt::Compound(_) => v.get("potion").and_then(Nbt::as_str),
                _ => return None,
            };
            match potion {
                Some(p) => {
                    w.push(1);
                    write_varint(&mut w, registry_id_of(n.potions, p, n.indexed)?);
                }
                None => w.push(0),
            }
            write_option(&mut w, v.get("custom_color").and_then(int), |w, c| w.extend_from_slice(&c.to_be_bytes()));
            let effects = elements(v.get("custom_effects"))?;
            write_varint(&mut w, effects.len() as i32);
            for e in &effects {
                write_varint(&mut w, registry_id_of(n.effects, e.get("id")?.as_str()?, n.indexed)?);
                write_effect(&mut w, e, 0)?;
            }
            write_option(&mut w, v.get("custom_name").and_then(Nbt::as_str), rc_proto::write_str);
        }
        "painting/variant" => write_varint(&mut w, id_of(n.paintings, str_of(v)?)? + 1),
        "instrument" => write_varint(&mut w, id_of(n.instruments, str_of(v)?)? + 1),
        "fireworks" => {
            // A byte without sign: 200 is saved as -56.
            write_varint(&mut w, v.get("flight_duration").and_then(int).unwrap_or(0) & 0xff);
            let explosions = elements(v.get("explosions"))?;
            write_varint(&mut w, explosions.len() as i32);
            for e in &explosions {
                write_explosion(&mut w, e)?;
            }
        }
        "block_state" => {
            let Nbt::Compound(m) = v else { return None };
            write_varint(&mut w, m.len() as i32);
            for (k, x) in m {
                rc_proto::write_str(&mut w, k);
                rc_proto::write_str(&mut w, str_of(x)?);
            }
        }
        "tooltip_display" => {
            w.push(u8::from(v.get("split_lines").and_then(int).unwrap_or(1) != 0));
            w.push(u8::from(v.get("hide_tooltip").and_then(int).unwrap_or(0) != 0));
            let empty = Vec::new();
            let l = match v.get("hidden_components") {
                Some(Nbt::List(l)) => l,
                None => &empty,
                _ => return None,
            };
            write_varint(&mut w, l.len() as i32);
            for c in l {
                write_varint(&mut w, registry_id_of(n.components, str_of(c)?, n.indexed)?);
            }
        }
        "banner_patterns" => {
            let Nbt::List(l) = v else { return None };
            write_varint(&mut w, l.len() as i32);
            for x in l {
                write_varint(&mut w, id_of(n.banner_patterns, x.get("pattern").and_then(Nbt::as_str)?)? + 1);
                let c = x.get("color").and_then(Nbt::as_str).unwrap_or("white");
                write_varint(&mut w, DYES.iter().position(|d| *d == c)? as i32);
            }
        }
        "suspicious_stew_effects" => {
            let Nbt::List(l) = v else { return None };
            write_varint(&mut w, l.len() as i32);
            for x in l {
                write_varint(&mut w, registry_id_of(n.effects, x.get("id").and_then(Nbt::as_str)?, n.indexed)?);
                write_varint(&mut w, x.get("duration").and_then(int).unwrap_or(160));
            }
        }
        _ => return None,
    }
    Some(w)
}

/// Stack → persistent compound (`{}` if empty).
pub fn stack_to_nbt(s: Option<&ItemStack>, n: &Names<'_>) -> Nbt {
    let Some(s) = s.filter(|s| s.count > 0) else { return Nbt::Compound(Vec::new()) };
    let Some(id) = usize::try_from(s.item).ok().and_then(|i| n.items.entries.get(i)) else {
        return Nbt::Compound(Vec::new());
    };
    let mut out = vec![("id".to_owned(), Nbt::String(id.clone())), ("count".to_owned(), Nbt::Int(s.count))];
    let mut comps = Vec::new();
    for (ty, b) in &s.added {
        let Some(name) = n.components.entries.get(usize::from(*ty)) else { continue };
        match to_persistent(name, b, n) {
            Some(v) => comps.push((name.clone(), v)),
            None => comps.push((format!("{RAW}{name}"), Nbt::ByteArray(b.to_vec()))),
        }
    }
    for ty in &s.removed {
        if let Some(name) = n.components.entries.get(usize::from(*ty)) {
            comps.push((format!("!{name}"), Nbt::Compound(Vec::new())));
        }
    }
    if !comps.is_empty() {
        out.push(("components".to_owned(), Nbt::Compound(comps)));
    }
    Nbt::Compound(out)
}

/// Persistent compound → stack; unreadable or empty: `None`.
pub fn stack_from_nbt(v: &Nbt, n: &Names<'_>) -> Option<ItemStack> {
    let count = v.get("count").and_then(Nbt::as_i64).unwrap_or(1) as i32;
    read_stack(v.get("id")?.as_str()?, count, v.get("components"), n, Reading { strict: true, depth: 0 })
}

/// Stack that a text or a server dialog shows. A component that cannot be read is missing from it;
/// `None`: unknown item, no item.
pub fn shown_stack(id: &str, count: i32, components: Option<&Nbt>, n: &Names<'_>) -> Option<ItemStack> {
    read_stack(id, count, components, n, Reading { strict: false, depth: 0 })
}

/// How a stack in persistent form is read.
#[derive(Clone, Copy)]
struct Reading {
    /// Refused whole for one unreadable component (saved hotbars: a save writes back what was read).
    /// Otherwise the component alone is left out.
    strict: bool,
    /// Stacks that hold this one.
    depth: u32,
}

fn read_stack(id: &str, count: i32, components: Option<&Nbt>, n: &Names<'_>, how: Reading) -> Option<ItemStack> {
    let item = registry_id_of(n.items, id, n.indexed)?;
    if count <= 0 {
        return None;
    }
    let component = |name: &str| registry_id_of(n.components, name, n.indexed).map(|id| id as u16);
    let mut s = ItemStack { item, count, added: Vec::new(), removed: Vec::new() };
    let Some(Nbt::Compound(m)) = components else { return Some(s) };
    for (k, x) in m {
        let read = if let Some(t) = k.strip_prefix('!') {
            component(t).map(|t| s.removed.push(t))
        } else {
            let value = match (k.strip_prefix(RAW), x) {
                // Bytes kept by Rustcraft in its own file, never those a server would write in a text.
                (Some(t), Nbt::ByteArray(b)) if how.strict => component(t).zip(Some(b.clone())),
                (Some(_), _) => None,
                (None, _) => component(k).zip(to_network(k, x, n, how)),
            };
            value.map(|(t, b)| s.added.push((t, b.into_boxed_slice())))
        };
        if read.is_none() && how.strict {
            return None;
        }
    }
    Some(s)
}

/// What the rows of the hotbars tab read besides the saved file and the version data, which never
/// change during a session.
pub struct HotbarSources<'a> {
    pub data: &'a VersionData,
    pub received: &'a crate::creative::Received,
    /// The bound keys named on the paper of an empty row.
    pub options: &'a crate::options::Options,
    /// Language of the key names; `None` without a renderer (raw key names then).
    pub language: Option<&'a rc_text::Lang>,
    /// `RUSTCRAFT_OPT_INDEXED_NAME_LOOKUPS`.
    pub indexed: bool,
}

/// What the rows of the hotbars tab were made from besides the saved file, compared whole.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TabRowsInputs {
    /// Generation of the registries received from the server: the names of the saved stacks.
    received_registries: u64,
    /// Revision of the settings: the keys named on the paper of an empty row.
    settings: u64,
    /// Identity of the language of the key names, `None` without a renderer.
    language: Option<u64>,
}

impl HotbarSources<'_> {
    pub fn names(&self) -> Names<'_> {
        Names::of(self.data, self.received, self.indexed)
    }

    /// Name of the key bound to `option` (`key.hotbar.1`…), translated when there is a renderer.
    pub fn key_text(&self, option: &str) -> String {
        let name = self.options.s(&format!("key_{option}")).to_owned();
        match self.language {
            Some(lang) => crate::options::key_label(lang, &name),
            None => name,
        }
    }

    /// "Creative slot lock" paper named `inventory.hotbarInfo`, shown in an empty row `r` (§ 3.4).
    pub fn locked_paper(&self, r: usize) -> Option<ItemStack> {
        let id = |n: &str| crate::stack::component_type_id(self.data, n);
        let names = self.data.items().map_or(&[][..], |items| &items.entries);
        let item = crate::item_ids::item_id(self.data, names, "minecraft:paper", self.indexed)?;
        let name = Nbt::Compound(vec![
            ("translate".into(), Nbt::String("inventory.hotbarInfo".into())),
            (
                "with".into(),
                Nbt::List(vec![
                    Nbt::String(self.key_text("key.saveToolbarActivator")),
                    Nbt::String(self.key_text(&format!("key.hotbar.{}", r + 1))),
                ]),
            ),
        ]);
        let mut b = Vec::new();
        rc_proto::nbt::write(&mut b, Some(&name));
        Some(ItemStack {
            item,
            count: 1,
            added: vec![
                (id("minecraft:creative_slot_lock")?, Vec::new().into_boxed_slice()),
                (id("minecraft:custom_name")?, b.into_boxed_slice()),
            ],
            removed: Vec::new(),
        })
    }

    fn rows_inputs(&self) -> TabRowsInputs {
        TabRowsInputs {
            received_registries: self.received.generation,
            settings: self.options.revision(),
            language: self.language.map(|lang| lang.generation),
        }
    }
}

/// `RUSTCRAFT_OPT_HOTBAR_ROWS_ON_DEMAND` (on; `=0`: the rows of the hotbars tab made again at every
/// tick of the open creative screen and at every call, old path).
pub fn rows_on_demand() -> bool {
    rc_data::opt_switch!("RUSTCRAFT_OPT_HOTBAR_ROWS_ON_DEMAND")
}

/// Saved hotbars, read lazily on first access.
#[derive(Default)]
pub struct Hotbars {
    raw: Option<Nbt>,
    /// The file read and written: `hotbar.nbt` of the game folder unless a test gives its own.
    file: Option<PathBuf>,
    /// Rows of the hotbars tab and what they were made from; forgotten when a row is saved.
    tab_rows: Option<(TabRowsInputs, Vec<Option<ItemStack>>)>,
    /// Times [`Self::kept_tab_rows`] made the rows (proofs).
    #[cfg(test)]
    tab_rows_made: usize,
}

impl Hotbars {
    /// Hotbars saved in `file` instead of the game folder's.
    #[cfg(test)]
    pub fn at(file: PathBuf) -> Hotbars {
        Hotbars { file: Some(file), ..Hotbars::default() }
    }

    fn path(&self) -> PathBuf {
        self.file.clone().unwrap_or_else(|| crate::servers::game_dir().join("hotbar.nbt"))
    }

    fn raw(&mut self) -> &Nbt {
        let path = if self.raw.is_none() { Some(self.path()) } else { None };
        self.raw.get_or_insert_with(|| {
            path.and_then(|p| std::fs::read(p).ok())
                .and_then(|b| rc_proto::nbt::read_named(&mut Reader::new(&b)).ok().flatten())
                .map_or(Nbt::Compound(Vec::new()), |(_, v)| v)
        })
    }

    /// Contents of the hotbars tab: 9 rows of 9, each saved row or the locked paper of an empty
    /// one (§ 3.4), made now.
    pub fn make_tab_rows(&mut self, sources: &HotbarSources<'_>) -> Vec<Option<ItemStack>> {
        let mut out = Vec::with_capacity(81);
        for r in 0..9 {
            if self.is_empty(r) {
                let mut row = vec![None; 9];
                row[r] = sources.locked_paper(r);
                out.extend(row);
            } else {
                out.extend(self.row(r, &sources.names()));
            }
        }
        out
    }

    /// [`Self::make_tab_rows`], made again only when what they read changed or a row was saved.
    pub fn kept_tab_rows(&mut self, sources: &HotbarSources<'_>) -> &[Option<ItemStack>] {
        let inputs = sources.rows_inputs();
        if self.tab_rows.as_ref().is_none_or(|(made_from, _)| *made_from != inputs) {
            let rows = self.make_tab_rows(sources);
            self.tab_rows = Some((inputs, rows));
            #[cfg(test)]
            {
                self.tab_rows_made += 1;
            }
        }
        self.tab_rows.as_ref().map_or(&[], |(_, rows)| rows)
    }

    /// Hotbar `i` (0..9) decoded; list of size ≠ 9: empty hotbar.
    pub fn row(&mut self, i: usize, n: &Names<'_>) -> Row {
        let mut out: Row = Default::default();
        if let Some(Nbt::List(l)) = self.raw().get(&i.to_string())
            && l.len() == 9
        {
            for (o, x) in out.iter_mut().zip(l) {
                *o = stack_from_nbt(x, n);
            }
        }
        out
    }

    /// Empty hotbar: 9 empty compounds (or absent).
    pub fn is_empty(&mut self, i: usize) -> bool {
        match self.raw().get(&i.to_string()) {
            Some(Nbt::List(l)) if l.len() == 9 => l.iter().all(|x| matches!(x, Nbt::Compound(m) if m.is_empty())),
            _ => true,
        }
    }

    /// Saving of hotbar `i` then rewriting of the file.
    pub fn save(&mut self, i: usize, row: &[Option<ItemStack>], n: &Names<'_>) -> std::io::Result<()> {
        let list = Nbt::List(row.iter().map(|s| stack_to_nbt(s.as_ref(), n)).collect());
        self.raw();
        self.tab_rows = None;
        let Some(Nbt::Compound(m)) = &mut self.raw else { return Ok(()) };
        m.retain(|(k, _)| k != "DataVersion" && *k != i.to_string());
        m.insert(0, ("DataVersion".into(), Nbt::Int(DATA_VERSION)));
        m.push((i.to_string(), list));
        let mut w = Vec::new();
        rc_proto::nbt::write_named(&mut w, "", self.raw.as_ref().expect("read"));
        let p = self.path();
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d)?;
        }
        // Written in full beside the file, then put in its place: a write cut short (full disk)
        // keeps the rows saved before.
        let beside = beside(&p);
        let written = std::fs::File::create(&beside).and_then(|mut f| {
            std::io::Write::write_all(&mut f, &w)?;
            f.sync_all()
        });
        written.and_then(|()| std::fs::rename(&beside, &p)).inspect_err(|_| {
            let _ = std::fs::remove_file(&beside);
        })
    }
}

/// File the new contents of `file` are written to before replacing it.
fn beside(file: &std::path::Path) -> PathBuf {
    let mut name = file.as_os_str().to_owned();
    name.push(".tmp");
    PathBuf::from(name)
}

#[cfg(test)]
#[path = "tests_ecarts_m30/hotbars.rs"]
mod tests_ecarts_m30;

#[cfg(test)]
mod tests {
    use super::*;

    /// Names without any entry, completed by the tests.
    fn no_names(indexed: bool) -> Names<'static> {
        let none = empty_registry();
        Names {
            items: none,
            components: none,
            potions: none,
            effects: none,
            attributes: none,
            entities: none,
            block_entities: none,
            blocks: none,
            component_predicates: none,
            paintings: &[],
            instruments: &[],
            enchantments: &[],
            banner_patterns: &[],
            trim_materials: &[],
            trim_patterns: &[],
            songs: &[],
            indexed,
        }
    }

    #[test]
    fn components_round_trip() {
        let items = vec!["minecraft:air".to_owned(), "minecraft:painting".into(), "minecraft:enchanted_book".into()];
        let comps = vec![
            "minecraft:painting/variant".to_owned(),
            "minecraft:stored_enchantments".into(),
            "minecraft:lore".into(),
        ];
        let (items, comps) = (Registry::new("minecraft:item", items), Registry::new("components", comps));
        for indexed in [false, true] {
            let n = Names {
                items: &items,
                components: &comps,
                paintings: &["minecraft:kebab".into(), "minecraft:aztec".into()],
                enchantments: &["minecraft:sharpness".into()],
                ..no_names(indexed)
            };
            let s = ItemStack {
                item: 2,
                count: 1,
                added: vec![(1, vec![1, 0, 5].into_boxed_slice()), (2, vec![9, 9].into_boxed_slice())],
                removed: vec![],
            };
            let nbt = stack_to_nbt(Some(&s), &n);
            assert_eq!(
                nbt.get("components")
                    .and_then(|c| c.get("minecraft:stored_enchantments"))
                    .and_then(|e| e.get("minecraft:sharpness")),
                Some(&Nbt::Int(5))
            );
            assert_eq!(stack_from_nbt(&nbt, &n), Some(s));
            let p = ItemStack { item: 1, count: 1, added: vec![(0, vec![2].into_boxed_slice())], removed: vec![] };
            let nbt = stack_to_nbt(Some(&p), &n);
            assert_eq!(
                nbt.get("components").and_then(|c| c.get("minecraft:painting/variant")),
                Some(&Nbt::String("minecraft:aztec".into()))
            );
            assert_eq!(stack_from_nbt(&nbt, &n), Some(p));
            assert_eq!(stack_to_nbt(None, &n), Nbt::Compound(vec![]));
            // A flight of 200 is saved as the byte -56 and sent as 200.
            let rocket = Nbt::Compound(vec![("flight_duration".into(), Nbt::Byte(-56))]);
            assert_eq!(to_network("minecraft:fireworks", &rocket, &n, Reading { strict: true, depth: 0 }), Some(vec![0xC8, 1, 0]));
        }
    }

    /// A save that cannot write its new contents leaves the file saved before whole (the new
    /// contents go beside it first), and a save that succeeds leaves nothing beside it.
    #[test]
    fn failed_save_keeps_the_previous_file() {
        let items = Registry::new("minecraft:item", vec!["minecraft:air".into(), "minecraft:stone".into()]);
        let comps = Registry::new("components", Vec::new());
        let n = Names { items: &items, components: &comps, ..no_names(false) };
        let dir = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-hotbar-save-{}", std::process::id())));
        let file = dir.join("hotbar.nbt");
        let mut row = vec![None; 9];
        row[0] = Some(ItemStack { item: 1, count: 3, added: Vec::new(), removed: Vec::new() });
        let mut hotbars = Hotbars::at(file.clone());
        hotbars.save(0, &row, &n).expect("first save");
        let saved = std::fs::read(&file).expect("hotbar.nbt written");
        assert_eq!(std::fs::read_dir(&dir).expect("test folder").count(), 1, "only hotbar.nbt");
        // The place of the new contents taken (as a full disk would refuse them): the save
        // fails, the rows saved before stay.
        std::fs::create_dir(beside(&file)).expect("blocking folder");
        assert!(hotbars.save(1, &row, &n).is_err());
        assert_eq!(std::fs::read(&file).expect("hotbar.nbt kept"), saved);
    }

    /// The game's data, the received registries and the settings of the hotbars tab proofs.
    struct TabRowsWorld {
        data: VersionData,
        received: crate::creative::Received,
        options: crate::options::Options,
        english: rc_text::Lang,
        french: rc_text::Lang,
    }

    impl TabRowsWorld {
        fn new() -> Option<TabRowsWorld> {
            let data = rc_testdata::version_data()?;
            let mut options = crate::options::Options::default();
            // A mouse button: its name is translated, unlike a letter key.
            options.set("key_key.saveToolbarActivator", crate::options::Val::S("key.mouse.left".into()));
            let english = br#"{"key.mouse.left": "Left Button"}"#;
            let french = r#"{"key.mouse.left": "Bouton gauche"}"#;
            let mut world = TabRowsWorld {
                data,
                received: crate::creative::Received::default(),
                options,
                english: rc_text::Lang::load(english, None, None),
                french: rc_text::Lang::load(english, Some(french.as_bytes()), None),
            };
            world.enchantments(&["minecraft:sharpness", "minecraft:unbreaking"]);
            Some(world)
        }

        fn enchantments(&mut self, names: &[&str]) {
            let entries: Vec<(String, Option<Nbt>)> = names.iter().map(|n| ((*n).to_owned(), None)).collect();
            self.received.registry("minecraft:enchantment", &entries);
        }

        fn sources<'a>(&'a self, language: Option<&'a rc_text::Lang>, indexed: bool) -> HotbarSources<'a> {
            HotbarSources { data: &self.data, received: &self.received, options: &self.options, language, indexed }
        }

        fn stack(&self, item: &str, component: Option<(&str, Vec<u8>)>) -> Option<ItemStack> {
            let item = self.data.registry_id("minecraft:item", item).expect("item") as i32;
            let added = component
                .map(|(name, bytes)| {
                    (crate::stack::component_type_id(&self.data, name).expect("component"), bytes.into_boxed_slice())
                })
                .into_iter()
                .collect();
            Some(ItemStack { item, count: 1, added, removed: Vec::new() })
        }

        /// A row holding a stone, a sharpness III book and a stack of 5 arrows.
        fn row(&self) -> Vec<Option<ItemStack>> {
            let mut row = vec![None; 9];
            row[0] = self.stack("minecraft:stone", None);
            row[4] = self.stack("minecraft:enchanted_book", Some(("minecraft:stored_enchantments", vec![1, 0, 3])));
            row[8] = self.stack("minecraft:arrow", None).map(|s| ItemStack { count: 5, ..s });
            row
        }

        /// Hotbars saved in a test folder of their own, rows `saved` filled.
        fn hotbars(&self, folder: &str, saved: &[usize]) -> Hotbars {
            let dir = rc_testdata::scratch(std::env::temp_dir().join(format!("{folder}-{}", std::process::id())));
            let mut hotbars = Hotbars::at(dir.join("hotbar.nbt"));
            let names = Names::of(&self.data, &self.received, true);
            for &r in saved {
                hotbars.save(r, &self.row(), &names).expect("hotbar.nbt written");
            }
            hotbars
        }
    }

    /// The kept rows of the hotbars tab are the rows made at every tick, over 100 ticks during
    /// which a renderer appears, the language changes, a key is bound again, a row is saved, the
    /// server sends other enchantments and the renderer goes; each change shows in the rows, and
    /// the rows are made again at these changes only.
    #[test]
    fn kept_tab_rows_are_the_rows_made_at_every_tick() {
        let Some(mut world) = TabRowsWorld::new() else { return };
        for indexed in [false, true] {
            let mut hotbars = world.hotbars("rc-hotbar-tab-rows", &[0, 4, 8]);
            let (mut changes, mut previous_rows) = (0, Vec::new());
            for tick in 0..100 {
                match tick {
                    40 => {
                        world.options.set("key_key.hotbar.4", crate::options::Val::S("key.keyboard.z".into()));
                    }
                    55 => {
                        let names = Names::of(&world.data, &world.received, indexed);
                        hotbars.save(2, &world.row(), &names).expect("hotbar.nbt written");
                    }
                    75 => world.enchantments(&["minecraft:unbreaking", "minecraft:sharpness"]),
                    _ => {}
                }
                let language = match tick {
                    10..25 | 70..85 => Some(&world.english),
                    25..70 => Some(&world.french),
                    _ => None,
                };
                let sources = world.sources(language, indexed);
                let kept = hotbars.kept_tab_rows(&sources).to_vec();
                let made = hotbars.make_tab_rows(&sources);
                assert_eq!(kept, made, "tick {tick}, indexed {indexed}");
                assert_eq!(made.len(), 81);
                changes += usize::from(tick > 0 && made != previous_rows);
                previous_rows = made;
            }
            let makes = hotbars.tab_rows_made;
            // Renderer at 10, French at 25, key at 40, saved row at 55, English at 70, registries
            // at 75, no renderer at 85.
            assert_eq!(changes, 7, "indexed {indexed}: every change shows in the rows");
            assert_eq!(makes, 8, "indexed {indexed}: rows made at the start and at each change only");
            world.enchantments(&["minecraft:sharpness", "minecraft:unbreaking"]);
            world.options.set("key_key.hotbar.4", crate::options::Val::S("key.keyboard.4".into()));
        }
    }

    /// Micro-bench (ignored): `cargo test --release -p rc-app bench_hotbar_tab_rows -- --ignored
    /// --nocapture`. Rows of the hotbars tab made at every tick against kept, with 0, 1 and 9 saved
    /// rows.
    #[test]
    #[ignore = "micro-bench"]
    fn bench_hotbar_tab_rows() {
        let Some(world) = TabRowsWorld::new() else { return };
        let sources = world.sources(Some(&world.english), true);
        let walk = world.sources(Some(&world.english), false);
        for saved in [0, 1, 9] {
            let mut hotbars = world.hotbars("rc-hotbar-tab-rows-bench", &(0..saved).collect::<Vec<_>>());
            let time = |f: &mut dyn FnMut()| {
                let n = 2_000;
                (0..5)
                    .map(|_| {
                        let start = std::time::Instant::now();
                        for _ in 0..n {
                            f();
                        }
                        start.elapsed().as_nanos() as f64 / f64::from(n)
                    })
                    .fold(f64::MAX, f64::min)
            };
            let made_walk = time(&mut || drop(std::hint::black_box(hotbars.make_tab_rows(&walk))));
            let made = time(&mut || drop(std::hint::black_box(hotbars.make_tab_rows(&sources))));
            let kept = time(&mut || {
                std::hint::black_box(hotbars.kept_tab_rows(&sources).len());
            });
            println!("{saved} saved rows: made (walks) {made_walk:>9.0} ns, made (indexes) {made:>9.0} ns, kept {kept:>6.1} ns");
        }
    }
}
