//! Interaction components of a stack (`docs/specs/interactions.md`, `item-components.md`):
//! network patch first (decoded here), then the item's default components (`rc-data`).

use hashbrown::HashMap;
use std::borrow::Cow;
use std::cell::RefCell;

use rc_data::{BlockSet, Consumable, ItemInfo, Tool, ToolRule, VersionData};
use rc_proto::Reader;
use rc_proto::nbt::Nbt;
use rc_proto::varint::read_varint;
use rc_packets::item::{ItemCodec, ItemStack};

/// Network ids of the components read for the interactions.
#[derive(Default, Clone)]
pub struct UseIds {
    tool: Option<u16>,
    consumable: Option<u16>,
    food: Option<u16>,
    attack_range: Option<u16>,
    min_charge: Option<u16>,
    piercing: Option<u16>,
    kinetic: Option<u16>,
    blocks_attacks: Option<u16>,
    attack_anim: Option<u16>,
    interact_anim: Option<u16>,
    can_break: Option<u16>,
    can_place_on: Option<u16>,
    use_effects: Option<u16>,
    potion_contents: Option<u16>,
    banner_patterns: Option<u16>,
    /// Layout of the component values: skips a block predicate that refuses the block.
    codec: ItemCodec,
}

impl UseIds {
    pub fn new(data: &VersionData) -> Self {
        let names = data.registry("minecraft:data_component_type").map(|r| r.entries.as_slice()).unwrap_or(&[]);
        let id =
            |n: &str| names.iter().position(|e| e == &format!("minecraft:{n}")).and_then(|i| u16::try_from(i).ok());
        UseIds {
            tool: id("tool"),
            consumable: id("consumable"),
            food: id("food"),
            attack_range: id("attack_range"),
            min_charge: id("minimum_attack_charge"),
            piercing: id("piercing_weapon"),
            kinetic: id("kinetic_weapon"),
            blocks_attacks: id("blocks_attacks"),
            attack_anim: id("attack_animation"),
            interact_anim: id("interact_animation"),
            can_break: id("can_break"),
            can_place_on: id("can_place_on"),
            use_effects: id("use_effects"),
            potion_contents: id("potion_contents"),
            banner_patterns: id("banner_patterns"),
            codec: ItemCodec::new(
                names,
                data.registry("minecraft:consume_effect_type").map_or(&[], |r| r.entries.as_slice()),
            ),
        }
    }
}

/// Synchronized block tags (`update_tags`): name → sorted block ids.
#[derive(Default)]
pub struct BlockTags(HashMap<String, Vec<u32>>);

impl BlockTags {
    pub fn set(&mut self, tags: &[(String, Vec<i32>)]) {
        self.0 = tags
            .iter()
            .map(|(n, ids)| {
                let mut v: Vec<u32> = ids.iter().filter_map(|&i| u32::try_from(i).ok()).collect();
                v.sort_unstable();
                (n.clone(), v)
            })
            .collect();
    }

    pub fn contains(&self, tag: &str, block: u32) -> bool {
        self.0.get(tag).is_some_and(|v| v.binary_search(&block).is_ok())
    }

    fn set_has(&self, set: &BlockSet, block: u32) -> bool {
        match set {
            BlockSet::Tag(t) => self.contains(t, block),
            BlockSet::Blocks(b) => b.contains(&block),
        }
    }
}

/// A block the adventure predicates of a stack (`can_break`, `can_place_on`) are tested on.
pub struct TestedBlock<'a> {
    pub state: u32,
    pub pos: [i32; 3],
    /// Data of the block entity at a position as this client knows them, with its id and position;
    /// `None` without a block entity.
    pub block_data: &'a dyn Fn([i32; 3]) -> Option<Nbt>,
    pub memory: &'a RefCell<AdventureMemory>,
}

