//! Data of an entity as the client knows it, for the `/summon` command copied by an operator with
//! Shift+F3+I (`debug-f3.md` § 6.4): what every entity saves, then the health, the equipment, the
//! age and the variant of its type. The rest of what a type saves stays out: the client does not
//! receive most of it, and the command then leaves it to the defaults of the type.

use rc_proto::nbt::Nbt;
use rc_proto_v777::entity::Meta;

use crate::entities::{Entity, Kind};
use crate::hotbars::{RAW, stack_to_nbt};

/// Names behind the numeric ids of the entity's data.
pub(crate) struct Names<'a> {
    pub stacks: crate::hotbars::Names<'a>,
    /// Entry of a registry of variants; without an id, the variant its type starts from.
    pub variant: &'a dyn Fn(&str, Option<i32>) -> Option<String>,
    /// Entry of a registry fixed by the game version.
    pub fixed: &'a dyn Fn(&str, i32) -> Option<String>,
}

/// Slots of `Entity::equipment`.
const SLOTS: [&str; 8] = ["mainhand", "offhand", "feet", "legs", "chest", "head", "body", "saddle"];

pub(crate) fn tag(e: &Entity, names: &Names<'_>) -> Nbt {
    let mut out = Fields(Vec::new());
    let flag = |i: u8| e.meta_bool(i);
    out.put("Motion", Nbt::List(e.velocity.map(Nbt::Double).to_vec()));
    out.put("Rotation", Nbt::List(vec![Nbt::Float(e.yaw), Nbt::Float(e.pitch)]));
    out.put("fall_distance", Nbt::Double(0.0));
    out.put("Fire", Nbt::Short(0));
    out.put("Air", Nbt::Short(e.meta_int(1).unwrap_or_else(|| full_air(&e.kind)) as i16));
    out.bool("OnGround", e.on_ground);
    out.bool("Invulnerable", false);
    out.put("PortalCooldown", Nbt::Int(0));
    if let Some(Meta::Text(Some(name))) = e.meta.get(&2) {
        out.put("CustomName", name.clone());
    }
    for (key, i) in [("CustomNameVisible", 3), ("Silent", 4), ("NoGravity", 5)] {
        if flag(i) {
            out.bool(key, true);
        }
    }
    if let Some(frozen) = e.meta_int(7).filter(|&ticks| ticks > 0) {
        out.put("TicksFrozen", Nbt::Int(frozen));
    }
    if e.class != Kind::Other {
        if let Some(&Meta::Float(health)) = e.meta.get(&9) {
            out.put("Health", Nbt::Float(health));
        }
        equipment(e, names, &mut out);
    }
    age(e, &mut out);
    variant(e, names, &mut out);
    Nbt::Compound(out.0)
}

struct Fields(Vec<(String, Nbt)>);

impl Fields {
    fn put(&mut self, key: &str, value: Nbt) {
        self.0.push((key.to_owned(), value));
    }

    fn bool(&mut self, key: &str, value: bool) {
        self.put(key, Nbt::Byte(i8::from(value)));
    }

    fn text(&mut self, key: &str, value: &str) {
        self.put(key, Nbt::String(value.to_owned()));
    }
}

/// Air of an entity whose supply was never announced: the full one of its type.
fn full_air(kind: &str) -> i32 {
    match kind {
        "axolotl" => 6000,
        "dolphin" => 4800,
        _ => 300,
    }
}

fn equipment(e: &Entity, names: &Names<'_>, out: &mut Fields) {
    let worn = SLOTS.iter().zip(&e.equipment).filter(|(_, stack)| stack.as_ref().is_some_and(|s| s.count > 0));
    let worn: Vec<(String, Nbt)> = worn
        .map(|(slot, stack)| ((*slot).to_owned(), without_raw_components(stack_to_nbt(stack.as_ref(), &names.stacks))))
        .collect();
    if !worn.is_empty() {
        out.put("equipment", Nbt::Compound(worn));
    }
}

