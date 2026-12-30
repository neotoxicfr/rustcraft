//! Status effects of the player (S7, `mechanics-s7.md` § 1): instances (duration, amplifier,
//! hidden longer-duration effect), adding and merging, tick (regeneration, poison, wither, hunger,
//! absorption, instant), attribute modifiers, `update_mob_effect` /
//! `remove_mob_effect` packets, particles and entity flags, `active_effects` save.

use rc_client::{EntityEvent, Event};
use rc_proto::nbt::Nbt;
use rc_packets::entity::{Meta, Particle};

use crate::nbtio::{int, list};
use crate::resource_id::id_eq;
use crate::server::Server;

/// Category: beneficial, neutral, harmful.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cat {
    Good,
    Neutral,
    Bad,
}

/// Attribute modifier of an effect: attribute, identifier, amount per level, operation
/// (0 add, 1 multiplied base, 2 multiplied total).
pub type Attr = (&'static str, &'static str, f64, i32);

pub struct Def {
    pub id: &'static str,
    pub cat: Cat,
    pub color: u32,
    pub attrs: &'static [Attr],
    pub instant: bool,
    /// Sound played on addition.
    pub sound: Option<&'static str>,
    /// Own particle (otherwise tinted `entity_effect`).
    pub particle: Option<&'static str>,
}

const fn d(id: &'static str, cat: Cat, color: u32) -> Def {
    Def { id, cat, color, attrs: &[], instant: false, sound: None, particle: None }
}

use Cat::{Bad, Good, Neutral};

pub static DEFS: &[Def] = &[
    Def {
        attrs: &[("minecraft:movement_speed", "minecraft:effect.speed", 0.2f32 as f64, 2)],
        ..d("minecraft:speed", Good, 3402751)
    },
    Def {
        attrs: &[("minecraft:movement_speed", "minecraft:effect.slowness", -0.15f32 as f64, 2)],
        ..d("minecraft:slowness", Bad, 9154528)
    },
    Def {
        attrs: &[("minecraft:attack_speed", "minecraft:effect.haste", 0.1f32 as f64, 2)],
        ..d("minecraft:haste", Good, 14270531)
    },
    Def {
        attrs: &[("minecraft:attack_speed", "minecraft:effect.mining_fatigue", -0.1f32 as f64, 2)],
        ..d("minecraft:mining_fatigue", Bad, 4866583)
    },
    Def {
        attrs: &[("minecraft:attack_damage", "minecraft:effect.strength", 3.0, 0)],
        ..d("minecraft:strength", Good, 16762624)
    },
    Def { instant: true, ..d("minecraft:instant_health", Good, 16262179) },
    Def { instant: true, ..d("minecraft:instant_damage", Bad, 11101546) },
    Def {
        attrs: &[("minecraft:safe_fall_distance", "minecraft:effect.jump_boost", 1.0, 0)],
        ..d("minecraft:jump_boost", Good, 16646020)
    },
    d("minecraft:nausea", Bad, 5578058),
    d("minecraft:regeneration", Good, 13458603),
    d("minecraft:resistance", Good, 9520880),
    d("minecraft:fire_resistance", Good, 16750848),
    d("minecraft:water_breathing", Good, 10017472),
    Def {
        attrs: &[("minecraft:waypoint_transmit_range", "minecraft:effect.waypoint_transmit_range_hide", -1.0, 2)],
        ..d("minecraft:invisibility", Good, 16185078)
    },
    d("minecraft:blindness", Bad, 2039587),
    d("minecraft:night_vision", Good, 12779366),
    d("minecraft:hunger", Bad, 5797459),
    Def {
        attrs: &[("minecraft:attack_damage", "minecraft:effect.weakness", -4.0, 0)],
        ..d("minecraft:weakness", Bad, 4738376)
    },
    d("minecraft:poison", Bad, 8889187),
    d("minecraft:wither", Bad, 7561558),
    Def {
        attrs: &[("minecraft:max_health", "minecraft:effect.health_boost", 4.0, 0)],
        ..d("minecraft:health_boost", Good, 16284963)
    },
    Def {
        attrs: &[("minecraft:max_absorption", "minecraft:effect.absorption", 4.0, 0)],
        ..d("minecraft:absorption", Good, 2445989)
    },
    Def { instant: true, ..d("minecraft:saturation", Good, 16262179) },
    d("minecraft:glowing", Neutral, 9740385),
    d("minecraft:levitation", Bad, 13565951),
    Def { attrs: &[("minecraft:luck", "minecraft:effect.luck", 1.0, 0)], ..d("minecraft:luck", Good, 5882118) },
    Def { attrs: &[("minecraft:luck", "minecraft:effect.unluck", -1.0, 0)], ..d("minecraft:unluck", Bad, 12624973) },
    d("minecraft:slow_falling", Good, 15978425),
    d("minecraft:conduit_power", Good, 1950417),
    d("minecraft:dolphins_grace", Good, 8954814),
    Def { sound: Some("minecraft:event.mob_effect.bad_omen"), ..d("minecraft:bad_omen", Neutral, 745784) },
    d("minecraft:hero_of_the_village", Good, 4521796),
    d("minecraft:darkness", Bad, 2696993),
    Def {
        sound: Some("minecraft:event.mob_effect.trial_omen"),
        particle: Some("minecraft:trial_omen"),
        ..d("minecraft:trial_omen", Neutral, 1484454)
    },
    Def {
        sound: Some("minecraft:event.mob_effect.raid_omen"),
        particle: Some("minecraft:raid_omen"),
        ..d("minecraft:raid_omen", Neutral, 14565464)
    },
    // 1.21 effects: own particle (no tint), hooks in `mobs/effects.rs`.
    Def { particle: Some("minecraft:small_gust"), ..d("minecraft:wind_charged", Bad, 12438015) },
    Def { particle: Some("minecraft:item_cobweb"), ..d("minecraft:weaving", Bad, 7891290) },
    Def { particle: Some("minecraft:item_slime"), ..d("minecraft:oozing", Bad, 10092451) },
    Def { particle: Some("minecraft:infested"), ..d("minecraft:infested", Bad, 9214860) },
    d("minecraft:breath_of_the_nautilus", Good, 65518),
    Def {
        sound: Some("minecraft:event.mob_effect.freezing"),
        particle: Some("minecraft:freezing"),
        ..d("minecraft:freezing", Bad, 10415854)
    },
];