/// The last block one predicate list was tested on, and its answer.
struct LastBlock {
    component: u16,
    /// Network bytes of the component's value: two stacks carrying the same one share their memory.
    predicates: Box<[u8]>,
    state: u32,
    pos: [i32; 3],
    /// Data of that block then, kept when a predicate that asks for some accepted it.
    data: Option<Nbt>,
    accepted: bool,
}

/// Last block tested by the predicate lists used lately. As in the game, a list answers for a
/// block of the same state as the last one without testing it again (after a data predicate
/// accepted that one, the data must be the same too): a sign refused for its data also gets the
/// next sign of its state refused. The server keeps the same memory (`rc-sim`, `adventure.rs`).
#[derive(Default)]
pub struct AdventureMemory(Vec<LastBlock>);

/// How many predicate lists keep their last block (the oldest is forgotten past it).
const REMEMBERED_LISTS: usize = 16;

/// Data as two blocks are compared: id and data, without the position.
fn without_position(data: Option<Nbt>) -> Option<Nbt> {
    let Some(Nbt::Compound(mut fields)) = data else { return data };
    fields.retain(|(k, _)| !matches!(k.as_str(), "x" | "y" | "z"));
    Some(Nbt::Compound(fields))
}

impl AdventureMemory {
    /// Answer kept for this list if `block` is the same as the last one tested.
    fn answer(&self, component: u16, predicates: &[u8], block: &TestedBlock<'_>) -> Option<bool> {
        let last = self.0.iter().find(|m| m.component == component && *m.predicates == *predicates)?;
        if last.state != block.state {
            return None;
        }
        if last.data.is_none() {
            return Some(last.accepted);
        }
        let then = without_position((block.block_data)(last.pos)).or_else(|| last.data.clone());
        (without_position((block.block_data)(block.pos)) == then).then_some(last.accepted)
    }

    fn remember(&mut self, last: LastBlock) {
        self.0.retain(|m| m.component != last.component || m.predicates != last.predicates);
        if self.0.len() == REMEMBERED_LISTS {
            self.0.remove(0);
        }
        self.0.push(last);
    }
}

/// Component of a stack: removed, patched (network bytes) or default value of the item.
enum Comp<'a> {
    Removed,
    Patched(&'a [u8]),
    Default,
}

fn f32_be(r: &mut Reader<'_>) -> Option<f32> {
    Some(f32::from_be_bytes(r.take_array().ok()?))
}

fn boolean(r: &mut Reader<'_>) -> Option<bool> {
    Some(r.u8().ok()? != 0)
}

/// Set of network references: 0 → named tag, n > 0 → n − 1 ids.
fn ids_or_tag(r: &mut Reader<'_>) -> Option<BlockSet> {
    let n = read_varint(r).ok()?;
    if n == 0 {
        let s = rc_proto::read_str(r, 32767).ok()?;
        return Some(BlockSet::Tag(if s.contains(':') { s.to_owned() } else { format!("minecraft:{s}") }));
    }
    (1..n).map(|_| read_varint(r).ok().and_then(|v| u32::try_from(v).ok())).collect::<Option<_>>().map(BlockSet::Blocks)
}

fn decode_tool(b: &[u8]) -> Option<Tool> {
    let r = &mut Reader::new(b);
    let n = read_varint(r).ok()?;
    let mut rules = Vec::new();
    for _ in 0..n.clamp(0, 256) {
        let blocks = ids_or_tag(r)?;
        let speed = if boolean(r)? { Some(f32_be(r)?) } else { None };
        let correct = if boolean(r)? { Some(boolean(r)?) } else { None };
        rules.push(ToolRule { blocks, speed, correct });
    }
    Some(Tool {
        rules,
        default_speed: f32_be(r)?,
        damage_per_block: read_varint(r).ok()? as u32,
        creative_destroy: boolean(r)?,
    })
}

