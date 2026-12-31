//! Recipe book (`docs/specs/creative-inventory.md` § 9–12): model (known recipes,
//! collections, craftable), display on the left of inventory, crafting table and furnace screens,
//! ghost recipe, placement (`place_recipe`).

use std::borrow::Cow;
use std::rc::Rc;

use hashbrown::{HashMap, HashSet};

use rc_client::recipes::{IdsOrTag, RecipeDisplay, RecipeEntry, RecipeEvent, SlotDisplay};
use rc_proto::varint::write_varint;
use rc_packets::item::ItemStack;
use rc_text::{Component, StyledChar};

use crate::creative::Received;
use crate::gui::{Blend, Gui};
use crate::hud::HotbarItems;
use crate::inventory::PlayerInventory;
use crate::kept_text::Kept;
use crate::menu::{self, Kind};
use crate::screens::{Cached, SearchIndexKey, decorate, refresh, refresh_fake};
use crate::slot_focus::{AFTER_RESULT_TAB, BOOK_TAB, Node, Target};
use crate::tooltips::shared_cache::{self, ExtendedTooltip, ItemTooltip};
use crate::widgets::TextField;

mod narration;

/// Switches of the book's optimisations (`docs/perf.md`, C4-M20), read once at startup; the
/// proofs build books on either path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct BookOpts {
    /// `RUSTCRAFT_OPT_RECIPE_BOOK_CACHE`: what the pages show (listed collections, tabs, recipes
    /// of each button) kept until one of its inputs changes; old path: computed on every frame.
    pub page_cache: bool,
    /// `RUSTCRAFT_OPT_RECIPE_SHARED_RESULT_STACKS`: the result stacks of each recipe resolved once
    /// per book or tags change, shared by the buttons and the search index; old path: resolved
    /// again by every button on every frame and by every index build.
    pub shared_result_stacks: bool,
    /// `RUSTCRAFT_OPT_RECIPE_COLLECTIONS_BY_CATEGORY`: a tab's collections read from a list made
    /// once per book packet; old path: every collection scanned for each category of the tab.
    pub collections_by_category: bool,
    /// `RUSTCRAFT_OPT_RECIPE_BOOK_KEPT_TEXTS`: page number and search hint kept until their text
    /// changes, tab icons through the item registry's index; old path: translated, styled and
    /// walked over the item names on every frame.
    pub kept_texts: bool,
    /// `RUSTCRAFT_OPT_RECIPE_BOOK_CONTENT_SEQUENCE`: a change of the counted content found by
    /// comparing its stacks with the previous frame's; old path: a hash of the item counts.
    pub content_sequence: bool,
    /// `RUSTCRAFT_OPT_RECIPE_INGREDIENT_SETS`: item sets of the ingredients resolved once per book
    /// or tags change; old path: resolved again on every computation of the craftable recipes.
    pub ingredient_sets: bool,
    /// Where the search index's tooltip lines are made.
    pub index_threads: IndexThreads,
}

/// Threads that make the search index's tooltip lines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum IndexThreads {
    /// The main thread alone (old path, `RUSTCRAFT_OPT_RECIPE_INDEX_PARALLEL=0`).
    MainThread,
    /// The main thread and helper threads of the index's own, the main thread taking jobs too
    /// (`RUSTCRAFT_OPT_RECIPE_INDEX_PARALLEL`, on).
    MainAndHelpers,
    /// Rayon's global pool, the main thread waiting (`RUSTCRAFT_OPT_RECIPE_INDEX_ON_GLOBAL_POOL=1`,
    /// off: the pool's work queued before it delays the index, see `docs/perf.md`).
    GlobalPool,
}

impl BookOpts {
    #[cfg(test)]
    pub(crate) const OLD: BookOpts = BookOpts {
        page_cache: false,
        shared_result_stacks: false,
        collections_by_category: false,
        kept_texts: false,
        content_sequence: false,
        ingredient_sets: false,
        index_threads: IndexThreads::MainThread,
    };
    #[cfg(test)]
    pub(crate) const NEW: BookOpts = BookOpts {
        page_cache: true,
        shared_result_stacks: true,
        collections_by_category: true,
        kept_texts: true,
        content_sequence: true,
        ingredient_sets: true,
        index_threads: IndexThreads::MainAndHelpers,
    };

    fn from_switches() -> BookOpts {
        let index_threads = if rc_data::opt_switch!("RUSTCRAFT_OPT_RECIPE_INDEX_ON_GLOBAL_POOL", default_off) {
            IndexThreads::GlobalPool
        } else if rc_data::opt_switch!("RUSTCRAFT_OPT_RECIPE_INDEX_PARALLEL") {
            IndexThreads::MainAndHelpers
        } else {
            IndexThreads::MainThread
        };
        BookOpts {
            page_cache: rc_data::opt_switch!("RUSTCRAFT_OPT_RECIPE_BOOK_CACHE"),
            shared_result_stacks: rc_data::opt_switch!("RUSTCRAFT_OPT_RECIPE_SHARED_RESULT_STACKS"),
            collections_by_category: rc_data::opt_switch!("RUSTCRAFT_OPT_RECIPE_COLLECTIONS_BY_CATEGORY"),
            kept_texts: rc_data::opt_switch!("RUSTCRAFT_OPT_RECIPE_BOOK_KEPT_TEXTS"),
            content_sequence: rc_data::opt_switch!("RUSTCRAFT_OPT_RECIPE_BOOK_CONTENT_SEQUENCE"),
            ingredient_sets: rc_data::opt_switch!("RUSTCRAFT_OPT_RECIPE_INGREDIENT_SETS"),
            index_threads,
        }
    }
}

impl Default for BookOpts {
    fn default() -> Self {
        BookOpts::from_switches()
    }
}

/// Book types: 0 crafting table (and inventory), 1 furnace, 2 blast furnace, 3 smoker.
pub fn book_type(kind: Kind) -> Option<usize> {
    match kind {
        Kind::Player | Kind::Crafting => Some(0),
        Kind::Furnace(v) => Some(1 + usize::from(v.min(2))),
        _ => None,
    }
}

/// Book tab: categories (names of `recipe_book_category`, empty = search) and icons.
struct TabDef {
    categories: &'static [&'static str],
    icons: &'static [&'static str],
}

const CRAFT_SEARCH: &[&str] = &["crafting_equipment", "crafting_building_blocks", "crafting_misc", "crafting_redstone"];

fn tabs(book: usize) -> &'static [TabDef] {
    const C: &[TabDef] = &[
        TabDef { categories: &[], icons: &["compass"] },
        TabDef { categories: &["crafting_equipment"], icons: &["iron_axe", "golden_sword"] },
        TabDef { categories: &["crafting_building_blocks"], icons: &["bricks"] },
        TabDef { categories: &["crafting_misc"], icons: &["lava_bucket", "apple"] },
        TabDef { categories: &["crafting_redstone"], icons: &["redstone"] },
    ];
    const F: &[TabDef] = &[
        TabDef { categories: &[], icons: &["compass"] },
        TabDef { categories: &["furnace_food"], icons: &["porkchop"] },
        TabDef { categories: &["furnace_blocks"], icons: &["stone"] },
        TabDef { categories: &["furnace_misc"], icons: &["lava_bucket", "emerald"] },
    ];
    const B: &[TabDef] = &[
        TabDef { categories: &[], icons: &["compass"] },
        TabDef { categories: &["blast_furnace_blocks"], icons: &["redstone_ore"] },
        TabDef { categories: &["blast_furnace_misc"], icons: &["iron_shovel", "golden_leggings"] },
    ];
    const S: &[TabDef] = &[
        TabDef { categories: &[], icons: &["compass"] },
        TabDef { categories: &["smoker_food"], icons: &["porkchop"] },
    ];
    [C, F, B, S][book.min(3)]
}

fn search_categories(book: usize) -> &'static [&'static str] {
    [
        CRAFT_SEARCH,
        &["furnace_food", "furnace_blocks", "furnace_misc"][..],
        &["blast_furnace_blocks", "blast_furnace_misc"][..],
        &["smoker_food"][..],
    ][book.min(3)]
}

/// Name of a tab: its translation key.
fn tab_name(book: usize, t: usize) -> String {
    match tabs(book)[t].categories {
        [category, ..] => format!("recipe_book_category.minecraft.{category}"),
        [] => "gui.recipebook.tab.all".to_owned(),
    }
}

/// Who an item drawn belongs to, for its model: the needles of a compass follow the player.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Owner {
    Player,
    Nobody,
}

/// Item to draw: stack, corner, scale across and down, count and bar drawn, owner.
type Drawn = (ItemStack, f32, f32, (f32, f32), bool, Owner);

/// Numbers of the book's elements for the keyboard (`slot_focus::Target::Button`).
pub(crate) const TOGGLE: u32 = 0;
pub(crate) const SEARCH: u32 = 1;
pub(crate) const FILTER: u32 = 2;
pub(crate) const PREVIOUS: u32 = 3;
pub(crate) const NEXT: u32 = 4;
/// Tabs by their number, buttons by their place on the page, recipes of the variants menu.
pub(crate) const TABS: u32 = 10;
pub(crate) const RECIPES: u32 = 20;
pub(crate) const VARIANTS: u32 = 100;

/// Tooltip lines of a button and the button's rectangle.
type WidgetTip = (Vec<Vec<StyledChar>>, (i32, i32, i32, i32));

/// A sprite at rest and under the mouse.
type HoverSprites = [&'static str; 2];

/// Filter button by book (crafting, the three furnaces) and state (all, craftable only).
const FILTER_BUTTON_IMAGES: [[HoverSprites; 2]; 2] = [
    [
        ["recipe_book/filter_disabled", "recipe_book/filter_disabled_highlighted"],
        ["recipe_book/filter_enabled", "recipe_book/filter_enabled_highlighted"],
    ],
    [
        ["recipe_book/furnace_filter_disabled", "recipe_book/furnace_filter_disabled_highlighted"],
        ["recipe_book/furnace_filter_enabled", "recipe_book/furnace_filter_enabled_highlighted"],
    ],
];

const NEXT_PAGE_SPRITES: HoverSprites = ["recipe_book/page_forward", "recipe_book/page_forward_highlighted"];
const PREVIOUS_PAGE_SPRITES: HoverSprites = ["recipe_book/page_backward", "recipe_book/page_backward_highlighted"];

/// Background of a recipe button: several recipes or one, one of them craftable or none.
fn slot_sprite(several: bool, craftable: bool) -> &'static str {
    match (several, craftable) {
        (false, false) => "recipe_book/slot_uncraftable",
        (false, true) => "recipe_book/slot_craftable",
        (true, false) => "recipe_book/slot_many_uncraftable",
        (true, true) => "recipe_book/slot_many_craftable",
    }
}

/// Offset of a shaped recipe of `size` cells on a grid side of `grid` cells: centred only
/// when it takes less than half of the side (a 1-wide recipe on 3 columns goes to the
/// middle one, a 2-wide stays on the left).
fn centre_offset(grid: i32, size: i32) -> i32 {
    if (size as f32) < grid as f32 / 2.0 { (grid as f32 / 2.0 - size as f32 / 2.0).floor() as i32 } else { 0 }
}

/// Thumbnail cells (column, row, ingredient) of a variant on the 3×3 pattern of the
/// variants menu: shaped centred like the placement on the grid, shapeless in reading
/// order, furnace in the middle.
fn overlay_cells(display: &RecipeDisplay) -> Vec<(i32, i32, &SlotDisplay)> {
    match display {
        RecipeDisplay::Shaped { width, height, ingredients, .. } => {
            let (dx, dy) = (centre_offset(3, *width), centre_offset(3, *height));
            ingredients.iter().enumerate().map(|(k, d)| (k as i32 % width + dx, k as i32 / width + dy, d)).collect()
        }
        RecipeDisplay::Shapeless { ingredients, .. } => {
            ingredients.iter().enumerate().map(|(k, d)| (k as i32 % 3, k as i32 / 3, d)).collect()
        }
        RecipeDisplay::Furnace { ingredient, .. } => vec![(1, 1, ingredient)],
        _ => Vec::new(),
    }
}

/// Ghost recipe: slots of the current menu and stacks to show (§ 11.4).
pub struct Ghost {
    pub window: i32,
    pub slots: Vec<(usize, Vec<ItemStack>, bool)>,
}

/// Variants menu (§ 11.5).
struct Overlay {
    x: i32,
    y: i32,
    cols: i32,
    recipes: Vec<(i32, bool)>,
    /// Place on the page of the button that opened it.
    opener: usize,
}

impl Overlay {
    fn button(&self, i: usize) -> (i32, i32, i32, i32) {
        let (column, row) = (i as i32 % self.cols, i as i32 / self.cols);
        (self.x + 4 + 25 * column, self.y + 5 + 25 * row, 24, 24)
    }

    fn node(&self) -> Node {
        let button = |i| (Target::Button(VARIANTS + i as u32), self.button(i));
        Node::group(0, (0..self.recipes.len()).map(button).collect())
    }
}

/// Collection: recipes of the same (category, group), in order of encounter.
struct Collection {
    category: i32,
    recipes: Vec<i32>,
}

/// Resolution context for slot displays.
pub struct Ctx<'a> {
    pub data: &'a rc_data::VersionData,
    pub rec: &'a Received,
    pub item_names: &'a [String],
}