/// The components our own files keep as raw bytes mean nothing to a command.
fn without_raw_components(mut stack: Nbt) -> Nbt {
    if let Nbt::Compound(fields) = &mut stack {
        for (_, value) in fields.iter_mut().filter(|(key, _)| key == "components") {
            if let Nbt::Compound(components) = value {
                components.retain(|(name, _)| !name.starts_with(RAW));
            }
        }
        fields.retain(|(key, value)| key != "components" || !matches!(value, Nbt::Compound(c) if c.is_empty()));
    }
    stack
}

/// A baby: `IsBaby` for the types that never grow up, a negative age for the others.
fn age(e: &Entity, out: &mut Fields) {
    if !e.baby() {
        return;
    }
    match e.kind.as_str() {
        "zombie" | "husk" | "drowned" | "zombie_villager" | "zombified_piglin" | "piglin" | "zoglin" => {
            out.bool("IsBaby", true);
        }
        _ => out.put("Age", Nbt::Int(-1)),
    }
}

/// Dye of a collar never announced: red.
const RED: i32 = 14;

/// Colour or variant of the type, under the key and in the form its save uses.
fn variant(e: &Entity, names: &Names<'_>, out: &mut Fields) {
    let int = |i: u8, start: i32| e.meta_int(i).unwrap_or(start);
    let byte = |v: i32| Nbt::Byte(v as i8);
    let named = |out: &mut Fields, registry: &str, serializer: u8| {
        if let Some(name) = (names.variant)(registry, e.variant(serializer)) {
            out.put("variant", Nbt::String(name));
        }
    };
    match e.kind.as_str() {
        "sheep" => {
            let wool = e.meta_byte(18);
            out.bool("Sheared", wool & 16 != 0);
            out.put("Color", Nbt::Byte(wool & 15));
        }
        "shulker" => {
            let color = if e.meta.get(&18).is_some() { e.meta_byte(18) } else { 16 };
            out.put("Color", Nbt::Byte(color));
        }
        "cat" => {
            named(out, "minecraft:cat_variant", 21);
            out.put("CollarColor", byte(int(23, RED)));
        }
        "wolf" => {
            out.put("CollarColor", byte(int(21, RED)));
            named(out, "minecraft:wolf_variant", 25);
        }
        "cow" => named(out, "minecraft:cow_variant", 23),
        "frog" => named(out, "minecraft:frog_variant", 27),
        "pig" => named(out, "minecraft:pig_variant", 28),
        "chicken" => named(out, "minecraft:chicken_variant", 30),
        "zombie_nautilus" => named(out, "minecraft:zombie_nautilus_variant", 32),
        "painting" => named(out, "minecraft:painting_variant", 34),
        "axolotl" => out.put("Variant", Nbt::Int(int(18, 0))),
        "horse" => out.put("Variant", Nbt::Int(int(19, 0))),
        "parrot" => out.put("Variant", Nbt::Int(int(20, 0))),
        "tropical_fish" => out.put("Variant", Nbt::Int(int(17, 0))),
        "llama" | "trader_llama" => {
            out.put("Variant", Nbt::Int(int(21, 0)));
            out.put("Strength", Nbt::Int(int(20, 0)));
        }
        "rabbit" => out.put("RabbitType", Nbt::Int(int(18, 0))),
        "fox" => out.text("Type", if int(18, 0) == 1 { "snow" } else { "red" }),
        "mooshroom" => out.text("Type", if int(18, 0) == 1 { "brown" } else { "red" }),
        "salmon" => out.text("type", ["small", "medium", "large"][int(17, 1).clamp(0, 2) as usize]),
        "slime" | "magma_cube" => out.put("Size", Nbt::Int(int(16, 1) - 1)),
        "villager" | "zombie_villager" => {
            let received = e.meta.values().find_map(|m| if let Meta::Villager(v) = m { Some(*v) } else { None });
            let name =
                |registry, i, start: &str| Nbt::String((names.fixed)(registry, i).unwrap_or_else(|| start.to_owned()));
            let [ty, profession, level] = received.unwrap_or([-1, -1, 1]);
            let data = vec![
                ("type".to_owned(), name("minecraft:villager_type", ty, "minecraft:plains")),
                ("profession".to_owned(), name("minecraft:villager_profession", profession, "minecraft:none")),
                ("level".to_owned(), Nbt::Int(level)),
            ];
            out.put("VillagerData", Nbt::Compound(data));
        }
        _ => {}
    }
}
