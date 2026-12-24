//! Common entity fields that nearly every entity leaves at their default: custom name, silence,
//! no gravity, glow, freezing, visual fire, tags, custom data. The families that keep no compound
//! of their own (items, orbs, projectiles, clouds, falling blocks and TNT) hold them in one boxed
//! block, absent while every field has its default value, so that an ordinary entity costs a
//! pointer.

use rc_proto::nbt::Nbt;
use rc_proto_v777::entity::Meta;

use crate::nbtio;
use crate::server::Server;

/// Most tags an entity keeps.
const MAX_TAGS: usize = 1024;

/// Shared flags (data 0).
pub(crate) const ON_FIRE: i8 = 0x01;
pub(crate) const GLOWING: i8 = 0x40;

/// The fields themselves (see the module).
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct KeptFields {
    pub custom_name: Option<Nbt>,
    pub name_visible: bool,
    pub silent: bool,
    pub no_gravity: bool,
    pub glowing: bool,
    pub ticks_frozen: i32,
    pub visual_fire: bool,
    /// List of strings, without repeats; absent when empty.
    pub tags: Option<Nbt>,
    /// Custom data (`data`), absent when empty.
    pub data: Option<Nbt>,
    /// Ground item only: the one player allowed to pick it up (`Owner`).
    pub reserved_for: Option<u128>,
    /// Ground item only: who threw it (`Thrower`), kept as read whether or not that entity is
    /// in the world; looked up only where it matters ([`Server::living_owner`]).
    pub thrown_by: Option<u128>,
}

/// [`KeptFields`] of an entity, absent while they all have their default value.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Kept(Option<Box<KeptFields>>);

/// The fields of an entity that keeps none.
static NONE: KeptFields = KeptFields {
    custom_name: None,
    name_visible: false,
    silent: false,
    no_gravity: false,
    glowing: false,
    ticks_frozen: 0,
    visual_fire: false,
    tags: None,
    data: None,
    reserved_for: None,
    thrown_by: None,
};

impl std::ops::Deref for Kept {
    type Target = KeptFields;
    fn deref(&self) -> &KeptFields {
        self.0.as_deref().unwrap_or(&NONE)
    }
}

impl Kept {
    fn holding(fields: KeptFields) -> Kept {
        Kept((fields != NONE).then(|| Box::new(fields)))
    }

    /// Changes the fields (the block is made when needed, and dropped once back to the defaults).
    pub(crate) fn update(&mut self, change: impl FnOnce(&mut KeptFields)) {
        let mut fields = self.0.take().map_or_else(KeptFields::default, |b| *b);
        change(&mut fields);
        *self = Kept::holding(fields);
    }

    /// The fields of compound `n`, read like the game's load: any number for a flag, an unreadable
    /// name is no name, tags are the readable strings of the list.
    pub(crate) fn read(n: &Nbt) -> Kept {
        let flag = |k: &str| nbtio::float(n, k).is_some_and(|v| v as i32 as i8 != 0);
        Kept::holding(KeptFields {
            custom_name: n.get("CustomName").filter(|c| rc_text::from_nbt(c).is_some()).cloned(),
            name_visible: flag("CustomNameVisible"),
            silent: flag("Silent"),
            no_gravity: flag("NoGravity"),
            glowing: flag("Glowing"),
            ticks_frozen: nbtio::int(n, "TicksFrozen").unwrap_or(0) as i32,
            visual_fire: flag("HasVisualFire"),
            tags: tag_list(nbtio::list(n.get("Tags")).iter().filter_map(|t| nbtio::unwrap_hetero(t).as_str())),
            data: n.get("data").filter(|d| matches!(d, Nbt::Compound(f) if !f.is_empty())).cloned(),
            reserved_for: None,
            thrown_by: None,
        })
    }

    /// Replaces the tags.
    pub(crate) fn set_tags(&mut self, tags: &[String]) {
        self.update(|k| k.tags = tag_list(tags.iter().map(String::as_str)));
    }

    /// Writes the fields in the game's order: they come right after the UUID.
    pub(crate) fn write(&self, f: &mut Vec<(String, Nbt)>) {
        let Some(k) = self.0.as_deref() else { return };
        let mut put = |key: &str, v: Nbt| f.push((key.to_owned(), v));
        if let Some(name) = &k.custom_name {
            put("CustomName", name.clone());
        }
        for (key, on) in [
            ("CustomNameVisible", k.name_visible),
            ("Silent", k.silent),
            ("NoGravity", k.no_gravity),
            ("Glowing", k.glowing),
        ] {
            if on {
                put(key, Nbt::Byte(1));
            }
        }
        if k.ticks_frozen > 0 {
            put("TicksFrozen", Nbt::Int(k.ticks_frozen));
        }
        if k.visual_fire {
            put("HasVisualFire", Nbt::Byte(1));
        }
        if let Some(tags) = &k.tags {
            put("Tags", tags.clone());
        }
        if let Some(data) = &k.data {
            put("data", data.clone());
        }
    }

