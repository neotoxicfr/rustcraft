//! Map of nested data: for each kind, where its value holds data of other kinds, per version.
//!
//! The game describes its saved formats with one schema per version, and a conversion rule reads
//! the data with the schema they are in at that moment, so a rule on item stacks reaches the
//! stacks in a chest inside a minecart inside a chunk. This map is that description, from the
//! oldest data (99) to the current ones: [`until_1451`], then [`from_1456`]. Fields not listed
//! hold nothing the conversion visits and are kept as they are.
//!
//! A step changes the map as a whole, but the data only when the rule that changes their layout
//! has run: [`Layouts`] says which kinds are still in the map before the step.

mod from_1456;
mod stack_names;
mod until_1451;

use std::borrow::Cow;

pub(crate) use stack_names::{block_entity_of_item, entity_of_item};

use crate::kind::Kind;
use crate::walk::namespaced_id;

/// How a value is laid out, as far as the conversion is concerned.
///
/// "Reads" is the game's word: a value reads as a node when it has the form the node describes.
/// An optional field that does not read is put aside (out of the rules' sight, kept as it is);
/// anywhere else, what holds the value does not read either.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Node {
    /// Data of another kind.
    Of(Kind),
    /// A list whose every element is the inner node (a number array is a list of numbers).
    List(&'static Node),
    /// A compound: each listed field, when present, is the given node, or is put aside.
    Fields(&'static [(&'static str, Node)]),
    /// A compound whose listed fields must all be present and read.
    Required(&'static [(&'static str, Node)]),
    /// A compound whose every value is the inner node (keys are free text).
    Values(&'static Node),
    /// A compound whose keys are identifiers of a kind, values the inner node.
    KeysOf(Kind, &'static Node),
    /// A compound whose keys are identifiers of no particular kind, values the inner node.
    NamespacedKeys(&'static Node),
    /// An identifier of no particular kind.
    Namespaced,
    /// A number of any type, turned into an int as it is read.
    Number,
    /// The first alternative that reads. [`Node::Plain`] as the last one keeps a value that reads
    /// as none of the others (a block entity of unknown identifier), unvisited.
    Either(&'static [Node]),
    /// Several descriptions of the same compound.
    All(&'static [Node]),
    /// A compound whose `key` field picks which fields it has among `cases`; `plain` lists the
    /// keys known, at every version, to hold nothing nested. Both are sorted by identifier. With
    /// `namespaced`, the key is an identifier (completed with `minecraft:` when it has no
    /// namespace, and listed here without it); otherwise it is compared as it is written.
    Choice { key: &'static str, namespaced: bool, cases: &'static [Case], plain: &'static [&'static str] },
    /// Plain text.
    Text,
    /// Holds nothing the conversion visits; anything reads.
    Plain,
}

/// What one identifier gives in a [`Node::Choice`], and the versions that know it. The same
/// identifier may come several times, for versions that do not overlap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Case {
    pub(crate) id: &'static str,
    node: Node,
    since: i32,
    until: i32,
}

/// `id` gives the fields of `node` ([`Node::Plain`]: known, nothing nested), at every version
/// unless [`Case::since`] or [`Case::until`] says otherwise.
pub(crate) const fn case(id: &'static str, node: Node) -> Case {
    Case { id, node, since: i32::MIN, until: i32::MAX }
}

impl Case {
    /// Known from the map of `version.step` on.
    pub(crate) const fn since(mut self, version: i32, step: i32) -> Case {
        self.since = version * 10 + step;
        self
    }

    /// No longer known (or known with other fields) from the map of `version.step` on.
    pub(crate) const fn until(mut self, version: i32, step: i32) -> Case {
        self.until = version * 10 + step;
        self
    }

    fn in_force(&self, schema: Schema) -> bool {
        self.since <= schema.0 && schema.0 < self.until
    }
}

/// What `id` gives in a choice, in `schema`; `None` when it is not known there.
pub(crate) fn choice(id: &str, namespaced: bool, cases: &[Case], plain: &[&str], schema: Schema) -> Option<Node> {
    let full: Cow<'_, str>;
    let id = if namespaced {
        full = namespaced_id(id);
        // The one identifier without a namespace is not this name with it.
        full.strip_prefix("minecraft:").filter(|id| *id != "DUMMY").unwrap_or(&full)
    } else {
        id
    };
    let first = cases.partition_point(|c| c.id < id);
    let known = cases[first..].iter().take_while(|c| c.id == id).find(|c| c.in_force(schema)).map(|c| c.node);
    known.or_else(|| plain.binary_search_by(|p| (*p).cmp(id)).is_ok().then_some(Node::Plain))
}

/// The map of a step: a version key (`version * 10 + step`), like the game's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Schema(pub(crate) i32);

impl Schema {
    /// The map data saved at data version `version` are read with. The oldest is the one of 99.
    pub(crate) fn of_version(version: i32) -> Schema {
        Schema(version.max(99).saturating_mul(10))
    }

    /// The map in force once every rule of data version `version` has run, all its steps included.
    pub(crate) fn after_version(version: i32) -> Schema {
        Schema(version.saturating_mul(10).saturating_add(9))
    }

    pub(crate) fn at_least(self, version: i32, step: i32) -> bool {
        self.0 >= version * 10 + step
    }

    /// Item stacks hold `components`, and may be written as their bare identifier; before, they
    /// hold a `tag`, completed as it is read ([`block_entity_of_item`], [`entity_of_item`]).
    pub(crate) fn stacks_have_components(self) -> bool {
        self.at_least(3818, 5)
    }

    /// An objective's criterion is seen by the rules as `CriteriaType: {type, id}`.
    pub(crate) fn criteria_are_unpacked(self) -> bool {
        self.at_least(1451, 6)
    }
}

/// The map the data are in at one moment of the conversion: the one of a step, except for the
/// kinds whose layout a rule of this step has still to change.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Layouts<'a> {
    step: Schema,
    before: Schema,
    pending: &'a [Kind],
    converted: Option<Kind>,
}

impl<'a> Layouts<'a> {
    /// Every kind in the same map.
    pub(crate) fn of(schema: Schema) -> Layouts<'static> {
        Layouts { step: schema, before: schema, pending: &[], converted: None }
    }

    /// Within the step of version key `key`, while the `pending` kinds have not changed yet.
    pub(crate) fn within(key: i32, pending: &'a [Kind]) -> Layouts<'a> {
        Layouts { step: Schema(key), before: Schema(key - 1), pending, converted: None }
    }

    /// What a value holds while a rule on data of `kind` changes it: those are converted already.
    pub(crate) fn once_converted(self, kind: Kind) -> Layouts<'a> {
        Layouts { converted: Some(kind), ..self }
    }

    /// The map data of `kind` are in.
    pub(crate) fn schema(self, kind: Kind) -> Schema {
        if self.pending.contains(&kind) && self.converted != Some(kind) { self.before } else { self.step }
    }
}