pub fn def(id: &str) -> Option<&'static Def> {
    DEFS.iter().find(|d| d.id == id)
}

/// Base values of the player's attributes: those specific to the player, otherwise the default of
/// the attribute (`attrs::ATTRS`).
pub fn player_base(attr: &str) -> f64 {
    player_base_or(attr, crate::attrs::def(attr).map_or(0.0, |d| d.default))
}

/// Player-specific base, otherwise `default`.
pub fn player_base_or(attr: &str, default: f64) -> f64 {
    match attr {
        "minecraft:movement_speed" => f64::from(0.1f32),
        "minecraft:attack_damage" => 1.0,
        "minecraft:waypoint_transmit_range" | "minecraft:waypoint_receive_range" => 6.0e7,
        _ => default,
    }
}

/// Effect instance.
#[derive(Debug, Clone, PartialEq)]
pub struct Inst {
    pub id: String,
    pub amp: i32,
    /// Remaining ticks, −1 infinite.
    pub dur: i32,
    pub ambient: bool,
    pub visible: bool,
    pub icon: bool,
    pub hidden: Option<Box<Inst>>,
}

impl Inst {
    pub fn new(id: &str, dur: i32, amp: i32) -> Inst {
        Inst { id: id.to_owned(), amp: amp.clamp(0, 255), dur, ambient: false, visible: true, icon: true, hidden: None }
    }

    pub fn infinite(&self) -> bool {
        self.dur == -1
    }

    fn shorter_than(&self, o: &Inst) -> bool {
        !self.infinite() && (self.dur < o.dur || o.infinite())
    }

    fn set_details(&mut self, o: &Inst) {
        self.dur = o.dur;
        self.amp = o.amp;
        self.ambient = o.ambient;
        self.visible = o.visible;
        self.icon = o.icon;
    }

    /// Merge of a new instance of the same effect (`update`); true if changed.
    pub fn update(&mut self, o: &Inst) -> bool {
        let mut changed = false;
        if o.amp > self.amp {
            if o.shorter_than(self) {
                let prev = self.hidden.take();
                let mut h = self.clone();
                h.hidden = prev;
                self.hidden = Some(Box::new(h));
            }
            self.amp = o.amp;
            self.dur = o.dur;
            changed = true;
        } else if self.shorter_than(o) {
            if o.amp == self.amp {
                self.dur = o.dur;
                changed = true;
            } else {
                match &mut self.hidden {
                    None => {
                        let mut h = o.clone();
                        h.hidden = None;
                        self.hidden = Some(Box::new(h));
                    }
                    Some(h) => {
                        h.update(o);
                    }
                }
            }
        }
        if (!o.ambient && self.ambient) || changed {
            self.ambient = o.ambient;
            changed = true;
        }
        if o.visible != self.visible {
            self.visible = o.visible;
            changed = true;
        }
        if o.icon != self.icon {
            self.icon = o.icon;
            changed = true;
        }
        changed
    }

    pub(crate) fn remaining(&self) -> bool {
        self.infinite() || self.dur > 0
    }

    pub(crate) fn tick_down(&mut self) {
        if let Some(h) = &mut self.hidden {
            h.tick_down();
        }
        if !self.infinite() && self.dur != 0 {
            self.dur -= 1;
        }
    }

    pub(crate) fn downgrade(&mut self) -> bool {
        if self.dur == 0
            && let Some(h) = self.hidden.take()
        {
            self.set_details(&h);
            self.hidden = h.hidden;
            return true;
        }
        false
    }

    /// Scaled duration (lingering potion, arrow): at least 1 tick.
    pub fn scaled(&self, scale: f32) -> Inst {
        let mut c = self.clone();
        if !c.infinite() && c.dur != 0 {
            c.dur = ((c.dur as f32 * scale).floor() as i32).max(1);
        }
        c
    }

    fn details_nbt(&self) -> Vec<(String, Nbt)> {
        let mut f = vec![
            ("amplifier".into(), Nbt::Byte(self.amp as u8 as i8)),
            ("duration".into(), Nbt::Int(self.dur)),
            ("ambient".into(), Nbt::Byte(i8::from(self.ambient))),
            ("show_particles".into(), Nbt::Byte(i8::from(self.visible))),
            ("show_icon".into(), Nbt::Byte(i8::from(self.icon))),
        ];
        if let Some(h) = &self.hidden {
            f.push(("hidden_effect".into(), Nbt::Compound(h.details_nbt())));
        }
        f
    }

    pub fn to_nbt(&self) -> Nbt {
        let mut f = vec![("id".into(), Nbt::String(self.id.clone()))];
        f.extend(self.details_nbt());
        Nbt::Compound(f)
    }

    fn details_from(id: &str, n: &Nbt, depth: u32) -> Inst {
        let flag = |k: &str, d: bool| int(n, k).map_or(d, |v| v != 0);
        let visible = flag("show_particles", true);
        Inst {
            id: id.to_owned(),
            amp: int(n, "amplifier").map_or(0, |v| (v as i32) & 0xFF),
            dur: int(n, "duration").unwrap_or(0) as i32,
            ambient: flag("ambient", false),
            visible,
            icon: flag("show_icon", visible),
            hidden: n
                .get("hidden_effect")
                .filter(|_| depth < 16)
                .map(|h| Box::new(Inst::details_from(id, h, depth + 1))),
        }
    }

    pub fn from_nbt(n: &Nbt) -> Option<Inst> {
        let id = n.get("id")?.as_str()?;
        def(id)?;
        Some(Inst::details_from(id, n, 0))
    }

