//! Singleplayer player attributes: the attribute table (default, bounds, synchronisation), tracking
//! of the modifiers of worn equipment (the `attribute_modifiers` component and the attribute
//! effects of enchantments) tick after tick, the full clamped value, and sending the client only
//! the attributes that changed (`update_attributes`).
//!
//! Equipment tracking: on every player tick, each slot (main hand, off hand, feet, legs, chest,
//! head, body, saddle, in that order) is compared with the stack seen on the previous tick; for each changed
//! slot, the modifiers of the old stack are removed (by identifier), then those of the new stack
//! (if it is not broken) are applied, replacing the identifier. As in the game, two slots that
//! apply the same identifier get in each other's way: removing one also removes the other until
//! the latter changes again.

use hashbrown::HashMap;

use rc_proto::nbt::Nbt;

use crate::mobs::mob::Mob;
use crate::mobs::species::Kind;
use crate::player::Stack;
use crate::server::Server;

/// Attribute: identifier, default, minimum, maximum, sent to the client.
pub(crate) struct AttrDef {
    pub name: &'static str,
    pub default: f64,
    pub min: f64,
    pub max: f64,
    pub synced: bool,
}

const fn a(name: &'static str, default: f64, min: f64, max: f64, synced: bool) -> AttrDef {
    AttrDef { name, default, min, max, synced }
}

/// Attributes the first tick of a new player looks at: the game tells them then, unchanged ones
/// included. The reaches first, with its world part, then its speed.
const FIRST_TOLD: [&str; 3] =
    ["minecraft:block_interaction_range", "minecraft:entity_interaction_range", "minecraft:movement_speed"];

/// Attributes of game 26.3 (bounds and synchronisation from the registry).
pub(crate) const ATTRS: &[AttrDef] = &[
    a("minecraft:air_drag_modifier", 1.0, 0.0, 2048.0, true),
    a("minecraft:armor", 0.0, 0.0, 30.0, true),
    a("minecraft:armor_toughness", 0.0, 0.0, 20.0, true),
    a("minecraft:attack_damage", 2.0, 0.0, 2048.0, false),
    a("minecraft:attack_knockback", 0.0, 0.0, 5.0, false),
    a("minecraft:attack_speed", 4.0, 0.0, 1024.0, true),
    a("minecraft:below_name_distance", 10.0, 0.0, 512.0, true),
    a("minecraft:block_break_speed", 1.0, 0.0, 1024.0, true),
    a("minecraft:block_interaction_range", 4.5, 0.0, 64.0, true),
    a("minecraft:bounciness", 0.0, 0.0, 1.0, true),
    a("minecraft:burning_time", 1.0, 0.0, 1024.0, true),
    a("minecraft:camera_distance", 4.0, 0.0, 32.0, true),
    a("minecraft:explosion_knockback_resistance", 0.0, 0.0, 1.0, true),
    a("minecraft:entity_interaction_range", 3.0, 0.0, 64.0, true),
    a("minecraft:fall_damage_multiplier", 1.0, 0.0, 100.0, true),
    a("minecraft:flying_speed", 0.4, 0.0, 1024.0, true),
    a("minecraft:follow_range", 32.0, 0.0, 2048.0, false),
    a("minecraft:friction_modifier", 1.0, 0.0, 2048.0, true),
    a("minecraft:gravity", 0.08, -1.0, 1.0, true),
    a("minecraft:jump_strength", 0.42f32 as f64, 0.0, 32.0, true),
    a("minecraft:knockback_resistance", 0.0, -2.0, 1.0, false),
    a("minecraft:luck", 0.0, -1024.0, 1024.0, true),
    a("minecraft:max_absorption", 0.0, 0.0, 2048.0, true),
    a("minecraft:max_health", 20.0, 1.0, 1024.0, true),
    a("minecraft:mining_efficiency", 0.0, 0.0, 1024.0, true),
    a("minecraft:movement_efficiency", 0.0, 0.0, 1.0, true),
    a("minecraft:movement_speed", 0.7, 0.0, 1024.0, true),
    a("minecraft:name_tag_distance", 64.0, 0.0, 512.0, true),
    a("minecraft:oxygen_bonus", 0.0, 0.0, 1024.0, true),
    a("minecraft:safe_fall_distance", 3.0, -1024.0, 1024.0, true),
    a("minecraft:scale", 1.0, 0.0625, 16.0, true),
    a("minecraft:sneaking_speed", 0.3, 0.0, 1.0, true),
    a("minecraft:spawn_reinforcements", 0.0, 0.0, 1.0, false),
    a("minecraft:step_height", 0.6, 0.0, 10.0, true),
    a("minecraft:submerged_mining_speed", 0.2, 0.0, 20.0, true),
    a("minecraft:sweeping_damage_ratio", 0.0, 0.0, 1.0, true),
    a("minecraft:tempt_range", 10.0, 0.0, 2048.0, false),
    a("minecraft:water_movement_efficiency", 0.0, 0.0, 1.0, true),
    a("minecraft:waypoint_transmit_range", 0.0, 0.0, 6.0e7, false),
    a("minecraft:waypoint_receive_range", 0.0, 0.0, 6.0e7, false),
];

pub(crate) fn def(name: &str) -> Option<&'static AttrDef> {
    ATTRS.iter().find(|d| d.name == name)
}