// Names both halves of the map use.
const ITEM: Node = Node::Of(Kind::ItemStack);
const ITEMS: Node = Node::List(&ITEM);
const TEXT: Node = Node::Of(Kind::TextComponent);
const TEXTS: Node = Node::List(&TEXT);
const STATE: Node = Node::Of(Kind::BlockState);
const ENTITY_TREE: Node = Node::Of(Kind::EntityTree);
const ENTITY_TREES: Node = Node::List(&ENTITY_TREE);
const BLOCK_ENTITY: Node = Node::Of(Kind::BlockEntity);
const ITEM_NAME: Node = Node::Of(Kind::ItemName);
const BLOCK_NAME: Node = Node::Of(Kind::BlockName);
const ENTITY_NAME: Node = Node::Of(Kind::EntityName);
const BIOME: Node = Node::Of(Kind::Biome);
const FLUID_NAME: Node = Node::Of(Kind::FluidName);
const RECIPE: Node = Node::Of(Kind::Recipe);

/// Where `kind` holds other data, in `schema`.
pub(crate) fn shape(kind: Kind, schema: Schema) -> Node {
    if schema.at_least(1456, 0) { from_1456::shape(kind, schema) } else { until_1451::shape(kind, schema) }
}

/// The field `name` belongs to `kind` in a compound that is data of several kinds at once: an
/// entity with its passengers, with its equipment, with its spawner... Writing one of them out and
/// reading it again leaves the fields of the others as they are.
pub(crate) fn owns(kind: Kind, name: &str) -> bool {
    match kind {
        Kind::Entity => !matches!(name, "Passengers" | "Riding"),
        Kind::EntityEquipment => {
            matches!(name, "equipment" | "Equipment" | "ArmorItems" | "HandItems" | "body_armor_item" | "saddle")
        }
        Kind::UntaggedSpawner => matches!(name, "EntityId" | "SpawnData" | "SpawnPotentials"),
        Kind::LevelSummary => name != "CustomBossEvents",
        _ => true,
    }
}