    /// Instance described in JSON (`consumable`, `potion_contents` components of the reports).
    pub fn from_json(v: &serde_json::Value) -> Option<Inst> {
        let id = v["id"].as_str()?;
        def(id)?;
        let visible = v["show_particles"].as_bool().unwrap_or(true);
        Some(Inst {
            id: id.to_owned(),
            amp: v["amplifier"].as_i64().unwrap_or(0).clamp(0, 255) as i32,
            dur: v["duration"].as_i64().unwrap_or(0) as i32,
            ambient: v["ambient"].as_bool().unwrap_or(false),
            visible,
            icon: v["show_icon"].as_bool().unwrap_or(visible),
            hidden: None,
        })
    }
}

/// Active effects saved in the compound `e` of a living entity.
pub(crate) fn saved(e: &Nbt) -> Vec<Inst> {
    list(e.get("active_effects")).iter().filter_map(Inst::from_nbt).collect()
}

/// Takes out of the attributes of the player file `root` the modifiers its active effects gave:
/// the game saves them with the attributes, here the effects themselves give them.
pub(crate) fn take_saved_modifiers(root: &mut Nbt) {
    let given: Vec<Attr> = saved(root).iter().filter_map(|e| def(&e.id)).flat_map(|d| d.attrs).copied().collect();
    let Some(Nbt::List(attributes)) = crate::nbtio::get_mut(root, "attributes") else { return };
    for a in attributes {
        let Some(name) = a.get("id").and_then(Nbt::as_str).map(str::to_owned) else { continue };
        if let Some(Nbt::List(mods)) = crate::nbtio::get_mut(a, "modifiers") {
            mods.retain(|m| {
                let id = m.get("id").and_then(Nbt::as_str).unwrap_or("");
                !given.iter().any(|g| id_eq(&name, g.0) && id_eq(id, g.1))
            });
        }
    }
}

/// Active effects `effects` saved in the compound `e` of a living entity: no field without any.
pub(crate) fn save(effects: &[Inst], e: &mut Nbt) {
    if effects.is_empty() {
        crate::nbtio::remove(e, "active_effects");
    } else {
        crate::nbtio::set(e, "active_effects", Nbt::List(effects.iter().map(Inst::to_nbt).collect()));
    }
}

/// Effects of the player.
#[derive(Debug, Clone, Default)]
pub struct Effects {
    pub list: Vec<Inst>,
    pub absorption: f32,
    /// Particles and invisibility to send back ("effects modified" indicator).
    pub dirty: bool,
    sent_absorption: f32,
    sent_flags: Option<i8>,
    /// Forced resend of the flags to the host's client at the next tick (even unchanged: gliding
    /// refusal); a guest's gets them from the tracking pass (`PlayerEntityData::tell_flags_again`).
    pub resend_flags: bool,
    /// Effect particle list (data 10) and ambient flag (data 11) as the clients hold them; a new
    /// player entity starts from the game's defaults (no particle, not ambient).
    synced_particles: Vec<Particle>,
    synced_ambient: bool,
    /// Modifiers `/attribute` removed from the effects (attribute, identifier): each one is back
    /// once its effect changes or is given again.
    removed_modifiers: Vec<(String, String)>,
}

impl Effects {
    pub fn read(p: &Nbt) -> Effects {
        let absorption = crate::nbtio::float(p, "AbsorptionAmount").unwrap_or(0.0);
        Effects { list: saved(p), absorption, dirty: true, ..Default::default() }
    }

    pub fn write(&self, root: &mut Nbt) {
        save(&self.list, root);
        crate::nbtio::set(root, "AbsorptionAmount", Nbt::Float(self.absorption));
    }

    pub fn get(&self, id: &str) -> Option<&Inst> {
        self.list.iter().find(|e| e.id == id)
    }

    pub fn has(&self, id: &str) -> bool {
        self.get(id).is_some()
    }

    /// Amplifier of the effect, `None` absent.
    pub fn amp(&self, id: &str) -> Option<i32> {
        self.get(id).map(|e| e.amp)
    }

    /// Each modifier of the effects on an attribute, in their order: identifier, amount, operation.
    pub(crate) fn visit_bonuses(&self, attr: &str, mut visit: impl FnMut(&str, f64, i32)) {
        for e in &self.list {
            let Some(d) = def(&e.id) else { continue };
            for (a, id, amount, op) in d.attrs {
                if *a == attr && !self.removed_modifiers.iter().any(|r| r.0 == attr && r.1 == *id) {
                    visit(id, amount * f64::from(e.amp + 1), *op);
                }
            }
        }
    }

    /// Takes the modifier `id` the effects give attribute `attr` away, their next change apart.
    pub(crate) fn remove_modifier(&mut self, attr: &str, id: &str) {
        let given = |e: &Inst| def(&e.id).is_some_and(|d| d.attrs.iter().any(|m| m.0 == attr && m.1 == id));
        if self.list.iter().any(given) {
            self.removed_modifiers.push((attr.to_owned(), id.to_owned()));
        }
    }

    /// Effect `id` put its modifiers on again, or left with them.
    fn modifiers_renewed(&mut self, id: &str) {
        if let Some(d) = def(id) {
            self.removed_modifiers.retain(|r| !d.attrs.iter().any(|m| m.0 == r.0 && m.1 == r.1));
        }
    }

    /// Absorption and shared flags go out again. Not the particle list nor the ambient flag: a
    /// client keeps its entity data through a dimension change, and a player entered or respawned
    /// starts from fresh `Effects`, at the defaults of its new entity.
    pub fn forget_sent(&mut self) {
        // Nothing to tell again of the zero every client starts from.
        if self.sent_absorption != 0.0 {
            self.sent_absorption = f32::NAN;
        }
        self.sent_flags = None;
        self.dirty = true;
    }
}

/// Shared flags.
const INVISIBLE: i8 = 0x20;
const GLOWING: i8 = 0x40;

/// Absorption reserve the absorption effect of amplifier `amp` fills when it starts: 4 per level.
pub(crate) fn absorption_amount(amp: i32) -> f32 {
    4.0 * (1 + amp) as f32
}

/// Health instant health gives at amplifier `amp`: 4 doubled per level, the shift taken modulo
/// 32 like the game's (an amplifier of 32 heals 4 again; 29 and up overflow).
fn heal_amount(amp: i32) -> i32 {
    4i32.wrapping_shl(amp as u32)
}