impl Ctx<'_> {
    fn stack(&self, item: i32) -> ItemStack {
        ItemStack { item, count: 1, added: Vec::new(), removed: Vec::new() }
    }

    fn ids_or_tag(&self, h: &IdsOrTag) -> Vec<i32> {
        match h {
            IdsOrTag::Ids(v) => v.clone(),
            IdsOrTag::Tag(t) => {
                let t = t.strip_prefix('#').unwrap_or(t);
                let t = if t.contains(':') { t.to_owned() } else { format!("minecraft:{t}") };
                self.rec.item_tags().iter().find(|(n, _)| *n == t).map(|(_, v)| v.clone()).unwrap_or_default()
            }
        }
    }

    fn component(&self, name: &str) -> Option<u16> {
        crate::stack::component_type_id(self.data, name)
    }

    /// The stack carries the component: in its patch, or by default without having removed it.
    fn has(&self, s: &ItemStack, c: u16) -> bool {
        s.component(c).is_some()
            || (!s.removed.contains(&c)
                && usize::try_from(s.item).ok().and_then(|i| self.data.items.get(i)).is_some_and(|i| i.components.contains(&c)))
    }

    /// Colour (0..16) of a dye: the stack's `dye` component, else the default, else white.
    fn dye_of(&self, s: &ItemStack, dye: Option<u16>) -> usize {
        if let Some(c) = dye {
            if let Some(b) = s.component(c) {
                let v = rc_proto::varint::read_varint(&mut rc_proto::Reader::new(b));
                return v.map_or(0, |v| v.clamp(0, 15) as usize);
            }
            if s.removed.contains(&c) {
                return 0;
            }
        }
        let info = usize::try_from(s.item).ok().and_then(|i| self.data.items.get(i));
        info.map_or(0, |i| usize::from(i.dye.saturating_sub(1)))
    }

    /// Dyeing demo: targets × dyes (the target varies fastest), 16 at most, each target
    /// receiving the colour mixed with its own.
    fn dyed_demo(&self, dye: &SlotDisplay, target: &SlotDisplay) -> Vec<ItemStack> {
        let targets = self.resolve(target);
        let dyes = if targets.is_empty() { Vec::new() } else { self.resolve(dye) };
        let Some(dc) = self.component("minecraft:dyed_color") else { return Vec::new() };
        let dye_c = self.component("minecraft:dye");
        let n = targets.len();
        (0..n * dyes.len())
            .take(16)
            .map(|k| {
                let (t, d) = (&targets[k % n], &dyes[k / n]);
                let current = t.component(dc).and_then(|b| Some(i32::from_be_bytes(b.get(..4)?.try_into().ok()?)));
                let color = crate::entity_render::DYE_COLORS[self.dye_of(d, dye_c)] as i32;
                let rgb = rc_sim::mobs::apply_dyes(current, &[color]);
                let mut s = t.clone();
                s.count = 1;
                s.added.retain(|a| a.0 != dc);
                s.removed.retain(|r| *r != dc);
                s.added.push((dc, rgb.to_be_bytes().into()));
                s
            })
            .collect()
    }

    /// Trim material a stack provides, as its component writes it: the stack's own component, else
    /// the default one. The client's data say which items have a default, not its value: it is the
    /// material the item is named after (`iron_ingot`: `iron`), which holds for all of them.
    fn trim_material_of(&self, s: &ItemStack) -> Option<Vec<u8>> {
        let c = self.component("minecraft:provides_trim_material")?;
        if let Some(b) = s.component(c) {
            return Some(b.to_vec());
        }
        if !self.has(s, c) {
            return None;
        }
        let item = self.item_names.get(usize::try_from(s.item).ok()?)?;
        let named_after = |m: &String| item.strip_prefix(m.as_str()).is_some_and(|r| r.is_empty() || r.starts_with('_'));
        let mut b = Vec::new();
        write_varint(&mut b, self.rec.trim_materials.iter().position(named_after)? as i32 + 1);
        Some(b)
    }

    /// Trimmed armour demo: up to 16 stacks out of 256 random pairs of a base and a material, a pair
    /// that changes nothing being skipped. The draw is the same for a recipe during the whole run,
    /// another one at the next launch.
    fn trim_demo(&self, base: &SlotDisplay, material: &SlotDisplay, pattern: i32) -> Vec<ItemStack> {
        static LAUNCH: std::sync::LazyLock<u64> = std::sync::LazyLock::new(|| {
            let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
            t.map_or(0, |t| t.as_nanos() as u64)
        });
        let bases = self.resolve(base);
        let materials = if bases.is_empty() { Vec::new() } else { self.resolve(material) };
        let Some(trim) = self.component("minecraft:trim") else { return Vec::new() };
        // A pattern written in full (-1) is not kept: no trim to show.
        if materials.is_empty() || pattern < 0 {
            return Vec::new();
        }
        let mut rng = crate::block_anim::Rand::new(*LAUNCH ^ (pattern as u64) << 48);
        let mut draw = |n: usize| rng.int(n as i32) as usize;
        let pairs = (0..256).map(|_| (&bases[draw(bases.len())], &materials[draw(materials.len())]));
        pairs
            .filter_map(|(b, m)| {
                let mut worn = self.trim_material_of(m)?;
                write_varint(&mut worn, pattern.wrapping_add(1));
                if b.component(trim) == Some(&worn[..]) {
                    return None;
                }
                let mut s = b.clone();
                s.count = 1;
                s.added.retain(|a| a.0 != trim);
                s.removed.retain(|r| *r != trim);
                s.added.push((trim, worn.into()));
                Some(s)
            })
            .take(16)
            .collect()
    }

    /// Stacks of a slot display, in order (§ 9.4).
    pub fn resolve(&self, d: &SlotDisplay) -> Vec<ItemStack> {
        match d {
            SlotDisplay::Empty => Vec::new(),
            // Items with a default `cooking_fuel`, grouped by value (groups in the order of their
            // first item), in id order within a group.
            SlotDisplay::AnyFuel => {
                let mut fuels: Vec<(u16, i32)> = (self.data.items.iter().enumerate())
                    .filter(|(_, i)| i.fuel != 0)
                    .map(|(k, i)| (i.fuel, k as i32))
                    .collect();
                fuels.sort_unstable();
                fuels.into_iter().map(|(_, i)| self.stack(i)).collect()
            }
            SlotDisplay::WithAnyPotion(x) => {
                let base = self.resolve(x);
                let Some(pc) = self.component("minecraft:potion_contents") else { return base };
                let n = self.data.registry("minecraft:potion").map_or(0, |r| r.entries.len());
                let mut out = Vec::new();
                for p in 0..n {
                    let mut b = vec![1];
                    write_varint(&mut b, p as i32);
                    b.extend_from_slice(&[0, 0, 0]);
                    for s in &base {
                        let mut s = s.clone();
                        s.added.retain(|c| c.0 != pc);
                        s.added.push((pc, b.clone().into_boxed_slice()));
                        out.push(s);
                    }
                }
                out
            }
            SlotDisplay::OnlyWithComponent(x, c) => {
                let Ok(c) = u16::try_from(*c) else { return Vec::new() };
                self.resolve(x).into_iter().filter(|s| self.has(s, c)).collect()
            }
            SlotDisplay::Item(i) => vec![self.stack(*i)],
            SlotDisplay::Stack(s) => vec![s.clone()],
            SlotDisplay::Tag(h) => self.ids_or_tag(h).into_iter().map(|i| self.stack(i)).collect(),
            SlotDisplay::Dyed(dye, target) => self.dyed_demo(dye, target),
            SlotDisplay::SmithingTrim(base, material, pattern) => self.trim_demo(base, material, *pattern),
            SlotDisplay::WithRemainder(x) => self.resolve(x),
            SlotDisplay::Composite(l) => l.iter().flat_map(|x| self.resolve(x)).collect(),
        }
    }
}

/// Corner of the variants menu (`total` recipes over `cols` columns) opened from the button
/// `(x, y)`, book center `(cx, cy)`: shifted by a whole number of buttons (25 px) so as not to
/// exceed cx + 50 on the right, cy + 50 at the bottom (⌈⌉), cy − 100 at the top.
fn overlay_origin((x, y): (i32, i32), total: i32, cols: i32, (cx, cy): (i32, i32)) -> (i32, i32) {
    let rows = (total + cols - 1) / cols;
    let (mut ox, mut oy) = (x, y);
    let right = ox + total.min(cols) * 25;
    if right > cx + 50 {
        ox -= 25 * ((right - (cx + 50)) / 25);
    }
    let bottom = oy + rows * 25;
    if bottom > cy + 50 {
        oy -= 25 * ((bottom - (cy + 50) + 24) / 25);
    }
    if oy < cy - 100 {
        // Negative overflow: truncated division equals ⌈⌉.
        oy -= 25 * ((oy - (cy - 100)) / 25);
    }
    (ox, oy)
}

/// Assignment: each ingredient receives one unit of an item of its set (§ 10.2).
fn can_assign(ingredients: &[Vec<i32>], counts: &HashMap<i32, i32>) -> bool {
    fn augment(
        i: usize,
        ingredients: &[Vec<i32>],
        counts: &HashMap<i32, i32>,
        owner: &mut HashMap<i32, Vec<usize>>,
        seen: &mut HashSet<i32>,
    ) -> bool {
        for &t in &ingredients[i] {
            let cap = counts.get(&t).copied().unwrap_or(0);
            if cap <= 0 || !seen.insert(t) {
                continue;
            }
            let used = owner.get(&t).map_or(0, Vec::len) as i32;
            if used < cap {
                owner.entry(t).or_default().push(i);
                return true;
            }
            let holders = owner.get(&t).cloned().unwrap_or_default();
            for j in holders {
                if augment(j, ingredients, counts, owner, seen) {
                    let v = owner.get_mut(&t).expect("owner");
                    if let Some(p) = v.iter().position(|&x| x == j) {
                        v[p] = i;
                    }
                    return true;
                }
            }
        }
        false
    }
    let mut owner: HashMap<i32, Vec<usize>> = HashMap::new();
    (0..ingredients.len())
        .all(|i| ingredients[i].is_empty() || augment(i, ingredients, counts, &mut owner, &mut HashSet::new()))
}

/// Known recipes by id, with their rank of insertion.
type KnownRecipes = HashMap<i32, (RecipeEntry, u64)>;

/// A stack of the counted content (§ 10.2): item, count, and whether it counts.
type CountedStack = (i32, i32, bool);

/// Components that leave a stack out of the counted content (§ 10.2): a name, enchantments,
/// damage.
#[derive(Clone, Copy)]
struct UncountedComponents {
    custom_name: Option<u16>,
    enchantments: Option<u16>,
    damage: Option<u16>,
}

impl UncountedComponents {
    fn of(ctx: &Ctx<'_>) -> UncountedComponents {
        UncountedComponents {
            custom_name: ctx.component("minecraft:custom_name"),
            enchantments: ctx.component("minecraft:enchantments"),
            damage: ctx.component("minecraft:damage"),
        }
    }

    /// The stack counts: not renamed, without enchantments, not damaged.
    fn counts(&self, s: &ItemStack) -> bool {
        !s.added.iter().any(|(t, b)| {
            Some(*t) == self.custom_name
                || (Some(*t) == self.enchantments && b.first().is_some_and(|&n| n > 0))
                || (Some(*t) == self.damage && b.first().is_some_and(|&d| d > 0))
        })
    }
}

/// Stacks the craftable recipes are computed from (§ 10.2): main inventory, then the crafting
/// grid of the screen.
fn counted_stacks(inv: &PlayerInventory, kind: Kind) -> impl Iterator<Item = &ItemStack> {
    let (_, slots, _, _) = crate::screens::current(inv);
    let grid = match kind {
        Kind::Player => 1..5,
        Kind::Crafting => 1..10,
        _ => 0..0,
    };
    inv.menu[9..45].iter().flatten().chain(slots.get(grid).into_iter().flatten().flatten())
}

/// Units available per item: each counted stack up to its item's stack size (§ 10.2).
fn unit_counts(stacks: impl Iterator<Item = (i32, i32)>, ctx: &Ctx<'_>) -> HashMap<i32, i32> {
    let mut out: HashMap<i32, i32> = HashMap::new();
    for (item, count) in stacks {
        let max = ctx.data.items.get(item as usize).map_or(64, |i| i32::from(i.max_stack_size)).max(1);
        *out.entry(item).or_default() += count.min(max);
    }
    out
}

/// What the craftable recipes were last computed from (new path of
/// `RUSTCRAFT_OPT_RECIPE_BOOK_CONTENT_SEQUENCE`): the screen, the book's generation and the counted
/// stacks in slot order, compared whole, so that no hash can collide.
#[derive(PartialEq)]
struct CountedContent {
    kind: Kind,
    book_generation: u64,
    stacks: Vec<CountedStack>,
}

/// Places of the received item tags in their list, by full name: the first tag of a name, like
/// the walk over the list finds.
#[derive(Default)]
struct ItemTagPlaces(HashMap<String, usize>);

impl ItemTagPlaces {
    fn of(rec: &Received) -> ItemTagPlaces {
        let mut by_name = HashMap::new();
        for (place, (name, _)) in rec.item_tags().iter().enumerate() {
            by_name.entry(name.clone()).or_insert(place);
        }
        ItemTagPlaces(by_name)
    }

    /// Items of a set: the ids, or those of the tag (namespace `minecraft` when absent).
    fn items(&self, h: &IdsOrTag, rec: &Received) -> Vec<i32> {
        match h {
            IdsOrTag::Ids(v) => v.clone(),
            IdsOrTag::Tag(t) => {
                let t = t.strip_prefix('#').unwrap_or(t);
                let place = if t.contains(':') {
                    self.0.get(t).copied()
                } else {
                    rc_data::ids::with_key(&["minecraft:", t], |name| self.0.get(name).copied())
                };
                place.map(|p| rec.item_tags()[p].1.clone()).unwrap_or_default()
            }
        }
    }
}

/// Item sets of the ingredients of known recipes (§ 10.2), each recipe's resolved the first time
/// the craftable recipes need them and kept until the book or the received tags change (new path
/// of `RUSTCRAFT_OPT_RECIPE_INGREDIENT_SETS`). Resolving at first need, not all at once: a book
/// packet then costs the recipes of the open screen only, like the old path.
#[derive(Default)]
struct IngredientSets {
    /// Book generation and received generation they were resolved for.
    resolved_for: Option<(u64, u64)>,
    by_recipe: HashMap<i32, Vec<Vec<i32>>>,
    /// Places of the item tags, made again only when the received tags change.
    tags: ItemTagPlaces,
}

impl IngredientSets {
    /// Forgets the sets resolved for another book or other tags.
    fn follow(&mut self, (book, received): (u64, u64), rec: &Received) {
        if self.resolved_for == Some((book, received)) {
            return;
        }
        if self.resolved_for.is_none_or(|(_, tags_of)| tags_of != received) {
            self.tags = ItemTagPlaces::of(rec);
        }
        self.by_recipe.clear();
        self.resolved_for = Some((book, received));
    }
}

/// Stacks of the result display of known recipes (§ 9.4), each resolved at its first use and kept
/// until the book or the received tags change (new path of
/// `RUSTCRAFT_OPT_RECIPE_SHARED_RESULT_STACKS`): the page buttons and the search index read them.
#[derive(Default)]
struct ResultStacks {
    resolved_for: Option<(u64, u64)>,
    by_recipe: HashMap<i32, Vec<ItemStack>>,
}

impl ResultStacks {
    /// Forgets the stacks resolved for another book or other tags.
    fn follow(&mut self, generations: (u64, u64)) {
        if self.resolved_for != Some(generations) {
            self.by_recipe.clear();
            self.resolved_for = Some(generations);
        }
    }

    fn resolve(&mut self, ids: &[i32], known: &KnownRecipes, ctx: &Ctx<'_>) {
        for &id in ids {
            self.by_recipe
                .entry(id)
                .or_insert_with(|| known.get(&id).map(|e| ctx.resolve(e.0.display.result())).unwrap_or_default());
        }
    }

    fn of(&self, id: i32) -> &[ItemStack] {
        self.by_recipe.get(&id).map_or(&[], Vec::as_slice)
    }
}

/// What a page view is built from, compared whole (the search text aside).
#[derive(Clone, Copy, PartialEq)]
struct PageViewKey {
    book_generation: u64,
    craftable_version: u64,
    book: usize,
    tab: usize,
    filter: bool,
    kind: Kind,
    /// Index the search was matched against (`None`: no search).
    search_index: Option<SearchIndexKey>,
}

/// What the pages show for one screen, tab, filter and search (§ 10.1–11.2).
struct PageView {
    key: PageViewKey,
    search: Vec<char>,
    /// Collections listed on the pages.
    listed: Vec<usize>,
    /// Tabs shown, in column order.
    tabs: Vec<usize>,
    /// Kept view only: the recipes each listed collection shows, filled when its button is first
    /// drawn (a page shows 20 of the few hundred listed collections).
    shown: Vec<std::cell::OnceCell<Vec<i32>>>,
}

/// Mouse in whole interface units; away, far from every widget.
#[derive(Clone, Copy)]
struct MouseAt {
    x: i32,
    y: i32,
}

impl MouseAt {
    fn of(mouse: Option<(f32, f32)>) -> MouseAt {
        mouse.map_or(MouseAt { x: -1000, y: -1000 }, |(x, y)| MouseAt { x: x.floor() as i32, y: y.floor() as i32 })
    }

    fn over(self, x: i32, y: i32, w: i32, h: i32) -> bool {
        self.x >= x && self.x < x + w && self.y >= y && self.y < y + h
    }
}