fn decode_consumable(b: &[u8], sounds: &[String]) -> Option<Consumable> {
    let r = &mut Reader::new(b);
    let seconds = f32_be(r)?;
    let animation = read_varint(r).ok()? as u8;
    // Without a sound (optional since 26.4.1), nothing is heard.
    let sound = match boolean(r)?.then(|| read_varint(r).ok()) {
        None => String::new(),
        Some(None) => return None,
        Some(Some(0)) => {
            let s = rc_proto::read_str(r, 32767).ok()?.to_owned();
            if boolean(r)? {
                f32_be(r)?;
            }
            s
        }
        Some(Some(i)) => sounds.get(i as usize - 1).cloned().unwrap_or_default(),
    };
    Some(Consumable { seconds, animation, sound, particles: boolean(r)? })
}

/// Stack as seen by the interactions.
pub struct ItemView<'a> {
    pub stack: &'a ItemStack,
    pub info: Option<&'a ItemInfo>,
    pub ids: &'a UseIds,
    /// Version data: the `minecraft:sound_event` registry names the sounds referenced by id.
    data: &'a VersionData,
}

impl<'a> ItemView<'a> {
    pub fn new(stack: &'a ItemStack, data: &'a VersionData, ids: &'a UseIds) -> Self {
        ItemView { stack, info: usize::try_from(stack.item).ok().and_then(|i| data.items.get(i)), ids, data }
    }