/// Attributes every living entity has (the game's common table).
const LIVING: &[&str] = &[
    "minecraft:max_health",
    "minecraft:knockback_resistance",
    "minecraft:movement_speed",
    "minecraft:armor",
    "minecraft:armor_toughness",
    "minecraft:max_absorption",
    "minecraft:step_height",
    "minecraft:scale",
    "minecraft:gravity",
    "minecraft:safe_fall_distance",
    "minecraft:fall_damage_multiplier",
    "minecraft:jump_strength",
    "minecraft:entity_interaction_range",
    "minecraft:oxygen_bonus",
    "minecraft:burning_time",
    "minecraft:explosion_knockback_resistance",
    "minecraft:water_movement_efficiency",
    "minecraft:movement_efficiency",
    "minecraft:attack_knockback",
    "minecraft:camera_distance",
    "minecraft:waypoint_transmit_range",
    "minecraft:bounciness",
    "minecraft:air_drag_modifier",
    "minecraft:friction_modifier",
    "minecraft:name_tag_distance",
    "minecraft:below_name_distance",
];

/// Attributes the player adds to the common table.
const PLAYER_ONLY: &[&str] = &[
    "minecraft:attack_damage",
    "minecraft:attack_speed",
    "minecraft:luck",
    "minecraft:block_interaction_range",
    "minecraft:block_break_speed",
    "minecraft:submerged_mining_speed",
    "minecraft:sneaking_speed",
    "minecraft:mining_efficiency",
    "minecraft:sweeping_damage_ratio",
    "minecraft:waypoint_receive_range",
];

/// Base of attribute `name` for an entity of type `ty` without a value of its own (its type's
/// table): `None` if the type does not have the attribute. Player, armor stand, mannequin.
pub(crate) fn type_default(ty: &str, name: &str) -> Option<f64> {
    let living = LIVING.contains(&name);
    let d = def(name)?.default;
    match ty {
        "minecraft:player" if living || PLAYER_ONLY.contains(&name) => Some(crate::effects::player_base_or(name, d)),
        "minecraft:armor_stand" if name == "minecraft:step_height" => Some(0.0),
        "minecraft:armor_stand" | "minecraft:mannequin" if living => Some(d),
        _ => None,
    }
}

/// Step height of a living entity of type `ty` (`minecraft:…`) that no attribute changes: what the
/// client counts with for an entity whose server never sent the attribute.
pub fn default_step_height(ty: &str) -> f64 {
    match ty {
        "minecraft:armor_stand" => 0.0,
        _ => crate::mobs::species::Kind::from_name(ty).map_or(0.6, |k| k.info().step),
    }
}

/// Modifiers of an attribute: identifier, amount, operation.
pub(crate) type Mods = Vec<(String, f64, i32)>;

/// Saved entry of attribute `name` in an `attributes` list: base (`None` if left out) and
/// modifiers.
pub(crate) fn saved_entry(list: &[Nbt], name: &str) -> Option<(Option<f64>, Mods)> {
    let a = list.iter().find(|a| a.get("id").and_then(Nbt::as_str) == Some(name))?;
    let mods = crate::nbtio::list(a.get("modifiers"))
        .iter()
        .filter_map(|m| {
            let id = m.get("id")?.as_str()?.to_owned();
            let amount = m.get("amount").and_then(crate::mobs::mob::f64_of).unwrap_or(0.0);
            Some((id, amount, op_of(m.get("operation").and_then(Nbt::as_str))))
        })
        .collect();
    Some((a.get("base").and_then(crate::mobs::mob::f64_of), mods))
}

/// Whether mobs of species `kind` have an attribute outside the table common to every mob (the
/// one of the living entities and the follow range): `None` when `name` is not such an attribute.
fn species_attribute(kind: Kind, name: &str) -> Option<bool> {
    use Kind::*;
    Some(match name {
        "minecraft:tempt_range" => (kind.is_animal() && kind != Hoglin) || matches!(kind, Tadpole | SulfurCube),
        "minecraft:flying_speed" => flying_speed_default(kind).is_some(),
        "minecraft:spawn_reinforcements" => kind.zombie_like(),
        "minecraft:attack_damage" => {
            (kind.is_monster() && !matches!(kind, SulfurCube | Ghast | Shulker | EnderDragon | ZombieHorse | CamelHusk))
                || matches!(
                    kind,
                    Allay
                        | Axolotl
                        | Bee
                        | Dolphin
                        | Cat
                        | Ocelot
                        | Fox
                        | Frog
                        | Goat
                        | IronGolem
                        | Nautilus
                        | ZombieNautilus
                        | Panda
                        | Parrot
                        | PolarBear
                        | Rabbit
                        | Wolf
                )
        }
        _ => return None,
    })
}

/// Base flight speed of the species that have one.
fn flying_speed_default(kind: Kind) -> Option<f64> {
    Some(match kind {
        Kind::Allay => f64::from(0.1f32),
        Kind::Bee => f64::from(0.6f32),
        Kind::Wither => crate::mobs::wither::FLYING_SPEED,
        Kind::Parrot => f64::from(0.4f32),
        Kind::Ghast => 0.06,
        Kind::HappyGhast => 0.05,
        _ => return None,
    })
}

/// Base of attribute `name` for a mob of species `kind` without a value of its own: the one a
/// freshly built mob has for a simulated attribute (before any spawn draw), the table of the
/// species otherwise. `None`: the species does not have the attribute.
pub(crate) fn mob_type_default(kind: Kind, name: &str) -> Option<f64> {
    if species_attribute(kind, name) == Some(false) {
        return None;
    }
    let fresh = Mob::new(kind, 0, 0, [0.0; 3], 0.0, crate::mobs::jrand::JRand::new(0));
    match fresh.attrs.by_name(name) {
        Some(a) => Some(a.base),
        None => kept_default(kind, name),
    }
}

/// Base of attribute `name`, which the simulation of the mobs keeps without reading it, for
/// species `kind`. `None`: the species does not have it.
fn kept_default(kind: Kind, name: &str) -> Option<f64> {
    match name {
        "minecraft:flying_speed" => flying_speed_default(kind),
        "minecraft:camera_distance" if matches!(kind, Kind::EnderDragon | Kind::Giant) => Some(16.0),
        "minecraft:camera_distance" if matches!(kind, Kind::Ghast | Kind::HappyGhast) => Some(8.0),
        _ => LIVING.contains(&name).then(|| def(name).map(|d| d.default)).flatten(),
    }
}