/// What the mouse is over, for the tooltip drawn last.
#[derive(Default)]
struct Hover {
    /// A ghost slot: the stack's tooltip.
    ghost_stack: Option<ItemStack>,
    /// A recipe button: the result's tooltip, and the text added when it stands for several recipes.
    recipe_button: Option<(Rc<ItemTooltip>, Option<&'static str>)>,
    /// Corner and size of the highlight over that button's items.
    front: Option<[f32; 4]>,
    /// A widget (button of the book, tabs, filter, page arrows): its line, placed against the widget,
    /// not the mouse.
    widget: Option<WidgetTip>,
}

/// The container screen the book is drawn beside: kind, window, slot count and corner.
#[derive(Clone, Copy)]
struct ScreenPlace {
    kind: Kind,
    window: i32,
    slots: usize,
    x: i32,
    y: i32,
}

/// Vertical scale of a bounce with `left` ticks to go (15 in all): up to 1.1, then back to 1.
fn bounce_squeeze(left: f32) -> f32 {
    if left > 0.0 { 1.0 + 0.1 * (left / 15.0 * std::f32::consts::PI).sin() } else { 1.0 }
}

/// All the stacks are the same item with the same components as the first.
fn all_identical<'a>(mut stacks: impl Iterator<Item = &'a ItemStack>) -> bool {
    let Some(first) = stacks.next() else { return true };
    stacks.all(|s| crate::creative::same(s, first))
}

/// Search lines of a recipe (§ 10.3): the tooltip lines of its result stacks, and their item ids.
fn search_lines(
    stacks: &[ItemStack],
    it: &HotbarItems<'_>,
    ench: &[String],
    lang: &rc_text::Lang,
    item_names: &[String],
) -> Vec<String> {
    let mut lines = Vec::new();
    for s in stacks {
        lines.extend(crate::screens::tooltip_search_lines(s, it, ench, lang));
        if let Some(n) = item_names.get(s.item as usize) {
            lines.push(n.clone());
        }
    }
    lines
}

/// Recipes per job of the index's threads (about 80 µs of lines on one core): small enough that
/// the main thread never waits long for a job a late helper took, large enough that taking a job
/// costs nothing next to it.
const INDEX_RECIPES_PER_JOB: usize = 64;