/// The game knows files of `kind` at `schema`: it refuses to convert those it does not.
pub(crate) fn knows_file(kind: Kind, schema: Schema) -> bool {
    match kind {
        Kind::Hotbar => schema.at_least(1022, 0),
        Kind::Advancements => schema.at_least(1125, 0),
        _ => true,
    }
}

/// Listed fields that a rule moves without its holder being read again, and the step from which
/// the map no longer lists them. The game then writes the old field too, as it was when its
/// holder was last read; ours are kept for that from the moment they are read.
const MOVED_FIELDS: &[(&str, i32, i32)] = &[
    ("Equipment", 100, 0),
    ("Riding", 135, 0),
    ("inTile", 1451, 3),
    ("DisplayTile", 1451, 3),
    ("Block", 1451, 3),
    ("carried", 1451, 3),
    ("Potion", 2511, 1),
    ("shards", 3448, 0),
    ("Trident", 3685, 0),
    ("hoverEvent", 4292, 0),
    ("ArmorItems", 4301, 0),
    ("HandItems", 4301, 0),
    ("body_armor_item", 4301, 0),
    ("saddle", 4301, 0),
    ("Particle", 4420, 0),
];

/// The field `name`, listed by `schema`, leaves its old copy behind when a later rule moves it.
pub(crate) fn leaves_a_copy(name: &str, schema: Schema) -> bool {
    MOVED_FIELDS.iter().any(|&(field, version, step)| field == name && !schema.at_least(version, step))
}

/// Data of kind `target` can lie somewhere inside data of kind `holder` (itself excluded), in
/// `layouts`: what lets a rule skip the files where its kind never occurs.
pub(crate) fn can_hold(holder: Kind, target: Kind, layouts: Layouts<'_>) -> bool {
    let mut seen: Vec<Kind> = Vec::new();
    let mut todo = vec![holder];
    while let Some(kind) = todo.pop() {
        if seen.contains(&kind) {
            continue;
        }
        seen.push(kind);
        let schema = layouts.schema(kind);
        let from = todo.len();
        kinds_in(shape(kind, schema), schema, &mut todo);
        if todo[from..].contains(&target) {
            return true;
        }
    }
    false
}