    /// Names of the sound registry (sounds of a patched component referenced by id).
    fn sounds(&self) -> &'a [String] {
        self.data.registry("minecraft:sound_event").map_or(&[], |r| r.entries.as_slice())
    }

    fn comp(&self, id: Option<u16>) -> Comp<'a> {
        let Some(id) = id else { return Comp::Default };
        if self.stack.removed.contains(&id) {
            return Comp::Removed;
        }
        self.stack.component(id).map_or(Comp::Default, Comp::Patched)
    }

    fn has(&self, id: Option<u16>, default: bool) -> bool {
        match self.comp(id) {
            Comp::Removed => false,
            Comp::Patched(_) => true,
            Comp::Default => default,
        }
    }

    pub fn tool(&self) -> Option<Cow<'a, Tool>> {
        match self.comp(self.ids.tool) {
            Comp::Removed => None,
            Comp::Patched(b) => decode_tool(b).map(Cow::Owned),
            Comp::Default => self.info.and_then(|i| i.tool.as_ref()).map(Cow::Borrowed),
        }
    }

    pub fn consumable(&self) -> Option<Cow<'a, Consumable>> {
        match self.comp(self.ids.consumable) {
            Comp::Removed => None,
            Comp::Patched(b) => decode_consumable(b, self.sounds()).map(Cow::Owned),
            Comp::Default => self.info.and_then(|i| i.consumable.as_ref()).map(Cow::Borrowed),
        }
    }

    /// `food` present: "can always be eaten".
    pub fn food(&self) -> Option<bool> {
        match self.comp(self.ids.food) {
            Comp::Removed => None,
            Comp::Patched(b) => {
                let r = &mut Reader::new(b);
                read_varint(r).ok()?;
                f32_be(r)?;
                boolean(r)
            }
            Comp::Default => self.info.and_then(|i| i.food),
        }
    }

    pub fn attack_range(&self) -> Option<[f32; 6]> {
        match self.comp(self.ids.attack_range) {
            Comp::Removed => None,
            Comp::Patched(b) => {
                let r = &mut Reader::new(b);
                Some([f32_be(r)?, f32_be(r)?, f32_be(r)?, f32_be(r)?, f32_be(r)?, f32_be(r)?])
            }
            Comp::Default => self.info.and_then(|i| i.attack_range),
        }
    }

    pub fn min_attack_charge(&self) -> f32 {
        match self.comp(self.ids.min_charge) {
            Comp::Removed => 0.0,
            Comp::Patched(b) => f32_be(&mut Reader::new(b)).unwrap_or(0.0),
            Comp::Default => self.info.map_or(0.0, |i| i.min_attack_charge),
        }
    }

    pub fn piercing(&self) -> bool {
        self.has(self.ids.piercing, self.info.is_some_and(|i| i.piercing))
    }

    pub fn kinetic(&self) -> bool {
        self.has(self.ids.kinetic, self.info.is_some_and(|i| i.kinetic))
    }

    /// Component present (patch, otherwise list of the item's default components).
    pub(crate) fn present(&self, id: Option<u16>) -> bool {
        self.has(id, id.is_some_and(|i| self.info.is_some_and(|inf| inf.components.contains(&i))))
    }

    /// `banner_patterns` with at least one layer (the water cauldron removes one).
    pub fn banner_has_layers(&self) -> bool {
        match self.comp(self.ids.banner_patterns) {
            Comp::Patched(b) => read_varint(&mut Reader::new(b)).is_ok_and(|n| n > 0),
            _ => false,
        }
    }

    /// Potion id of `potion_contents` (none if absent, empty or removed).
    pub fn potion_id(&self) -> Option<i32> {
        match self.comp(self.ids.potion_contents) {
            Comp::Patched(b) => {
                let r = &mut Reader::new(b);
                (r.u8().ok()? == 1).then(|| read_varint(r).ok()).flatten()
            }
            _ => None,
        }
    }

    pub fn blocks_attacks(&self) -> bool {
        self.has(self.ids.blocks_attacks, self.info.is_some_and(|i| i.blocks_attacks))
    }

    fn anim(&self, id: Option<u16>, default: Option<[u8; 2]>) -> [u8; 2] {
        match self.comp(id) {
            Comp::Removed => [1, 6],
            Comp::Patched(b) => {
                let r = &mut Reader::new(b);
                match (read_varint(r), read_varint(r)) {
                    (Ok(k), Ok(d)) => [k as u8, d.clamp(0, 255) as u8],
                    _ => [1, 6],
                }
            }
            Comp::Default => default.unwrap_or([1, 6]),
        }
    }

    /// Use effects: speed multiplier, sprint allowed.
    pub fn use_effects(&self) -> (f32, bool) {
        let default = self.info.map_or((0.2, false), |i| (i.use_speed, i.use_sprint));
        match self.comp(self.ids.use_effects) {
            Comp::Patched(b) => {
                let r = &mut Reader::new(b);
                match (boolean(r), boolean(r), f32_be(r)) {
                    (Some(sprint), Some(_), Some(speed)) => (speed, sprint),
                    _ => default,
                }
            }
            Comp::Removed => (0.2, false),
            Comp::Default => default,
        }
    }

    /// Attack animation: (kind, duration).
    pub fn attack_anim(&self) -> [u8; 2] {
        self.anim(self.ids.attack_anim, self.info.map(|i| i.attack_anim))
    }

    /// Interaction animation: (kind, duration).
    pub fn interact_anim(&self) -> [u8; 2] {
        self.anim(self.ids.interact_anim, self.info.map(|i| i.interact_anim))
    }

    /// Block predicates (`can_break` / `can_place_on`): at least one predicate accepts the block.
    /// Tested: the block sets, the state properties and the data of the block entity as this client
    /// knows them. The components a predicate may also name are never looked at here, like the game.
    fn predicate(&self, id: Option<u16>, data: &VersionData, tags: &BlockTags, block: &TestedBlock<'_>) -> bool {
        let (Some(component), Comp::Patched(b)) = (id, self.comp(id)) else { return false };
        if let Some(kept) = block.memory.borrow().answer(component, b, block) {
            return kept;
        }
        let answer = self.first_accepting(b, data, tags, block);
        let (accepted, asks_data) = (answer.is_some(), answer == Some(true));
        block.memory.borrow_mut().remember(LastBlock {
            component,
            predicates: b.into(),
            state: block.state,
            pos: block.pos,
            data: if asks_data { without_position((block.block_data)(block.pos)) } else { None },
            accepted,
        });
        accepted
    }

    /// Whether the first predicate of the list `b` that accepts the block asks for block data;
    /// `None` when they all refuse it.
    fn first_accepting(&self, b: &[u8], data: &VersionData, tags: &BlockTags, block: &TestedBlock<'_>) -> Option<bool> {
        let r = &mut Reader::new(b);
        let n = read_varint(r).ok()?;
        for _ in 0..n {
            match one_predicate(&mut r.clone(), data, tags, block)? {
                (true, asks_data) => return Some(asks_data),
                // Refused: the next one starts after everything this one carries, tested or not.
                (false, _) => self.ids.codec.skip_block_predicate(r).ok()?,
            }
        }
        None
    }

    pub fn can_break(&self, data: &VersionData, tags: &BlockTags, block: &TestedBlock<'_>) -> bool {
        self.predicate(self.ids.can_break, data, tags, block)
    }

    pub fn can_place_on(&self, data: &VersionData, tags: &BlockTags, block: &TestedBlock<'_>) -> bool {
        self.predicate(self.ids.can_place_on, data, tags, block)
    }
}

