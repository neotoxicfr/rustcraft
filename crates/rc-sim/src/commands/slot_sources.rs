//! Slots a command names with a slot source (`item`, `execute if|unless items|slots`): a definition
//! of the packs (`slot_source`), or one written where a slot name goes. The walk starts from the
//! slots the source begins with. Each one is offered to the filters and the limits around it with
//! what it holds at that moment, then read or written where it is, also inside the stack that
//! holds it (shulker box, bundle, loaded crossbow).

use serde_json::Value;

use super::cmds_s9b::{Holder, Slot, SlotView, nbt_to_json};
use super::ents::E;
use super::src::{Fail, Src};
use super::{args, snbt};
use crate::items::Items;
use crate::loot::{HOLDERS, held_stacks};
use crate::lootfn::store_held;
use crate::menus::bundle::{self, Bag, Frac};
use crate::player::Stack;
use crate::progress::pred::whole;
use crate::server::Server;
use crate::tr;

/// The slots a command names.
pub(crate) enum SlotArg {
    /// A name of the game's table (`container.*`, `weapon`…).
    Range(String),
    /// A slot source, with its id when it is one of the packs'.
    Source(Value, Option<String>),
}

impl SlotArg {
    /// The name of the table; empty (it names no slot) for a source.
    pub(crate) fn range(&self) -> &str {
        match self {
            SlotArg::Range(name) => name,
            SlotArg::Source(..) => "",
        }
    }

    /// The refusal of a command whose `side` (`target`, `source`) has none of these slots.
    pub(crate) fn missing(&self, side: &str) -> Fail {
        match self {
            SlotArg::Range(name) | SlotArg::Source(_, Some(name)) => {
                Fail(tr!(&format!("commands.item.{side}.no_such_slot"), name.clone()))
            }
            SlotArg::Source(_, None) => Fail(tr!(&format!("commands.item.{side}.no_such_slot.unnamed"))),
        }
    }
}

/// How a supply goes on after its last stack.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum After {
    Stops,
    StartsAgain,
    GivesNothing,
}

/// The stacks a command gives out, one per slot chosen.
pub(super) struct Supply<'a> {
    pub items: &'a [Stack],
    pub after: After,
    pub at: usize,
}

impl Supply<'_> {
    fn has_next(&self) -> bool {
        match self.after {
            After::Stops => self.at < self.items.len(),
            After::StartsAgain => !self.items.is_empty(),
            After::GivesNothing => true,
        }
    }

    fn peek(&self) -> Option<Stack> {
        let at = if self.after == After::StartsAgain { self.at % self.items.len().max(1) } else { self.at };
        self.items.get(at).cloned().and_then(filled)
    }

    fn next(&mut self) -> Option<Stack> {
        let next = self.peek();
        self.at += 1;
        next
    }

    /// Goes on to the next stack that is not empty; stays where it is when there is none.
    fn skip_empty(&mut self) -> bool {
        let start = self.at;
        let end = if self.after == After::StartsAgain { start + self.items.len() } else { self.items.len() };
        for at in start..end {
            self.at = at;
            if self.peek().is_some() {
                return true;
            }
        }
        self.at = start;
        false
    }
}

fn filled(s: Stack) -> Option<Stack> {
    (s.count > 0 && s.id != "minecraft:air").then_some(s)
}

/// The stacks a stack holds in one of its components, while a command goes through them.
struct Held {
    key: &'static str,
    list: Vec<Option<Stack>>,
    /// Weight of a bundle.
    weight: Frac,
    changed: bool,
}

impl Held {
    fn of(items: &Items, holder: Option<&Stack>, key: &'static str) -> Held {
        let mut list = holder.map_or_else(Vec::new, |s| held_stacks(s, key));
        let mut weight = Frac::ZERO;
        if key != "minecraft:container" {
            list.retain(Option::is_some);
        }
        if key == "minecraft:bundle_contents" {
            // An impossible weight gives an empty bundle.
            match bundle::contents_weight(items, list.iter().flatten()) {
                Some(w) => weight = w,
                None => list.clear(),
            }
        }
        Held { key, list, weight, changed: false }
    }

    fn is_bundle(&self) -> bool {
        self.key == "minecraft:bundle_contents"
    }

    /// Writes slot `at`; a bundle refuses what it cannot hold.
    fn set(&mut self, items: &Items, at: usize, v: Option<Stack>) -> bool {
        if self.is_bundle() {
            let left = match &self.list[at] {
                Some(old) => bundle::weight_without(items, self.weight, old),
                None => Some(self.weight),
            };
            let new = match &v {
                Some(s) => left.and_then(|w| bundle::weight_with(items, w, s)),
                None => left,
            };
            let Some(new) = new else { return false };
            self.weight = new;
            self.changed = true;
        }
        self.list[at] = v;
        true
    }