/// Damage instant damage deals at amplifier `amp`: 6 doubled per level, shifted like
/// [`heal_amount`] (negative from 29 to 30, 0 at 31, 6 again at 32).
fn harm_amount(amp: i32) -> i32 {
    6i32.wrapping_shl(amp as u32)
}

/// Ambient flag of a living entity (data 11): none of its visible effects is a non-ambient one.
fn all_visible_are_ambient(list: &[Inst]) -> bool {
    list.iter().all(|e| !e.visible || e.ambient)
}

/// Value of an attribute: base, then additions, multiplications of the base, of the total.
pub fn attribute_value(base: f64, mods: &[(String, f64, i32)]) -> f64 {
    let mut b = base;
    for (_, a, op) in mods {
        if *op == 0 {
            b += a;
        }
    }
    let mut v = b;
    for (_, a, op) in mods {
        if *op == 1 {
            v += b * a;
        }
    }
    for (_, a, op) in mods {
        if *op == 2 {
            v *= 1.0 + a;
        }
    }
    v
}

/// Each modifier of a saved attribute (`{id, base, modifiers}`), in their order.
fn visit_saved_modifiers(attribute: &Nbt, visit: &mut dyn FnMut(&str, f64, i32)) {
    for m in list(attribute.get("modifiers")) {
        let Some(id) = m.get("id").and_then(Nbt::as_str) else { continue };
        let amount = m.get("amount").and_then(crate::mobs::mob::f64_of).unwrap_or(0.0);
        let op = match m.get("operation").and_then(Nbt::as_str) {
            Some("add_multiplied_base") => 1,
            Some("add_multiplied_total") => 2,
            _ => 0,
        };
        visit(id, amount, op);
    }
}

/// The modifiers of a saved attribute: identifier, amount, operation.
pub(crate) fn saved_modifiers(attribute: &Nbt) -> Vec<(String, f64, i32)> {
    let mut out = Vec::new();
    visit_saved_modifiers(attribute, &mut |id, amount, op| out.push((id.to_owned(), amount, op)));
    out
}

impl Server {
    pub(crate) fn fx(&self) -> &Effects {
        &self.life.fx
    }

    /// Maximum health (`max_health` attribute: base and modifiers of the player, effects).
    pub(crate) fn max_health(&self) -> f32 {
        let base = self.base_attr("minecraft:max_health");
        attribute_value(base, &self.player_mods("minecraft:max_health")).clamp(1.0, 1024.0) as f32
    }

    /// Registered modifiers of a player attribute (set by `/attribute`).
    pub(crate) fn stored_mods(&self, name: &str) -> Vec<(String, f64, i32)> {
        let mut out = Vec::new();
        self.for_each_stored_mod(name, |id, amount, op| out.push((id.to_owned(), amount, op)));
        out
    }

    /// Each registered modifier of a player attribute, in their order, read in place.
    pub(crate) fn for_each_stored_mod(&self, name: &str, mut visit: impl FnMut(&str, f64, i32)) {
        let registered = list(self.pdata.root.get("attributes"));
        let Some(a) = registered.iter().find(|a| a.get("id").and_then(Nbt::as_str) == Some(name)) else { return };
        visit_saved_modifiers(a, &mut visit);
    }

    /// Modifiers of a player attribute, in the order of [`Server::for_each_player_mod`].
    pub(crate) fn player_mods(&self, name: &str) -> Vec<(String, f64, i32)> {
        let mut out = Vec::new();
        self.for_each_player_mod(name, |id, amount, op| out.push((id.to_owned(), amount, op)));
        out
    }

    fn max_absorption(&self) -> f32 {
        attribute_value(self.base_attr("minecraft:max_absorption"), &self.player_mods("minecraft:max_absorption"))
            .clamp(0.0, 2048.0) as f32
    }

    /// Fall distance without damage (base 3, `/attribute`, improved jump).
    pub(crate) fn safe_fall_distance(&self) -> f64 {
        let base = self.base_attr("minecraft:safe_fall_distance");
        attribute_value(base, &self.player_mods("minecraft:safe_fall_distance")).clamp(-1024.0, 1024.0)
    }

    /// Luck (chest loot).
    pub(crate) fn luck(&self) -> f32 {
        let base = self.base_attr("minecraft:luck");
        attribute_value(base, &self.player_mods("minecraft:luck")).clamp(-1024.0, 1024.0) as f32
    }

    /// Base of an attribute: player file, otherwise default value.
    pub(crate) fn base_attr(&self, name: &str) -> f64 {
        for a in list(self.pdata.root.get("attributes")) {
            if a.get("id").and_then(Nbt::as_str) == Some(name) {
                return match a.get("base") {
                    Some(Nbt::Double(d)) => *d,
                    Some(o) => o.as_i64().unwrap_or(0) as f64,
                    None => player_base(name),
                };
            }
        }
        player_base(name)
    }

    /// Writes the modifiers of the effects with the attributes of the player file `root`, like the
    /// game, which does not work them out again when it reads the file.
    pub(crate) fn write_effect_modifiers(&self, root: &mut Nbt) {
        let mut names: Vec<&str> =
            self.life.fx.list.iter().filter_map(|e| def(&e.id)).flat_map(|d| d.attrs).map(|m| m.0).collect();
        names.sort_unstable();
        names.dedup();
        for name in names {
            let mut mods = self.stored_mods(name);
            self.life.fx.visit_bonuses(name, |id, amount, op| {
                mods.retain(|m| m.0 != id);
                mods.push((id.to_owned(), amount, op));
            });
            let entry = crate::commands::cmds_s9b::attribute_entry(name, self.base_attr(name), &mods);
            let mut attributes = list(root.get("attributes")).to_vec();
            match attributes.iter_mut().find(|a| a.get("id").and_then(Nbt::as_str) == Some(name)) {
                Some(a) => *a = entry,
                None => attributes.push(entry),
            }
            crate::nbtio::set(root, "attributes", Nbt::List(attributes));
        }
    }