/// One block predicate: whether it accepts the block, and whether it asks for block data. Its
/// components are left unread; `None` if the bytes cannot be read (the rest is then abandoned).
fn one_predicate(
    r: &mut Reader<'_>,
    data: &VersionData,
    tags: &BlockTags,
    tested: &TestedBlock<'_>,
) -> Option<(bool, bool)> {
    let state = data.state(tested.state);
    let block = state.map_or(u32::MAX, |s| u32::from(s.block));
    let mut ok = true;
    if boolean(r)? {
        let set = ids_or_tag(r)?;
        ok &= tags.set_has(&set, block);
    }
    if boolean(r)? {
        let owner = state.and_then(|s| data.blocks.get(s.block as usize));
        let n = read_varint(r).ok()?;
        for _ in 0..n {
            let name = rc_proto::read_str(r, 32767).ok()?;
            let value = data.state_properties(tested.state).find(|p| p.0 == name).map(|p| p.1);
            // Values compared in the game's order (numbers, false before true, directions, listed
            // order); one the property does not have never matches.
            let values = owner
                .and_then(|b| b.properties.iter().map(|&p| &data.properties[p as usize]).find(|p| p.name == name))
                .map_or(&[][..], |p| p.values.as_slice());
            let rank = |v: &str| rc_sim::value_rank(values, v);
            let have = value.and_then(rank);
            if boolean(r)? {
                let exact = rc_proto::read_str(r, 32767).ok()?;
                ok &= have.is_some() && rank(exact) == have;
            } else {
                let min = if boolean(r)? { Some(rc_proto::read_str(r, 32767).ok()?) } else { None };
                let max = if boolean(r)? { Some(rc_proto::read_str(r, 32767).ok()?) } else { None };
                ok &= have.is_some_and(|v| {
                    min.is_none_or(|m| rank(m).is_some_and(|m| v >= m))
                        && max.is_none_or(|m| rank(m).is_some_and(|m| v <= m))
                });
            }
        }
    }
    let asks_data = boolean(r)?;
    if asks_data && ok {
        let wanted = rc_proto::nbt::read(r).ok()??;
        ok = (tested.block_data)(tested.pos).is_some_and(|have| rc_sim::commands::select::nbt_matches(&wanted, &have));
    }
    Some((ok, asks_data))
}