    /// Shared flags (data 0) of an entity with `fire` ticks of fire left. The visual fire alone
    /// sets the fire bit from the entity's first tick on, as the game does.
    pub(crate) fn shared_flags(&self, fire: i32) -> i8 {
        (if fire > 0 || self.visual_fire { ON_FIRE } else { 0 }) | (if self.glowing { GLOWING } else { 0 })
    }

    /// Entity data 2 to 5 and 7 that differ from what `before` had: every value away from its
    /// default for an entity just announced (`before` empty), a value back to its default included
    /// after a change.
    pub(crate) fn data_changes(&self, before: &Kept) -> Vec<(u8, Meta)> {
        let mut out = Vec::new();
        if self.0.is_none() && before.0.is_none() {
            return out;
        }
        if self.custom_name != before.custom_name {
            out.push((2, Meta::Text(self.custom_name.clone())));
        }
        for (i, now, was) in [
            (3, self.name_visible, before.name_visible),
            (4, self.silent, before.silent),
            (5, self.no_gravity, before.no_gravity),
        ] {
            if now != was {
                out.push((i, Meta::Bool(now)));
            }
        }
        if self.ticks_frozen != before.ticks_frozen {
            out.push((7, Meta::Int(self.ticks_frozen)));
        }
        out
    }

    /// Entity data of an entity being announced: the shared flags and the fields, defaults left out.
    pub(crate) fn announced_data(&self, flags: i8) -> Vec<(u8, Meta)> {
        let mut out = Vec::new();
        if flags != 0 {
            out.push((0, Meta::Byte(flags)));
        }
        out.extend(self.data_changes(&Kept(None)));
        out
    }
}

/// Where a command left an entity.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Place {
    pub pos: [f64; 3],
    pub vel: [f64; 3],
    pub rot: [f32; 2],
    pub on_ground: bool,
}

/// What commands changed of an entity during its own tick (see [`OwnTick`]).
#[derive(Debug, Clone, Default)]
pub(crate) struct Commanded {
    pub kept: Option<Kept>,
    pub place: Option<Place>,
    /// Stack put in the slot of a projectile (`/item`).
    pub item: Option<crate::player::Stack>,
    /// Keys changed by `/data`, over the others; no value for a key removed.
    pub data: Vec<(String, Option<Nbt>)>,
}

impl Commanded {
    pub(crate) fn tagged(&mut self, kept: &Kept) {
        self.data.retain(|(k, _)| k != "Tags");
        self.kept = Some(kept.clone());
    }

    pub(crate) fn moved(&mut self, place: Place) {
        self.data.retain(|(k, _)| !matches!(k.as_str(), "Pos" | "Motion" | "Rotation" | "OnGround"));
        self.place = Some(place);
    }

    pub(crate) fn given(&mut self, item: crate::player::Stack) {
        self.data.retain(|(k, _)| !matches!(k.as_str(), "item" | "Item"));
        self.item = Some(item);
    }

    /// The compound `before` became `after`.
    pub(crate) fn rewritten(&mut self, before: &Nbt, after: &Nbt) {
        let (Nbt::Compound(was), Nbt::Compound(now)) = (before, after) else { return };
        let changed = now.iter().filter(|(k, v)| before.get(k) != Some(v)).map(|(k, v)| (k, Some(v.clone())));
        let gone = was.iter().filter(|(k, _)| after.get(k).is_none()).map(|(k, _)| (k, None));
        for (key, value) in changed.chain(gone) {
            self.data.retain(|(k, _)| k != key);
            self.data.push((key.clone(), value));
        }
    }

    /// Compound `n` of the entity with the changes of `/data` over it.
    pub(crate) fn over(self, mut n: Nbt) -> Nbt {
        for (key, value) in self.data {
            match value {
                Some(v) => nbtio::set(&mut n, &key, v),
                None => nbtio::remove(&mut n, &key),
            }
        }
        n
    }
}

/// Slot of an entity whose own tick works on a copy of it: a command run meanwhile (the reward of
/// an advancement its very hit earned) finds the entity in the slot, and what it changes there is
/// noted for the copy, as the game has one entity only.
#[derive(Debug, Clone, Default)]
pub(crate) struct OwnTick {
    on: bool,
    changes: Option<Box<Commanded>>,
}

impl OwnTick {
    pub(crate) const DURING: OwnTick = OwnTick { on: true, changes: None };

    pub(crate) fn is_on(&self) -> bool {
        self.on
    }

    pub(crate) fn note(&mut self, change: impl FnOnce(&mut Commanded)) {
        if self.on {
            change(self.changes.get_or_insert_default());
        }
    }

    pub(crate) fn take(&mut self) -> Option<Commanded> {
        self.changes.take().map(|c| *c)
    }
}