    fn effect_index(&self, id: &str) -> Option<i32> {
        self.data.registry("minecraft:mob_effect")?.entries.iter().position(|e| e == id).map(|i| i as i32)
    }

    fn send_effect(&self, e: &Inst, blend: bool) {
        if let Some(event) = self.effect_event(self.player_id, e, blend) {
            let _ = self.send(event);
        }
    }

    /// The packet of effect `e` of entity `entity` (`None`: an effect unknown to the registry).
    pub(crate) fn effect_event(&self, entity: i32, e: &Inst, blend: bool) -> Option<Event> {
        let effect = self.effect_index(&e.id)?;
        let flags = i8::from(e.ambient) | (i8::from(e.visible) << 1) | (i8::from(e.icon) << 2) | (i8::from(blend) << 3);
        Some(Event::Entity(EntityEvent::Effect { id: entity, effect, amplifier: e.amp, duration: e.dur, flags }))
    }

    /// The packet removing effect `id` from entity `entity`.
    pub(crate) fn effect_removal_event(&self, entity: i32, id: &str) -> Option<Event> {
        let effect = self.effect_index(id)?;
        Some(Event::Entity(EntityEvent::RemoveEffect { id: entity, effect }))
    }

    /// All effects (entering the game, dimension change, respawn).
    pub(crate) fn send_all_effects(&mut self) {
        for e in self.life.fx.list.clone() {
            self.send_effect(&e, false);
        }
        self.life.fx.forget_sent();
    }

    /// Adding an effect without a source; true if the state changed.
    pub(crate) fn add_effect(&mut self, e: Inst) -> bool {
        self.add_effect_from(e, None)
    }

    /// Adding an effect by a source (mob); an addition or update that changes
    /// the state triggers `effects_changed` with this source.
    pub(crate) fn add_effect_from(&mut self, e: Inst, source: Option<crate::progress::pred::Who<'_>>) -> bool {
        let Some(def) = def(&e.id) else { return false };
        let changed;
        match self.life.fx.list.iter().position(|x| x.id == e.id) {
            None => {
                self.life.fx.list.push(e.clone());
                self.life.fx.dirty = true;
                self.send_effect(&e, true);
                self.attributes_changed();
                if let Some(s) = def.sound {
                    self.play_sound(s, 7, self.pos, 1.0, 1.0);
                }
                changed = true;
            }
            Some(i) => {
                let mut cur = self.life.fx.list[i].clone();
                changed = cur.update(&e);
                self.life.fx.list[i] = cur.clone();
                if changed {
                    self.life.fx.dirty = true;
                    self.life.fx.modifiers_renewed(&cur.id);
                    self.attributes_changed();
                    self.send_effect(&cur, false);
                }
            }
        }
        // Absorption fills its reserve, within the maximum absorption like every write of it.
        if e.id == "minecraft:absorption" {
            let max = self.max_absorption();
            self.life.fx.absorption = self.life.fx.absorption.max(absorption_amount(e.amp)).min(max);
        }
        if changed {
            self.trig_effects_changed(source);
        }
        changed
    }

    pub(crate) fn remove_effect(&mut self, id: &str) -> bool {
        let Some(i) = self.life.fx.list.iter().position(|x| x.id == id) else { return false };
        let e = self.life.fx.list.remove(i);
        self.effects_removed(&[e]);
        true
    }

    /// Milk: all effects removed.
    pub(crate) fn clear_effects(&mut self) -> bool {
        if self.life.fx.list.is_empty() {
            return false;
        }
        let all = std::mem::take(&mut self.life.fx.list);
        self.effects_removed(&all);
        true
    }

    fn effects_removed(&mut self, list: &[Inst]) {
        self.life.fx.dirty = true;
        for e in list {
            self.life.fx.modifiers_renewed(&e.id);
            if let Some(effect) = self.effect_index(&e.id) {
                let _ = self.send(Event::Entity(EntityEvent::RemoveEffect { id: self.player_id, effect }));
            }
        }
        self.attributes_changed();
        self.trig_effects_changed(None);
    }

    /// Attributes recomputed: health and absorption capped, attributes sent back.
    fn attributes_changed(&mut self) {
        let max = self.max_health();
        if self.life.vit.health > max {
            self.life.vit.health = max;
        }
        self.cap_absorption_to_maximum();
        self.send_attributes();
    }

    /// The absorption reserve brought down to the maximum absorption when it is above.
    pub(crate) fn cap_absorption_to_maximum(&mut self) {
        if self.life.fx.absorption <= 0.0 {
            return; // asked at every player tick: nearly always there is no reserve
        }
        let max = self.max_absorption();
        if self.life.fx.absorption > max {
            self.life.fx.absorption = max;
        }
    }

    /// Healing (`heal`): only if alive, capped at maximum health.
    pub(crate) fn heal(&mut self, amount: f32) {
        let h = self.life.vit.health;
        if h > 0.0 {
            self.life.vit.health = (h + amount).clamp(0.0, self.max_health());
        }
    }

    /// Effect of a tick; false if the effect must stop.
    fn apply_effect_tick(&mut self, id: &str, amp: i32) -> bool {
        match id {
            "minecraft:regeneration" => {
                if self.life.vit.health < self.max_health() {
                    self.heal(1.0);
                }
            }
            "minecraft:poison" => {
                if self.life.vit.health > 1.0 {
                    self.hurt("minecraft:magic", 1.0);
                }
            }
            "minecraft:wither" => {
                self.hurt("minecraft:wither", 1.0);
            }
            "minecraft:hunger" => {
                let invul = self.abilities().invulnerable;
                self.life.vit.exhaust(0.005 * (amp + 1) as f32, invul);
            }
            "minecraft:absorption" => return self.life.fx.absorption > 0.0,
            "minecraft:freezing" if self.player_can_freeze() => {
                let v = &mut self.life.vit;
                v.ticks_frozen = (v.ticks_frozen + 1).min(crate::inside_blocks::FREEZE_REQUIRED);
            }
            // F07: omens (raid at the village).
            "minecraft:bad_omen" => return self.bad_omen_tick(amp),
            "minecraft:raid_omen" => return self.raid_omen_tick(),
            "minecraft:saturation" => {
                let n = amp + 1;
                let v = &mut self.life.vit;
                v.food = (v.food + n).clamp(0, 20);
                v.saturation = (v.saturation + n as f32 * 2.0).clamp(0.0, v.food as f32);
            }
            "minecraft:instant_health" => self.heal(heal_amount(amp).max(0) as f32),
            "minecraft:instant_damage" => {
                self.hurt("minecraft:magic", harm_amount(amp) as f32);
            }
            _ => {}
        }
        true
    }