/// Tool speed and "correct" for a block (`interactions.md` § 1.2).
pub fn tool_speed(tool: Option<&Tool>, tags: &BlockTags, block: u32) -> (f32, bool) {
    let Some(t) = tool else { return (1.0, false) };
    let speed = t
        .rules
        .iter()
        .find(|r| r.speed.is_some() && tags.set_has(&r.blocks, block))
        .and_then(|r| r.speed)
        .unwrap_or(t.default_speed);
    let correct = t
        .rules
        .iter()
        .find(|r| r.correct.is_some() && tags.set_has(&r.blocks, block))
        .and_then(|r| r.correct)
        .unwrap_or(false);
    (speed, correct)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn network_tool_decodes() {
        // One rule: tag "mineable/pickaxe", speed 8, correct; default 1, 1 damage, creative.
        let mut b = vec![1, 0];
        let tag = b"minecraft:mineable/pickaxe";
        b.push(tag.len() as u8);
        b.extend_from_slice(tag);
        b.push(1);
        b.extend_from_slice(&8f32.to_be_bytes());
        b.extend_from_slice(&[1, 1]);
        b.extend_from_slice(&1f32.to_be_bytes());
        b.extend_from_slice(&[1, 1]);
        let t = decode_tool(&b).unwrap();
        assert_eq!(t.rules.len(), 1);
        assert_eq!(t.rules[0].speed, Some(8.0));
        assert_eq!(t.rules[0].correct, Some(true));
        let mut tags = BlockTags::default();
        tags.set(&[("minecraft:mineable/pickaxe".into(), vec![1, 5])]);
        assert_eq!(tool_speed(Some(&t), &tags, 1), (8.0, true));
        assert_eq!(tool_speed(Some(&t), &tags, 2), (1.0, false));
        assert_eq!(tool_speed(None, &tags, 1), (1.0, false));
    }

    /// Two alternatives, the first with block data, an exact component and a component predicate: a
    /// block it refuses is still offered to the second.
    #[test]
    fn block_predicate_after_a_refused_one_is_tested() {
        let Some(data) = rc_testdata::version_data() else { return };
        let ids = UseIds::new(&data);
        let block = |name: &str| data.block_named(name).expect("block").default_state;
        let set = |out: &mut Vec<u8>, state: u32| {
            // Present, one direct reference.
            out.extend_from_slice(&[1, 2]);
            rc_proto::varint::write_varint(out, i32::from(data.state(state).expect("state").block));
        };
        let (chest, stone, dirt) = (block("minecraft:chest"), block("minecraft:stone"), block("minecraft:dirt"));
        let names = &data.registry("minecraft:data_component_type").expect("components").entries;
        let damage = names.iter().position(|n| n == "minecraft:damage").expect("damage component") as i32;
        let empty_compound = [10, 0];
        let mut value = vec![2];
        set(&mut value, chest);
        // No property; block data; one exact component (damage 5); one component predicate.
        value.extend_from_slice(&[0, 1]);
        value.extend_from_slice(&empty_compound);
        value.push(1);
        rc_proto::varint::write_varint(&mut value, damage);
        value.extend_from_slice(&[5, 1, 1, 0]);
        value.extend_from_slice(&empty_compound);
        set(&mut value, stone);
        value.extend_from_slice(&[0, 0, 0, 0]);
        let mut whole = Reader::new(&value);
        read_varint(&mut whole).expect("count");
        for _ in 0..2 {
            ids.codec.skip_block_predicate(&mut whole).expect("predicate");
        }
        assert!(whole.is_empty(), "the test's bytes are one component value");

        let stack = ItemStack {
            item: 0,
            count: 1,
            added: vec![
                (ids.can_break.expect("can_break component"), value.clone().into_boxed_slice()),
                (ids.can_place_on.expect("can_place_on component"), value.into_boxed_slice()),
            ],
            removed: Vec::new(),
        };
        let (view, tags) = (ItemView::new(&stack, &data, &ids), BlockTags::default());
        let memory = RefCell::new(AdventureMemory::default());
        for (state, accepted) in [(chest, true), (stone, true), (dirt, false)] {
            let block_data = |_: [i32; 3]| (state == chest).then(|| Nbt::Compound(Vec::new()));
            let block = TestedBlock { state, pos: [0; 3], block_data: &block_data, memory: &memory };
            assert_eq!(view.can_break(&data, &tags, &block), accepted, "state {state}");
            assert_eq!(view.can_place_on(&data, &tags, &block), accepted, "state {state}");
        }
    }

    /// Network bytes of a `can_break` list of one predicate: `block`, the properties and the data
    /// given (written by the caller), one exact component `custom_name` when `named`.
    fn one_block_predicate(data: &VersionData, block: &str, props: &[u8], nbt: &[u8], named: bool) -> Vec<u8> {
        let mut out = vec![1, 1, 2];
        let state = data.block_named(block).expect("block").default_state;
        rc_proto::varint::write_varint(&mut out, i32::from(data.state(state).expect("state").block));
        for part in [props, nbt] {
            out.push(u8::from(!part.is_empty()));
            out.extend_from_slice(part);
        }
        if named {
            let names = &data.registry("minecraft:data_component_type").expect("components").entries;
            let id = names.iter().position(|n| n == "minecraft:custom_name").expect("custom_name") as i32;
            out.push(1);
            rc_proto::varint::write_varint(&mut out, id);
            // The text "a".
            out.extend_from_slice(&[8, 0, 1, b'a', 0]);
        } else {
            out.extend_from_slice(&[0, 0]);
        }
        out
    }

    /// Whether a stack with this `can_break` value breaks the block, its memory kept in `memory`.
    fn breaks(
        (data, ids): (&VersionData, &UseIds),
        value: &[u8],
        (state, pos): (u32, [i32; 3]),
        block_data: &dyn Fn([i32; 3]) -> Option<Nbt>,
        memory: &RefCell<AdventureMemory>,
    ) -> bool {
        let id = ids.can_break.expect("can_break component");
        let stack = ItemStack { item: 0, count: 1, added: vec![(id, value.into())], removed: Vec::new() };
        let block = TestedBlock { state, pos, block_data, memory };
        ItemView::new(&stack, data, ids).can_break(data, &BlockTags::default(), &block)
    }

    fn sign(waxed: Option<i8>) -> Nbt {
        let mut n = vec![("id".into(), Nbt::String("minecraft:sign".into()))];
        n.extend(waxed.map(|w| ("is_waxed".into(), Nbt::Byte(w))));
        Nbt::Compound(n)
    }

    /// `{is_waxed:1b}` in network form.
    const WAXED: &[u8] = b"\x0a\x01\x00\x08is_waxed\x01\x00";

    /// A predicate asking for block data reads them on the block: an outline and a break only for a
    /// sign that has them. Before, any sign was taken as fitting.
    #[test]
    fn block_predicate_with_block_data_reads_the_block() {
        let Some(data) = rc_testdata::version_data() else { return };
        let ids = UseIds::new(&data);
        let state = data.block_named("minecraft:oak_sign").expect("sign").default_state;
        let value = one_block_predicate(&data, "minecraft:oak_sign", &[], WAXED, false);
        for (known, accepted) in
            [(None, false), (Some(sign(None)), false), (Some(sign(Some(0))), false), (Some(sign(Some(1))), true)]
        {
            let memory = RefCell::new(AdventureMemory::default());
            let seen = breaks((&data, &ids), &value, (state, [0; 3]), &|_| known.clone(), &memory);
            assert_eq!(seen, accepted, "{known:?}");
        }
    }

    /// The components of a predicate are not looked at on this path, like the game.
    #[test]
    fn block_predicate_components_are_ignored() {
        let Some(data) = rc_testdata::version_data() else { return };
        let ids = UseIds::new(&data);
        let state = data.block_named("minecraft:chest").expect("chest").default_state;
        let value = one_block_predicate(&data, "minecraft:chest", &[], &[], true);
        ids.codec.skip_block_predicate(&mut Reader::new(&value[1..])).expect("the test's bytes are one predicate");
        let memory = RefCell::new(AdventureMemory::default());
        assert!(breaks((&data, &ids), &value, (state, [0; 3]), &|_| None, &memory));
    }

    /// Bounds follow the game's order of the values, not the alphabet: a trapdoor facing up to
    /// north (down, up, north, south…). Before, "west" was refused and "east" taken between "down"
    /// and "north".
    #[test]
    fn block_predicate_bounds_follow_the_order_of_the_values() {
        let Some(data) = rc_testdata::version_data() else { return };
        let ids = UseIds::new(&data);
        // One property, `facing`, not an exact value: from "down" to "north".
        let props = b"\x01\x06facing\x00\x01\x04down\x01\x05north";
        let value = one_block_predicate(&data, "minecraft:dispenser", props, &[], false);
        let block =
            data.state(data.block_named("minecraft:dispenser").expect("dispenser").default_state).expect("state").block;
        let memory = RefCell::new(AdventureMemory::default());
        let mut accepted: Vec<String> = (0..data.states.len() as u32)
            .filter(|&s| data.states[s as usize].block == block)
            .filter(|&s| breaks((&data, &ids), &value, (s, [0; 3]), &|_| None, &memory))
            .flat_map(|s| {
                data.state_properties(s).filter(|p| p.0 == "facing").map(|p| p.1.to_owned()).collect::<Vec<_>>()
            })
            .collect();
        accepted.sort_unstable();
        accepted.dedup();
        assert_eq!(accepted, ["down", "north", "up"]);
    }

    /// The last block's answer serves for the next block of its state, like the game: a sign that
    /// fits is refused right after one that did not, until another block is tested; after an
    /// accepted one, the data are compared again.
    #[test]
    fn block_predicate_remembers_the_last_block() {
        let Some(data) = rc_testdata::version_data() else { return };
        let ids = UseIds::new(&data);
        let state = |b: &str| data.block_named(b).expect("block").default_state;
        let (oak, stone) = (state("minecraft:oak_sign"), state("minecraft:stone"));
        let value = one_block_predicate(&data, "minecraft:oak_sign", &[], WAXED, false);
        let memory = RefCell::new(AdventureMemory::default());
        let (waxed, bare, dirt) = ([1, 0, 0], [2, 0, 0], [3, 0, 0]);
        let known = |p: [i32; 3]| (p != dirt).then(|| sign(Some(i8::from(p == waxed))));
        let test = |s: u32, p: [i32; 3]| breaks((&data, &ids), &value, (s, p), &known, &memory);
        assert!(!test(oak, bare), "not waxed");
        assert!(!test(oak, waxed), "same state: the answer kept");
        assert!(!test(stone, dirt), "another block");
        assert!(test(oak, waxed), "tested again");
        assert!(!test(oak, bare), "accepted for its data: compared again");
    }

    /// A patched `consumable` naming its sound by registry id reads the name in the version data
    /// (no copy of the 1,700-entry sound registry kept beside the component ids).
    #[test]
    fn patched_consumable_names_its_sound_from_the_registry() {
        let Some(data) = rc_testdata::version_data() else { return };
        let ids = UseIds::new(&data);
        let sounds = &data.registry("minecraft:sound_event").expect("sound registry").entries;
        let eat = sounds.iter().position(|s| s == "minecraft:entity.generic.eat").expect("eating sound");
        // 1.6 s, animation 1, a sound, its id + 1 (registry reference), particles.
        let mut value = 1.6f32.to_be_bytes().to_vec();
        value.extend([1, 1]);
        rc_proto::varint::write_varint(&mut value, eat as i32 + 1);
        value.push(1);
        let read = |value: Vec<u8>| {
            let stack = ItemStack {
                item: 0,
                count: 1,
                added: vec![(ids.consumable.expect("consumable component"), value.into_boxed_slice())],
                removed: Vec::new(),
            };
            ItemView::new(&stack, &data, &ids).consumable().expect("patched consumable").into_owned()
        };
        let c = read(value);
        assert_eq!(c.sound, "minecraft:entity.generic.eat");
        assert_eq!((c.seconds, c.animation, c.particles), (1.6, 1, true));
        // Drunk in one second, without a sound nor particles.
        let c = read([&1.0f32.to_be_bytes()[..], &[2, 0, 0]].concat());
        assert_eq!((c.seconds, c.animation, c.sound.as_str(), c.particles), (1.0, 2, "", false));
    }
}