/// Tooltip lines of the search index by recipe id, made on `threads`. `lines_of` gets the items
/// of the thread it runs on: the lines read the item tables, never the inventory, whose text field
/// cannot cross threads, so the other threads get an empty one.
fn index_lines<F>(
    results: &[(i32, Cow<'_, [ItemStack]>)],
    threads: IndexThreads,
    it: &HotbarItems<'_>,
    lines_of: F,
) -> HashMap<i32, Vec<String>>
where
    F: Fn(&HotbarItems<'_>, &[ItemStack]) -> Vec<String> + Sync,
{
    match threads {
        IndexThreads::MainThread => results.iter().map(|(id, stacks)| (*id, lines_of(it, stacks))).collect(),
        IndexThreads::MainAndHelpers => index_lines_with_helpers(results, it, &lines_of, index_helpers(results.len())),
        IndexThreads::GlobalPool => {
            use rayon::prelude::*;
            let HotbarItems { ids, data, infos, names, env, pt, .. } = *it;
            let made: Vec<(i32, Vec<String>)> = results
                .par_iter()
                .map_init(PlayerInventory::default, |inv, (id, stacks)| {
                    (*id, lines_of(&HotbarItems { inv, ids, data, infos, names, env, pt }, stacks))
                })
                .collect();
            made.into_iter().collect()
        }
    }
}

/// Jobs of the index per helper thread. Starting a thread costs about 50 µs on Windows, most of a
/// job: with four jobs each, a helper's start is a small part of its work. More helpers lost on
/// the whole book (`bench_search_index_with_busy_pool`: 7 helpers 658 µs, 31 helpers 1,520 µs).
const INDEX_JOBS_PER_HELPER: usize = 4;

/// Helper threads the index starts besides the main thread: one per four jobs, at most one per
/// further logical core (`RUSTCRAFT_THREADS` sets the cores); none for a small book.
fn index_helpers(recipes: usize) -> usize {
    static CORES: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    let cores = *CORES.get_or_init(|| {
        let forced = rc_data::env_str!("RUSTCRAFT_THREADS").and_then(|v| v.trim().parse().ok()).filter(|&n| n > 0);
        forced.unwrap_or_else(|| std::thread::available_parallelism().map_or(1, std::num::NonZero::get))
    });
    let jobs = recipes.div_ceil(INDEX_RECIPES_PER_JOB);
    cores.saturating_sub(1).min(jobs / INDEX_JOBS_PER_HELPER)
}

/// The index's lines on the main thread and `helpers` threads started for it (new path of
/// `RUSTCRAFT_OPT_RECIPE_INDEX_PARALLEL`). Not rayon's global pool: chunk generation and meshing
/// keep it busy, and a thread outside the pool that hands it work waits idle until workers are
/// free, behind all the work queued before. Here whoever is free takes the next job, the main
/// thread included: with every core busy it makes the whole index itself (the old path's time),
/// and a helper that starts late finds nothing left.
fn index_lines_with_helpers<F>(
    results: &[(i32, Cow<'_, [ItemStack]>)],
    it: &HotbarItems<'_>,
    lines_of: &F,
    helpers: usize,
) -> HashMap<i32, Vec<String>>
where
    F: Fn(&HotbarItems<'_>, &[ItemStack]) -> Vec<String> + Sync,
{
    let HotbarItems { ids, data, infos, names, env, pt, .. } = *it;
    let next_job = std::sync::atomic::AtomicUsize::new(0);
    let take_jobs = || {
        let inventory = PlayerInventory::default();
        let it = HotbarItems { inv: &inventory, ids, data, infos, names, env, pt };
        let mut made = Vec::new();
        let next = || results.chunks(INDEX_RECIPES_PER_JOB).nth(next_job.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
        while let Some(job) = next() {
            made.extend(job.iter().map(|(id, stacks)| (*id, lines_of(&it, stacks))));
        }
        made
    };
    std::thread::scope(|scope| {
        let started: Vec<_> = (0..helpers)
            .map(|_| std::thread::Builder::new().name("search-index".into()).spawn_scoped(scope, take_jobs))
            .collect();
        let mut index: HashMap<i32, Vec<String>> = take_jobs().into_iter().collect();
        // A helper the system could not start leaves its jobs to the others.
        for helper in started.into_iter().flatten() {
            index.extend(helper.join().expect("search index thread"));
        }
        index
    })
}

/// One translated line of the interface.
fn translated_line(gui: &Gui, key: impl Into<String>) -> Vec<StyledChar> {
    rc_text::styled_chars(&rc_text::flatten(&Component::translate(key, vec![]), &gui.lang))
}

/// Hint of the search field, grey and italic like the other search fields of the menus.
fn search_hint_line(gui: &Gui) -> Vec<StyledChar> {
    let mut line = translated_line(gui, "gui.recipebook.search_hint");
    grey_italic(&mut line);
    line
}

fn grey_italic(line: &mut [StyledChar]) {
    for c in line {
        c.style.color = Some(0xaa_aaaa);
        c.style.italic = true;
    }
}

const WHITE: u32 = 0xffff_ffff;

#[derive(Default)]
pub struct RecipeBook {
    /// Known recipes and insertion rank.
    known_recipes: KnownRecipes,
    inserted: u64,
    pub highlight: HashSet<i32>,
    /// (open, filter) per book type.
    pub settings: [(bool, bool); 4],
    collections: Vec<Collection>,
    /// Collections of each category, in collection order (what a tab lists, § 10.1).
    collections_by_category: HashMap<i32, Vec<usize>>,
    /// Book visible for the open screen.
    pub visible: bool,
    book: usize,
    tab: usize,
    page: usize,
    pub search: TextField,
    pub focused: bool,
    /// The press comes less than 250 ms after another one of the same button (set by the caller).
    pub quick: bool,
    /// Left button held: the search field with the focus follows the mouse, wherever the press was.
    held: bool,
    pub ghost: Option<Ghost>,
    last_placed: Option<i32>,
    /// Last recipe placed by a click since the screen opened (Enter / Space).
    last_recipe: Option<i32>,
    /// Click sounds to play (book buttons).
    pub clicks: u32,
    /// End of the bounce of each slot of the page, in `clock` ticks (newly shown recipe).
    anim: [f32; 20],
    /// End of the vertical bounce of each tab, in `clock` ticks (tab holding a newly
    /// unlocked recipe); `tab_bounce_pending` asks for the check at the next drawing (book shown,
    /// recipes changed).
    tab_anim: [f32; 5],
    tab_bounce_pending: bool,
    /// The search reads the easter egg word: the client switches to the pirate language.
    pub pirate: bool,
    /// Elapsed ticks, Ctrl included (the bounce does not stop with Ctrl, scrolling does).
    pub clock: u64,
    overlay: Option<Overlay>,
    craftable: HashSet<i32>,
    /// Hash of the counted content the craftable recipes were computed from (old path of
    /// `RUSTCRAFT_OPT_RECIPE_BOOK_CONTENT_SEQUENCE`); 0: to compute again.
    craftable_fingerprint: u64,
    /// The counted content itself (new path); `None`: to compute again.
    counted_content: Option<CountedContent>,
    /// Counted stacks of the current frame, compared with `counted_content` (buffer kept).
    counted_now: Vec<CountedStack>,
    uncounted_components: Option<UncountedComponents>,
    /// Raised on every computation of the craftable recipes: the page view follows it.
    craftable_version: u64,
    ingredient_sets: IngredientSets,
    result_stacks: ResultStacks,
    /// Page view of the last frame (`RUSTCRAFT_OPT_RECIPE_BOOK_CACHE`).
    page_view: Option<Rc<PageView>>,
    search_hint: Kept<Vec<StyledChar>>,
    /// "Page n of m" line and its width, for the page and page count `page_line_for`.
    page_line: Kept<(Vec<StyledChar>, i32)>,
    page_line_for: (usize, usize),
    /// Time in ticks (does not advance with Ctrl).
    pub time: u64,
    cache: Vec<Option<Cached>>,
    cursor: usize,
    /// List of the items to draw, empty between two frames (its capacity is kept).
    to_draw: Vec<Drawn>,
    index: Option<(SearchIndexKey, HashMap<i32, Vec<String>>)>,
    /// Raised by every book packet: what is built from the known recipes follows it.
    generation: u64,
    /// Tooltip of the hovered recipe button; its own input: the "more recipes" line shown.
    button_tooltip: Option<ExtendedTooltip<Option<&'static str>>>,
    /// Notifications of unlocked recipes to create: (station stack, result stack).
    pub unlocked: Vec<(Option<ItemStack>, Option<ItemStack>)>,
    /// Tracked screen (window, type): a change reapplies the settings.
    pub screen: Option<(i32, Kind)>,
    /// Element the book gives the focus to, until the screen takes it from here.
    pub(crate) focus_to: Option<Target>,
    /// For the narrator.
    hovered: narration::Hovered,
    /// The book button of the inventory was used: the next release of the mouse does nothing.
    skip_release: bool,
    /// The book and its tabs at the last drawing.
    drawn: Layout,
    drawn_tabs: Vec<usize>,
    /// Demo `RUSTCRAFT_BOOKTEST`: elapsed ticks.
    pub test: u32,
    opts: BookOpts,
}

/// Geometry (§ 11.1–11.2).
#[derive(Clone, Default)]
struct Layout {
    bx: i32,
    by: i32,
    /// Places, in the list, of the collections of the page.
    page_items: std::ops::Range<usize>,
    pages: usize,
}

impl Layout {
    /// Tabs shown: corner and tab.
    fn tabs<'v>(&self, tabs: &'v [usize]) -> impl Iterator<Item = (i32, i32, usize)> + use<'v> {
        let (x, y) = (self.bx - 30, self.by + 3);
        tabs.iter().enumerate().map(move |(i, &t)| (x, y + 27 * i as i32, t))
    }

    /// Recipe buttons of the page: corner and place of the collection in the list.
    fn buttons(&self) -> impl Iterator<Item = (i32, i32, usize)> + use<> {
        let (x, y) = (self.bx + 11, self.by + 31);
        self.page_items.clone().enumerate().map(move |(i, k)| (x + 25 * (i as i32 % 5), y + 25 * (i as i32 / 5), k))
    }
}

impl RecipeBook {
    pub fn new() -> RecipeBook {
        RecipeBook { search: Self::empty_search_field(), ..Default::default() }
    }

    fn empty_search_field() -> TextField {
        let mut search = TextField::new(Vec::new());
        search.max_len = 50;
        search.text_color = WHITE;
        search
    }

    /// A book on the paths `opts` instead of the switches' (proofs, micro-benches).
    #[cfg(test)]
    pub(crate) fn with_opts(opts: BookOpts) -> RecipeBook {
        RecipeBook { opts, ..RecipeBook::new() }
    }

    /// The craftable recipes are computed again at the next drawing.
    fn forget_craftable(&mut self) {
        self.craftable_fingerprint = 0;
        self.counted_content = None;
    }

    /// Client-bound packet (§ 9.5).
    pub fn on_event(&mut self, e: RecipeEvent, ctx: &Ctx<'_>) {
        match e {
            RecipeEvent::Add(entries, replace) => {
                if replace {
                    self.known_recipes.clear();
                    self.highlight.clear();
                }
                for (entry, flags) in entries {
                    let id = entry.id;
                    if flags & 1 != 0 {
                        let station = ctx.resolve(entry.display.station()).into_iter().next();
                        let result = ctx.resolve(entry.display.result()).into_iter().next();
                        self.unlocked.push((station, result));
                    }
                    if flags & 2 != 0 {
                        self.highlight.insert(id);
                    }
                    let rank = self.known_recipes.get(&id).map_or_else(
                        || {
                            self.inserted += 1;
                            self.inserted
                        },
                        |e| e.1,
                    );
                    self.known_recipes.insert(id, (entry, rank));
                }
            }
            RecipeEvent::Remove(ids) => {
                for id in ids {
                    self.known_recipes.remove(&id);
                    self.highlight.remove(&id);
                }
            }
            RecipeEvent::Settings(s) => self.settings = s,
            RecipeEvent::Ghost { .. } => return,
        }
        // Any book packet refreshes the tabs of the open screen, bounce included.
        self.tab_bounce_pending = true;
        self.regroup();
        self.generation += 1;
        self.forget_craftable();
    }

    /// Iteration order of the recipe table (§ 14, point 1): id modulo the
    /// capacity, then insertion order.
    fn ordered(&self) -> Vec<i32> {
        let mut cap = 16usize;
        while self.known_recipes.len() * 4 > cap * 3 {
            cap *= 2;
        }
        let mut ids: Vec<(usize, u64, i32)> =
            self.known_recipes.iter().map(|(&id, (_, rank))| (id as usize % cap, *rank, id)).collect();
        ids.sort_unstable();
        ids.into_iter().map(|x| x.2).collect()
    }

    /// Grouping into collections (§ 10.1), and the collections of each category.
    fn regroup(&mut self) {
        let mut out: Vec<Collection> = Vec::new();
        let mut by_group: HashMap<(i32, i32), usize> = HashMap::new();
        let mut by_category: HashMap<i32, Vec<usize>> = HashMap::new();
        for id in self.ordered() {
            let e = &self.known_recipes[&id].0;
            match e.group.and_then(|g| by_group.get(&(e.category, g)).copied()) {
                Some(k) => out[k].recipes.push(id),
                None => {
                    if let Some(g) = e.group {
                        by_group.insert((e.category, g), out.len());
                    }
                    by_category.entry(e.category).or_default().push(out.len());
                    out.push(Collection { category: e.category, recipes: vec![id] });
                }
            }
        }
        self.collections = out;
        self.collections_by_category = by_category;
    }

    /// Recipe displayable in this screen (§ 10.2).
    fn selected(&self, id: i32, kind: Kind) -> bool {
        let Some((e, _)) = self.known_recipes.get(&id) else { return false };
        let (gw, gh) = match kind {
            Kind::Player => (2, 2),
            Kind::Crafting => (3, 3),
            _ => return matches!(e.display, RecipeDisplay::Furnace { .. }),
        };
        match &e.display {
            RecipeDisplay::Shaped { width, height, .. } => *width <= gw && *height <= gh,
            RecipeDisplay::Shapeless { ingredients, .. } => ingredients.len() as i32 <= gw * gh,
            _ => false,
        }
    }

    /// Recompute of the "craftable" if the content changed (§ 10.2).
    pub fn refresh_craftable(&mut self, inv: &PlayerInventory, kind: Kind, ctx: &Ctx<'_>) {
        let counts = if self.opts.content_sequence {
            let Some(counts) = self.counted_content_change(inv, kind, ctx) else { return };
            counts
        } else {
            let Some(counts) = self.hashed_content_change(inv, kind, ctx) else { return };
            counts
        };
        self.craftable.clear();
        self.craftable_version += 1;
        if self.opts.ingredient_sets {
            self.ingredient_sets.follow((self.generation, ctx.rec.generation), ctx.rec);
        }
        for (&id, (e, _)) in &self.known_recipes {
            if !self.selected(id, kind) {
                continue;
            }
            let Some(req) = &e.requirements else { continue };
            let craftable = if self.opts.ingredient_sets {
                let IngredientSets { by_recipe, tags, .. } = &mut self.ingredient_sets;
                let sets = by_recipe.entry(id).or_insert_with(|| req.iter().map(|h| tags.items(h, ctx.rec)).collect());
                can_assign(sets, &counts)
            } else {
                let sets: Vec<Vec<i32>> = req.iter().map(|h| ctx.ids_or_tag(h)).collect();
                can_assign(&sets, &counts)
            };
            if craftable {
                self.craftable.insert(id);
            }
        }
    }

    /// Old path: the units counted per item, if their hash (with the screen and the book's
    /// generation) changed since the last computation.
    fn hashed_content_change(&mut self, inv: &PlayerInventory, kind: Kind, ctx: &Ctx<'_>) -> Option<HashMap<i32, i32>> {
        let uncounted = UncountedComponents::of(ctx);
        let counted = counted_stacks(inv, kind).filter(|s| uncounted.counts(s)).map(|s| (s.item, s.count));
        let counts = unit_counts(counted, ctx);
        let mut v: Vec<_> = counts.iter().collect();
        v.sort();
        // `| 1`: never the "to recompute" fingerprint (0).
        let fingerprint = crate::cache_key::cache_key(&(v, format!("{kind:?}"), self.generation)) | 1;
        if fingerprint == self.craftable_fingerprint {
            return None;
        }
        self.craftable_fingerprint = fingerprint;
        Some(counts)
    }

    /// New path: the units counted per item, if the counted stacks (with the screen and the
    /// book's generation) differ from those of the last computation. Comparing the stacks costs
    /// one pass and no allocation on the frames where nothing changed, the usual ones.
    fn counted_content_change(&mut self, inv: &PlayerInventory, kind: Kind, ctx: &Ctx<'_>) -> Option<HashMap<i32, i32>> {
        let uncounted = *self.uncounted_components.get_or_insert_with(|| UncountedComponents::of(ctx));
        let mut now = std::mem::take(&mut self.counted_now);
        now.clear();
        now.extend(counted_stacks(inv, kind).map(|s| (s.item, s.count, uncounted.counts(s))));
        let unchanged = self
            .counted_content
            .as_ref()
            .is_some_and(|c| c.kind == kind && c.book_generation == self.generation && c.stacks == now);
        if unchanged {
            self.counted_now = now;
            return None;
        }
        let counts = unit_counts(now.iter().filter(|s| s.2).map(|s| (s.0, s.1)), ctx);
        let content = CountedContent { kind, book_generation: self.generation, stacks: now };
        // The previous stacks' buffer serves the next frame.
        self.counted_now = self.counted_content.replace(content).map(|c| c.stacks).unwrap_or_default();
        Some(counts)
    }

    fn category_ids(&self, ctx: &Ctx<'_>, names: &[&str]) -> Vec<i32> {
        let reg = ctx.data.registry("minecraft:recipe_book_category").map(|r| &r.entries[..]).unwrap_or(&[]);
        names
            .iter()
            .filter_map(|n| reg.iter().position(|e| e.strip_prefix("minecraft:").unwrap_or(e) == *n).map(|i| i as i32))
            .collect()
    }

    /// Collections of a tab (§ 10.1), in category order for the search.
    fn tab_collections(&self, tab: usize, ctx: &Ctx<'_>) -> Vec<usize> {
        let def = &tabs(self.book)[tab.min(tabs(self.book).len() - 1)];
        let cats = if def.categories.is_empty() {
            self.category_ids(ctx, search_categories(self.book))
        } else {
            self.category_ids(ctx, def.categories)
        };
        if self.opts.collections_by_category {
            // Collections of each category in collection order: what the scan below finds.
            let of = |c: &i32| self.collections_by_category.get(c).into_iter().flatten().copied();
            return cats.iter().flat_map(of).collect();
        }
        cats.iter()
            .flat_map(|&c| self.collections.iter().enumerate().filter(move |(_, x)| x.category == c).map(|(i, _)| i))
            .collect()
    }

    /// A recipe of the collection is displayable in this screen.
    fn has_selected(&self, collection: usize, kind: Kind) -> bool {
        self.collections[collection].recipes.iter().any(|&id| self.selected(id, kind))
    }

    fn shown_recipes(&self, collection: usize, kind: Kind) -> Vec<i32> {
        let filter = self.settings[self.book].1;
        self.collections[collection]
            .recipes
            .iter()
            .copied()
            .filter(|&id| if filter { self.craftable.contains(&id) } else { self.selected(id, kind) })
            .collect()
    }

    /// Recipes the `k`-th listed collection shows: kept in the view, or computed again.
    fn shown_of<'v>(&self, view: &'v PageView, k: usize, kind: Kind) -> Cow<'v, [i32]> {
        match view.shown.get(k) {
            Some(kept) => Cow::Borrowed(kept.get_or_init(|| self.shown_recipes(view.listed[k], kind))),
            None => Cow::Owned(self.shown_recipes(view.listed[k], kind)),
        }
    }

    /// What the pages show (§ 10.1–11.2): kept from the previous frame while its inputs are the
    /// same (`RUSTCRAFT_OPT_RECIPE_BOOK_CACHE`), built again otherwise.
    fn page_view(
        &mut self,
        kind: Kind,
        ctx: &Ctx<'_>,
        lang: &rc_text::Lang,
        it: &HotbarItems<'_>,
        ench: &[String],
    ) -> Rc<PageView> {
        let searching = !self.search.text.is_empty();
        if searching {
            self.ensure_index(ctx, lang, it, ench);
        }
        let key = PageViewKey {
            book_generation: self.generation,
            craftable_version: self.craftable_version,
            book: self.book,
            tab: self.tab,
            filter: self.settings[self.book].1,
            kind,
            search_index: self.index.as_ref().filter(|_| searching).map(|x| x.0),
        };
        if let Some(view) = &self.page_view
            && view.key == key
            && view.search == self.search.text
        {
            return view.clone();
        }
        let view = Rc::new(self.build_page_view(key, kind, ctx));
        if self.opts.page_cache {
            self.page_view = Some(view.clone());
        }
        view
    }

    fn build_page_view(&self, key: PageViewKey, kind: Kind, ctx: &Ctx<'_>) -> PageView {
        let listed = self.listed(kind, ctx);
        let shown_tabs = (0..tabs(self.book).len())
            .filter(|&t| {
                tabs(self.book)[t].categories.is_empty()
                    || self.tab_collections(t, ctx).into_iter().any(|c| self.has_selected(c, kind))
            })
            .collect();
        let (mut shown, mut search) = (Vec::new(), Vec::new());
        if self.opts.page_cache {
            shown.resize_with(listed.len(), Default::default);
            search.clone_from(&self.search.text);
        }
        PageView { key, search, listed, tabs: shown_tabs, shown }
    }

    /// Collections listed on the pages (§ 11.2); the search index is up to date.
    fn listed(&self, kind: Kind, ctx: &Ctx<'_>) -> Vec<usize> {
        let q = self.search.value().to_lowercase();
        let filter = self.settings[self.book].1;
        let idx = self.index.as_ref().map(|x| &x.1);
        self.tab_collections(self.tab, ctx)
            .into_iter()
            .filter(|&c| self.has_selected(c, kind))
            .filter(|&c| {
                q.is_empty()
                    || self.collections[c].recipes.iter().any(|id| {
                        idx.and_then(|m| m.get(id)).is_some_and(|lines| match q.split_once(':') {
                            None => lines.iter().any(|l| l.contains(&q)),
                            Some((a, b)) => lines.iter().any(|l| {
                                l.split_once(':').is_some_and(|(ns, p)| ns.contains(a.trim()) && p.contains(b.trim()))
                            }),
                        })
                    })
            })
            .filter(|&c| !filter || self.collections[c].recipes.iter().any(|id| self.craftable.contains(id)))
            .collect()
    }

    /// Search index (§ 10.3): tooltip lines of the results and ids. Like the game, it is made again
    /// after a book packet or a language change only: a tags packet alone leaves the results of a
    /// tag display indexed with the former tags (the received data are not part of the key).
    fn ensure_index(&mut self, ctx: &Ctx<'_>, lang: &rc_text::Lang, it: &HotbarItems<'_>, ench: &[String]) {
        let key = SearchIndexKey { language: lang.generation, listed_content: self.generation, server_data: 0 };
        if self.index.as_ref().is_some_and(|x| x.0 == key) {
            return;
        }
        if self.opts.shared_result_stacks {
            // The result stacks resolved here serve the page buttons too.
            let ids: Vec<i32> = self.known_recipes.keys().copied().collect();
            self.result_stacks.follow((self.generation, ctx.rec.generation));
            self.result_stacks.resolve(&ids, &self.known_recipes, ctx);
        }
        let results: Vec<(i32, Cow<'_, [ItemStack]>)> = self
            .known_recipes
            .iter()
            .map(|(&id, (e, _))| match self.opts.shared_result_stacks {
                true => (id, Cow::Borrowed(self.result_stacks.of(id))),
                false => (id, Cow::Owned(ctx.resolve(e.display.result()))),
            })
            .collect();
        let index = index_lines(&results, self.opts.index_threads, it, |it, stacks| {
            search_lines(stacks, it, ench, lang, ctx.item_names)
        });
        self.index = Some((key, index));
    }

    /// Recipe shown by the `n`-th listed collection (demos).
    pub fn nth_recipe(&self, kind: Kind, ctx: &Ctx<'_>, n: usize) -> Option<i32> {
        let cats: Vec<i32> = self.collections.iter().map(|c| c.category).collect();
        let sel = self.known_recipes.keys().filter(|&&id| self.selected(id, kind)).count();
        eprintln!(
            "book: {} recipes, {} collections, {} selected, tab {} → {} collections, categories {:?}, settings {:?}",
            self.known_recipes.len(),
            self.collections.len(),
            sel,
            self.tab,
            self.tab_collections(self.tab, ctx).len(),
            {
                let mut c = cats.clone();
                c.sort_unstable();
                c.dedup();
                c
            },
            self.settings
        );
        let cols: Vec<usize> =
            self.tab_collections(self.tab, ctx).into_iter().filter(|&c| self.has_selected(c, kind)).collect();
        self.shown_recipes(*cols.get(n)?, kind).first().copied()
    }

    /// Opening a screen: book visible according to the settings (§ 11.1). The game builds a new
    /// book for every screen, so only the server's open / filter settings and the known recipes
    /// carry over: empty search, first tab and page, no last placed or clicked recipe, ingredient
    /// cycle restarted.
    pub fn on_screen(&mut self, kind: Kind) {
        match book_type(kind) {
            Some(b) => {
                self.book = b;
                self.visible = self.settings[b].0;
            }
            None => self.visible = false,
        }
        self.search = Self::empty_search_field();
        self.tab = 0;
        self.page = 0;
        self.time = 0;
        self.last_placed = None;
        self.last_recipe = None;
        // New screen: fresh tab buttons, checked at the first drawing.
        self.tab_anim = [0.0; 5];
        self.tab_bounce_pending = true;
        self.overlay = None;
        self.focused = false;
        self.focus_to = None;
        self.hovered = Default::default();
        self.held = false;
        self.skip_release = false;
        self.forget_craftable();
    }

    pub(crate) fn narrow(gui: &Gui) -> bool {
        (gui.width as i32) < 379
    }

    /// Corner of the book.
    fn corner(gui: &Gui) -> (i32, i32) {
        let d = if Self::narrow(gui) { 0 } else { 86 };
        ((gui.width as i32 - 147) / 2 - d, (gui.height as i32 - 166) / 2)
    }

    /// Geometry of the book on this frame for the page view `view`.
    fn layout(&self, gui: &Gui, view: &PageView) -> Layout {
        let (bx, by) = Self::corner(gui);
        let listed = view.listed.len();
        let pages = listed.div_ceil(20).max(1);
        let first = self.page_of(pages) * 20;
        Layout { bx, by, page_items: first..listed.min(first + 20), pages }
    }

    /// Page shown out of `pages`: typing, the filter and new contents keep the current one while it
    /// exists, else the book goes back to the first; only another tab always starts from it.
    fn page_of(&self, pages: usize) -> usize {
        if self.page < pages { self.page } else { 0 }
    }

    /// The mouse is over the tabs, where an item is not thrown away.
    pub fn over_tabs(&self, m: (f32, f32)) -> bool {
        let (l, height) = (&self.drawn, 27 * self.drawn_tabs.len() as i32);
        self.visible && MouseAt::of(Some(m)).over(l.bx - 30, l.by + 3, 35, height)
    }

    /// What the keyboard reaches: the book as last drawn, then its button on the screen of kind `kind`
    /// whose image is at the abscissa `gx`.
    pub(crate) fn nodes(&self, gui: &Gui, kind: Kind, gx: i32) -> Vec<Node> {
        let toggle_tab = if kind == Kind::Player { AFTER_RESULT_TAB } else { BOOK_TAB };
        let button = Self::button_pos(gui, kind, gx).filter(|_| !(self.visible && Self::narrow(gui)));
        let button = button.map(|(x, y)| Node::button(toggle_tab, TOGGLE, (x, y, 20, 18)));
        self.visible.then(|| self.book_node()).into_iter().chain(button).collect()
    }

    fn book_node(&self) -> Node {
        let l = &self.drawn;
        let (bx, by) = (l.bx, l.by);
        let target = |first: u32, i: usize| Target::Button(first + i as u32);
        let tabs = l.tabs(&self.drawn_tabs).map(|(x, y, t)| (target(TABS, t), (x, y, 35, 27)));
        let mut inside = vec![
            Node::tabs(0, Some(target(TABS, self.tab)), tabs.collect()),
            Node::button(0, SEARCH, (bx + 25, by + 13, 81, 14)),
            Node::button(0, FILTER, (bx + 110, by + 12, 26, 16)),
        ];
        let mut page = Vec::new();
        if let Some(o) = &self.overlay {
            inside.push(o.node());
        } else {
            let buttons = l.buttons().enumerate().map(|(i, (x, y, _))| (target(RECIPES, i), (x, y, 25, 25)));
            page.push(Node::area(0, (bx + 11, by + 31, 125, 100), 100, buttons.collect()));
        }
        let arrow = |id, dx| Node::button(0, id, (bx + dx, by + 137, 12, 17));
        page.extend((self.page > 0).then(|| arrow(PREVIOUS, 38)));
        page.extend((self.page + 1 < l.pages).then(|| arrow(NEXT, 93)));
        inside.push(Node::panel(0, (bx + 11, by + 31, 125, 126), page));
        Node::panel(BOOK_TAB, (bx, by, 147, 166), inside)
    }

    /// The variants menu closes; the focus goes back to the button that opened it. False without a menu.
    pub(crate) fn close_variants(&mut self) -> bool {
        let Some(o) = self.overlay.take() else { return false };
        self.focus_to = Some(Target::Button(RECIPES + o.opener as u32));
        true
    }

    pub(crate) fn variants_open(&self) -> bool {
        self.overlay.is_some()
    }

    /// Tab leaves the variants menu, which closes.
    pub(crate) fn hide_variants(&mut self) {
        self.overlay = None;
    }

    /// Elements of the variants menu alone, which holds the arrows.
    pub(crate) fn variants_node(&self) -> Option<Node> {
        self.overlay.as_ref().map(Overlay::node)
    }

    /// Book button of the screen (`inventories.md` § 5.1, 5.5, 5.6).
    pub fn button_pos(gui: &Gui, kind: Kind, gx: i32) -> Option<(i32, i32)> {
        let h2 = gui.height as i32 / 2;
        match kind {
            Kind::Player => Some((gx + 104, h2 - 22)),
            Kind::Crafting => Some((gx + 5, h2 - 49)),
            Kind::Furnace(_) => Some((gx + 20, h2 - 49)),
            _ => None,
        }
    }

    /// Book toggle (button, Esc in narrow mode).
    pub fn toggle(&mut self, link: &rc_client::link::Link) {
        self.set_visible(!self.visible, link);
    }

    /// Shows or hides the book: the open setting follows and the settings go to the
    /// server each time. Shown: fresh search field (no focus) and tab buttons; hidden:
    /// variants menu closed.
    pub fn set_visible(&mut self, visible: bool, link: &rc_client::link::Link) {
        if visible {
            self.focused = false;
            self.tab_anim = [0.0; 5];
            self.tab_bounce_pending = true;
        } else {
            self.overlay = None;
        }
        self.visible = visible;
        self.settings[self.book].0 = visible;
        let (o, f) = self.settings[self.book];
        let _ = link.send_recipe_book_settings(self.book as i32, o, f);
    }

    /// Screen tick: the book follows the open setting (the server can change it), and
    /// every change of visibility echoes the settings back like a toggle.
    pub fn follow_settings(&mut self, link: &rc_client::link::Link) {
        let open = self.settings[self.book].0;
        if self.visible != open {
            self.set_visible(open, link);
        }
    }

    /// Ghost recipe received (§ 11.4).
    pub fn on_ghost(&mut self, window: i32, display: &RecipeDisplay, inv: &PlayerInventory, ctx: &Ctx<'_>) {
        let (kind, slots, cur, _) = crate::screens::current(inv);
        if window != cur || book_type(kind).is_none() {
            return;
        }
        let mut out = Vec::new();
        out.push((if matches!(kind, Kind::Furnace(_)) { 2 } else { 0 }, ctx.resolve(display.result()), true));
        let (gw, gh) = if kind == Kind::Player { (2, 2) } else { (3, 3) };
        match display {
            RecipeDisplay::Shaped { width, height, ingredients, .. } => {
                let (dx, dy) = (centre_offset(gw, *width), centre_offset(gh, *height));
                for (k, d) in ingredients.iter().enumerate() {
                    let (c, r) = (k as i32 % width, k as i32 / width);
                    let cell = (r + dy) * gw + c + dx;
                    out.push((1 + cell as usize, ctx.resolve(d), false));
                }
            }
            RecipeDisplay::Shapeless { ingredients, .. } => {
                for (k, d) in ingredients.iter().enumerate() {
                    out.push((1 + k, ctx.resolve(d), false));
                }
            }
            RecipeDisplay::Furnace { ingredient, fuel, .. } => {
                out.push((0, ctx.resolve(ingredient), false));
                if slots.get(1).is_some_and(Option::is_none) {
                    out.push((1, ctx.resolve(fuel), false));
                }
            }
            _ => {}
        }
        out.retain(|x| !x.1.is_empty());
        self.ghost = Some(Ghost { window, slots: out });
    }

    /// Click on a crafting slot: ghost and last recipe cleared (§ 12).
    pub fn crafting_click(&mut self, kind: Kind, slot: i16) {
        let craft = match kind {
            Kind::Player => (0..5).contains(&slot),
            Kind::Crafting => (0..10).contains(&slot),
            Kind::Furnace(_) => (0..3).contains(&slot),
            _ => false,
        };
        if craft {
            self.ghost = None;
            self.last_placed = None;
            self.forget_craftable();
        }
    }

    /// Placement of a recipe; false if refused (non-craftable recipe already placed). Retained for the
    /// repeat key.
    fn place(&mut self, id: i32, window: i32, shift: bool, link: &rc_client::link::Link) -> bool {
        if !self.craftable.contains(&id) && self.last_placed == Some(id) {
            return false;
        }
        self.last_placed = Some(id);
        self.last_recipe = Some(id);
        self.ghost = None;
        let _ = link.send_place_recipe(window, id, shift);
        true
    }

    /// Placement by a click (recipe button or variant): the narrow book then closes, which
    /// writes the open setting and sends it (otherwise the next tick would show it again).
    /// The button takes the click even if the placement is refused.
    fn place_clicked(&mut self, id: i32, window: i32, shift: bool, narrow: bool, link: &rc_client::link::Link) {
        if self.place(id, window, shift, link) && narrow {
            self.set_visible(false, link);
        }
    }

    /// The repeat key places the last recipe again, with its button's sound: false if there is none.
    pub(crate) fn repeat(&mut self, window: i32, shift: bool, narrow: bool, link: &rc_client::link::Link) -> bool {
        let Some(id) = self.last_recipe.filter(|_| self.visible) else { return false };
        self.clicks += 1;
        self.place_clicked(id, window, shift, narrow, link);
        true
    }

    /// Mouse press (0 left, 1 right, others as is); true if the book or its button consumed it. The
    /// book comes first (never for a spectator), then a narrow book swallows what is left, then the
    /// book button of the screen.
    #[allow(clippy::too_many_arguments)]
    pub fn press(
        &mut self,
        gui: &Gui,
        inv: &PlayerInventory,
        it: &HotbarItems<'_>,
        ench: &[String],
        ctx: &Ctx<'_>,
        m: (f32, f32),
        button: u8,
        shift: bool,
        spectator: bool,
        link: &rc_client::link::Link,
    ) -> bool {
        let (kind, slots, window, _) = crate::screens::current(inv);
        let narrow = Self::narrow(gui);
        let at = MouseAt::of(Some(m));
        self.held = button == 0;
        if self.visible {
            if !spectator {
                let view = self.page_view(kind, ctx, &gui.lang, it, ench);
                let layout = self.layout(gui, &view);
                if self.press_book(&view, &layout, kind, window, at, button, shift, narrow, link) {
                    return true;
                }
            }
            if narrow {
                return true;
            }
        }
        let (gx, _, _, _) = crate::screens::origin(gui, kind, slots.len(), (self.visible, narrow));
        Self::button_pos(gui, kind, gx).is_some_and(|corner| self.press_book_button(kind, corner, at, button, link))
    }

    /// Press on the slots' side of the screen: true if it is on the book button, at `(x, y)`.
    fn press_book_button(
        &mut self,
        kind: Kind,
        (x, y): (i32, i32),
        at: MouseAt,
        button: u8,
        link: &rc_client::link::Link,
    ) -> bool {
        if !at.over(x, y, 20, 18) {
            return false;
        }
        if button == 0 {
            self.press_button(kind, link);
        }
        button == 0
    }

    /// The book button of the screen is activated (click, then Enter or Space). The screen moves
    /// under the mouse; the inventory alone, not the crafting table nor the furnaces, then ignores
    /// the next release, which would throw the item held or put it down elsewhere.
    pub(crate) fn press_button(&mut self, kind: Kind, link: &rc_client::link::Link) {
        self.clicks += 1;
        self.toggle(link);
        self.skip_release = kind == Kind::Player;
    }

    /// A mouse button, any of them, comes up: true if the slots must not see it.
    pub fn release(&mut self) -> bool {
        self.held = false;
        std::mem::take(&mut self.skip_release)
    }

    /// Mouse moved: true if the search field took it (focus on it, left button held), which leaves
    /// nothing to the slots.
    pub fn motion(&mut self, gui: &Gui, m: (f32, f32)) -> bool {
        self.motion_from(Self::corner(gui).0, MouseAt::of(Some(m)))
    }

    fn motion_from(&mut self, bx: i32, at: MouseAt) -> bool {
        let taken = self.visible && self.focused && self.held;
        if taken {
            self.search.drag(at.x - (bx + 25), 81);
        }
        taken
    }

    /// Press in the visible book: variants menu, page arrows, recipe buttons, search field, filter,
    /// tabs. What takes it takes the focus from the search field; a press on nothing leaves it there.
    #[allow(clippy::too_many_arguments)]
    fn press_book(
        &mut self,
        view: &PageView,
        layout: &Layout,
        kind: Kind,
        window: i32,
        at: MouseAt,
        button: u8,
        shift: bool,
        narrow: bool,
        link: &rc_client::link::Link,
    ) -> bool {
        // Variants menu open: every click goes to it (§ 11.5), whatever is under the mouse. A left
        // click on a variant places it (click sound) and the menu stays open; any other closes it.
        if let Some(o) = self.overlay.take() {
            let hit = o.recipes.iter().enumerate().find_map(|(i, &(id, _))| {
                let (x, y) = (o.x + 4 + 25 * (i as i32 % o.cols), o.y + 5 + 25 * (i as i32 / o.cols));
                (button == 0 && at.over(x, y, 24, 24)).then_some(id)
            });
            self.overlay = Some(o);
            match hit {
                Some(id) => {
                    self.clicks += 1;
                    self.place_clicked(id, window, shift, narrow, link);
                }
                None => _ = self.close_variants(),
            }
            return true;
        }
        let page = self.page_of(layout.pages);
        if button == 0 {
            for (shown, dx, target) in [(page + 1 < layout.pages, 93, page + 1), (page > 0, 38, page.wrapping_sub(1))] {
                if shown && at.over(layout.bx + dx, layout.by + 137, 12, 17) {
                    self.clicks += 1;
                    self.page = target;
                    self.focused = false;
                    // The arrow the keyboard is on is gone: the other one takes the focus.
                    if crate::input_mode::keyboard() && target == 0 {
                        self.focus_to = Some(Target::Button(NEXT));
                    } else if crate::input_mode::keyboard() && target + 1 == layout.pages {
                        self.focus_to = Some(Target::Button(PREVIOUS));
                    }
                    return true;
                }
            }
        }
        // Recipe button: placement by the left button, variants menu by the right one, if there are any.
        if button <= 1
            && let Some((x, y, k)) = layout.buttons().find(|&(x, y, _)| at.over(x, y, 25, 25))
        {
            let shown = self.shown_of(view, k, kind);
            if shown.is_empty() || button == 1 && shown.len() == 1 {
                return false;
            }
            self.clicks += 1;
            self.focused = false;
            if button == 0 {
                let id = shown[(self.time / 30) as usize % shown.len()];
                self.place_clicked(id, window, shift, narrow, link);
            } else {
                self.open_variants(&shown, (x, y), k - layout.page_items.start, layout);
            }
            return true;
        }
        if button != 0 {
            return false;
        }
        // The magnifier gives the focus without moving the cursor.
        if at.over(layout.bx + 8, layout.by + 13, 17, 14) {
            self.focused = true;
            return true;
        }
        if at.over(layout.bx + 25, layout.by + 13, 81, 14) {
            self.focused = true;
            self.search.click(at.x - (layout.bx + 25), 81, shift, self.quick);
            return true;
        }
        if at.over(layout.bx + 110, layout.by + 12, 26, 16) {
            self.focused = false;
            self.clicks += 1;
            self.settings[self.book].1 = !self.settings[self.book].1;
            let (o, f) = self.settings[self.book];
            let _ = link.send_recipe_book_settings(self.book as i32, o, f);
            self.forget_craftable();
            return true;
        }
        // The chosen tab is drawn 2 px to the left, its click zone does not move.
        let Some((_, _, t)) = layout.tabs(&view.tabs).find(|&(x, y, _)| at.over(x, y, 35, 27)) else { return false };
        self.focused = false;
        if self.tab != t {
            self.clicks += 1;
            self.tab = t;
            self.page = 0;
        }
        true
    }

    /// Variants menu of a button of several recipes (§ 11.5): the craftable ones first, then (book
    /// not filtered) the others.
    fn open_variants(&mut self, shown: &[i32], button: (i32, i32), opener: usize, layout: &Layout) {
        let mut recipes: Vec<(i32, bool)> =
            shown.iter().filter(|id| self.craftable.contains(*id)).map(|&id| (id, true)).collect();
        if !self.settings[self.book].1 {
            recipes.extend(shown.iter().filter(|id| !self.craftable.contains(*id)).map(|&id| (id, false)));
        }
        let t = recipes.len() as i32;
        let cols = if t <= 16 { 4 } else { 5 };
        let (x, y) = overlay_origin(button, t, cols, (layout.bx + 73, layout.by + 94));
        self.overlay = Some(Overlay { x, y, cols, recipes, opener });
        self.focus_to = Some(Target::Button(VARIANTS));
    }

    /// Key: true if consumed (`clicks`: button sounds to play), by a visible book and not for a
    /// spectator. Esc closes the variants menu, then a narrow book; search with focus: everything goes
    /// to it except Esc; chat key: focus of the search (its character is not typed); repeat key: the
    /// last clicked recipe is placed again.
    #[allow(clippy::too_many_arguments)]
    pub fn key(
        &mut self,
        k: winit::keyboard::KeyCode,
        mods: winit::keyboard::ModifiersState,
        text: Option<&str>,
        (chat_key, repeat_key): (bool, bool),
        narrow: bool,
        window: i32,
        spectator: bool,
        link: &rc_client::link::Link,
    ) -> bool {
        let escape = k == winit::keyboard::KeyCode::Escape;
        if !self.visible || spectator {
            return false;
        }
        if escape && self.close_variants() {
            return true;
        }
        if escape && narrow {
            self.toggle(link);
            return true;
        }
        if self.focused {
            if escape {
                return false;
            }
            let (mut used, _) = self.search.key(k, mods);
            if let Some(t) = text.and_then(crate::widgets::chat_typed) {
                self.search.insert(&t);
                used = true;
            }
            // Every input taken by the field rereads the easter egg word.
            if used && self.search.value().to_lowercase() == "excitedze" {
                self.pirate = true;
            }
            return true;
        }
        if chat_key && self.overlay.is_none() {
            self.focused = true;
            return true;
        }
        repeat_key && self.repeat(window, mods.shift_key(), narrow, link)
    }

    /// Drawing (§ 11) after the container screen.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        gui: &mut Gui,
        queue: &wgpu::Queue,
        inv: &PlayerInventory,
        it: &HotbarItems<'_>,
        ench: &[String],
        ctx: &Ctx<'_>,
        mouse: Option<(f32, f32)>,
        link: &rc_client::link::Link,
    ) {
        let (kind, slots, window, _) = crate::screens::current(inv);
        if book_type(kind).is_none() {
            return;
        }
        self.cursor = 0;
        let narrow = Self::narrow(gui);
        let (x, y, _, _) = crate::screens::origin(gui, kind, slots.len(), (self.visible, narrow));
        let screen = ScreenPlace { kind, window, slots: slots.len(), x, y };
        let at = MouseAt::of(mouse);
        let mut items = std::mem::take(&mut self.to_draw);
        let mut hover = Hover::default();
        gui.next_layer();
        // A book shown alone (narrow screen) hides the screen, its button included.
        if !(self.visible && narrow)
            && let Some((bx, by)) = Self::button_pos(gui, kind, screen.x)
        {
            let lit = at.over(bx, by, 20, 18);
            let name = if lit { "recipe_book/button_highlighted" } else { "recipe_book/button" };
            gui.sprite(name, bx as f32, by as f32, 20.0, 18.0, WHITE);
            crate::widgets::button_cursor(lit, true);
            if lit {
                hover.widget = Some((vec![translated_line(gui, "gui.recipebook.tooltip")], (bx, by, 20, 18)));
            }
        }
        if !(self.visible && narrow) {
            self.place_ghost(gui, screen, at, &mut items, &mut hover);
        }
        if !self.visible {
            self.flush_items(gui, queue, it, &mut items);
            self.to_draw = items;
            self.veil_ghost(gui, screen);
            return self.draw_hover_tooltip(gui, queue, it, ench, hover, mouse);
        }
        self.refresh_craftable(inv, kind, ctx);
        let view = self.page_view(kind, ctx, &gui.lang, it, ench);
        let layout = self.layout(gui, &view);
        self.page = self.page_of(layout.pages);
        if !view.tabs.contains(&self.tab) {
            self.tab = 0;
        }
        self.drawn = layout.clone();
        self.drawn_tabs.clear();
        self.drawn_tabs.extend_from_slice(&view.tabs);
        // Under the variants menu, nothing sees the mouse.
        let variants_at = at;
        let at = if self.overlay.is_some() { MouseAt::of(None) } else { at };
        gui.next_layer();
        let (bx, by) = (layout.bx as f32, layout.by as f32);
        gui.sprite_region("bg/recipe_book", 256.0, 256.0, 1.0, 1.0, bx, by, 147.0, 166.0);
        self.draw_search_field(gui, queue, &layout, at);
        self.draw_filter(gui, &layout, at, &mut hover);
        self.hovered = if at.over(layout.bx + 25, layout.by + 13, 81, 14) {
            narration::Hovered::Search
        } else if at.over(layout.bx + 110, layout.by + 12, 26, 16) {
            narration::Hovered::Filter
        } else if let Some((x, y, t)) = layout.tabs(&view.tabs).find(|&(x, y, _)| at.over(x, y, 35, 27)) {
            hover.widget = Some((vec![translated_line(gui, tab_name(self.book, t))], (x, y, 35, 27)));
            narration::Hovered::Tab(t)
        } else {
            narration::Hovered::Nothing
        };
        // A category tab holding a newly unlocked recipe (among those its filter shows) bounces
        // vertically for 15 ticks; checked when the book shows and when recipes change, before
        // the page marks its recipes as seen.
        let now = self.clock as f32 + it.pt;
        self.start_tab_bounce(&view.tabs, kind, ctx, now);
        self.draw_tabs(gui, &view, &layout, ctx, now, &mut items);
        let mut other_tabs = layout.tabs(&view.tabs).filter(|t| t.2 != self.tab);
        crate::widgets::button_cursor(other_tabs.any(|(x, y, _)| at.over(x, y, 35, 27)), true);
        self.draw_recipe_buttons(gui, it, ench, ctx, &view, &layout, at, link, &mut items, &mut hover);
        if layout.pages > 1 {
            self.draw_page_arrows(gui, queue, &layout, at, &mut hover);
        }
        self.flush_items(gui, queue, it, &mut items);
        if let Some([x, y, w, h]) = hover.front {
            gui.sprite("recipe_book/slot_highlight_front", x, y, w, h, WHITE);
        }
        if !narrow {
            self.veil_ghost(gui, screen);
        }
        self.draw_variants(gui, queue, it, ctx, variants_at, &mut items);
        self.to_draw = items;
        self.draw_hover_tooltip(gui, queue, it, ench, hover, mouse);
    }

    /// Ghost recipe on the screen's slots (§ 11.4): red fill, the stack of this cycle, its
    /// tooltip while hovered.
    fn place_ghost(&self, gui: &mut Gui, screen: ScreenPlace, at: MouseAt, items: &mut Vec<Drawn>, hover: &mut Hover) {
        let Some(ghost) = self.ghost.as_ref().filter(|g| g.window == screen.window) else { return };
        for (slot, stacks, result) in &ghost.slots {
            let d = menu::slot_def(screen.kind, *slot, screen.slots);
            let (x, y) = (screen.x + d.x, screen.y + d.y);
            if *result && screen.kind != Kind::Player {
                gui.fill((x - 4) as f32, (y - 4) as f32, (x + 20) as f32, (y + 20) as f32, 0x30ff_0000);
            } else {
                gui.fill(x as f32, y as f32, (x + 16) as f32, (y + 16) as f32, 0x30ff_0000);
            }
            let s = stacks[(self.time / 30) as usize % stacks.len()].clone();
            if at.over(x, y, 16, 16) {
                hover.ghost_stack = Some(s.clone());
            }
            items.push((s, x as f32, y as f32, (1.0, 1.0), *result, Owner::Nobody));
        }
    }

    /// Veil of the ghost slots, above their stacks.
    fn veil_ghost(&self, gui: &mut Gui, screen: ScreenPlace) {
        let Some(ghost) = self.ghost.as_ref().filter(|g| g.window == screen.window) else { return };
        for (slot, _, _) in &ghost.slots {
            let d = menu::slot_def(screen.kind, *slot, screen.slots);
            let (x, y) = ((screen.x + d.x) as f32, (screen.y + d.y) as f32);
            gui.fill(x, y, x + 16.0, y + 16.0, 0x30ff_ffff);
        }
    }

    /// Search field (§ 11.1): the hint while it is empty and without focus.
    fn draw_search_field(&mut self, gui: &mut Gui, queue: &wgpu::Queue, layout: &Layout, at: MouseAt) {
        let (x, y) = (layout.bx + 25, layout.by + 13);
        let over = at.over(x, y, 81, 14);
        crate::widgets::text_cursor(over, true);
        if self.search.text.is_empty() && !self.focused {
            let frame = if over { "widget/text_field_highlighted" } else { "widget/text_field" };
            gui.sprite(frame, x as f32, y as f32, 81.0, 14.0, WHITE);
            let keep = self.opts.kept_texts;
            let hint = self.search_hint.get(gui, keep, search_hint_line);
            gui.text(queue, hint, (x + 4) as f32, (y + 3) as f32, WHITE, true, 0);
        } else {
            let blink = self.focused && (self.time / 6).is_multiple_of(2);
            crate::widgets::draw_field_blink(gui, queue, &self.search, [x, y, 81, 14], self.focused || over, blink);
        }
    }

    /// Craftable filter button (§ 11.1), and its line while hovered.
    fn draw_filter(&self, gui: &mut Gui, layout: &Layout, at: MouseAt, hover: &mut Hover) {
        let filter = self.settings[self.book].1;
        let (x, y) = (layout.bx + 110, layout.by + 12);
        let hovered = at.over(x, y, 26, 16);
        let sprites = FILTER_BUTTON_IMAGES[usize::from(self.book != 0)][usize::from(filter)];
        gui.sprite(sprites[usize::from(hovered)], x as f32, y as f32, 26.0, 16.0, WHITE);
        crate::widgets::button_cursor(hovered, true);
        if hovered {
            let line = translated_line(gui, self.filter_key(filter));
            hover.widget = Some((vec![line], (x, y, 26, 16)));
        }
    }

    /// Tab column (§ 11.1): the chosen tab 2 px to the left, a bouncing tab scaled around its middle.
    fn draw_tabs(
        &self,
        gui: &mut Gui,
        view: &PageView,
        layout: &Layout,
        ctx: &Ctx<'_>,
        now: f32,
        items: &mut Vec<Drawn>,
    ) {
        for (x, y, t) in layout.tabs(&view.tabs) {
            let chosen = t == self.tab;
            let x = if chosen { x - 2 } else { x };
            let squeeze = bounce_squeeze(self.tab_anim[t] - now);
            let middle = y as f32 + 13.5;
            let scaled = |v: i32| middle + (v as f32 - middle) * squeeze;
            let sprite = if chosen { "recipe_book/tab_selected" } else { "recipe_book/tab" };
            gui.sprite(sprite, x as f32, scaled(y), 35.0, 27.0 * squeeze, WHITE);
            let icons = tabs(self.book)[t].icons;
            let xs: &[i32] = if icons.len() == 1 { &[9] } else { &[3, 14] };
            for (icon, dx) in icons.iter().zip(xs) {
                if let Some(id) = self.icon_item(icon, ctx) {
                    items.push((ctx.stack(id), (x + dx) as f32, scaled(y + 5), (1.0, squeeze), false, Owner::Nobody));
                }
            }
        }
    }

    /// Item of a tab icon: through the registry's index, or by a walk over the names (old path).
    fn icon_item(&self, icon: &str, ctx: &Ctx<'_>) -> Option<i32> {
        rc_data::ids::with_key(&["minecraft:", icon], |name| {
            if self.opts.kept_texts {
                ctx.data.registry_id("minecraft:item", name).map(|id| id as i32)
            } else {
                ctx.item_names.iter().position(|n| *n == name).map(|i| i as i32)
            }
        })
    }

    /// Recipe buttons of the page (§ 11.2–11.3): background, the result of the recipe of this
    /// cycle, the result's tooltip while hovered.
    #[allow(clippy::too_many_arguments)]
    fn draw_recipe_buttons(
        &mut self,
        gui: &mut Gui,
        it: &HotbarItems<'_>,
        ench: &[String],
        ctx: &Ctx<'_>,
        view: &PageView,
        layout: &Layout,
        at: MouseAt,
        link: &rc_client::link::Link,
        items: &mut Vec<Drawn>,
        hover: &mut Hover,
    ) {
        if self.opts.shared_result_stacks {
            self.result_stacks.follow((self.generation, ctx.rec.generation));
        }
        let now = self.clock as f32 + it.pt;
        for (x, y, k) in layout.buttons() {
            let shown = self.shown_of(view, k, view.key.kind);
            if shown.is_empty() {
                continue;
            }
            let squeeze = self.mark_seen(&shown, k % 20, now, link);
            // Scale around (x + 8, y + 12).
            let (px, py) = ((x + 8) as f32, (y + 12) as f32);
            let scaled = |v: i32, p: f32| p + (v as f32 - p) * squeeze;
            let collection = view.listed[k];
            let any_craftable = self.collections[collection].recipes.iter().any(|id| self.craftable.contains(id));
            let background = slot_sprite(shown.len() > 1, any_craftable);
            let place = [scaled(x, px), scaled(y, py), 25.0 * squeeze, 25.0 * squeeze];
            let [left, top, w, h] = place;
            gui.sprite(background, left, top, w, h, WHITE);
            let over = at.over(x, y, 25, 25);
            if over {
                gui.sprite("recipe_book/slot_highlight_back", left, top, w, h, WHITE);
                hover.front = Some(place);
                crate::widgets::button_cursor(true, true);
            }
            let Some((stack, identical_display)) = self.button_stack(&shown, (self.time / 30) as usize, ctx) else {
                continue;
            };
            if over {
                self.hovered = narration::Hovered::Recipe(k % 20, stack.clone(), shown.len() > 1);
            }
            let scale = (squeeze, squeeze);
            if identical_display {
                items.push((stack.clone(), scaled(x + 5, px), scaled(y + 5, py), scale, false, Owner::Player));
                items.push((stack.clone(), scaled(x + 3, px), scaled(y + 3, py), scale, false, Owner::Nobody));
            } else {
                items.push((stack.clone(), scaled(x + 4, px), scaled(y + 4, py), scale, false, Owner::Nobody));
            }
            if over {
                let tooltip = shared_cache::item_tooltip(&stack, it, ench, gui, crate::screens::advanced(), false);
                let more = if crate::input_mode::keyboard() {
                    "gui.recipebook.moreRecipes.keyboard"
                } else {
                    "gui.recipebook.moreRecipes"
                };
                hover.recipe_button = Some((tooltip, (shown.len() > 1).then_some(more)));
            }
        }
    }

    /// Highlighted recipes of a button that became visible (§ 11.3): seen, told to the server, and
    /// the slot bounces for 15 ticks (animation attached to the slot; `anim` = end tick). Returns
    /// the slot's scale on this frame.
    fn mark_seen(&mut self, shown: &[i32], slot: usize, now: f32, link: &rc_client::link::Link) -> f32 {
        for r in shown {
            if self.highlight.remove(r) {
                let _ = link.send_recipe_seen(*r);
                self.anim[slot] = now + 15.0;
            }
        }
        bounce_squeeze(self.anim[slot] - now)
    }

    /// The stack a recipe button shows at `cycle` (`None`: its recipe of the cycle shows none),
    /// and whether all the displayed items of all its recipes are identical (item and
    /// components) to the first: drawn twice, offset.
    fn button_stack(&mut self, shown: &[i32], cycle: usize, ctx: &Ctx<'_>) -> Option<(ItemStack, bool)> {
        let shown_count = shown.len();
        let id = shown[cycle % shown_count];
        if self.opts.shared_result_stacks {
            self.result_stacks.resolve(shown, &self.known_recipes, ctx);
            let results = self.result_stacks.of(id);
            if results.is_empty() {
                return None;
            }
            let stack = results[(cycle / shown_count) % results.len()].clone();
            let identical_display =
                shown_count > 1 && all_identical(shown.iter().flat_map(|r| self.result_stacks.of(*r)));
            return Some((stack, identical_display));
        }
        let resolve = |r: &i32| self.known_recipes.get(r).map(|e| ctx.resolve(e.0.display.result())).unwrap_or_default();
        let results = resolve(&id);
        if results.is_empty() {
            return None;
        }
        let stack = results[(cycle / shown_count) % results.len()].clone();
        let identical_display = shown_count > 1 && {
            let all: Vec<ItemStack> = shown.iter().flat_map(resolve).collect();
            all_identical(all.iter())
        };
        Some((stack, identical_display))
    }

    /// Page arrows, highlighted and with their line while hovered, and the page number (§ 11.2).
    fn draw_page_arrows(&mut self, gui: &mut Gui, queue: &wgpu::Queue, layout: &Layout, at: MouseAt, hover: &mut Hover) {
        let page = self.page;
        let arrows = [
            (page + 1 < layout.pages, 93, NEXT_PAGE_SPRITES, "next_page"),
            (page > 0, 38, PREVIOUS_PAGE_SPRITES, "previous_page"),
        ];
        for (shown, dx, sprites, key) in arrows {
            if !shown {
                continue;
            }
            let r = (layout.bx + dx, layout.by + 137, 12, 17);
            let hovered = at.over(r.0, r.1, r.2, r.3);
            gui.sprite(sprites[usize::from(hovered)], r.0 as f32, r.1 as f32, 12.0, 17.0, WHITE);
            crate::widgets::button_cursor(hovered, true);
            if hovered {
                self.hovered = narration::Hovered::Arrow(key);
                hover.widget = Some((vec![translated_line(gui, format!("gui.recipebook.{key}"))], r));
            }
        }
        let (line, width) = self.page_number_line(gui, page, layout.pages);
        gui.text(queue, line, (layout.bx + 73 - width / 2) as f32, (layout.by + 141) as f32, WHITE, true, 0);
    }

    /// The "page n of m" line and its width, kept until the page, the page count or the
    /// interface texts change (`RUSTCRAFT_OPT_RECIPE_BOOK_KEPT_TEXTS`).
    fn page_number_line(&mut self, gui: &Gui, page: usize, pages: usize) -> &(Vec<StyledChar>, i32) {
        if self.page_line_for != (page, pages) {
            self.page_line.forget();
            self.page_line_for = (page, pages);
        }
        self.page_line.get(gui, self.opts.kept_texts, |gui| {
            let args = vec![rc_text::Arg::Text((page + 1).to_string()), rc_text::Arg::Text(pages.to_string())];
            let page_of = Component::translate("gui.recipebook.page", args);
            let line = rc_text::styled_chars(&rc_text::flatten(&page_of, &gui.lang));
            let width = rc_text::width(gui, &line);
            (line, width)
        })
    }

    /// Variants menu (§ 11.5): a button per recipe, and the thumbnails of its ingredients (listed in
    /// `thumbnails`, empty before and after).
    fn draw_variants(
        &mut self,
        gui: &mut Gui,
        queue: &wgpu::Queue,
        it: &HotbarItems<'_>,
        ctx: &Ctx<'_>,
        at: MouseAt,
        thumbnails: &mut Vec<Drawn>,
    ) {
        let Some(o) = &self.overlay else { return };
        gui.next_layer();
        let t = o.recipes.len() as i32;
        let rows = (t + o.cols - 1) / o.cols;
        let (w, h) = ((t.min(o.cols) * 25 + 8) as f32, (rows * 25 + 8) as f32);
        gui.sprite("recipe_book/overlay_recipe", o.x as f32, o.y as f32, w, h, WHITE);
        let base = if self.book != 0 { "recipe_book/furnace_overlay" } else { "recipe_book/crafting_overlay" };
        for (i, &(id, craftable)) in o.recipes.iter().enumerate() {
            let (x, y, ..) = o.button(i);
            let state = if craftable { "" } else { "_disabled" };
            let over = at.over(x, y, 24, 24);
            crate::widgets::button_cursor(over, true);
            let highlight = if over { "_highlighted" } else { "" };
            gui.sprite(&format!("{base}{state}{highlight}"), x as f32, y as f32, 24.0, 24.0, WHITE);
            let Some((e, _)) = self.known_recipes.get(&id) else { continue };
            if over && let Some(result) = ctx.resolve(e.display.result()).into_iter().next() {
                self.hovered = narration::Hovered::Variant(i, result);
            }
            for (column, row, display) in overlay_cells(&e.display) {
                let stacks = ctx.resolve(display);
                if stacks.is_empty() {
                    continue;
                }
                let s = stacks[(self.time / 30) as usize % stacks.len()].clone();
                let (cx, cy) = (x + 2 + 3 + 7 * column, y + 2 + 3 + 7 * row);
                thumbnails.push((s, cx as f32 - 3.0, cy as f32 - 3.0, (0.375, 0.375), false, Owner::Player));
            }
        }
        self.flush_items(gui, queue, it, thumbnails);
    }

    /// Tooltip of what the mouse or the keyboard is on, drawn last: a ghost slot, else a recipe button,
    /// else a widget.
    fn draw_hover_tooltip(
        &mut self,
        gui: &mut Gui,
        queue: &wgpu::Queue,
        it: &HotbarItems<'_>,
        ench: &[String],
        hover: Hover,
        mouse: Option<(f32, f32)>,
    ) {
        let at = MouseAt::of(mouse);
        if let Some(s) = hover.ghost_stack {
            Self::draw_stack_tooltip(gui, queue, it, ench, &s, at);
        } else if let Some((result, more_recipes)) = hover.recipe_button {
            let tooltip = ExtendedTooltip::refresh(&mut self.button_tooltip, result, more_recipes, gui, |lines| {
                if let Some(more) = more_recipes {
                    lines.push(translated_line(gui, more));
                }
            });
            // Recipe button: component tooltip (no gap under the name).
            crate::screens::draw_text_tooltip(gui, queue, &tooltip.lines, tooltip.width, at.x, at.y);
        } else if let Some((lines, r)) = hover.widget {
            crate::widgets::draw_tooltip(gui, queue, &lines, r, mouse);
        }
    }

    /// Pending tab check (book shown, recipes changed): every shown category tab holding a
    /// highlighted recipe among those its filter shows starts its 15-tick bounce at `now`.
    fn start_tab_bounce(&mut self, shown: &[usize], kind: Kind, ctx: &Ctx<'_>, now: f32) {
        if !std::mem::take(&mut self.tab_bounce_pending) {
            return;
        }
        for &t in shown {
            let hot = !tabs(self.book)[t].categories.is_empty()
                && self
                    .tab_collections(t, ctx)
                    .into_iter()
                    .any(|c| self.shown_recipes(c, kind).iter().any(|id| self.highlight.contains(id)));
            if hot {
                self.tab_anim[t] = now + 15.0;
            }
        }
    }

    /// Ghost slot: component tooltip (no gap under the name), with the stack's style.
    fn draw_stack_tooltip(
        gui: &mut Gui,
        queue: &wgpu::Queue,
        it: &HotbarItems<'_>,
        ench: &[String],
        s: &ItemStack,
        at: MouseAt,
    ) {
        let tooltip = shared_cache::item_tooltip(s, it, ench, gui, crate::screens::advanced(), false);
        let style = tooltip.style.as_deref();
        crate::screens::draw_tooltip_ex(gui, queue, &tooltip.lines, tooltip.width, (at.x, at.y), false, style);
    }

    /// Up-to-date layers then drawing of the pending items (x, y, scale, decorations).
    fn flush_items(
        &mut self,
        gui: &mut Gui,
        queue: &wgpu::Queue,
        it: &HotbarItems<'_>,
        items: &mut Vec<Drawn>,
    ) {
        if items.is_empty() {
            return;
        }
        // Same indices from one frame to the next: the remembered render of an unchanged stack is used.
        let base = self.cursor;
        if self.cache.len() < base + items.len() {
            self.cache.resize_with(base + items.len(), || None);
        }
        if let Some(models) = gui.items.as_ref().map(|a| &a.models) {
            for (k, (s, .., owner)) in items.iter().enumerate() {
                let cache = &mut self.cache[base + k];
                match owner {
                    Owner::Player => refresh(cache, s, it, models, 2000 + k as i32),
                    Owner::Nobody => refresh_fake(cache, s, it, models),
                }
            }
        }
        gui.stratum(Blend::Premultiplied);
        for (k, (_, x, y, sc, ..)) in items.iter().enumerate() {
            if let Some(c) = &self.cache[base + k]
                && !c.layers.is_empty()
            {
                if *sc == (1.0, 1.0) {
                    gui.item(c.key, &c.layers, *x, *y, 0.0);
                } else {
                    gui.item_stretched(c.key, &c.layers, *x, *y, sc.0, sc.1);
                }
            }
        }
        gui.stratum(Blend::Normal);
        for (k, (_, x, y, _, deco, _)) in items.iter().enumerate() {
            if *deco && let Some(c) = &self.cache[base + k] {
                decorate(gui, queue, c, *x, *y, (c.stack.count, false));
            }
        }
        self.cursor += items.len();
        items.clear();
    }
}

#[cfg(test)]
mod click_tests;
#[cfg(test)]
pub(crate) mod equivalence_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlay_rises_by_whole_buttons() {
        // Center (100, 100): maximum bottom 150. Button at y = 140, 2 rows → bottom 190,
        // overflow 40 → raise by 2 buttons (50), not by 40 + 24 = 64.
        assert_eq!(overlay_origin((0, 140), 8, 4, (100, 100)), (0, 90));
        // Right: 4 columns from x = 120 → 220 > 150, overflow 70 → 2 buttons.
        assert_eq!(overlay_origin((120, 0), 4, 4, (100, 100)), (70, 0));
    }

    /// Slot displays resolved like the game: fuels from `cooking_fuel` (grouped by value),
    /// default components, coloured dyeing demo.
    #[test]
    fn slot_displays_follow_item_components() {
        let data = rc_testdata::version_data().expect("version data missing (extraction)");
        let names = data.registry("minecraft:item").expect("item registry").entries.clone();
        let rec = Received::default();
        let ctx = Ctx { data: &data, rec: &rec, item_names: &names };
        let id = |n: &str| names.iter().position(|x| x == &format!("minecraft:{n}")).expect(n) as i32;
        let items = |v: &[ItemStack]| v.iter().map(|s| s.item).collect::<Vec<_>>();
        // Fuels: 347 items from the report, each value in one block.
        let fuels = items(&ctx.resolve(&SlotDisplay::AnyFuel));
        assert_eq!(fuels.len(), 347);
        for n in ["coal", "oak_planks", "lava_bucket", "white_wool", "dried_kelp_block"] {
            assert!(fuels.contains(&id(n)), "{n} fuel");
        }
        for n in ["stone_slab", "crimson_stem", "bucket"] {
            assert!(!fuels.contains(&id(n)), "{n} not a fuel");
        }
        let groups: Vec<u16> = fuels.iter().map(|&i| data.items[i as usize].fuel).collect();
        assert!(groups.windows(2).all(|w| w[0] <= w[1]), "values grouped");
        // Default component: the red dye carries `dye` without a patch.
        let comp = |n: &str| ctx.component(n).expect(n);
        let only = SlotDisplay::OnlyWithComponent(
            Box::new(SlotDisplay::Composite(vec![SlotDisplay::Item(id("red_dye")), SlotDisplay::Item(id("stone"))])),
            i32::from(comp("minecraft:dye")),
        );
        assert_eq!(items(&ctx.resolve(&only)), vec![id("red_dye")]);
        // Dyeing: fastest target, colour of the dye (red 0xB02E26, blue 0x3C44AA).
        let both = |a: &str, b: &str| {
            Box::new(SlotDisplay::Composite(vec![SlotDisplay::Item(id(a)), SlotDisplay::Item(id(b))]))
        };
        let dyed = ctx.resolve(&SlotDisplay::Dyed(both("red_dye", "blue_dye"), both("leather_helmet", "leather_boots")));
        let dc = comp("minecraft:dyed_color");
        let shown: Vec<(i32, i32)> = dyed
            .iter()
            .map(|s| (s.item, i32::from_be_bytes(s.component(dc).expect("colour").try_into().unwrap())))
            .collect();
        let (h, b) = (id("leather_helmet"), id("leather_boots"));
        assert_eq!(shown, vec![(h, 0xB02E26), (b, 0xB02E26), (h, 0x3C44AA), (b, 0x3C44AA)]);
        // Target already dyed: mixture (black 0x1D1D21 + white 0xF9FFFE).
        let black = ItemStack { item: h, count: 3, added: vec![(dc, 0x1D1D21i32.to_be_bytes().into())], removed: Vec::new() };
        let mixed = ctx.resolve(&SlotDisplay::Dyed(
            Box::new(SlotDisplay::Item(id("white_dye"))),
            Box::new(SlotDisplay::Stack(black)),
        ));
        assert_eq!(mixed.len(), 1);
        assert_eq!(mixed[0].count, 1);
        let rgb = i32::from_be_bytes(mixed[0].component(dc).unwrap().try_into().unwrap());
        assert_eq!(rgb, rc_sim::mobs::apply_dyes(Some(0x1D1D21), &[0xF9FFFE]));
        assert_eq!(mixed[0].added.iter().filter(|a| a.0 == dc).count(), 1);
    }

    /// The notification of an unlocked trim recipe shows armour wearing the trim: material of the
    /// drawn ingredient, pattern of the recipe.
    #[test]
    fn trim_recipe_shows_trimmed_armour() {
        let data = rc_testdata::version_data().expect("version data missing (extraction)");
        let names = data.registry("minecraft:item").expect("item registry").entries.clone();
        let mut rec = Received::default();
        let materials = ["amethyst", "copper", "diamond", "emerald", "gold", "iron", "lapis", "netherite", "quartz"];
        let materials = materials.into_iter().chain(["redstone", "resin"]);
        let entries: Vec<_> = materials.map(|m| (format!("minecraft:{m}"), None)).collect();
        rec.registry("minecraft:trim_material", &entries);
        let ctx = Ctx { data: &data, rec: &rec, item_names: &names };
        let id = |n: &str| names.iter().position(|x| x == &format!("minecraft:{n}")).expect(n) as i32;
        let trim = ctx.component("minecraft:trim").expect("trim");
        let demo = |material: SlotDisplay, base: Vec<SlotDisplay>| {
            ctx.resolve(&SlotDisplay::SmithingTrim(Box::new(SlotDisplay::Composite(base)), Box::new(material), 3))
        };
        let helmets = || vec![SlotDisplay::Item(id("iron_helmet")), SlotDisplay::Item(id("diamond_helmet"))];
        let shown = demo(SlotDisplay::Item(id("iron_ingot")), helmets());
        assert_eq!(shown.len(), 16);
        for s in &shown {
            assert!([id("iron_helmet"), id("diamond_helmet")].contains(&s.item));
            assert_eq!((s.count, s.component(trim)), (1, Some(&[6u8, 4][..])), "iron, pattern 3");
        }
        assert_eq!(shown, demo(SlotDisplay::Item(id("iron_ingot")), helmets()), "same draw for the same recipe");
        assert!(demo(SlotDisplay::Item(id("stone")), helmets()).is_empty(), "stone gives no trim");
        let worn = ItemStack { item: id("iron_helmet"), count: 1, added: vec![(trim, [6u8, 4][..].into())], removed: vec![] };
        assert!(demo(SlotDisplay::Item(id("iron_ingot")), vec![SlotDisplay::Stack(worn)]).is_empty(), "nothing changes");
        // Every item that gives a trim by default is named after its material.
        let gives = ctx.component("minecraft:provides_trim_material").expect("provides_trim_material");
        let all: Vec<i32> = (0..names.len() as i32).filter(|&i| ctx.has(&ctx.stack(i), gives)).collect();
        let mut found: Vec<u8> = all.iter().map(|&i| ctx.trim_material_of(&ctx.stack(i)).expect("material")[0]).collect();
        found.sort_unstable();
        assert_eq!(found, (1..=11).collect::<Vec<u8>>(), "one item per material");
    }

    /// In-memory link and the packet ids it sends.
    fn link() -> Option<(rc_client::Session, rc_client::memory::Peer)> {
        let data = rc_testdata::version_data()?;
        Some(rc_client::memory::session(std::sync::Arc::new(data), 1).expect("session"))
    }

    fn sent(peer: &rc_client::memory::Peer) -> Vec<Vec<u8>> {
        peer.packets.try_iter().collect()
    }

    fn settings_packet(s: &rc_client::Session, book: u8, open: bool, filter: bool) -> Vec<u8> {
        let mut v = Vec::new();
        write_varint(&mut v, s.link.ids.recipe_book_change_settings);
        v.extend([book, u8::from(open), u8::from(filter)]);
        v
    }

    /// Narrow book: a placement by click hides the book AND writes the open setting sent to
    /// the server, so the tick that follows the setting keeps it hidden.
    #[test]
    fn narrow_click_placement_keeps_the_book_closed() {
        let Some((s, peer)) = link() else { return };
        let mut b = RecipeBook::new();
        b.settings[0] = (true, false);
        b.on_screen(Kind::Crafting);
        assert!(b.visible);
        b.place_clicked(7, 3, false, true, &s.link);
        assert!(!b.visible);
        assert_eq!(b.settings[0], (false, false));
        b.follow_settings(&s.link);
        assert!(!b.visible, "the next tick must not reopen the book");
        let p = sent(&peer);
        assert_eq!(p.len(), 2, "placement then settings");
        let mut place = Vec::new();
        write_varint(&mut place, s.link.ids.place_recipe);
        place.extend([3, 7, 0]);
        assert_eq!(p[0], place);
        assert_eq!(p[1], settings_packet(&s, 0, false, false));
        // Wide book: the placement leaves it open, no settings sent.
        b.settings[0].0 = true;
        b.on_screen(Kind::Player);
        b.place_clicked(8, 0, true, false, &s.link);
        assert!(b.visible);
        assert_eq!(sent(&peer).len(), 1);
    }

    /// The repeat key places the last recipe again like a click on it: the narrow book goes away.
    #[test]
    fn repeat_in_narrow_mode_hides_the_book() {
        let Some((s, peer)) = link() else { return };
        let mut b = RecipeBook::new();
        b.settings[0] = (true, false);
        b.on_screen(Kind::Crafting);
        b.last_recipe = Some(5);
        let none = winit::keyboard::ModifiersState::empty();
        let used = b.key(winit::keyboard::KeyCode::Enter, none, None, (false, true), true, 2, false, &s.link);
        assert_eq!((used, b.clicks), (true, 1));
        assert!(!b.visible);
        let sent = sent(&peer);
        assert_eq!((sent.len(), &sent[1]), (2, &settings_packet(&s, 0, false, false)), "placement, then the book closed");
    }

    /// The server opens the book: the screen follows at the tick and echoes the settings;
    /// Esc in narrow mode closes it the same way.
    #[test]
    fn open_setting_is_followed_and_echoed() {
        let Some((s, peer)) = link() else { return };
        let mut b = RecipeBook::new();
        b.on_screen(Kind::Furnace(0));
        assert!(!b.visible);
        b.focused = true;
        b.settings[1] = (true, true);
        b.follow_settings(&s.link);
        assert!(b.visible);
        assert!(!b.focused, "fresh search field");
        assert_eq!(sent(&peer), vec![settings_packet(&s, 1, true, true)]);
        b.follow_settings(&s.link);
        assert!(sent(&peer).is_empty(), "no change, nothing sent");
        let none = winit::keyboard::ModifiersState::empty();
        let _ = b.key(winit::keyboard::KeyCode::Escape, none, None, (false, false), true, 1, false, &s.link);
        assert!(!b.visible);
        assert_eq!(sent(&peer), vec![settings_packet(&s, 1, false, true)]);
    }

    /// Every screen gets a fresh book like the game's: search, tab, page, ingredient cycle and the
    /// last placed / clicked recipe are forgotten, even for the same book type; the server's
    /// settings stay. A non-craftable recipe placed before is placed (asked again) after reopening.
    #[test]
    fn reopening_a_screen_starts_a_fresh_book() {
        let Some((s, peer)) = link() else { return };
        let mut b = RecipeBook::new();
        b.settings[0] = (true, true);
        b.on_screen(Kind::Player);
        b.focused = true;
        let none = winit::keyboard::ModifiersState::empty();
        let _ = b.key(winit::keyboard::KeyCode::KeyW, none, Some("wood"), (false, false), false, 0, false, &s.link);
        assert_eq!(b.search.value(), "wood");
        (b.tab, b.page, b.time) = (2, 1, 95);
        assert!(b.place(9, 1, false, &s.link), "first placement asked");
        assert!(!b.place(9, 1, false, &s.link), "same non-craftable recipe refused on the same screen");
        b.on_screen(Kind::Player);
        assert_eq!((b.search.value().as_str(), b.tab, b.page, b.time), ("", 0, 0, 0));
        assert_eq!((b.last_placed, b.last_recipe), (None, None));
        assert_eq!(b.settings[0], (true, true));
        assert!(b.visible);
        assert!(b.place(9, 1, false, &s.link), "asked again after reopening");
        assert_eq!(sent(&peer).len(), 2);
    }

    /// Typing the easter egg word in the search asks for the pirate language.
    #[test]
    fn search_word_asks_for_the_pirate_language() {
        let Some((s, _peer)) = link() else { return };
        let mut b = RecipeBook::new();
        b.settings[0] = (true, false);
        b.on_screen(Kind::Player);
        b.focused = true;
        let none = winit::keyboard::ModifiersState::empty();
        let k = winit::keyboard::KeyCode::KeyE;
        let _ = b.key(k, none, Some("Excited"), (false, false), false, 0, false, &s.link);
        assert!(!b.pirate);
        let _ = b.key(k, none, Some("ze"), (false, false), false, 0, false, &s.link);
        assert!(b.pirate);
    }

    /// Reference walk of the official grid placement, in our words: rows from the top, a short
    /// recipe (less than half of the side) starts at the middle row / column.
    fn grid_walk(grid: i32, w: i32, h: i32, n: usize) -> Vec<(i32, i32)> {
        let mut out = Vec::new();
        let mut y = 0;
        while y < grid {
            let start_y = (grid as f32 / 2.0 - h as f32 / 2.0).floor() as i32;
            if (h as f32) < grid as f32 / 2.0 && start_y > y {
                y += 1;
            }
            for x in 0..grid {
                if out.len() == n {
                    return out;
                }
                let start_x = (grid as f32 / 2.0 - w as f32 / 2.0).floor() as i32;
                let centred = (w as f32) < grid as f32 / 2.0;
                let (end, take) = if centred { (start_x + w, start_x <= x && x < start_x + w) } else { (w, x < w) };
                if take {
                    out.push((x, y));
                } else if x == end {
                    break;
                }
            }
            y += 1;
        }
        out
    }

    #[test]
    fn shaped_cells_follow_the_grid_placement() {
        for grid in [2, 3] {
            for w in 1..=grid {
                for h in 1..=grid {
                    let n = (w * h) as usize;
                    let ours: Vec<(i32, i32)> = (0..n as i32)
                        .map(|k| (k % w + centre_offset(grid, w), k / w + centre_offset(grid, h)))
                        .collect();
                    assert_eq!(ours, grid_walk(grid, w, h, n), "grid {grid}, recipe {w}×{h}");
                }
            }
        }
        // Thumbnails of the variants menu: stick (1×2) in the middle column, slab (3×1) on the
        // middle row.
        let d = |w: i32, h: i32| RecipeDisplay::Shaped {
            width: w,
            height: h,
            ingredients: vec![SlotDisplay::Empty; (w * h) as usize],
            result: SlotDisplay::Empty,
            station: SlotDisplay::Empty,
        };
        let cells = |r: &RecipeDisplay| overlay_cells(r).into_iter().map(|(c, r, _)| (c, r)).collect::<Vec<_>>();
        assert_eq!(cells(&d(1, 2)), vec![(1, 0), (1, 1)]);
        assert_eq!(cells(&d(3, 1)), vec![(0, 1), (1, 1), (2, 1)]);
        assert_eq!(cells(&d(2, 2)), vec![(0, 0), (1, 0), (0, 1), (1, 1)]);
    }

    /// Index built in English, language switched to French (same number of keys): the next search
    /// indexes the French name, like the game that rebuilds its search trees.
    #[test]
    fn search_index_follows_a_language_change() {
        use crate::screens::SwordInTwoLanguages;
        let f = SwordInTwoLanguages::new(rc_data::VersionData::default());
        let rec = Received::default();
        let ctx = Ctx { data: &f.data, rec: &rec, item_names: &f.names };
        let display = RecipeDisplay::Shapeless {
            ingredients: vec![SlotDisplay::Item(0)],
            result: SlotDisplay::Item(0),
            station: SlotDisplay::Empty,
        };
        let entry = RecipeEntry { id: 1, display, group: None, category: 0, requirements: None };
        let mut b = RecipeBook::new();
        b.known_recipes.insert(1, (entry, 0));
        let mut indexed = |lang: &rc_text::Lang| {
            b.ensure_index(&ctx, lang, &f.items(), &[]);
            b.index.as_ref().expect("index built").1[&1].clone()
        };
        assert!(indexed(&f.english).contains(&"diamond sword".to_owned()));
        let french = indexed(&f.french);
        assert!(french.contains(&"épée en diamant".to_owned()), "index still in English: {french:?}");
    }

    /// A result shown by a tag, on every path: a tags packet alone leaves the index on the former
    /// tags, like the game; the next book packet, or a language change, indexes the tag's new items.
    #[test]
    fn search_index_follows_the_tags_at_book_packets_and_language_changes_only() {
        let Some(data) = rc_testdata::version_data() else { return };
        let names = data.registry("minecraft:item").expect("item registry").entries.clone();
        let id = |n: &str| names.iter().position(|x| x == &format!("minecraft:{n}")).expect(n) as i32;
        let planks = |item: &str| vec![("minecraft:item".to_owned(), vec![("minecraft:planks".to_owned(), vec![id(item)])])];
        let display = RecipeDisplay::Shapeless {
            ingredients: vec![SlotDisplay::Item(id("oak_log"))],
            result: SlotDisplay::Tag(IdsOrTag::Tag("minecraft:planks".into())),
            station: SlotDisplay::Empty,
        };
        let entry = RecipeEntry { id: 1, display, group: None, category: 0, requirements: None };
        let (ids, inventory, env) =
            (crate::stack::ComponentIds::new(&data), PlayerInventory::default(), crate::stack::HudEnv::empty());
        let it = HotbarItems { inv: &inventory, ids: &ids, data: &data, infos: &data.items, names: &names, env: &env, pt: 0.0 };
        let indexed = |b: &mut RecipeBook, rec: &Received, lang: &rc_text::Lang| {
            b.ensure_index(&Ctx { data: &data, rec, item_names: &names }, lang, &it, &[]);
            b.index.as_ref().expect("index built").1[&1].clone()
        };
        let (oak, bamboo) = ("minecraft:oak_planks".to_owned(), "minecraft:bamboo_planks".to_owned());
        for opts in [BookOpts::OLD, BookOpts::NEW] {
            for book_packet in [true, false] {
                let mut lang = rc_text::Lang::load(b"{}", None, None);
                let mut rec = Received::default();
                rec.tags(&planks("oak_planks"));
                let mut b = RecipeBook::with_opts(opts);
                let learn = RecipeEvent::Add(vec![(entry.clone(), 0)], false);
                b.on_event(learn.clone(), &Ctx { data: &data, rec: &rec, item_names: &names });
                assert!(indexed(&mut b, &rec, &lang).contains(&oak));
                rec.tags(&planks("bamboo_planks"));
                let lines = indexed(&mut b, &rec, &lang);
                assert!(lines.contains(&oak) && !lines.contains(&bamboo), "{opts:?}: index after a tags packet: {lines:?}");
                if book_packet {
                    b.on_event(learn, &Ctx { data: &data, rec: &rec, item_names: &names });
                } else {
                    lang = rc_text::Lang::load(b"{}", None, None);
                }
                let lines = indexed(&mut b, &rec, &lang);
                let after = if book_packet { "a book packet" } else { "a language change" };
                assert!(lines.contains(&bamboo) && !lines.contains(&oak), "{opts:?}: index after {after}: {lines:?}");
            }
        }
    }

    /// The parallel index never hands work to rayon's global pool, which chunk generation and
    /// meshing keep busy in the game: with every worker of the pool held until the index returns,
    /// it is still made, on the main thread and its own helpers. An index that waited for the
    /// pool would only return once the anti-hang guard (120 s) released it: the verdict is
    /// whether the pool was still held when the index returned, never a duration.
    #[test]
    fn parallel_index_does_not_wait_for_the_global_pool() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
        use std::time::Duration;
        let f = crate::screens::SwordInTwoLanguages::new(rc_data::VersionData::default());
        let results: Vec<(i32, Cow<'_, [ItemStack]>)> = (0..2000).map(|id| (id, Cow::Owned(Vec::new()))).collect();
        let (held, release) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicBool::new(false)));
        let workers = rayon::current_num_threads();
        for _ in 0..workers {
            let (held, release) = (held.clone(), release.clone());
            rayon::spawn(move || {
                held.fetch_add(1, SeqCst);
                while !release.load(SeqCst) {
                    std::thread::yield_now();
                }
            });
        }
        while held.load(SeqCst) < workers {
            std::thread::yield_now();
        }
        let (index_done, done) = std::sync::mpsc::channel::<()>();
        let guard = {
            let release = release.clone();
            std::thread::spawn(move || {
                // Anti-hang guard only: the pool is released by the test as soon as the index returns.
                let _ = done.recv_timeout(Duration::from_secs(120));
                release.store(true, SeqCst);
            })
        };
        let index = index_lines(&results, IndexThreads::MainAndHelpers, &f.items(), |_, _| vec![String::new()]);
        let pool_still_held = !release.load(SeqCst);
        let _ = index_done.send(());
        guard.join().expect("guard");
        assert_eq!(index.len(), results.len());
        assert!(pool_still_held, "the index waited for the pool (released by the 120 s anti-hang guard)");
    }

    /// A tab whose category holds a newly unlocked recipe bounces (search tab never); filtered
    /// book: only for a craftable one.
    #[test]
    fn tab_with_new_recipe_bounces() {
        let Some(data) = rc_testdata::version_data() else { return };
        let names = data.registry("minecraft:item").expect("item registry").entries.clone();
        let cats = data.registry("minecraft:recipe_book_category").expect("categories").entries.clone();
        let cat = |n: &str| cats.iter().position(|c| c == &format!("minecraft:{n}")).expect(n) as i32;
        let rec = Received::default();
        let ctx = Ctx { data: &data, rec: &rec, item_names: &names };
        let entry = |id: i32, category: i32| RecipeEntry {
            id,
            display: RecipeDisplay::Shapeless {
                ingredients: vec![SlotDisplay::Item(1)],
                result: SlotDisplay::Item(1),
                station: SlotDisplay::Empty,
            },
            group: None,
            category,
            requirements: None,
        };
        let mut b = RecipeBook::new();
        b.on_event(
            RecipeEvent::Add(vec![(entry(1, cat("crafting_building_blocks")), 2), (entry(2, cat("crafting_misc")), 0)], true),
            &ctx,
        );
        b.settings[0] = (true, false);
        b.on_screen(Kind::Crafting);
        let shown = [0, 2, 3];
        b.start_tab_bounce(&shown, Kind::Crafting, &ctx, 100.0);
        assert_eq!(b.tab_anim[..4], [0.0, 0.0, 115.0, 0.0], "building blocks only");
        // Checked once: a later drawing does not restart it.
        b.start_tab_bounce(&shown, Kind::Crafting, &ctx, 105.0);
        assert_eq!(b.tab_anim[2], 115.0);
        // Filtered book: the highlighted recipe is not craftable, no bounce.
        b.settings[0].1 = true;
        b.on_screen(Kind::Crafting);
        b.start_tab_bounce(&shown, Kind::Crafting, &ctx, 200.0);
        assert_eq!(b.tab_anim[2], 0.0);
    }

    #[test]
    fn assignment_uses_each_unit_once() {
        let counts: HashMap<i32, i32> = [(1, 1), (2, 1)].into_iter().collect();
        // The first ingredient accepts 1 or 2, the second only 1: it must be reassigned.
        assert!(can_assign(&[vec![1, 2], vec![1]], &counts));
        assert!(!can_assign(&[vec![1], vec![1]], &counts));
        assert!(can_assign(&[vec![2], vec![1], vec![]], &counts));
        let many: HashMap<i32, i32> = [(5, 4)].into_iter().collect();
        assert!(can_assign(&vec![vec![5]; 4], &many));
        assert!(!can_assign(&vec![vec![5]; 5], &many));
    }
}