    pub(crate) fn should_apply(id: &str, tick_count: i32, amp: i32) -> bool {
        let every = |base: i32| {
            // A shift by the amplifier modulo 32, like the game's (an amplifier of 32 is level I's pace).
            let i = base.wrapping_shr(amp as u32);
            i <= 0 || tick_count % i == 0
        };
        match id {
            "minecraft:regeneration" => every(50),
            "minecraft:poison" => every(25),
            "minecraft:wither" => every(40),
            "minecraft:hunger" | "minecraft:absorption" | "minecraft:bad_omen" | "minecraft:freezing" => true,
            // F07: the raid omen acts on the last tick.
            "minecraft:raid_omen" => tick_count == 1,
            "minecraft:instant_health" | "minecraft:instant_damage" | "minecraft:saturation" => tick_count >= 1,
            _ => false,
        }
    }

    /// Instant effect applied directly (drunk potion, cloud) with a scale.
    pub(crate) fn apply_instant(&mut self, id: &str, amp: i32, scale: f64) {
        match id {
            "minecraft:instant_health" => {
                let n = (scale * f64::from(heal_amount(amp)) + 0.5) as i32;
                self.heal(n as f32);
            }
            "minecraft:instant_damage" => {
                let n = (scale * f64::from(harm_amount(amp)) + 0.5) as i32;
                self.hurt("minecraft:magic", n as f32);
            }
            _ => {
                self.apply_effect_tick(id, amp);
            }
        }
    }

    /// Effects tick (end of the player's base tick); those of a dead player run down too.
    pub(crate) fn effects_tick(&mut self) {
        let ids: Vec<String> = self.life.fx.list.iter().map(|e| e.id.clone()).collect();
        for id in ids {
            let Some(mut e) = self.life.fx.get(&id).cloned() else { continue };
            let keep = if !e.remaining() {
                false
            } else {
                let tc = if e.infinite() { self.life.vit.age as i32 } else { e.dur };
                if Self::should_apply(&e.id, tc, e.amp) && !self.apply_effect_tick(&e.id, e.amp) {
                    false
                } else {
                    // The effect may have changed during its tick (absorption removed…): we take up
                    // the current state again.
                    if let Some(c) = self.life.fx.get(&id) {
                        e = c.clone();
                    }
                    e.tick_down();
                    let down = e.downgrade();
                    if let Some(c) = self.life.fx.list.iter_mut().find(|x| x.id == id) {
                        *c = e.clone();
                    }
                    if down {
                        self.life.fx.dirty = true;
                        self.life.fx.modifiers_renewed(&e.id);
                        self.attributes_changed();
                        self.send_effect(&e, false);
                        self.trig_effects_changed(None);
                    }
                    e.remaining()
                }
            };
            if !keep {
                if let Some(i) = self.life.fx.list.iter().position(|x| x.id == id) {
                    let r = self.life.fx.list.remove(i);
                    self.effects_removed(&[r]);
                }
            } else if e.dur % 600 == 0 {
                self.life.fx.dirty = true;
                self.send_effect(&e, false);
                self.trig_effects_changed(None);
            }
        }
        // Slow falling, levitation: fall distance reset to zero.
        if self.life.fx.has("minecraft:slow_falling") || self.life.fx.has("minecraft:levitation") {
            self.life.vit.fall = 0.0;
        }
        self.sync_effect_data();
    }

    /// Player entity data: effect particles (10), ambient flag (11) and absorption (17), each one
    /// sent only when its own value changed.
    pub(crate) fn sync_effect_data(&mut self) {
        let mut values = Vec::new();
        if self.life.fx.dirty {
            self.life.fx.dirty = false;
            self.refresh_effect_particle_data(&mut values);
        }
        let a = self.life.fx.absorption;
        if self.life.fx.sent_absorption != a {
            self.life.fx.sent_absorption = a;
            values.push((17, Meta::Float(a)));
        }
        if !values.is_empty() {
            let _ = self.send(Event::Entity(EntityEvent::Data { id: self.player_id, values }));
        }
    }

    /// The effects changed: data 10 and 11 recomputed the way the game does it, and pushed to
    /// `values` when they differ from what the clients hold. A spectator, or a player without any
    /// effect, only has its list emptied: the ambient flag is rewritten for a player that carries
    /// effects, and keeps its last value otherwise.
    fn refresh_effect_particle_data(&mut self, values: &mut Vec<(u8, Meta)>) {
        let fx = &self.life.fx;
        let carries_effects = self.game_mode != 3 && !fx.list.is_empty();
        let shown: &[Inst] = if carries_effects { &fx.list } else { &[] };
        let ambient = if carries_effects { all_visible_are_ambient(shown) } else { fx.synced_ambient };
        // Compared in place before any list is built: effects touched without a visible change
        // (one renewed every tick, like the turtle helmet's) then cost no allocation.
        let mut held = fx.synced_particles.iter();
        let list_unchanged =
            self.visible_effect_particles(shown).all(|p| held.next() == Some(&p)) && held.next().is_none();
        let new_list = (!list_unchanged).then(|| self.visible_effect_particles(shown).collect::<Vec<_>>());

        let fx = &mut self.life.fx;
        if let Some(particles) = new_list {
            fx.synced_particles.clone_from(&particles);
            values.push((10, Meta::Particles(particles)));
        }
        if fx.synced_ambient != ambient {
            fx.synced_ambient = ambient;
            values.push((11, Meta::Bool(ambient)));
        }
    }