/// Every kind `node`, of a layout in `schema`, names directly (not through those kinds' own shapes).
fn kinds_in(node: Node, schema: Schema, out: &mut Vec<Kind>) {
    match node {
        Node::Of(kind) => out.push(kind),
        Node::KeysOf(kind, inner) => {
            out.push(kind);
            kinds_in(*inner, schema, out);
        }
        Node::List(inner) | Node::Values(inner) | Node::NamespacedKeys(inner) => kinds_in(*inner, schema, out),
        Node::Fields(fields) | Node::Required(fields) => fields.iter().for_each(|(_, n)| kinds_in(*n, schema, out)),
        Node::Either(nodes) | Node::All(nodes) => nodes.iter().for_each(|n| kinds_in(*n, schema, out)),
        Node::Choice { cases, .. } => {
            cases.iter().filter(|c| c.in_force(schema)).for_each(|c| kinds_in(c.node, schema, out));
        }
        Node::Namespaced | Node::Number | Node::Text | Node::Plain => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BEFORE_AND_AFTER: &[Case] = &[
        case("a", Node::Text).until(200, 0),
        case("a", Node::Number).since(200, 0).until(300, 1),
        case("b", Node::Plain).since(300, 0),
    ];

    /// An identifier is known in the versions its cases give, with the fields of that version.
    #[test]
    fn a_case_is_in_force_between_its_versions() {
        let at = |id: &str, version: i32, step: i32| {
            choice(id, true, BEFORE_AND_AFTER, &["always", "known"], Schema(version * 10 + step))
        };
        assert_eq!((at("a", 199, 7), at("a", 200, 0)), (Some(Node::Text), Some(Node::Number)));
        assert_eq!((at("a", 300, 0), at("a", 300, 1)), (Some(Node::Number), None));
        assert_eq!((at("b", 299, 0), at("minecraft:b", 300, 0)), (None, Some(Node::Plain)));
        assert_eq!((at("known", 0, 0), at("c", 300, 0), at("othermod:a", 0, 0)), (Some(Node::Plain), None, None));
        // Compared as written: an identifier is not completed, nor its prefix taken off.
        let raw = |id: &str| choice(id, false, BEFORE_AND_AFTER, &[], Schema(0));
        assert_eq!((raw("a"), raw("minecraft:a")), (Some(Node::Text), None));
    }

    /// Lookups are binary searches: the lists of every choice, at every step, are sorted.
    #[test]
    fn choices_are_sorted() {
        fn check(node: Node) {
            match node {
                Node::Choice { cases, plain, .. } => {
                    assert!(cases.is_sorted_by_key(|c| c.id), "cases out of order: {cases:?}");
                    assert!(plain.is_sorted(), "identifiers out of order: {plain:?}");
                    cases.iter().for_each(|c| check(c.node));
                }
                Node::List(inner) | Node::Values(inner) | Node::NamespacedKeys(inner) | Node::KeysOf(_, inner) => {
                    check(*inner);
                }
                Node::Fields(fields) | Node::Required(fields) => fields.iter().for_each(|(_, n)| check(*n)),
                Node::Either(nodes) | Node::All(nodes) => nodes.iter().for_each(|n| check(*n)),
                Node::Of(_) | Node::Namespaced | Node::Number | Node::Text | Node::Plain => {}
            }
        }
        let kinds = [
            Kind::Entity,
            Kind::BlockEntity,
            Kind::TextComponent,
            Kind::Objective,
            Kind::WorldGenSettings,
            Kind::DataComponents,
        ];
        for version in (99..=crate::CURRENT_VERSION).rev() {
            for step in 0..8 {
                kinds.iter().for_each(|kind| check(shape(*kind, Schema(version * 10 + step))));
            }
        }
    }

    /// Within a step, a kind keeps the map before it until the rule that changes it has run.
    #[test]
    fn a_pending_kind_is_in_the_map_before_the_step() {
        let pending = [Kind::DataComponents];
        let layouts = Layouts::within(49960, &pending);
        assert_eq!(layouts.schema(Kind::DataComponents), Schema(49959));
        assert_eq!(layouts.schema(Kind::ItemStack), Schema(49960));
        assert_ne!(shape(Kind::DataComponents, Schema(49959)), shape(Kind::DataComponents, Schema(49960)));
    }
}
