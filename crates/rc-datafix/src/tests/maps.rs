//! The map of nested data against the one of the game's own conversion, at every step from 99 to
//! the current version, and the walk over the layouts of old versions.

use std::collections::BTreeSet;

use super::snbt::{nbt, show};
use crate::kind::Kind;
use crate::map::{self, Layouts, Node, Schema};
use crate::{CURRENT_VERSION, SavedData, walk};

/// Steps (version, step) with the layout in force from each.
type Steps = &'static [(i32, i32, &'static str)];

/// The layout of every kind, as [`digest`] shortens it, from each step (version, step) that
/// changes it until the next one listed. A kind that the game does not know from the start begins
/// at its first step.
///
/// Taken from the official converter, not from our map: `oracle.py dump <version>[.<step>]` prints
/// the layouts in force at a step. Where the test fails, compare that with the layout it prints.
/// The converter's print does not say which identifiers are completed with their namespace (`~`):
/// that comes from reading the game.
#[rustfmt::skip]
const LAYOUTS: &[(Kind, Steps)] = &[
    (Kind::Level, &[
        (99, 0, "{&LevelSummary, CustomBossEvents?: {*=> {Name?: TextComponent}}}"), (4771, 0, "LevelSummary"),
    ]),
    (Kind::LevelSummary, &[(99, 0, "any")]),
    (Kind::Player, &[
        (99, 0, "{EnderItems?: [ItemStack], Inventory?: [ItemStack]}"), (135, 0, "#741ca733"), (1022, 0, "#9d0a0208"),
        (4312, 0, "#44044e73"),
    ]),
    (Kind::Chunk, &[
        (99, 0, "#cde07b35"), (1451, 1, "#8a37b386"), (1466, 0, "#5cde65d5"), (2832, 0, "#204a8b0a"),
        (2842, 0, "#0c543390"), (5116, 0, "#f42dfc4f"), (5123, 0, "#dd88d6d8"),
    ]),
    (Kind::EntityChunk, &[(99, 0, "{Entities?: [EntityTree]}")]),
    (Kind::PoiChunk, &[(99, 0, "any")]),
    (Kind::Hotbar, &[(1022, 0, "{*=> [ItemStack]}")]),
    (Kind::Structure, &[(99, 0, "#3cf27564")]),
    (Kind::Stats, &[(99, 0, "any"), (1451, 6, "#e4f91f79")]),
    (Kind::Advancements, &[(1125, 0, "#375efd10")]),
    (Kind::Options, &[(99, 0, "any")]),
    (Kind::DebugProfile, &[(99, 0, "any")]),
    (Kind::SavedData(SavedData::CommandStorage), &[(99, 0, "any")]),
    (Kind::SavedData(SavedData::CustomBossEvents), &[(99, 0, "{data?: {*=> {Name?: TextComponent}}}")]),
    (Kind::SavedData(SavedData::EnderDragonFight), &[(99, 0, "any")]),
    (Kind::SavedData(SavedData::GameRules), &[(99, 0, "any")]),
    (Kind::SavedData(SavedData::Tickets), &[(99, 0, "any")]),
    (Kind::SavedData(SavedData::MapData), &[
        (99, 0, "{data?: {banners?: [{Name?: TextComponent}]}}"),
        (3813, 0, "{data?: {banners?: [{name?: TextComponent}]}}"),
    ]),
    (Kind::SavedData(SavedData::MapIndex), &[(99, 0, "any")]),
    (Kind::SavedData(SavedData::Raids), &[(99, 0, "any")]),
    (Kind::SavedData(SavedData::RandomSequences), &[(99, 0, "any")]),
    (Kind::SavedData(SavedData::ScheduledEvents), &[(99, 0, "any")]),
    (Kind::SavedData(SavedData::Scoreboard), &[(99, 0, "#c04240ba")]),
    (Kind::SavedData(SavedData::Stopwatches), &[(99, 0, "any")]),
    (Kind::SavedData(SavedData::StructureFeatureIndices), &[(99, 0, "{data?: {Features?: {*=> StructureFeature}}}")]),
    (Kind::SavedData(SavedData::WanderingTrader), &[(99, 0, "any")]),
    (Kind::SavedData(SavedData::Weather), &[(99, 0, "any")]),
    (Kind::SavedData(SavedData::WorldBorder), &[(99, 0, "any")]),
    (Kind::SavedData(SavedData::WorldClocks), &[(99, 0, "any")]),
    (Kind::SavedData(SavedData::WorldGenSettings), &[(99, 0, "{data: WorldGenSettings}")]),
    (Kind::EntityTree, &[
        (99, 0, "{&Entity, Riding?: EntityTree}"), (135, 0, "{&Entity, Passengers?: [EntityTree]}"),
    ]),
    (Kind::Entity, &[
        (99, 0, "#7d1809f4"), (107, 0, "#860d9bde"), (143, 0, "#7f5eee47"), (501, 0, "#6f0d1895"),
        (700, 0, "#fbfd770a"), (701, 0, "#20b87e33"), (702, 0, "#56083b88"), (703, 0, "#3cb7b915"),
        (705, 0, "#5cc586d9"), (1451, 3, "#3328e39d"), (1458, 0, "#e1f3f4e4"), (1470, 0, "#30a33764"),
        (1483, 0, "#ea59db3b"), (1486, 0, "#6bccac75"), (1510, 0, "#f90a4c2b"), (1800, 0, "#f43a3017"),
        (1801, 0, "#bc679ee3"), (1904, 0, "#ed1fb9eb"), (1928, 0, "#4b24e2c1"), (1929, 0, "#8879a0f5"),
        (1931, 0, "#091e5bca"), (2100, 0, "#e0239029"), (2502, 0, "#8190781c"), (2505, 0, "#055b9a55"),
        (2509, 0, "#6f9df4cb"), (2511, 1, "#d4de9273"), (2519, 0, "#77419d90"), (2522, 0, "#b4c46bf3"),
        (2568, 0, "#a301e36b"), (2571, 0, "#8c65d006"), (2686, 0, "#6324e1a7"), (2688, 0, "#38197213"),
        (2707, 0, "#75f9209f"), (3078, 0, "#25c771d8"), (3081, 0, "#62e5ddc4"), (3082, 0, "#ce213126"),
        (3083, 0, "#d552f950"), (3203, 0, "#7998bed2"), (3325, 0, "#8d11b721"), (3326, 0, "#176a452e"),
        (3328, 0, "#225c8916"), (3683, 0, "#dcfd9b94"), (3685, 0, "#a834fb93"), (3689, 0, "#9303417e"),
        (3799, 0, "#3b69760d"), (3808, 0, "#0dd29729"), (3808, 1, "#ffcc2f5f"), (3808, 2, "#3933dfc9"),
        (3816, 0, "#1f89bf39"), (3825, 0, "#8a177777"), (3938, 0, "#65ce93df"), (4067, 0, "#98bcb8af"),
        (4070, 0, "#38d9d415"), (4071, 0, "#36ea29aa"), (4300, 0, "#a0a4873c"), (4306, 0, "#4baba100"),
        (4420, 0, "#6bf68b00"), (4421, 0, "#13a89e1c"), (4531, 0, "#9312f756"), (4543, 0, "#bd030222"),
        (4648, 0, "#e7919619"), (4656, 0, "#101bbc3e"), (4881, 0, "#70a682f3"), (4997, 0, "#a30f60a9"),
        (5000, 0, "#50bbe58e"), (5121, 0, "#f5ca0d64"),
    ]),
    (Kind::EntityEquipment, &[(99, 0, "{Equipment?: [ItemStack]}"), (100, 0, "#67b2853a"), (4301, 0, "#f6e5fb21")]),
    (Kind::BlockEntity, &[
        (99, 0, "#ad04f8be"), (704, 0, "#5699cff7"), (808, 0, "#d61825b1"), (1125, 0, "#0e2c6648"),
        (1451, 0, "#d89a7a66"), (1451, 2, "#2252347d"), (1451, 5, "#e1c41d0f"), (1458, 0, "#9dbe8c25"),
        (1466, 0, "#2511c8f5"), (1481, 0, "#2f00e93f"), (1488, 0, "#d43a94ce"), (1906, 0, "#82b05940"),
        (1909, 0, "#deb3dff7"), (1920, 0, "#de610e16"), (2100, 0, "#5037ad6d"), (2501, 0, "#414951ee"),
        (2684, 0, "#b4375322"), (3076, 0, "#eaedeec8"), (3078, 0, "#66656b77"), (3202, 0, "#71571699"),
        (3204, 0, "#148ae386"), (3327, 0, "#9734b40b"), (3438, 0, "#2d16fa4e"), (3439, 0, "#a374738c"),
        (3439, 1, "#9599346c"), (3448, 0, "#e26c74a8"), (3682, 0, "#dd040b74"), (3689, 0, "#0cb49bf6"),
        (3807, 0, "#3517f00a"), (3818, 0, "#2bee5531"), (4071, 0, "#a022fc04"), (4302, 0, "#aa3274f2"),
        (4532, 0, "#110e37b5"), (4533, 0, "#922d4101"), (4881, 0, "#6628c19d"), (4885, 0, "#bdcdf324"),
        (4996, 1, "#39d7ccb7"),
    ]),
    (Kind::ItemStack, &[
        (99, 0, "#cdf947f1"), (102, 0, "#842f6d17"), (3818, 5, "{components?: DataComponents, id?: ItemName}"),
    ]),
    (Kind::DataComponents, &[
        (99, 0, "any"), (3818, 3, "#edbfc21f"), (4059, 0, "#012e269c"), (4307, 0, "#92d0c5b0"),
        (4996, 0, "#e537661f"),
    ]),
    (Kind::BlockState, &[(99, 0, "any")]),
    (Kind::FlatBlockState, &[(99, 0, "any")]),
    (Kind::VillagerTrade, &[(99, 0, "{buy?: ItemStack, buyB?: ItemStack, sell?: ItemStack}")]),
    (Kind::Particle, &[(99, 0, "text"), (3818, 4, "{block_state?: BlockState, item?: ItemStack}")]),
    (Kind::TextComponent, &[(99, 0, "text"), (4290, 0, "#dcef09d3"), (4292, 0, "#165f37f8")]),
    (Kind::UntaggedSpawner, &[(99, 0, "any"), (106, 0, "#b0a3a471"), (2831, 0, "#320283bc")]),
    (Kind::StructureFeature, &[(99, 0, "any")]),
    (Kind::Objective, &[(99, 0, "any"), (1451, 6, "#e8f0a64f")]),
    (Kind::Team, &[(99, 0, "#4c3fd1bc")]),
    (Kind::WorldGenSettings, &[(99, 0, "any"), (2551, 0, "#284aef32"), (2832, 0, "#8757f825")]),
    (Kind::BlockName, &[(99, 0, "(number | id)"), (1451, 4, "id")]),
    (Kind::ItemName, &[(99, 0, "id")]),
    (Kind::EntityName, &[(99, 0, "id")]),
    (Kind::GameEventName, &[(2684, 0, "id")]),
    (Kind::FluidName, &[(5123, 0, "id")]),
    (Kind::Biome, &[(1125, 0, "id")]),
    (Kind::Recipe, &[(1022, 0, "id")]),
    (Kind::MultiNoiseParameterList, &[(2832, 0, "id")]),
];