/// Entry of attribute `name` among those mob `m` keeps without simulating them, the modifiers of
/// its worn equipment included. They are kept as they were read: the namespace may be left out, a
/// missing base counts as 0.
pub(crate) fn kept_entry(m: &Mob, name: &str) -> Option<(f64, Mods)> {
    let kept = &m.attrs.extra;
    let (base, mut mods) =
        saved_entry(kept, name).or_else(|| saved_entry(kept, name.strip_prefix("minecraft:").unwrap_or(name)))?;
    for w in m.attrs.worn.iter().flat_map(|w| &w.0).filter(|w| w.attr == name) {
        mods.retain(|o| o.0 != w.id);
        mods.push((w.id.clone(), w.amount, w.op));
    }
    Some((base.unwrap_or(0.0), mods))
}

/// Modifiers the worn equipment of a mob gives the attributes it keeps without simulating them
/// (camera distance…). Never saved, like every modifier of an equipment.
#[derive(Debug, Clone, Default)]
pub(crate) struct WornOnKept(Vec<EquipMod>);

impl WornOnKept {
    pub(crate) fn iter(&self) -> impl Iterator<Item = &EquipMod> {
        self.0.iter()
    }
}

/// Puts modifier `md` of a worn stack on an attribute mob `m` keeps without simulating it; nothing
/// when its species does not have that attribute. Like in the game, the mob holds the attribute
/// from then on: saved with its base, still told to the clients once the modifier is gone.
pub(crate) fn wear_on_kept(m: &mut Mob, md: EquipMod) {
    let Some(base) = kept_default(m.kind, &md.attr) else { return };
    if kept_entry(m, &md.attr).is_none() {
        let entry = vec![("id".into(), Nbt::String(md.attr.clone())), ("base".into(), Nbt::Double(base))];
        m.attrs.extra.push(Nbt::Compound(entry));
    }
    take_off_kept(m, &md.attr, &md.id);
    m.attrs.worn.get_or_insert_default().0.push(md);
}

/// Takes that modifier off.
pub(crate) fn take_off_kept(m: &mut Mob, attr: &str, id: &str) {
    let Some(worn) = &mut m.attrs.worn else { return };
    worn.0.retain(|w| !(w.attr == attr && w.id == id));
    if worn.0.is_empty() {
        m.attrs.worn = None;
    }
}

/// `mods`, all the modifiers a command leaves on attribute `name` that mob `m` keeps without
/// simulating it: the equipment loses those that are missing, the others of its own stay its own;
/// gives back the rest, which is saved with the mob.
pub(crate) fn share_kept_mods(m: &mut Mob, name: &str, mods: &[(String, f64, i32)]) -> Mods {
    let gone: Vec<String> = m
        .attrs
        .worn
        .iter()
        .flat_map(|w| w.iter())
        .filter(|w| w.attr == name && !mods.iter().any(|o| o.0 == w.id))
        .map(|w| w.id.clone())
        .collect();
    for id in &gone {
        take_off_kept(m, name, id);
    }
    let worn = |id: &str| m.attrs.worn.iter().flat_map(|w| w.iter()).any(|w| w.attr == name && w.id == id);
    mods.iter().filter(|o| !worn(&o.0)).cloned().collect()
}

/// Value of that entry: its base through its modifiers, within the bounds of the attribute.
pub(crate) fn kept_value(m: &Mob, name: &str) -> Option<f64> {
    kept_entry(m, name).map(|(base, mods)| sanitize(name, crate::effects::attribute_value(base, &mods)))
}

/// Flight speed of a mob: the `flying_speed` it carries, otherwise the base of its species (0 for
/// a species that does not have it).
pub(crate) fn flying_speed(m: &Mob) -> f64 {
    kept_value(m, "minecraft:flying_speed").or_else(|| flying_speed_default(m.kind)).unwrap_or(0.0)
}

/// Equipment slots of an entity compound, in the game's order.
const ENTITY_SLOTS: [&str; 8] = ["mainhand", "offhand", "feet", "legs", "chest", "head", "body", "saddle"];

/// Clamps an attribute (`NaN`: minimum), as the game does on every value computation.
pub(crate) fn sanitize(name: &str, v: f64) -> f64 {
    match def(name) {
        Some(d) if v.is_nan() => d.min,
        Some(d) => v.clamp(d.min, d.max),
        None => v,
    }
}

/// Player equipment slots in the game's order and their group name.
pub(crate) const SLOTS: [&str; 8] = ENTITY_SLOTS;

/// Does the slot group `group` (the `slot` field of a modifier, the `slots` of an
/// enchantment) contain the slot `slot`?
pub(crate) fn group_has(group: &str, slot: &str) -> bool {
    match group {
        "any" => true,
        "hand" => matches!(slot, "mainhand" | "offhand"),
        "armor" => matches!(slot, "feet" | "legs" | "chest" | "head" | "body"),
        g => g == slot,
    }
}

pub(crate) fn op_of(s: Option<&str>) -> i32 {
    match s {
        Some("add_multiplied_base") => 1,
        Some("add_multiplied_total") => 2,
        _ => 0,
    }
}

/// Speed modifiers of a sprint and of the freezing.
const SPRINTING: &str = "minecraft:sprinting";
const FREEZING: &str = "minecraft:powder_snow";

/// Modifier `modifier` the stack `worn` gave attribute `attr` of a living decoration (armor stand,
/// mannequin), taken away by `/attribute`.
#[derive(Debug, Clone)]
pub(crate) struct TakenMod {
    id: i32,
    uuid: u128,
    slot: &'static str,
    worn: Stack,
    attr: String,
    modifier: String,
}