    /// Whether a slot can be added at the end.
    fn has_room(&self) -> bool {
        match self.key {
            "minecraft:container" => self.list.len() < 256,
            "minecraft:bundle_contents" => self.weight.is_below_one(),
            _ => self.list.len() < 1024,
        }
    }

    /// The next stack of `supply` in a slot added at the end. Only a container takes an empty one.
    fn add(&mut self, items: &Items, supply: &mut Supply<'_>) -> bool {
        if self.key != "minecraft:container" && !supply.skip_empty() {
            return false;
        }
        if self.is_bundle() {
            let Some(w) = supply.peek().and_then(|s| bundle::weight_with(items, self.weight, &s)) else { return false };
            self.weight = w;
            self.changed = true;
        }
        self.list.push(supply.next());
        true
    }

    /// `holder` with these stacks.
    fn store(self, items: &Items, mut holder: Stack) -> Stack {
        if !self.is_bundle() {
            let air = || Stack { id: "minecraft:air".into(), count: 0, components: None };
            return store_held(items, holder, self.key, self.list.into_iter().map(|s| s.unwrap_or_else(air)).collect());
        }
        let mut list: Vec<Stack> = self.list.into_iter().flatten().collect();
        if self.changed {
            bundle::merge(items, &mut list);
        }
        Bag::of(items, list).store(items, &mut holder);
        holder
    }
}

/// One slot of the walk.
enum Place<'a> {
    /// A slot of an entity, or of a container (`None`).
    World(Option<E>, Slot),
    Held(&'a mut Held, usize),
    /// The slot a holding stack would add at its end.
    New,
}

impl Place<'_> {
    fn get(&self, w: &mut Walk<'_>) -> Option<Stack> {
        match self {
            Place::World(of, slot) => w.sv.command_slot_read_of(*of, *slot, &mut w.view).and_then(filled),
            Place::Held(held, at) => held.list[*at].clone(),
            Place::New => None,
        }
    }

    fn set(&mut self, w: &mut Walk<'_>, v: Option<Stack>) -> bool {
        match self {
            Place::World(of, slot) => w.sv.command_slot_write_of(*of, *slot, v, &mut w.view),
            Place::Held(held, at) => held.set(&w.sv.life.items, *at, v),
            Place::New => false,
        }
    }

    /// The stack of the slot after a change of what it holds: it never left the slot, which has
    /// nothing to accept and makes no sound.
    fn changed_inside(&mut self, w: &mut Walk<'_>, v: Stack) {
        match self {
            Place::World(of, slot) => w.sv.command_slot_rewrite(*of, *slot, v, &mut w.view),
            Place::Held(held, at) => held.list[*at] = Some(v),
            Place::New => {}
        }
    }
}

/// Whether a slot is chosen; asked once for each slot, in order.
type Choose<'c> = dyn FnMut(&mut Walk<'_>, &mut Place<'_>) -> bool + 'c;

/// What a command does with the slots chosen.
trait Act {
    fn on(&mut self, w: &mut Walk<'_>, place: &mut Place<'_>);

    /// Whether the slots left in the row are passed over, without being offered.
    fn is_over(&self) -> bool {
        false
    }

    /// Whether a holding stack is given slots at its end, and the one it is given.
    fn adds(&self) -> bool {
        false
    }
    fn add(&mut self, _w: &Walk<'_>, _held: &mut Held) -> bool {
        false
    }

    /// Whether the stacks gone through are written back.
    fn writes(&self) -> bool {
        true
    }
}

/// Writes the stacks of a supply.
struct Put<'a> {
    supply: Supply<'a>,
    written: i32,
}

impl Act for Put<'_> {
    fn on(&mut self, w: &mut Walk<'_>, place: &mut Place<'_>) {
        let next = self.supply.next();
        self.written += i32::from(place.set(w, next));
    }
    fn is_over(&self) -> bool {
        !self.supply.has_next()
    }
    fn adds(&self) -> bool {
        self.supply.has_next()
    }
    fn add(&mut self, w: &Walk<'_>, held: &mut Held) -> bool {
        let added = held.add(&w.sv.life.items, &mut self.supply);
        self.written += i32::from(added);
        added
    }
}

/// Passes each stack through an item modifier, empty slots included.
struct Change<'a> {
    src: &'a Src,
    modifier: &'a Value,
    written: i32,
}

impl Act for Change<'_> {
    fn on(&mut self, w: &mut Walk<'_>, place: &mut Place<'_>) {
        let old = place.get(w).unwrap_or_else(|| Stack { id: "minecraft:air".into(), count: 0, components: None });
        let new = w.sv.apply_modifier(self.src, self.modifier, old);
        self.written += i32::from(place.set(w, filled(new)));
    }
}