    /// The respawned player has no effect or absorption left, and its new entity starts from the
    /// defaults: nothing is sent for it. Its own client is told first that the particle list and
    /// ambient flag of the old entity are back to those defaults (the other players drop the old
    /// entity: `renew_player_entity`).
    pub(crate) fn reset_effects_for_respawn(&mut self) {
        let fx = &self.life.fx;
        let mut values = Vec::new();
        if !fx.synced_particles.is_empty() {
            values.push((10, Meta::Particles(Vec::new())));
        }
        if fx.synced_ambient {
            values.push((11, Meta::Bool(false)));
        }
        if !values.is_empty() {
            let _ = self.send(Event::Entity(EntityEvent::Data { id: self.player_id, values }));
        }
        self.life.fx = Effects::default();
        self.life.fx.forget_sent();
    }

    /// The player entity was replaced while keeping its health and effects (after the end
    /// credits), in the game's order: the new entity takes the attribute bases and the modifiers
    /// saved with the player, those of its effects among them, then the health kept (capped by
    /// that maximum: the equipment does not count yet), then every effect again, which puts back
    /// the modifiers `/attribute` had taken from them, then the inventory (whose
    /// modifiers come back at its first tick: the caller has the equipment spotted afresh). Its
    /// absorption starts at 0: the reserve left is not carried over, the absorption effect fills
    /// it back to its full amount, capped by the maximum without the equipment. The new entity's
    /// values start from the defaults, so the next effect pass tells its particle list, ambient
    /// flag and absorption again, to its own client and to the other players.
    pub(crate) fn carry_health_and_effects_to_new_entity(&mut self) {
        self.life.vit.health = self.life.vit.health.min(self.max_health());
        self.life.fx.removed_modifiers.clear();
        let absorption_effects = self.life.fx.list.iter().filter(|e| e.id == "minecraft:absorption");
        let refilled = absorption_effects.map(|e| absorption_amount(e.amp)).fold(0.0, f32::max);
        let max = self.max_absorption();
        let fx = &mut self.life.fx;
        fx.absorption = refilled.min(max);
        fx.synced_particles.clear();
        fx.synced_ambient = false;
        fx.forget_sent();
    }

    /// Particles of a list of effects (data 10 and 11 of a living entity): visible effects
    /// only, ambient if all the visible ones are "ambient". Used for mobs.
    pub(crate) fn effect_particles(&self, list: &[Inst]) -> (Vec<Particle>, bool) {
        (self.visible_effect_particles(list).collect(), all_visible_are_ambient(list))
    }

    /// Particle of each visible effect of `list`, in order: its own, otherwise the swirl tinted
    /// with the effect's colour (fainter when ambient).
    fn visible_effect_particles<'a>(&'a self, list: &'a [Inst]) -> impl Iterator<Item = Particle> + 'a {
        // Ids through the registry's shared name index rather than a walk of its entries.
        let particle_types = self.data.particle_types();
        let kind = move |name: &str| particle_types.and_then(|r| r.id(name)).map_or(0, |id| id as i32);
        // Most effects share the tinted swirl: its id is looked up once, by the first that needs it.
        let mut swirl_kind = None;
        list.iter().filter(|e| e.visible).filter_map(move |e| {
            let d = def(&e.id)?;
            Some(match d.particle {
                Some(own) => Particle::plain(kind(own)),
                None => {
                    let alpha: u32 = if e.ambient { 38 } else { 255 };
                    let swirl = *swirl_kind.get_or_insert_with(|| kind("minecraft:entity_effect"));
                    Particle { color: (alpha << 24) | (d.color & 0xFF_FFFF), ..Particle::plain(swirl) }
                }
            })
        })
    }

    /// Before the tracking pass of an open world, like the game's: the effects or the mode of the
    /// installed player changed since the last one, their particles go with it, and whether it glows or
    /// cannot be seen.
    pub(crate) fn tell_changed_effects(&mut self) {
        if !self.life.fx.dirty {
            return;
        }
        self.sync_effect_data();
        let flags = self.effect_flags();
        self.entity_data.borrow_mut().set_shared_flags(INVISIBLE | GLOWING, flags);
    }

    /// The shared flags the effects and the mode give. A spectator is invisible whatever its effects,
    /// like the game: other spectators see it translucent.
    fn effect_flags(&self) -> i8 {
        let hidden = self.game_mode == 3 || self.life.fx.has("minecraft:invisibility");
        let glows = self.life.fx.has("minecraft:glowing");
        (if hidden { INVISIBLE } else { 0 }) | if glows { GLOWING } else { 0 }
    }

    /// Shared flags of the player entity (fire, sneaking, sprint, invisible, glowing).
    pub(crate) fn send_shared_flags(&mut self, burning: bool) {
        let mut flags = i8::from(burning) | if self.sneaking { 2 } else { 0 };
        // The client reads it too: a sprinting hit ends the sprint on this side only.
        if self.life.vit.sprinting {
            flags |= 8;
        }
        flags |= self.effect_flags();
        // Gliding (flag 7): the client relies on it to stop gliding on landing, and
        // a refused start sends back the current state (`resend_flags`).
        if self.proj_player.fall_flying {
            flags |= i8::MIN;
        }
        let forced = std::mem::take(&mut self.life.fx.resend_flags);
        if !forced && self.life.fx.sent_flags == Some(flags) {
            return;
        }
        // First send with nothing lit: the client already starts from zero (and knows its own
        // shift key); the other players are told a sneaking bit.
        if !forced && self.life.fx.sent_flags.is_none() && flags & !2 == 0 {
            self.life.fx.sent_flags = Some(flags);
            self.note_own_entity_value(0, Meta::Byte(flags));
            return;
        }
        self.life.fx.sent_flags = Some(flags);
        let _ = self.send(Event::Entity(EntityEvent::Data {
            id: self.player_id,
            values: vec![(0, Meta::Byte(flags))],
        }));
    }

    /// Resistance then absorption reserve (the actual application of damage).
    pub(crate) fn resistance_reduce(&self, ty_bypasses_resistance: bool, d: f32) -> f32 {
        match self.life.fx.amp("minecraft:resistance") {
            Some(a) if !ty_bypasses_resistance => {
                let absorb = 25 - (a + 1) * 5;
                (d * absorb as f32 / 25.0).max(0.0)
            }
            _ => d,
        }
    }