impl TakenMod {
    fn is(&self, attr: &str, modifier: &str) -> bool {
        self.attr == attr && self.modifier == modifier
    }
}

/// Stack worn in slot `slot` of entity compound `e`.
fn worn_stack(e: &Nbt, slot: &str) -> Option<Stack> {
    e.get("equipment")?.get(slot).and_then(Stack::from_nbt)
}

/// Applied equipment modifier: attribute, identifier, value, operation.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct EquipMod {
    pub attr: String,
    pub id: String,
    pub amount: f64,
    pub op: i32,
}

/// Sent attribute: base and modifiers (identifier, value, operation).
type Sent = (f64, Vec<(String, f64, i32)>);

/// Tracked equipment state and the attributes already sent.
#[derive(Default)]
pub struct EquipAttrs {
    /// Stack seen on the previous tick, per slot (`SLOTS`).
    last: [Option<Stack>; 8],
    /// Modifiers applied by the equipment (one per attribute/identifier pair).
    pub(crate) mods: Vec<EquipMod>,
    /// Attributes sent to the client: base and modifiers.
    sent: HashMap<i32, Sent>,
    /// Modifiers of the player's mode or pose `/attribute` removed (their attributes): back at the
    /// next player tick, which puts them on again.
    mode_removed: Vec<String>,
    /// `/attribute` took the speed modifier of the sprint away: back with the next sprint.
    sprint_removed: bool,
    /// Speed the freezing takes from the player (0: none), worked out at every player tick.
    frost: f64,
    /// The longer reaches of the creative mode count, as the last player tick found the mode.
    creative_ranges: bool,
    /// The player's scale attribute: `None` until the first attribute pass, then the clamped
    /// scale that pass computed, the default 1 included. The boxes of its poses are scaled by it.
    scale: Option<f32>,
    /// The body whose velocity the server simulates: it takes the attributes as they are sent.
    pub(crate) motion: crate::mobs::player_velocity::PlayerMotion,
    /// Enchantments of the worn items tied to where the player stands (Soul Speed, Frost Walker).
    pub(crate) worn: crate::ench_fx::WornEffects,
}

impl EquipAttrs {
    /// Has the next world part of a player in creative mode or not something to tell of its reaches,
    /// the first being attribute `reach`?
    pub(crate) fn reaches_wait(&self, creative: bool, reach: i32) -> bool {
        self.creative_ranges != creative || !self.sent.contains_key(&reach)
    }

    /// The client recreated its player (respawn): everything must be sent again.
    pub fn forget_sent(&mut self) {
        self.sent.clear();
        self.motion = Default::default();
    }

    /// A new player entity (after the end credits) spots its worn equipment afresh at its first
    /// tick: until then none of the equipment's modifiers count. What the client was told stays.
    pub(crate) fn forget_worn_equipment(&mut self) {
        self.last = Default::default();
        self.mods.clear();
        self.frost = 0.0;
        self.creative_ranges = false;
        self.worn = Default::default();
    }

    /// The client starts a sprint: its speed modifier is put on again.
    pub(crate) fn sprint_started(&mut self) {
        self.sprint_removed = false;
    }

    /// Speed the freezing takes from the player from this tick on (0: none).
    pub(crate) fn set_frost(&mut self, amount: f64) {
        self.frost = amount;
    }

    /// The player's scale (1 by default).
    pub(crate) fn scale(&self) -> f32 {
        self.scale.unwrap_or(1.0)
    }

    fn remove(&mut self, attr: &str, id: &str) {
        self.mods.retain(|m| !(m.attr == attr && m.id == id));
    }
}

impl Server {
    /// Stack worn in an equipment slot (`SLOTS`).
    pub(crate) fn equip_stack(&self, k: usize) -> Option<&Stack> {
        self.slots.get(crate::player::equipment_slot(self.held, k)).and_then(Option::as_ref)
    }

    /// Modifiers of a stack for a slot: the `attribute_modifiers` component (the stack's or the
    /// item's default), then the attribute effects of enchantments whose slots
    /// cover this one (identifier suffixed with the slot name).
    pub(crate) fn stack_mods(&self, s: &Stack, slot: &str) -> Vec<EquipMod> {
        let mut out = Vec::new();
        self.for_each_item_modifier(s, slot, |attr, id, amount, op| {
            out.push(EquipMod { attr: attr.to_owned(), id: id.to_owned(), amount, op });
        });
        for (ench, lvl) in crate::enchanting::read_comp(&self.life.items, s, "minecraft:enchantments") {
            let Some(d) = self.life.pack.get("enchantment", &ench) else { continue };
            let slots = d["slots"].as_array().map(Vec::as_slice).unwrap_or(&[]);
            if !slots.iter().any(|g| g.as_str().is_some_and(|g| group_has(g, slot))) {
                continue;
            }
            let effects = d["effects"]["minecraft:attributes"].as_array().map(Vec::as_slice).unwrap_or(&[]);
            for e in effects {
                let (Some(attr), Some(id)) = (e["attribute"].as_str(), e["id"].as_str()) else { continue };
                let amount = crate::projectiles::ench::level_value(&e["amount"], lvl);
                out.push(EquipMod {
                    attr: attr.to_owned(),
                    id: format!("{}/{slot}", full_id(id)),
                    amount: f64::from(amount),
                    op: op_of(e["operation"].as_str()),
                });
            }
        }
        out
    }