/// Our map is the game's. Layouts change at the steps listed only, so each of these steps and the
/// moment before it say everything.
#[test]
fn layouts_are_the_games_at_every_step() {
    let steps = LAYOUTS.iter().flat_map(|(_, steps)| steps.iter().map(|&(version, step, _)| version * 10 + step));
    let mut keys: BTreeSet<i32> = steps.flat_map(|key| [key - 1, key]).collect();
    keys.insert(Schema::after_version(CURRENT_VERSION).0);
    for key in keys {
        for &(kind, steps) in LAYOUTS {
            let in_force = steps.iter().rfind(|&&(version, step, _)| version * 10 + step <= key);
            let Some(&(.., expected)) = in_force else { continue };
            let ours = layout(map::shape(kind, Schema(key)), Schema(key));
            assert_eq!(digest(&ours), expected, "{kind:?} at step {}.{}: {ours}", key / 10, key % 10);
        }
    }
}

/// A short layout as it is, a longer one by its fingerprint (32-bit FNV-1a).
fn digest(layout: &str) -> String {
    if layout.len() <= 64 {
        return layout.to_owned();
    }
    let hash = layout.bytes().fold(0x811c_9dc5_u32, |hash, byte| (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193));
    format!("#{hash:08x}")
}

/// A layout as a text that does not depend on how our constants are cut. A compound lists its
/// fields in alphabetical order, with `?` after an optional one and `&` before what it is besides;
/// `=>` stands between the keys and the values of a table, and `<>` hold the cases of a choice,
/// after its key field, itself followed by `~` when it is an identifier.
fn layout(node: Node, schema: Schema) -> String {
    let of = |inner: &Node| layout(*inner, schema);
    match node {
        Node::Of(kind) => format!("{kind:?}"),
        Node::List(inner) => format!("[{}]", of(inner)),
        Node::Values(inner) => format!("{{*=> {}}}", of(inner)),
        Node::KeysOf(kind, inner) => format!("{{{kind:?}=> {}}}", of(inner)),
        Node::NamespacedKeys(inner) => format!("{{id=> {}}}", of(inner)),
        Node::Fields(_) | Node::Required(_) | Node::All(_) => format!("{{{}}}", sorted(parts(node, schema))),
        Node::Either(options) => format!("({})", options.iter().map(of).collect::<Vec<_>>().join(" | ")),
        Node::Choice { key, namespaced, cases, plain } => {
            let mut ids: Vec<&str> = cases.iter().map(|case| case.id).collect();
            ids.dedup();
            ids.extend(plain);
            let known = ids.into_iter().filter_map(|id| {
                let node = map::choice(id, namespaced, cases, plain, schema)?;
                Some(format!("{id}: {}", of(&node)))
            });
            format!("{key}{}<{}>", if namespaced { "~" } else { "" }, sorted(known.collect()))
        }
        Node::Text => "text".to_owned(),
        Node::Number => "number".to_owned(),
        Node::Namespaced => "id".to_owned(),
        Node::Plain => "any".to_owned(),
    }
}