/// Copies of the stacks.
struct Copies(Vec<Option<Stack>>);

impl Act for Copies {
    fn on(&mut self, w: &mut Walk<'_>, place: &mut Place<'_>) {
        let copy = place.get(w);
        self.0.push(copy);
    }
    fn writes(&self) -> bool {
        false
    }
}

/// Number of slots; nothing is read for it (a sealed container keeps its loot).
struct Count(i32);

impl Act for Count {
    fn on(&mut self, _w: &mut Walk<'_>, _place: &mut Place<'_>) {
        self.0 += 1;
    }
    fn writes(&self) -> bool {
        false
    }
}

/// Does `act` on the slots chosen inside each stack.
struct Inside<'a> {
    key: &'static str,
    choose: &'a mut Choose<'a>,
    act: &'a mut (dyn Act + 'a),
}

impl Act for Inside<'_> {
    fn on(&mut self, w: &mut Walk<'_>, place: &mut Place<'_>) {
        let holder = place.get(w);
        let mut held = Held::of(&w.sv.life.items, holder.as_ref(), self.key);
        for at in 0..held.list.len() {
            if self.act.is_over() {
                break;
            }
            let mut place = Place::Held(&mut held, at);
            if (self.choose)(w, &mut place) {
                self.act.on(w, &mut place);
            }
        }
        while self.act.adds()
            && held.has_room()
            && (self.choose)(w, &mut Place::New)
            && self.act.add(w, &mut held)
        {}
        if self.act.writes()
            && let Some(holder) = holder
        {
            let holder = held.store(&w.sv.life.items, holder);
            place.changed_inside(w, holder);
        }
    }
    fn writes(&self) -> bool {
        self.act.writes()
    }
}

struct Walk<'s> {
    sv: &'s mut Server,
    /// The entity or the container the command names.
    owner: &'s Holder,
    /// The entity that runs the command.
    this: Option<E>,
    view: SlotView,
}

impl Walk<'_> {
    /// Does `act` on the slots of `source` that `choose` keeps.
    fn go(&mut self, source: &Value, choose: &mut Choose<'_>, act: &mut dyn Act) {
        match source {
            Value::String(id) => {
                let members = match id.strip_prefix('#') {
                    Some(tag) => self.sv.life.pack.tag("slot_source", tag).to_vec(),
                    None => vec![id.clone()],
                };
                for id in members {
                    if let Some(named) = self.sv.life.pack.enter("slot_source", &id) {
                        self.go(&named, choose, act);
                    }
                }
            }
            Value::Array(terms) => terms.iter().for_each(|term| self.go(term, choose, act)),
            _ => match source["type"].as_str().unwrap_or("").trim_start_matches("minecraft:") {
                "group" => self.go(&source["terms"], choose, act),
                "slot_range" => self.row(source, choose, act),
                // The slot meets the innermost of the filters and limits first.
                "filtered" => {
                    let filter = &source["item_filter"];
                    let mut kept = |w: &mut Walk<'_>, place: &mut Place<'_>| {
                        let stack = place.get(w);
                        w.sv.p_item(filter, stack.as_ref()) && choose(w, place)
                    };
                    self.go(&source["slot_source"], &mut kept, act);
                }
                "limit_slots" => {
                    let mut left = whole(&source["limit"]).unwrap_or(0);
                    let mut kept = |w: &mut Walk<'_>, place: &mut Place<'_>| {
                        left -= 1;
                        left >= 0 && choose(w, place)
                    };
                    self.go(&source["slot_source"], &mut kept, act);
                }
                "contents" => {
                    let key = args::id(source["component"].as_str().unwrap_or(""));
                    if let Some(key) = HOLDERS.into_iter().find(|k| *k == key) {
                        let mut inside = Inside { key, choose, act };
                        self.go(&source["slot_source"], &mut |_: &mut Walk<'_>, _: &mut Place<'_>| true, &mut inside);
                    }
                }
                _ => {}
            },
        }
    }

    /// The slots of the entity or the container of the command, or of the entity that runs it.
    fn row(&mut self, source: &Value, choose: &mut Choose<'_>, act: &mut dyn Act) {
        let range = source["slots"].as_str().unwrap_or("");
        let slots = match (source["source"].as_str().unwrap_or("container"), self.this) {
            ("container", _) => self.sv.holder_slots(self.owner, range),
            ("this", Some(e)) => vec![(Some(e), self.sv.entity_slot_range(e, range))],
            _ => Vec::new(),
        };
        for (of, slot) in slots.into_iter().flat_map(|(of, slots)| slots.into_iter().map(move |s| (of, s))) {
            if act.is_over() {
                break;
            }
            let mut place = Place::World(of, slot);
            if choose(self, &mut place) {
                act.on(self, &mut place);
            }
        }
    }
}