    /// Each modifier of the stack's `attribute_modifiers` component (the stack's own, otherwise
    /// the item's default) that applies to `slot`, in its order: attribute, identifier, amount,
    /// operation (0 add, 1 multiply the base, 2 multiply the total). Nothing is allocated: the
    /// pickup comparisons read it for every candidate item.
    pub(crate) fn for_each_item_modifier(&self, s: &Stack, slot: &str, mut visit: impl FnMut(&str, &str, f64, i32)) {
        if let Some(n) = crate::items::component(s, "minecraft:attribute_modifiers") {
            let list = match n {
                Nbt::List(l) => l.as_slice(),
                o => o
                    .get("modifiers")
                    .and_then(|m| if let Nbt::List(l) = m { Some(l.as_slice()) } else { None })
                    .unwrap_or(&[]),
            };
            for m in list {
                let group = m.get("slot").and_then(Nbt::as_str).unwrap_or("any");
                if !group_has(group, slot) {
                    continue;
                }
                let (Some(attr), Some(id)) = (m.get("type").and_then(Nbt::as_str), m.get("id").and_then(Nbt::as_str))
                else {
                    continue;
                };
                let amount = m.get("amount").and_then(crate::mobs::mob::f64_of).unwrap_or(0.0);
                visit(attr, id, amount, op_of(m.get("operation").and_then(Nbt::as_str)));
            }
        } else if crate::items::component(s, "!minecraft:attribute_modifiers").is_none() {
            // Read in place in the shared table of default components (no copy of the value).
            let defaults = self.life.items.defaults(&s.id);
            let v = &defaults["minecraft:attribute_modifiers"];
            let list = v.as_array().or_else(|| v["modifiers"].as_array()).map(Vec::as_slice).unwrap_or(&[]);
            for m in list {
                if !group_has(m["slot"].as_str().unwrap_or("any"), slot) {
                    continue;
                }
                let (Some(attr), Some(id)) = (m["type"].as_str(), m["id"].as_str()) else { continue };
                visit(attr, id, m["amount"].as_f64().unwrap_or(0.0), op_of(m["operation"].as_str()));
            }
        }
    }

    /// Broken stack: usable and worn down to the end (its modifiers do not apply).
    pub(crate) fn stack_broken(&self, s: &Stack) -> bool {
        let items = &self.life.items;
        items.damageable(s) && items.damage(s) >= items.max_damage(s)
    }

    /// Removes from player attribute `attr` the modifier `id` its equipment, an effect, its sprint
    /// or its mode gives it (`/attribute … modifier remove`). The equipment's comes back when the
    /// slot changes, the effect's when the effect does, the sprint's with the next sprint, the
    /// mode's (creative ranges, crouching) and the freezing's at the next tick: its clients, told
    /// once a tick, see nothing of these.
    pub(crate) fn remove_unsaved_modifier(&mut self, attr: &str, id: &str) {
        match self.mode_modifiers(attr).into_iter().flatten().find(|m| m.0 == id).map(|m| m.0) {
            Some(SPRINTING) => self.life.attrs.sprint_removed = true,
            Some(FREEZING) => return self.life.attrs.frost = 0.0,
            Some(_) => return self.life.attrs.mode_removed.push(attr.to_owned()),
            None => {
                self.life.attrs.remove(attr, id);
                self.life.fx.remove_modifier(attr, id);
            }
        }
        self.sync_attributes();
    }

    /// A player back from death keeps the base of its attributes, not the modifiers saved with
    /// them (`/attribute`).
    pub(crate) fn drop_saved_modifiers(&mut self) {
        if let Some(Nbt::List(list)) = crate::nbtio::get_mut(&mut self.pdata.root, "attributes") {
            for a in list {
                crate::nbtio::remove(a, "modifiers");
            }
        }
    }