/// What a compound holds, all its descriptions together.
fn parts(node: Node, schema: Schema) -> Vec<String> {
    match node {
        Node::All(descriptions) => descriptions.iter().flat_map(|part| parts(*part, schema)).collect(),
        Node::Fields(fields) => {
            fields.iter().map(|(name, inner)| format!("{name}?: {}", layout(*inner, schema))).collect()
        }
        Node::Required(fields) => {
            fields.iter().map(|(name, inner)| format!("{name}: {}", layout(*inner, schema))).collect()
        }
        _ => vec![format!("&{}", layout(node, schema))],
    }
}

fn sorted(mut parts: Vec<String>) -> String {
    parts.sort_unstable();
    parts.join(", ")
}

/// The walk finds the item stacks of an old chunk where each version puts them, innermost first,
/// and none where the version puts nothing or in an entity it does not know.
#[test]
fn item_stacks_are_reached_in_old_chunks() {
    for (version, chunk, expected) in [
        // Numeric items, raw identifiers, the vehicle inside its rider.
        (
            99,
            r#"{Level: {
                Entities: [{id: "Zombie", Equipment: [{id: 1s}], ArmorItems: [{id: 9s}],
                    Riding: {id: "MinecartChest", Items: [{id: 2s}]}}],
                TileEntities: [{id: "Trap", Items: [{id: 3s}]}, {id: "minecraft:dispenser", Items: [{id: 9s}]}]}}"#,
            "2 1 3",
        ),
        // Stacks in a stack's tag, whose block entity takes its name from the item.
        (
            1460,
            r#"{Level: {
                Entities: [{id: "horse", ArmorItem: {id: "a"}, HandItems: [{id: "b"}],
                    Passengers: [{id: "commandblock_minecart", ArmorItems: [{id: "c"}], Items: [{id: "none"}]}]}],
                TileEntities: [{id: "chest", Items: [{id: "chest", tag: {BlockEntityTag: {Items: [{id: "d"}]}}}]},
                    {id: "mob_spawner", SpawnData: {id: "item", Item: {id: "e"}}}, {id: "barrel", Items: [{id: "none"}]}]}}"#,
            r#""minecraft:c" "minecraft:b" "minecraft:a" "minecraft:d" "minecraft:chest" "minecraft:e""#,
        ),
        // No `Level` any more; components, among them one that is gone since.
        (
            4000,
            r#"{entities: [{id: "llama", ArmorItems: [{id: "a"}], SaddleItem: {id: "b"}, DecorItem: {id: "none"}}],
                block_entities: [{id: "beehive", bees: [{entity_data: {id: "item", Item:
                    {id: "c", components: {"minecraft:food": {using_converts_to: "d"}}}}}]}]}"#,
            r#""minecraft:a" "minecraft:b" "minecraft:d" "minecraft:c""#,
        ),
    ] {
        let layouts = Layouts::of(Schema::of_version(version));
        let mut chunk = nbt(chunk);
        assert!(walk::read(Kind::Chunk, &mut chunk, layouts), "a chunk of {version} reads");
        let mut seen = Vec::new();
        let visited = walk::visit(Kind::Chunk, &mut chunk, layouts, &mut |kind, node| {
            if kind == Kind::ItemStack {
                seen.extend(node.get("id").map(show));
            }
            Ok(())
        });
        assert_eq!((visited, seen.join(" ").as_str()), (Ok(()), expected), "chunk of {version}");
    }
}
