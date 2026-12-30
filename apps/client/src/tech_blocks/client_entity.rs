//! Data of an entity as the client knows it, for the `/summon` command copied by an operator with
//! Shift+F3+I (`debug-f3.md` § 6.4): what every entity saves, the health, the equipment, the age and
//! the variant of its type, what armour stands, frames, paintings and creepers show, then its
//! passengers. The game writes every field of the type, with the value received from the server when
//! there is one and the client's default otherwise; those left out here are listed in the spec.

use rc_proto::nbt::Nbt;
use rc_packets::entity::Meta;

use crate::entities::{Entities, Entity, Kind};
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

/// Data of `e`, its passengers looked for in `all`.
pub(crate) fn tag(e: &Entity, all: &Entities, names: &Names<'_>) -> Nbt {
    let mut out = Fields(Vec::new());
    fields(e, all, names, &mut vec![e.id], &mut out);
    Nbt::Compound(out.0)
}

/// `written`: entities of the command so far, each one there once whatever the server announced.
fn fields(e: &Entity, all: &Entities, names: &Names<'_>, written: &mut Vec<i32>, out: &mut Fields) {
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
        equipment(e, names, out);
    }
    if e.class == Kind::Mob {
        let flags = e.meta_byte(15);
        out.bool("LeftHanded", flags & 2 != 0);
        if flags & 1 != 0 {
            out.bool("NoAI", true);
        }
    }
    age(e, out);
    variant(e, names, out);
    match e.kind.as_str() {
        "armor_stand" => armor_stand(e, out),
        "item_frame" | "glow_item_frame" => frame(e, names, out),
        "painting" => {
            out.put(
                "facing",
                Nbt::Byte(match e.attach_dir() {
                    4 => 1,
                    2 => 2,
                    5 => 3,
                    _ => 0,
                }),
            );
            out.put("block_pos", block_pos(e));
        }
        "creeper" => {
            out.bool("powered", flag(17));
            out.bool("ignited", flag(18));
        }
        _ => {}
    }
    passengers(e, all, names, written, out);
}

/// Riders in the server's order, each with its own; unlike the entity itself they keep their
/// identity and their position. Those that are never saved, the players first, stay out.
fn passengers(e: &Entity, all: &Entities, names: &Names<'_>, written: &mut Vec<i32>, out: &mut Fields) {
    let mut riders = Vec::new();
    for id in &e.passengers {
        let Some(rider) = all.map.get(id).filter(|r| !NEVER_SAVED.contains(&r.kind.as_str())) else { continue };
        if written.contains(id) {
            continue;
        }
        written.push(*id);
        let mut own = Fields(Vec::new());
        own.text("id", &format!("minecraft:{}", rider.kind));
        own.put("Pos", Nbt::List([e.pos[0], rider.pos[1], e.pos[2]].map(Nbt::Double).to_vec()));
        own.put("UUID", Nbt::IntArray([96, 64, 32, 0].map(|shift| (rider.uuid >> shift) as i32).to_vec()));
        fields(rider, all, names, written, &mut own);
        riders.push(Nbt::Compound(own.0));
    }
    if !riders.is_empty() {
        out.put("Passengers", Nbt::List(riders));
    }
}

const NEVER_SAVED: [&str; 4] = ["player", "fishing_bobber", "leash_knot", "lightning_bolt"];

fn invisible(e: &Entity) -> bool {
    e.meta_byte(0) & 0x20 != 0
}

fn block_pos(e: &Entity) -> Nbt {
    Nbt::IntArray(e.pos.map(|v| v.floor() as i32).to_vec())
}

/// Shape of an armour stand and the angles of its limbs, those of a new one left out like the game.
fn armor_stand(e: &Entity, out: &mut Fields) {
    let flags = e.meta_byte(15);
    out.bool("Invisible", invisible(e));
    out.bool("Small", flags & 1 != 0);
    out.bool("ShowArms", flags & 4 != 0);
    out.bool("NoBasePlate", flags & 8 != 0);
    if flags & 16 != 0 {
        out.bool("Marker", true);
    }
    let limbs = [
        ("Head", [0.0; 3]),
        ("Body", [0.0; 3]),
        ("LeftArm", [-10.0, 0.0, -10.0]),
        ("RightArm", [-15.0, 0.0, 10.0]),
        ("LeftLeg", [-1.0, 0.0, -1.0]),
        ("RightLeg", [1.0, 0.0, 1.0]),
    ];
    let mut pose = Fields(Vec::new());
    for (i, (limb, start)) in (16..).zip(limbs) {
        if let Some(&Meta::Rotations(angles)) = e.meta.get(&i)
            && angles != start
        {
            pose.put(limb, Nbt::List(angles.map(Nbt::Float).to_vec()));
        }
    }
    out.put("Pose", Nbt::Compound(pose.0));
}

fn frame(e: &Entity, names: &Names<'_>, out: &mut Fields) {
    out.put("block_pos", block_pos(e));
    if let Some(Meta::Item(Some(stack))) = e.meta.get(&9)
        && stack.count > 0
    {
        out.put("Item", without_raw_components(stack_to_nbt(Some(stack), &names.stacks)));
    }
    out.put("ItemRotation", Nbt::Byte(e.meta_int(10).unwrap_or(0) as i8));
    out.put("Facing", Nbt::Byte(e.attach_dir() as i8));
    out.bool("Invisible", invisible(e));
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

/// Types that grow up, those of them that have no baby left out.
#[rustfmt::skip]
const GROWING: &[&str] = &[
    "armadillo", "axolotl", "bee", "camel", "cat", "chicken", "cow", "dolphin", "donkey", "fox",
    "glow_squid", "goat", "happy_ghast", "hoglin", "horse", "llama", "mooshroom", "mule", "nautilus", "ocelot",
    "panda", "pig", "polar_bear", "rabbit", "sheep", "skeleton_horse", "sniffer", "squid", "strider", "sulfur_cube",
    "trader_llama", "turtle", "villager", "wandering_trader", "wolf", "zombie_horse",
];

/// `IsBaby` for the types that never grow up; for the others an age of which the client only knows
/// the side, and whether it is held there.
fn age(e: &Entity, out: &mut Fields) {
    match e.kind.as_str() {
        "zombie" | "husk" | "drowned" | "frostbite" | "zombie_villager" | "zombified_piglin" | "piglin" | "zoglin" => {
            out.bool("IsBaby", e.baby());
        }
        kind if GROWING.contains(&kind) => {
            out.put("Age", Nbt::Int(if e.baby() { -1 } else { 1 }));
            out.bool("AgeLocked", e.meta_bool(17));
        }
        _ => {}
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
        "slime" | "magma_cube" | "sulfur_cube" => out.put("Size", Nbt::Int(e.cube_size() - 1)),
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