/// Tag list without repeats, at most [`MAX_TAGS`]; `None` when empty.
fn tag_list<'a>(tags: impl Iterator<Item = &'a str>) -> Option<Nbt> {
    let mut kept: Vec<&str> = Vec::new();
    for t in tags.take(MAX_TAGS) {
        if !kept.contains(&t) {
            kept.push(t);
        }
    }
    (!kept.is_empty()).then(|| Nbt::List(kept.into_iter().map(|t| Nbt::String(t.to_owned())).collect()))
}

/// A random UUID (version 4) for the new entity `id`, without drawing on the world's random: the
/// game gives each entity its own source. In tests it depends on the identifier alone.
pub(crate) fn new_uuid(id: i32) -> u128 {
    use crate::mobs::jrand::JRand;
    let salt = i64::from(id) ^ 0x5333;
    let mut r = if cfg!(test) { JRand::new(salt.wrapping_mul(0x9E37_79B9)) } else { JRand::from_time(salt) };
    let u = (r.next_long() as u128) << 64 | r.next_long() as u64 as u128;
    (u & !(0xF000u128 << 64) | (0x4000u128 << 64)) & !(0xC000_0000_0000_0000u128) | 0x8000_0000_0000_0000u128
}

impl Server {
    /// UUID of an item or an orb being made: the one its compound carries, otherwise a drawn one.
    pub(crate) fn entity_uuid(&mut self, n: Option<&Nbt>) -> u128 {
        let r = &mut self.life.rng;
        let drawn = (r.next_long() as u128) << 64 | r.next_long() as u64 as u128;
        n.and_then(|n| nbtio::uuid(n.get("UUID"))).unwrap_or(drawn)
    }

    /// `Team` of a compound about to be read (`/summon`, a chunk, a spawner), its passengers
    /// included: the entity joins that team if it exists. The key leaves the compound (the
    /// scoreboard keeps the membership, no entity writes it back), which then carries the UUID
    /// the scoreboard was given. A passenger's type written without namespace gets the game's.
    pub(crate) fn join_teams_of_compound(&mut self, n: &mut Nbt) {
        if n.get("Team").is_some() {
            let uuid = self.entity_uuid(Some(n));
            self.join_team_of_entity(uuid, n);
            nbtio::remove(n, "Team");
            nbtio::set(n, "UUID", nbtio::uuid_nbt(uuid));
        }
        if let Some(Nbt::List(passengers)) = nbtio::get_mut(n, "Passengers") {
            for p in passengers {
                if let Some(short) = p.get("id").and_then(Nbt::as_str).filter(|id| !id.contains(':')) {
                    nbtio::set(p, "id", Nbt::String(format!("minecraft:{short}")));
                }
                self.join_teams_of_compound(p);
            }
        }
    }

    /// Entity `uuid` joins the `Team` of the compound `n` read over it, if that team exists.
    pub(crate) fn join_team_of_entity(&mut self, uuid: u128, n: &Nbt) {
        let Some(team) = n.get("Team").and_then(Nbt::as_str) else { return };
        if self.cmd.scores.team(team).is_none() {
            eprintln!("singleplayer: no team \"{team}\" for the entity that names it");
            return;
        }
        self.cmd.scores.join_team(&nbtio::uuid_text(uuid), team);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(s: &str) -> Nbt {
        crate::commands::snbt::parse(s).expect("snbt")
    }

    /// Every field is read, written in the game's order, and none is kept for a plain entity.
    #[test]
    fn kept_fields_round_trip_and_cost_nothing_when_absent() {
        assert!(Kept::read(&text("{Air:300s}")).0.is_none());
        let n = text(
            "{Tags:[\"b\",\"a\",\"b\"],NoGravity:1b,CustomName:\"x\",Silent:1,Glowing:1b,TicksFrozen:3,\
             HasVisualFire:1b,data:{k:1},CustomNameVisible:1b}",
        );
        let k = Kept::read(&n);
        let mut f = Vec::new();
        k.write(&mut f);
        let keys: Vec<&str> = f.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(
            keys,
            [
                "CustomName",
                "CustomNameVisible",
                "Silent",
                "NoGravity",
                "Glowing",
                "TicksFrozen",
                "HasVisualFire",
                "Tags",
                "data"
            ]
        );
        assert_eq!(Kept::read(&Nbt::Compound(f)), k);
        assert_eq!(k.shared_flags(0), ON_FIRE | GLOWING);
    }

    /// A value back to its default is sent, an unchanged one is not.
    #[test]
    fn a_field_back_to_its_default_is_sent() {
        let was = Kept::read(&text("{CustomName:\"x\",Silent:1b}"));
        let now = Kept::read(&text("{Silent:1b}"));
        assert_eq!(now.data_changes(&was), [(2, Meta::Text(None))]);
        assert!(was.data_changes(&was).is_empty());
    }
}