    /// Modifiers the player's sprint, freezing, mode or pose gives attribute `name`: identifier,
    /// amount, operation.
    fn mode_modifiers(&self, name: &str) -> [Option<(&'static str, f64, i32)>; 2] {
        if name == "minecraft:movement_speed" {
            let state = &self.life.attrs;
            let sprint = self.life.vit.sprinting && !state.sprint_removed;
            return [
                sprint.then_some((SPRINTING, f64::from(0.3f32), 2)),
                (state.frost != 0.0).then_some((FREEZING, state.frost, 0)),
            ];
        }
        let of_mode = match name {
            "minecraft:block_interaction_range" if self.life.attrs.creative_ranges => {
                Some(("minecraft:creative_mode_block_range", 0.5, 0))
            }
            "minecraft:entity_interaction_range" if self.life.attrs.creative_ranges => {
                Some(("minecraft:creative_mode_entity_range", 2.0, 0))
            }
            // Crouching hides the player from the other players' locator bar: the game's transient
            // modifier (total × 0), kept up to date on every player tick, read from the pose the
            // tick found: the one it ends with counts at the next.
            "minecraft:waypoint_transmit_range"
                if self.life.vit.pose_room.before == crate::mobs::PlayerPose::Crouching =>
            {
                Some(("minecraft:waypoint_transmit_range_crouch", -1.0, 2))
            }
            _ => None,
        };
        [of_mode.filter(|_| !self.life.attrs.mode_removed.iter().any(|a| a == name)), None]
    }

    /// The modifiers of `s`, no longer worn in `slot` or just broken there, stop counting.
    pub(crate) fn drop_stack_mods(&mut self, s: &Stack, slot: &str) {
        for m in self.stack_mods(s, slot) {
            self.life.attrs.remove(&m.attr, &m.id);
        }
    }

    /// Player tick: equipment changes spotted, modifiers updated.
    pub(crate) fn equipment_tick(&mut self) {
        self.life.attrs.mode_removed.clear();
        let mut changed: Vec<usize> = Vec::new();
        for (k, slot) in SLOTS.iter().enumerate() {
            let cur = self.equip_stack(k);
            if crate::items::matches(self.life.attrs.last[k].as_ref(), cur) {
                continue;
            }
            let cur = cur.cloned();
            changed.push(k);
            if let Some(p) = std::mem::replace(&mut self.life.attrs.last[k], cur) {
                self.drop_stack_mods(&p, slot);
            }
        }
        for k in changed {
            let Some(cur) = self.life.attrs.last[k].clone() else { continue };
            if self.stack_broken(&cur) {
                continue;
            }
            for m in self.stack_mods(&cur, SLOTS[k]) {
                self.life.attrs.remove(&m.attr, &m.id);
                self.life.attrs.mods.push(m);
            }
        }
        // A maximum absorption lowered since the last tick, by the equipment or by `/attribute`,
        // caps the reserve now, like the game's attribute update of the player's tick: a command
        // that lowers it and one that raises it again in the same tick cost nothing (the health
        // is capped by the vitals' own tick).
        self.cap_absorption_to_maximum();
    }

    /// Each modifier of player attribute `name`: registered (`/attribute`), creative mode (ranges),
    /// crouching, sprint, freezing, worn equipment, then effects. Identifier, amount, operation,
    /// read in place: the attribute pass of every player tick compares them with what the client
    /// was told.
    pub(crate) fn for_each_player_mod(&self, name: &str, mut visit: impl FnMut(&str, f64, i32)) {
        self.for_each_stored_mod(name, &mut visit);
        for (id, amount, op) in self.mode_modifiers(name).into_iter().flatten() {
            visit(id, amount, op);
        }
        for m in self.life.attrs.mods.iter().filter(|m| m.attr == name) {
            visit(&m.id, m.amount, m.op);
        }
        self.life.fx.visit_bonuses(name, visit);
    }

    /// Whether the modifiers of player attribute `name` are exactly `mods`, in order.
    fn player_mods_are(&self, name: &str, mods: &[(String, f64, i32)]) -> bool {
        let mut expected = mods.iter();
        let mut same = true;
        self.for_each_player_mod(name, |id, amount, op| {
            same = same && expected.next().is_some_and(|m| m.0 == id && m.1 == amount && m.2 == op);
        });
        same && expected.next().is_none()
    }

    /// Modifiers that the worn equipment of entity compound `e` applies (broken pieces left out,
    /// those `/attribute` took away too; a later slot replaces an attribute's identifier, like the
    /// game).
    pub(crate) fn nbt_equipment_mods(&self, e: &Nbt) -> Vec<EquipMod> {
        let mut out: Vec<EquipMod> = Vec::new();
        let Some(eq) = e.get("equipment") else { return out };
        let taken = &self.deco.taken_mods;
        let uuid = if taken.is_empty() { None } else { crate::nbtio::uuid(e.get("UUID")) };
        for slot in ENTITY_SLOTS {
            let Some(s) = eq.get(slot).and_then(Stack::from_nbt) else { continue };
            if self.stack_broken(&s) {
                continue;
            }
            for m in self.stack_mods(&s, slot) {
                if uuid.is_some_and(|u| taken.iter().any(|t| t.uuid == u && t.slot == slot && t.is(&m.attr, &m.id))) {
                    continue;
                }
                out.retain(|o| !(o.attr == m.attr && o.id == m.id));
                out.push(m);
            }
        }
        out
    }

    /// Takes from living decoration `id` the modifier `modifier` its equipment gives attribute
    /// `attr` (`/attribute … modifier remove`): it comes back when the stack of that slot changes.
    pub(crate) fn remove_deco_equipment_modifier(&mut self, id: i32, attr: &str, modifier: &str) {
        let Some(e) = self.deco_nbt(id) else { return };
        let Some(uuid) = crate::nbtio::uuid(e.get("UUID")) else { return };
        let worn = ENTITY_SLOTS.into_iter().filter_map(|slot| Some((slot, worn_stack(e, slot)?)));
        let taken: Vec<TakenMod> = worn
            .filter(|(slot, s)| self.stack_mods(s, slot).iter().any(|m| m.attr == attr && m.id == modifier))
            .map(|(slot, worn)| TakenMod { id, uuid, slot, worn, attr: attr.to_owned(), modifier: modifier.to_owned() })
            .collect();
        if !taken.is_empty() {
            self.deco.taken_mods.extend(taken);
            self.tell_deco_attribute(id, attr);
        }
    }

    /// Once a tick: the modifiers taken from the living decorations whose stack changed since, or
    /// which left the world, are forgotten; the clients are told those the new stack gives back.
    pub(crate) fn forget_taken_modifiers(&mut self) {
        if self.deco.taken_mods.is_empty() {
            return;
        }
        let taken = std::mem::take(&mut self.deco.taken_mods);
        let (kept, forgotten): (Vec<_>, Vec<_>) = taken.into_iter().partition(|t| {
            let now = self.deco_nbt(t.id).and_then(|e| worn_stack(e, t.slot));
            crate::items::matches(now.as_ref(), Some(&t.worn))
        });
        self.deco.taken_mods = kept;
        for t in &forgotten {
            self.tell_deco_attribute(t.id, &t.attr);
        }
    }

    /// Tells the clients the attributes the change of slot `slot` of living decoration `id`
    /// touches.
    pub(crate) fn tell_deco_equipment_attributes(&self, id: i32, slot: &str, old: Option<&Stack>, new: Option<&Stack>) {
        let mods = [old, new].into_iter().flatten().flat_map(|s| self.stack_mods(s, slot));
        let mut names: Vec<String> = mods.map(|m| m.attr).collect();
        names.sort_unstable();
        names.dedup();
        for name in &names {
            self.tell_deco_attribute(id, name);
        }
    }

    /// Base and modifiers (saved ones, then those of the worn equipment `eq`) of attribute `name`
    /// of a living entity kept as compound `e` of type `ty`; `None` if the type does not have it.
    fn nbt_attribute_parts(&self, e: &Nbt, ty: &str, name: &str, eq: &[EquipMod]) -> Option<Sent> {
        let default = type_default(ty, name)?;
        let (base, mut mods) = saved_entry(crate::nbtio::list(e.get("attributes")), name).unwrap_or((None, Vec::new()));
        for m in eq.iter().filter(|m| m.attr == name) {
            mods.retain(|o| o.0 != m.id);
            mods.push((m.id.clone(), m.amount, m.op));
        }
        Some((base.unwrap_or(default), mods))
    }

    /// Value of attribute `name` of a living entity kept as compound `e` of type `ty` (armor
    /// stand, mannequin): its saved base (its type's otherwise), saved modifiers and those of its
    /// worn equipment, clamped; `None` if the type does not have the attribute.
    pub(crate) fn nbt_attribute(&self, e: &Nbt, ty: &str, name: &str) -> Option<f64> {
        let (base, mods) = self.nbt_attribute_parts(e, ty, name, &self.nbt_equipment_mods(e))?;
        Some(sanitize(name, crate::effects::attribute_value(base, &mods)))
    }

    /// Synchronised attributes of a living entity kept as compound `e` of type `ty` for which
    /// the game holds an instance (a saved entry, or a modifier of its equipment): base and every
    /// modifier, as the spawn of the entity or a change sends them (`only`: that attribute alone,
    /// whatever it holds).
    pub(crate) fn nbt_synced_attributes(&self, e: &Nbt, ty: &str, only: Option<&str>) -> Vec<rc_packets::play::Attribute> {
        use rc_packets::play::{Attribute, Modifier};
        let Some(reg) = self.data.registry("minecraft:attribute") else { return Vec::new() };
        let eq = self.nbt_equipment_mods(e);
        let saved = crate::nbtio::list(e.get("attributes"));
        let mut out = Vec::new();
        for d in ATTRS.iter().filter(|d| d.synced && only.is_none_or(|o| o == d.name)) {
            if only.is_none() && saved_entry(saved, d.name).is_none() && !eq.iter().any(|m| m.attr == d.name) {
                continue;
            }
            let (Some((base, mods)), Some(id)) =
                (self.nbt_attribute_parts(e, ty, d.name, &eq), reg.entries.iter().position(|n| n == d.name))
            else {
                continue;
            };
            let modifiers = mods.into_iter().map(|(id, amount, operation)| Modifier { id, amount, operation }).collect();
            out.push(Attribute { id: id as i32, base, modifiers });
        }
        out
    }

    /// Full value of a player attribute (base, `/attribute`, effects, mode, equipment),
    /// clamped as the game does.
    pub(crate) fn player_attribute(&self, name: &str) -> f64 {
        let v = crate::effects::attribute_value(self.base_attr(name), &self.player_mods(name));
        sanitize(name, v)
    }

    /// The player's own tick: the reaches of its mode, then what changed ([`Server::send_attributes`]),
    /// the attributes a first tick looks at told once, whatever their value.
    pub(crate) fn sync_attributes(&mut self) {
        self.life.attrs.creative_ranges = self.game_mode == 1;
        self.tell_changed_attributes(&FIRST_TOLD);
    }

    /// The reaches of a guest's mode alone, at the end of the tick of its world: the changes of the
    /// tick are told then, before its own tick.
    pub(crate) fn sync_reaches(&mut self) {
        self.life.attrs.creative_ranges = self.game_mode == 1;
        self.tell_changed_attributes(&FIRST_TOLD[..2]);
    }

    /// Player attributes changed since the last send, told as soon as a packet, a command or an
    /// effect changes them: `/attribute`, sprint, effects. The reaches of a new mode and the
    /// equipment wait for the player's tick, like the game's.
    pub(crate) fn send_attributes(&mut self) {
        self.tell_changed_attributes(&[]);
    }

    /// Sends the transmissible attributes that changed since the last send (base or
    /// modifiers); an attribute that went back to its default state is sent without modifiers.
    /// Compared in place: a tick without a change allocates nothing.
    fn tell_changed_attributes(&mut self, looked_at: &[&str]) {
        use rc_packets::play::{Attribute, Modifier};
        let Some(reg) = self.data.registry("minecraft:attribute") else { return };
        let mut out: Vec<Attribute> = Vec::new();
        for d in ATTRS.iter().filter(|d| d.synced) {
            let Some(id) = reg.entries.iter().position(|e| e == d.name).map(|i| i as i32) else { continue };
            let base = self.base_attr(d.name);
            // What the client holds: the last send, the player's default without modifiers before it.
            let (told_base, told_mods) = match self.life.attrs.sent.get(&id) {
                Some((base, mods)) => (*base, mods.as_slice()),
                None => (crate::effects::player_base_or(d.name, d.default), Default::default()),
            };
            // Those the first tick of a player looks at are told once, whatever their value.
            let first = looked_at.contains(&d.name) && !self.life.attrs.sent.contains_key(&id);
            let changed = if !first && base == told_base && self.player_mods_are(d.name, told_mods) {
                None
            } else {
                Some(self.player_mods(d.name))
            };
            // Kept for the pose boxes, read many times a tick: computed here once, where its parts
            // already are, on every pass, the unchanged ones included.
            if d.name == "minecraft:scale" {
                let mods = changed.as_deref().unwrap_or(told_mods);
                self.life.attrs.scale = Some(sanitize(d.name, crate::effects::attribute_value(base, mods)) as f32);
            }
            let Some(mods) = changed else { continue };
            let modifiers = mods
                .iter()
                .map(|(mid, amount, op)| Modifier { id: mid.clone(), amount: *amount, operation: *op })
                .collect();
            out.push(Attribute { id, base, modifiers });
            self.life.attrs.motion.attribute(d.name, base, &mods);
            self.life.attrs.sent.insert(id, (base, mods));
        }
        if !out.is_empty() {
            out.sort_unstable_by_key(|a| a.id);
            self.note_own_attributes(&out);
            // A guest is told at the tracking pass too, like the game's players.
            if self.installed_seat().is_none() {
                let _ = self.send(rc_client::Event::Attributes { entity: self.player_id, attributes: out });
            }
        }
    }
}

impl EquipAttrs {
    /// Every synced attribute the player's own client holds (base and modifiers), in id order:
    /// what another player is told when it starts tracking this player.
    pub(crate) fn synced_attributes(&self) -> Vec<rc_packets::play::Attribute> {
        use rc_packets::play::{Attribute, Modifier};
        let mut out: Vec<Attribute> = self
            .sent
            .iter()
            .map(|(&id, (base, mods))| Attribute {
                id,
                base: *base,
                modifiers: mods
                    .iter()
                    .map(|(mid, amount, op)| Modifier { id: mid.clone(), amount: *amount, operation: *op })
                    .collect(),
            })
            .collect();
        out.sort_unstable_by_key(|a| a.id);
        out
    }
}

/// Full identifier (`minecraft:` implicit).
fn full_id(id: &str) -> String {
    if id.contains(':') { id.to_owned() } else { format!("minecraft:{id}") }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::other_dimension_send_tests::new_world;
    use rc_client::Event;

    /// Attributes told to the client since the last call: name, base, modifier identifiers.
    fn told(p: &mut crate::blocks::probe::Probe) -> Vec<(String, f64, Vec<String>)> {
        let names = p.s.data.registry("minecraft:attribute").expect("attributes").entries.clone();
        let sent = p.take_events().into_iter().filter_map(|e| match e {
            Event::Attributes { attributes, .. } => Some(attributes),
            _ => None,
        });
        sent.flatten()
            .map(|a| (names[a.id as usize].clone(), a.base, a.modifiers.into_iter().map(|m| m.id).collect()))
            .collect()
    }

    /// A player whose equipment, mode, effects and `/attribute` modifiers do not change costs its
    /// attribute ticks no allocation and no packet, whatever it holds; what changes is still told,
    /// in the registry's order, and an attribute back at its default is told without modifiers.
    /// Before: both compared stacks were copied, and every modifier list rebuilt, at each tick.
    #[test]
    fn unchanged_attributes_cost_no_allocation() {
        let (mut p, _dir) = new_world("attrs-steady");
        let named = |id: &str| Stack {
            id: id.to_owned(),
            count: 1,
            components: Some(Nbt::Compound(vec![("minecraft:custom_name".into(), Nbt::String("Épée".into()))])),
        };
        let hand = 36 + p.s.held as usize;
        p.s.slots[hand] = Some(named("minecraft:diamond_sword"));
        p.s.slots[6] = Some(named("minecraft:diamond_chestplate"));
        p.s.game_mode = 1;
        p.s.add_effect(crate::effects::Inst::new("minecraft:speed", 600, 1));
        let _ = crate::other_dimension_send_tests::run(
            &mut p,
            "attribute @a[limit=1] minecraft:scale modifier add rc:wide 0.5 add_value",
        );
        let attribute_ticks = |p: &mut crate::blocks::probe::Probe| {
            p.s.equipment_tick();
            p.s.sync_attributes();
        };
        // The world opened in creative mode: its ranges are told already.
        p.s.life.attrs.forget_sent();
        attribute_ticks(&mut p);
        let first = told(&mut p);
        let modifiers_of = |told: &[(String, f64, Vec<String>)], name: &str| {
            told.iter().find(|a| a.0 == name).map(|a| a.2.clone())
        };
        for (name, id) in [
            ("minecraft:attack_speed", "minecraft:base_attack_speed"),
            ("minecraft:armor", "minecraft:armor.chestplate"),
            ("minecraft:block_interaction_range", "minecraft:creative_mode_block_range"),
            ("minecraft:movement_speed", "minecraft:effect.speed"),
            ("minecraft:scale", "rc:wide"),
        ] {
            assert_eq!(modifiers_of(&first, name), Some(vec![id.to_owned()]), "{name}");
        }
        assert_eq!(p.s.life.attrs.scale(), 1.5);

        let counter_check = crate::test_alloc::allocations();
        drop(std::hint::black_box(Box::new(0u64)));
        assert!(crate::test_alloc::allocations() > counter_check, "the test allocator does not count (memstats feature?)");
        let before = crate::test_alloc::allocations();
        for _ in 0..10 {
            attribute_ticks(&mut p);
        }
        let allocations = crate::test_alloc::allocations() - before;
        assert_eq!(allocations, 0, "allocations of 10 ticks without a change");
        assert!(told(&mut p).is_empty(), "nothing changed: nothing told");
        assert_eq!(p.s.life.attrs.scale(), 1.5);

        // Empty hand, survival: each attribute back at its default told once, without modifiers.
        p.s.slots[hand] = None;
        p.s.game_mode = 0;
        attribute_ticks(&mut p);
        let reset = told(&mut p);
        for name in ["minecraft:attack_speed", "minecraft:block_interaction_range", "minecraft:entity_interaction_range"] {
            assert_eq!(modifiers_of(&reset, name), Some(Vec::new()), "{name}");
        }
        assert_eq!(modifiers_of(&reset, "minecraft:armor"), None, "still worn: not told again");
        let entries = &p.s.data.registry("minecraft:attribute").expect("attributes").entries;
        let ranks: Vec<_> = reset.iter().map(|a| entries.iter().position(|e| *e == a.0)).collect();
        assert!(ranks.is_sorted(), "{ranks:?}");
        attribute_ticks(&mut p);
        assert!(told(&mut p).is_empty(), "told once");
    }
}