    pub(crate) fn absorb(&mut self, d: f32) -> f32 {
        let a = self.life.fx.absorption;
        let rest = (d - a).max(0.0);
        // Every write of the reserve stays within [0, maximum absorption], like the game's.
        self.life.fx.absorption = (a - (d - rest)).clamp(0.0, self.max_absorption().max(0.0));
        rest
    }

    /// Water breathing by effect (respiration, conduit, nautilus shell breath).
    pub(crate) fn water_breathing(&self) -> bool {
        let f = &self.life.fx;
        f.has("minecraft:water_breathing")
            || f.has("minecraft:conduit_power")
            || f.has("minecraft:breath_of_the_nautilus")
    }

    /// Turtle helmet worn (slot designated by its `equippable` component), eyes out of
    /// the water: water breathing of 10 s without particles, with icon, re-applied at each tick
    /// (the client thus receives the update at each tick, as with the game).
    pub(crate) fn turtle_helmet_tick(&mut self) {
        let worn = crate::attrs::SLOTS.iter().enumerate().any(|(k, slot)| {
            self.equip_stack(k).is_some_and(|s| s.id == "minecraft:turtle_helmet" && self.stack_equips_to(s, slot))
        });
        if worn && !self.eye_in_water() {
            let e = Inst { visible: false, ..Inst::new("minecraft:water_breathing", 200, 0) };
            self.add_effect(e);
        }
    }

    /// Does the `equippable` component of `s` name the slot `slot`? Read without a copy: that of the
    /// stack, otherwise the default of the item (unless the component is removed).
    pub(crate) fn stack_equips_to(&self, s: &crate::player::Stack, slot: &str) -> bool {
        if let Some(n) = crate::items::component(s, "minecraft:equippable") {
            return n.get("slot").and_then(Nbt::as_str) == Some(slot);
        }
        crate::items::component(s, "!minecraft:equippable").is_none()
            && self.life.items.defaults(&s.id)["minecraft:equippable"]["slot"].as_str() == Some(slot)
    }

    /// Underwater without drowning: air rises except with the nautilus shell breath alone.
    pub(crate) fn effects_refill_air(&self) -> bool {
        let f = &self.life.fx;
        !f.has("minecraft:breath_of_the_nautilus")
            || f.has("minecraft:water_breathing")
            || f.has("minecraft:conduit_power")
    }

    /// Player eyes in water, game rule: in the feet column, a water cell
    /// (source, flowing, bubble column, waterlogged block) whose bottom is below the eye and whose
    /// height as seen by the camera (1 for a source under a full face, otherwise fluid height)
    /// reaches the eye; eye height according to the pose.
    pub(crate) fn eye_in_water(&self) -> bool {
        let eye = self.player_eye_y();
        let (x, z) = (self.pos[0].floor() as i32, self.pos[2].floor() as i32);
        let box_min = self.pos[1] + 0.001;
        // The eye touches at most two cells: its own, and the one below if it is exactly on
        // a boundary (height 1 reached).
        let top = eye.floor() as i32;
        [top - 1, top].into_iter().any(|y| {
            let f = self.fluid_at([x, y, z]);
            if f.kind != 1 || !self.is_loaded([x, y, z]) {
                return false;
            }
            let bottom = f64::from(y);
            if bottom + self.fluid_height_at([x, y, z]) < box_min || eye < bottom {
                return false;
            }
            let above = [x, y + 1, z];
            let cam = if f.source && self.view().sturdy(self.get(above), crate::blocks::Dir::Down) {
                1.0
            } else {
                self.fluid_height_at([x, y, z])
            };
            eye <= bottom + cam
        })
    }

    /// Mining speed factor of effects and enchantments applied to
    /// the tool speed.
    pub(crate) fn dig_speed(&self, tool_speed: f32, eye_in_water: bool) -> f32 {
        // W8a: efficiency, break speed, aquatic affinity read from the attributes
        // (tracked equipment, `/attribute`), like the destroy speed.
        let mut s = tool_speed;
        if s > 1.0 {
            s += self.player_attribute("minecraft:mining_efficiency") as f32;
        }
        let haste = self.life.fx.amp("minecraft:haste");
        let conduit = self.life.fx.amp("minecraft:conduit_power");
        if haste.is_some() || conduit.is_some() {
            let a = haste.unwrap_or(0).max(conduit.unwrap_or(0));
            s *= 1.0 + (a + 1) as f32 * 0.2;
        }
        if let Some(a) = self.life.fx.amp("minecraft:mining_fatigue") {
            s *= 0.3f64.powi(a + 1) as f32;
        }
        s *= self.player_attribute("minecraft:block_break_speed") as f32;
        if eye_in_water {
            s *= self.player_attribute("minecraft:submerged_mining_speed") as f32;
        }
        s
    }
}

#[cfg(test)]
mod shift_tests {
    use crate::server::Server;

    /// Amplifiers past 31 (`/effect` gives up to 255) shift by the amplifier modulo 32, like the
    /// game: regeneration 32 heals every 50 ticks again, instant health 32 heals 4, instant damage
    /// 31 deals 0. Fails on the code before (shifts capped at 31 or 30: every tick, 0 health,
    /// negative damage).
    #[test]
    fn amplifier_shifts_wrap_at_32() {
        assert!(!Server::should_apply("minecraft:regeneration", 1, 32), "level 33 regeneration: not every tick");
        assert!(Server::should_apply("minecraft:regeneration", 50, 32), "every 50 ticks, like level I");
        assert!(Server::should_apply("minecraft:poison", 7, 31), "25 >> 31 = 0: every tick");
        assert_eq!(super::heal_amount(32), 4);
        assert_eq!(super::heal_amount(30), 0);
        assert_eq!(super::harm_amount(33), 12);
        assert_eq!(super::harm_amount(31), 0);
        assert_eq!(super::harm_amount(30), i32::MIN);
        assert_eq!(super::heal_amount(2), 16);
    }
}