impl Server {
    /// The slots argument `text` of a command.
    pub(crate) fn slot_arg(&self, text: &str) -> Result<SlotArg, Fail> {
        let t = text.trim();
        if rc_commands::args::slot_count(t).is_some() {
            return Ok(SlotArg::Range(t.to_owned()));
        }
        let unread = || Fail(tr!("argument.resource_or_id.failed_to_parse", t.to_owned()));
        if t.starts_with(['{', '[']) {
            let source = nbt_to_json(&snbt::parse(t).map_err(|_| unread())?);
            self.check_source(&source, &unread)?;
            return Ok(SlotArg::Source(source, None));
        }
        let id = args::id(t);
        if self.life.pack.get("slot_source", &id).is_none() {
            return Err(unread());
        }
        let source = Value::String(id.clone());
        self.check_source(&source, &unread)?;
        Ok(SlotArg::Source(source, Some(id)))
    }

    /// A source that is badly written (`unread`), or that reads what a command does not give, is refused
    /// before anything moves: taken for a source without slots, `item override` would empty its target.
    fn check_source(&self, source: &Value, unread: &dyn Fn() -> Fail) -> Result<(), Fail> {
        let inner = || self.check_source(&source["slot_source"], unread);
        let written = |good: bool| if good { Ok(()) } else { Err(unread()) };
        match source {
            Value::String(id) => {
                let members = match id.strip_prefix('#') {
                    Some(tag) => self.life.pack.tag("slot_source", tag).to_vec(),
                    None => vec![id.clone()],
                };
                members.iter().try_for_each(|id| {
                    self.check_source(&*self.life.pack.enter("slot_source", id).ok_or_else(unread)?, unread)
                })
            }
            Value::Array(terms) => terms.iter().try_for_each(|term| self.check_source(term, unread)),
            _ => match source["type"].as_str().unwrap_or("").trim_start_matches("minecraft:") {
                "empty" => Ok(()),
                "group" => self.check_source(&source["terms"], unread),
                "slot_range" => {
                    written(source["slots"].as_str().is_some_and(|s| rc_commands::args::slot_count(s).is_some()))?;
                    match &source["source"] {
                        Value::Null => Ok(()),
                        Value::String(s) if s == "container" || s == "this" => Ok(()),
                        _ => Err(Fail(tr!("argument.resource.validation_failed"))),
                    }
                }
                "filtered" => written(source["item_filter"].is_object()).and_then(|()| inner()),
                "limit_slots" => written(whole(&source["limit"]).is_some_and(|n| n > 0)).and_then(|()| inner()),
                "contents" => {
                    let holds = |key: &str| HOLDERS.contains(&args::id(key).as_str());
                    written(source["component"].as_str().is_some_and(holds)).and_then(|()| inner())
                }
                _ => Err(unread()),
            },
        }
    }

    /// Does `act` on every slot of `source`; number of slots that got through its filters.
    fn slot_source_walk(&mut self, src: &Src, owner: &Holder, source: &Value, act: &mut dyn Act) -> i32 {
        let mut chosen = 0;
        let mut walk = Walk { sv: self, owner, this: src.entity, view: SlotView::default() };
        let mut choose = |_: &mut Walk<'_>, _: &mut Place<'_>| {
            chosen += 1;
            true
        };
        walk.go(source, &mut choose, act);
        chosen
    }

    /// Copies of the stacks in the slots of `source` (`None`: an empty slot), in order.
    pub(super) fn slot_source_copies(&mut self, src: &Src, owner: &Holder, source: &Value) -> Vec<Option<Stack>> {
        let mut copies = Copies(Vec::new());
        self.slot_source_walk(src, owner, source, &mut copies);
        copies.0
    }

    /// Number of slots of `source`.
    pub(super) fn slot_source_len(&mut self, src: &Src, owner: &Holder, source: &Value) -> i32 {
        let mut count = Count(0);
        self.slot_source_walk(src, owner, source, &mut count);
        count.0
    }

    /// Writes `supply` in the slots of `source`: numbers of slots chosen and written.
    pub(super) fn slot_source_put(
        &mut self,
        src: &Src,
        owner: &Holder,
        source: &Value,
        supply: Supply<'_>,
    ) -> (i32, i32) {
        let mut put = Put { supply, written: 0 };
        (self.slot_source_walk(src, owner, source, &mut put), put.written)
    }

    /// Passes the stacks in the slots of `source` through `modifier`: numbers of slots chosen and
    /// written.
    pub(super) fn slot_source_change(
        &mut self,
        src: &Src,
        owner: &Holder,
        source: &Value,
        modifier: &Value,
    ) -> (i32, i32) {
        let mut change = Change { src, modifier, written: 0 };
        (self.slot_source_walk(src, owner, source, &mut change), change.written)
    }
}

#[cfg(test)]
mod tests;
