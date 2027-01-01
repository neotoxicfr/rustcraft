//! Workstations (`docs/specs/special-screens.md` § 3, `inventories.md` § 5.8–5.9): grindstone,
//! stonecutter, loom, cartography table, smithing table, enchanting table,
//! anvil, beacon, crafter, Shulker box.

use std::cell::RefCell;
use std::sync::Arc;

use rc_packets::item::ItemStack;
use rc_text::StyledChar;
use winit::keyboard::{KeyCode, ModifiersState};

use crate::gui::Gui;
use crate::gui::aside::Aside;
use crate::inventory::Container;
use crate::kept_text::Kept;
use crate::menu_special::Sp;
use crate::scroll_list::{List, Scroll};
use crate::slot_focus::{BEFORE_INPUT_TAB, BETWEEN_TAB, Node, Rect, Target};
use crate::special::{Ctx, ModelReq, inside, tr};

mod narration;

pub(crate) use narration::{names_an_item, told_list, told_widgets};

/// A drawn text kept as long as the menu data it was made from (`from`) and the text context stay
/// the same.
#[derive(Default)]
struct KeptFor<K, T> {
    from: K,
    text: Kept<T>,
}

impl<K: PartialEq, T> KeptFor<K, T> {
    fn get(&mut self, gui: &Gui, from: K, build: impl FnOnce(&Gui) -> T) -> &T {
        if self.from != from {
            self.from = from;
            self.text.forget();
        }
        self.text.get(gui, gui.keeps_translated_texts(), build)
    }
}

/// Sprites an empty slot shows in turn.
type Icons = &'static [&'static str];

/// Cyclic empty-slot icon (smithing table, § 3.6).
#[derive(Default, Clone)]
pub struct Cycle {
    list: Icons,
    ticks: u32,
    index: usize,
}

impl Cycle {
    fn set(&mut self, list: Icons) {
        // The tick counter continues across the list changes (only the index
        // goes back to the start): the next switch keeps the 30-tick cadence already begun.
        if list != self.list {
            self.list = list;
            self.index = 0;
        }
    }

    fn tick(&mut self) {
        if self.list.is_empty() {
            return;
        }
        self.ticks += 1;
        if self.ticks.is_multiple_of(30) {
            self.index = (self.index + 1) % self.list.len();
        }
    }
}

/// Animated book of the enchanting table (§ 3.7).
#[derive(Default, Clone, Copy)]
pub struct BookAnim {
    open: f32,
    open_o: f32,
    flip: f32,
    flip_o: f32,
    target: f32,
    speed: f32,
    seed: u32,
}

impl BookAnim {
    fn rand4(&mut self) -> f32 {
        self.seed = self.seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        ((self.seed >> 16) % 4) as f32
    }

    fn tick(&mut self, changed: bool, offers: bool) {
        self.open_o = self.open;
        self.flip_o = self.flip;
        if changed {
            loop {
                self.target += self.rand4() - self.rand4();
                if (self.flip - self.target).abs() > 1.0 {
                    break;
                }
            }
        }
        self.open = (self.open + if offers { 0.2 } else { -0.2 }).clamp(0.0, 1.0);
        let d = ((self.target - self.flip) * 0.4).clamp(-0.2, 0.2);
        self.speed += (d - self.speed) * 0.9;
        self.flip += self.speed;
    }
}

#[derive(Default)]
pub struct Work {
    /// Mount whose inventory is open.
    pub mount_entity: Option<i32>,
    /// Inputs observed at the last tick (detection of changes).
    seen: Vec<Option<ItemStack>>,
    /// Stonecutter: recipes of the input item, scrolling, drag.
    recipes: Vec<Option<ItemStack>>,
    /// Stonecutter and loom: where the list of buttons is.
    scroll: Scroll,
    /// Loom: patterns offered (indices of the `banner_pattern` registry), and where their list was
    /// when it last showed.
    patterns: Vec<usize>,
    show_patterns: bool,
    patterns_scroll: f64,
    /// Smithing table: icons of the empty slots.
    icons: [Cycle; 3],
    book: BookAnim,
    /// Enchanting table: options as drawn, for the costs (0 to 2) and the seed (3).
    option_texts: RefCell<KeptFor<[i32; 4], [Option<OptionText>; 3]>>,
    /// Anvil: cost line as drawn, for the cost.
    cost_text: RefCell<KeptFor<i32, Vec<StyledChar>>>,
    /// Anvil: name field and last name sent (`None` until the first one: the first item put in
    /// slot 0 always sends its name).
    name: Option<crate::widgets::TextField>,
    sent_name: Option<String>,
    /// Anvil: stack of slot 0 when the field last took its name (changes of slot 0 detected at
    /// once, apart from the other inputs seen at the screen tick).
    anvil_first_seen: Option<ItemStack>,
    /// Anvil: the name field has the focus and takes the keys; the mouse selects in it.
    pub(crate) typing: bool,
    dragging: bool,
    /// Experience level of the player and creative mode (costs).
    pub level: i32,
    pub creative: bool,
    /// Beacon: effects chosen locally (`mob_effect` ids) and properties seen.
    primary: Option<i32>,
    secondary: Option<i32>,
    beacon_props: [i32; 3],
    effects: Vec<String>,
}

/// Data of the banner pattern registry (id, resource, translation key).
pub static PATTERNS: std::sync::RwLock<Vec<(String, String, String)>> = std::sync::RwLock::new(Vec::new());

/// Sprite of each pattern of [`PATTERNS`] in the interface atlas (`banner/<resource>`).
static PATTERN_SPRITES: std::sync::RwLock<Vec<Arc<str>>> = std::sync::RwLock::new(Vec::new());

/// Synchronised `banner_pattern` registry received.
pub fn set_patterns(entries: &[(String, Option<rc_proto::nbt::Nbt>)]) {
    let list: Vec<(String, String, String)> = entries
        .iter()
        .map(|(name, nbt)| {
            let field = |k: &str| nbt.as_ref().and_then(|n| n.get(k)).and_then(|v| v.as_str()).map(str::to_owned);
            let path = name.strip_prefix("minecraft:").unwrap_or(name);
            let asset = field("asset_id").unwrap_or_else(|| name.clone());
            let key = field("translation_key").unwrap_or_else(|| format!("block.minecraft.banner.{path}"));
            (name.clone(), asset, key)
        })
        .collect();
    let sprite = |asset: &str| format!("banner/{}", asset.strip_prefix("minecraft:").unwrap_or(asset)).into();
    *PATTERN_SPRITES.write().unwrap_or_else(|p| p.into_inner()) = list.iter().map(|e| sprite(&e.1)).collect();
    *PATTERNS.write().unwrap_or_else(|p| p.into_inner()) = list;
    // Banner tooltips name their patterns from this table.
    crate::tooltips::world_inputs_changed();
}

const DYES: [&str; 16] = [
    "white",
    "orange",
    "magenta",
    "light_blue",
    "yellow",
    "lime",
    "pink",
    "gray",
    "light_gray",
    "cyan",
    "purple",
    "blue",
    "brown",
    "green",
    "red",
    "black",
];

/// Texture colours of the dyes (ARGB), `DYES` order.
const DYE_RGB: [u32; 16] = [
    0xf9fffe, 0xf9801d, 0xc74ebd, 0x3ab3da, 0xfed83d, 0x80c71f, 0xf38baa, 0x474f52, 0x9d9d97, 0x169c9c, 0x8932b8,
    0x3c44aa, 0x835432, 0x5e7c16, 0xb02e26, 0x1d1d21,
];

fn dye_index(name: &str) -> Option<usize> {
    DYES.iter().position(|d| name.strip_suffix("_dye").or_else(|| name.strip_suffix("_banner")) == Some(*d))
}

fn name_of<'a>(it: &'a crate::hud::HotbarItems<'_>, s: &ItemStack) -> &'a str {
    let n = usize::try_from(s.item).ok().and_then(|i| it.names.get(i)).map_or("", String::as_str);
    n.strip_prefix("minecraft:").unwrap_or(n)
}

/// Id of the item named `name` without its namespace.
fn item_id(it: &crate::hud::HotbarItems<'_>, name: &str) -> Option<i32> {
    crate::item_ids::item_id_by_path(it.data, it.names, name, crate::item_ids::indexed_name_lookups())
}

fn simple(item: i32) -> ItemStack {
    ItemStack { item, count: 1, added: Vec::new(), removed: Vec::new() }
}

/// Position of a text in the image (`None`: absent; x < 0: centred on −x).
type Place = Option<(i32, i32)>;

/// Background, titles (`None`: no title) and position of "Inventory".
fn layout(s: Sp) -> (&'static str, Place, Place) {
    match s {
        Sp::Grindstone => ("container_bg/grindstone", Some((8, 6)), Some((8, 72))),
        Sp::Stonecutter => ("container_bg/stonecutter", Some((8, 5)), Some((8, 72))),
        Sp::Loom => ("container_bg/loom", Some((8, 4)), Some((8, 72))),
        Sp::Cartography => ("container_bg/cartography_table", Some((8, 4)), Some((8, 72))),
        Sp::Smithing => ("container_bg/smithing", Some((44, 15)), Some((8, 72))),
        Sp::Enchant => ("container_bg/enchanting_table", Some((8, 6)), Some((8, 72))),
        Sp::Anvil => ("container_bg/anvil", Some((60, 6)), Some((8, 72))),
        Sp::Beacon => ("container_bg/beacon", None, None),
        Sp::Crafter => ("container_bg/crafter", Some((-88, 6)), Some((8, 72))),
        _ => ("container_bg/shulker_box", Some((8, 6)), Some((8, 72))),
    }
}

pub fn draw_back(cx: &mut Ctx<'_, '_>, c: &Container, s: Sp) {
    let (gx, gy) = (cx.gx, cx.gy);
    let f = |v: i32| v as f32;
    let (bg, title, label) = layout(s);
    let (w, h) = crate::menu_special::image_size(s);
    cx.gui.sprite_region(bg, 256.0, 256.0, 0.0, 0.0, f(gx), f(gy), f(w), f(h));
    let slot = |i: usize| c.slots.get(i).and_then(Option::as_ref);
    match s {
        Sp::Grindstone | Sp::Anvil => {
            let (x, y) = if s == Sp::Grindstone { (92, 31) } else { (99, 45) };
            if (slot(0).is_some() || slot(1).is_some()) && slot(2).is_none() {
                let e = if s == Sp::Grindstone { "container/grindstone/error" } else { "container/anvil/error" };
                cx.gui.sprite(e, f(gx + x), f(gy + y), 28.0, 21.0, 0xffff_ffff);
            }
            if s == Sp::Anvil {
                draw_anvil(cx, c);
            }
        }
        Sp::Stonecutter => draw_stonecutter(cx, c),
        Sp::Loom => draw_loom(cx, c),
        Sp::Cartography => draw_cartography(cx, c),
        Sp::Smithing => draw_smithing(cx, c),
        Sp::Enchant => draw_enchant(cx, c),
        Sp::Beacon => draw_beacon(cx, c),
        Sp::Crafter => {
            for i in 0..9 {
                let d = crate::menu_special::slot_def(s, i, c.slots.len());
                // Every cell, switched off or holding an item included.
                crate::widgets::button_cursor(inside(cx.mouse, gx + d.x - 1, gy + d.y - 1, 18, 18), true);
                if c.props[i] == 1 {
                    cx.gui.sprite(
                        "container/crafter/disabled_slot",
                        f(gx + d.x - 1),
                        f(gy + d.y - 1),
                        18.0,
                        18.0,
                        0xffff_ffff,
                    );
                }
            }
            let (sw, sh) = (cx.gui.width as i32, cx.gui.height as i32);
            let r = if c.props[9] == 1 {
                "container/crafter/powered_redstone"
            } else {
                "container/crafter/unpowered_redstone"
            };
            cx.gui.sprite(r, f(sw / 2 + 9), f(sh / 2 - 48), 16.0, 16.0, 0xffff_ffff);
        }
        _ => {}
    }
    crate::special::titles(cx, c, title, label);
}

pub fn draw_front(cx: &mut Ctx<'_, '_>, c: &Container, s: Sp) {
    let Some(m) = cx.mouse else { return };
    // Tooltips specific to the screen: shown even with an item in hand, except the crafter's.
    let (gx, gy) = (cx.gx, cx.gy);
    match s {
        Sp::Stonecutter => {
            let w = &c.extra.work;
            if let Some(i) = list_of(c, s, (gx, gy)).hit(&w.scroll, Some(m))
                && let Some(Some(st)) = w.recipes.get(i)
            {
                crate::special::item_tooltip(cx.gui, cx.queue, cx.it, cx.enchantments, st, m, true);
            }
        }
        Sp::Loom => {
            let w = &c.extra.work;
            let list = list_of(c, s, (gx, gy));
            if let Some(i) = list.hit(&w.scroll, Some(m)) {
                let dye = c.slots.get(1).and_then(Option::as_ref).and_then(|d| dye_index(name_of(cx.it, d)));
                let line = tr(cx.gui, &pattern_key(w.patterns[i], dye));
                widget_tooltip(cx, &[line], list.cell(&w.scroll, i), m);
            }
        }
        Sp::Smithing => {
            if c.props[0] == 1 && inside(Some(m), gx + 65, gy + 46, 28, 21) {
                let lines = rc_text::wrap(cx.gui, &tr(cx.gui, "container.upgrade.error_tooltip"), 115.0);
                crate::special::text_tooltip(cx.gui, cx.queue, &lines, m);
                return;
            }
            let Some((i, slot)) = empty_slot_at(c, s, (gx, gy), m) else { return };
            let template = c.slots.first().and_then(Option::as_ref).map(|t| name_of(cx.it, t).to_owned());
            let kind = template.as_deref().and_then(|t| {
                if t == "netherite_upgrade_smithing_template" {
                    Some("netherite_upgrade")
                } else if t.ends_with("_armor_trim_smithing_template") {
                    Some("armor_trim")
                } else {
                    None
                }
            });
            let key = match (i, kind) {
                (0, _) => "container.upgrade.missing_template_tooltip".to_owned(),
                (1, Some(k)) => format!("item.minecraft.smithing_template.{k}.base_slot_description"),
                (2, Some(k)) => format!("item.minecraft.smithing_template.{k}.additions_slot_description"),
                _ => return,
            };
            let line = tr(cx.gui, &key);
            widget_tooltip(cx, &[line], slot, m);
        }
        Sp::Enchant => enchant_tooltip(cx, c, m),
        Sp::Beacon => beacon_tooltip(cx, c, m),
        Sp::Crafter if cx.inv.carried.is_none() => {
            if let Some((i, slot)) = empty_slot_at(c, s, (gx, gy), m)
                && i < 9
                && c.props[i] == 0
            {
                let line = tr(cx.gui, "gui.togglable_slot");
                widget_tooltip(cx, &[line], slot, m);
            }
        }
        _ => {}
    }
}

/// Key of the name of pattern `p` in the colour `dye`.
fn pattern_key(p: usize, dye: Option<usize>) -> String {
    let patterns = PATTERNS.read().unwrap_or_else(|p| p.into_inner());
    format!("{}.{}", patterns.get(p).map_or("", |e| &e.2), DYES[dye.unwrap_or(0)])
}

/// Empty slot under the mouse, and its rectangle.
fn empty_slot_at(c: &Container, s: Sp, (gx, gy): (i32, i32), m: (f32, f32)) -> Option<(usize, Rect)> {
    let empty = (0..c.slots.len()).filter(|&i| c.slots[i].is_none());
    let rect = |i: usize| {
        let d = crate::menu_special::slot_def(s, i, c.slots.len());
        (gx + d.x - 1, gy + d.y - 1, 18, 18)
    };
    empty.map(|i| (i, rect(i))).find(|&(_, (x, y, w, h))| inside(Some(m), x, y, w, h))
}

/// Tooltip of the element at `r`: its paragraphs cut at 170 pixels.
fn widget_tooltip(cx: &mut Ctx<'_, '_>, paragraphs: &[Vec<StyledChar>], r: Rect, m: (f32, f32)) {
    let mut lines = Vec::new();
    for p in paragraphs {
        match p.is_empty() {
            true => lines.push(Vec::new()),
            false => lines.extend(rc_text::wrap(cx.gui, p, 170.0)),
        }
    }
    crate::widgets::draw_tooltip(cx.gui, cx.queue, &lines, r, Some(m));
}

// ---------------------------------------------------------------------------------------------
// Lists of the stonecutter and of the loom.

/// Buttons of the stonecutter or of the loom, for the image's corner: those of the item in the
/// machine, 4 in a row.
fn list_of(c: &Container, s: Sp, (gx, gy): (i32, i32)) -> List {
    let w = &c.extra.work;
    let (area, cell, count) = if s == Sp::Loom {
        ((gx + 60, gy + 13, 56, 56), (14, 14), if w.show_patterns { w.patterns.len() } else { 0 })
    } else {
        let filled = c.slots.first().is_some_and(Option::is_some);
        ((gx + 52, gy + 15, 64, 54), (16, 18), if filled { w.recipes.len() } else { 0 })
    };
    List { area, gap: 3, handle: (12, 15), columns: 4, cell, count }
}

// ---------------------------------------------------------------------------------------------
// Stonecutter (§ 3.3).

/// Another input: its recipes, from the top. The same one in another number changes nothing.
fn stonecutter_input(w: &mut Work, input: Option<&ItemStack>) {
    w.recipes = input.map_or_else(Vec::new, |s| crate::menu_special::stonecutter_for(s.item));
    w.scroll = Scroll::default();
}

fn draw_stonecutter(cx: &mut Ctx<'_, '_>, c: &Container) {
    let (gx, gy) = (cx.gx, cx.gy);
    let f = |v: i32| v as f32;
    let w = &c.extra.work;
    let list = list_of(c, Sp::Stonecutter, (gx, gy));
    let sprites = ["container/stonecutter/scroller", "container/stonecutter/scroller_disabled"];
    list.draw_bar(cx.gui, sprites, &w.scroll, cx.mouse);
    let over = list.hit(&w.scroll, cx.mouse);
    // Even on the recipe already chosen.
    crate::widgets::button_cursor(over.is_some(), true);
    cx.gui.set_clip(Some(list.clip()));
    for i in list.shown(&w.scroll) {
        let (x, y, ..) = list.cell(&w.scroll, i);
        let bg = if i as i32 == c.props[0] {
            "container/stonecutter/recipe_selected"
        } else if over == Some(i) {
            "container/stonecutter/recipe_highlighted"
        } else {
            "container/stonecutter/recipe"
        };
        cx.gui.sprite(bg, f(x), f(y), 16.0, 18.0, 0xffff_ffff);
        if let Some(st) = &w.recipes[i] {
            crate::special::item(cx.gui, cx.it, st, f(x), f(y + 1));
        }
    }
    cx.gui.set_clip(None);
}

// ---------------------------------------------------------------------------------------------
// Loom (§ 3.4).

/// New loom inputs: the list comes back where it was when it last showed, as far as it goes.
fn loom_list_changed(c: &mut Container, list: Vec<usize>, show: bool) {
    let w = &mut c.extra.work;
    if w.show_patterns {
        w.patterns_scroll = w.scroll.amount();
    }
    w.patterns = list;
    w.show_patterns = show;
    let mut scroll = Scroll::at(w.patterns_scroll);
    list_of(c, Sp::Loom, (0, 0)).refresh(&mut scroll);
    c.extra.work.scroll = scroll;
}

/// Layers of a banner (`banner_patterns`), handed to `layer` in order: pattern index, dye.
fn banner_layers(it: &crate::hud::HotbarItems<'_>, st: &ItemStack, layer: impl FnMut(Option<usize>, usize)) {
    let info = usize::try_from(st.item).ok().and_then(|i| it.infos.get(i));
    let view = crate::stack::StackRef { stack: st, info, ids: it.ids, data: it.data, hold: crate::stack::Hold::NONE };
    if let Some(b) = view.patch("minecraft:banner_patterns") {
        read_banner_layers(b, layer);
    }
}

fn banner_layer_count(it: &crate::hud::HotbarItems<'_>, st: &ItemStack) -> usize {
    let mut n = 0;
    banner_layers(it, st, |_, _| n += 1);
    n
}

/// [`banner_layers`] of the component's network bytes, up to the first unreadable one.
fn read_banner_layers(b: &[u8], mut layer: impl FnMut(Option<usize>, usize)) {
    use rc_proto::Reader;
    use rc_proto::varint::read_varint;
    let mut r = Reader::new(b);
    let n = read_varint(&mut r).unwrap_or(0).clamp(0, 64);
    for _ in 0..n {
        let Ok(h) = read_varint(&mut r) else { break };
        let pattern = if h == 0 {
            let Ok(asset) = rc_proto::read_str(&mut r, 32767) else { break };
            if rc_proto::read_str(&mut r, 32767).is_err() {
                break;
            }
            PATTERNS.read().unwrap_or_else(|p| p.into_inner()).iter().position(|e| e.1 == asset)
        } else {
            Some((h - 1) as usize)
        };
        let Ok(color) = read_varint(&mut r) else { break };
        layer(pattern, color.clamp(0, 15) as usize);
    }
}

/// Sprite of a pattern in the interface atlas (`banner/<resource>`).
fn pattern_sprite(p: usize) -> Option<Arc<str>> {
    PATTERN_SPRITES.read().unwrap_or_else(|p| p.into_inner()).get(p).cloned()
}

fn tint(rgb: u32) -> u32 {
    0xff00_0000 | rgb
}

fn draw_loom(cx: &mut Ctx<'_, '_>, c: &Container) {
    let (gx, gy) = (cx.gx, cx.gy);
    let f = |v: i32| v as f32;
    let w = &c.extra.work;
    let list = list_of(c, Sp::Loom, (gx, gy));
    list.draw_bar(cx.gui, ["container/loom/scroller", "container/loom/scroller_disabled"], &w.scroll, cx.mouse);
    let banner = c.slots.first().and_then(Option::as_ref);
    let layers = banner.map_or(0, |b| banner_layer_count(cx.it, b));
    // Preview (flattened: flag seen from the front) or error with 6 layers.
    if layers >= 6 {
        cx.gui.sprite("container/loom/error", f(gx + 138), f(gy + 52), 26.0, 26.0, 0xffff_ffff);
    } else if let Some(res) = c.slots.get(3).and_then(Option::as_ref) {
        let base = dye_index(name_of(cx.it, res)).unwrap_or(0);
        let (x, y) = (f(gx + 141), f(gy + 8));
        cx.gui.draw_aside(Aside::Banner, [x, y, x + 20.0, y + 40.0], |gui| {
            let flag = [1.0, 1.0, 20.0, 40.0];
            gui.sprite_stretch("banner/base", (64.0, 64.0), flag, [x, y, 20.0, 40.0], tint(DYE_RGB[base]));
            banner_layers(cx.it, res, |p, color| {
                if let Some(sp) = p.and_then(pattern_sprite) {
                    gui.sprite_stretch(&sp, (64.0, 64.0), flag, [x, y, 20.0, 40.0], tint(DYE_RGB[color]));
                }
            });
        });
    }
    let over = list.hit(&w.scroll, cx.mouse);
    crate::widgets::button_cursor(over.is_some(), true);
    cx.gui.set_clip(Some(list.clip()));
    for i in list.shown(&w.scroll) {
        let p = w.patterns[i];
        let (x, y, ..) = list.cell(&w.scroll, i);
        let bg = if i as i32 == c.props[0] {
            "container/loom/pattern_selected"
        } else if over == Some(i) {
            "container/loom/pattern_highlighted"
        } else {
            "container/loom/pattern"
        };
        cx.gui.sprite(bg, f(x), f(y), 14.0, 14.0, 0xffff_ffff);
        // Thumbnail: grey flat (grey dye) then white pattern, untinted.
        cx.gui.fill(f(x + 4), f(y + 2), f(x + 9), f(y + 12), tint(DYE_RGB[7]));
        if let Some(sp) = pattern_sprite(p) {
            cx.gui.sprite_stretch(
                &sp,
                (64.0, 64.0),
                [0.0, 1.0, 21.0, 40.0],
                [f(x + 4), f(y + 2), 5.0, 10.0],
                0xffff_ffff,
            );
        }
    }
    cx.gui.set_clip(None);
}

/// Patterns offered (§ 3.4): without a pattern item, those of the `no_item_required` tag;
/// otherwise those of the tag carried by `provides_banner_patterns`.
fn loom_patterns(it: &crate::hud::HotbarItems<'_>, pattern_item: Option<&ItemStack>) -> Vec<usize> {
    let tag = match pattern_item {
        None => "minecraft:no_item_required".to_owned(),
        Some(st) => {
            let info = usize::try_from(st.item).ok().and_then(|i| it.infos.get(i));
            let view = crate::stack::StackRef { stack: st, info, ids: it.ids, data: it.data, hold: crate::stack::Hold::NONE };
            match view.patch("minecraft:provides_banner_patterns") {
                Some(b) => {
                    let mut r = rc_proto::Reader::new(b);
                    match rc_proto::read_str(&mut r, 32767) {
                        Ok(t) => t.to_owned(),
                        Err(_) => return Vec::new(),
                    }
                }
                // Default component of the item: tag of the same name as the item.
                None => format!("minecraft:pattern_item/{}", name_of(it, st).trim_end_matches("_banner_pattern")),
            }
        }
    };
    let tag = if tag.contains(':') { tag } else { format!("minecraft:{tag}") };
    crate::menu_special::pattern_tag(&tag)
}

// ---------------------------------------------------------------------------------------------
// Cartography table (§ 3.5): frames, error icon and map preview.

/// 2D affine `[a, b, c, d, e, f]` (x' = a·x + c·y + e, y' = b·x + d·y + f): product `p · q`.
fn affine_mul(p: [f32; 6], q: [f32; 6]) -> [f32; 6] {
    [
        p[0] * q[0] + p[2] * q[1],
        p[1] * q[0] + p[3] * q[1],
        p[0] * q[2] + p[2] * q[3],
        p[1] * q[2] + p[3] * q[3],
        p[0] * q[4] + p[2] * q[5] + p[4],
        p[1] * q[4] + p[3] * q[5] + p[5],
    ]
}

fn affine_translate(x: f32, y: f32) -> [f32; 6] {
    [1.0, 0.0, 0.0, 1.0, x, y]
}

fn affine_scale(s: f32) -> [f32; 6] {
    [s, 0.0, 0.0, s, 0.0, 0.0]
}

/// Last content sent in the slot `dyn/map/0`: interface that holds it (a reload of the resources makes another one, its slot
/// empty), map, generation, content stamp.
static MAP_SLOT: std::sync::Mutex<Option<(usize, i32, u32, u64)>> = std::sync::Mutex::new(None);

/// Sprite of each map decoration (`maps::DECORATIONS`).
static DECORATION_SPRITES: std::sync::LazyLock<Vec<String>> =
    std::sync::LazyLock::new(|| crate::maps::DECORATIONS.iter().map(|d| format!("map_deco/{}", d.0)).collect());

/// Map `id` drawn at `(x, y)` at scale `s`: 128 × 128 pixels then the decorations
/// visible in a frame (8 × 8 icon rotated in sixteenths of a turn, its name reduced).
fn draw_map_preview(cx: &mut Ctx<'_, '_>, id: i32, x: i32, y: i32, s: f32) {
    let store = crate::maps::store();
    let Some(d) = store.get(id) else { return };
    let stamp = d.content_stamp(rc_data::opt_switch!("RUSTCRAFT_OPT_MAP_VERSION"));
    let key = (cx.gui.font_generation(), id, store.generation, stamp);
    let mut last = MAP_SLOT.lock().unwrap_or_else(|p| p.into_inner());
    if *last != Some(key) {
        let pal = crate::maps::palette();
        let rgba: Vec<u8> = d.colors.iter().flat_map(|&c| pal[c as usize]).collect();
        if cx.gui.write_sprite(cx.queue, "dyn/map/0", (128, 128), &rgba) {
            *last = Some(key);
        }
    }
    drop(last);
    let (x, y) = (x as f32, y as f32);
    cx.gui.sprite("dyn/map/0", x, y, 128.0 * s, 128.0 * s, 0xffff_ffff);
    let base = affine_mul(affine_translate(x, y), affine_scale(s));
    for dec in &d.decorations {
        let Ok(kind) = usize::try_from(dec.kind) else { continue };
        if !crate::maps::DECORATIONS.get(kind).is_some_and(|&(_, on_frame)| on_frame) {
            continue;
        }
        let (px, py) = (f32::from(dec.x) / 2.0 + 64.0, f32::from(dec.y) / 2.0 + 64.0);
        let a = (f32::from(dec.rot) * 360.0 / 16.0).to_radians();
        let rot = [a.cos(), a.sin(), -a.sin(), a.cos(), 0.0, 0.0];
        let m = [base, affine_translate(px, py), rot, affine_scale(4.0), affine_translate(-0.125, 0.125)]
            .into_iter()
            .reduce(affine_mul)
            .unwrap_or(base);
        // Quad −1..1, texture flipped vertically (top of the quad = bottom of the sprite).
        let mark = cx.gui.mark();
        cx.gui.sprite_stretch(
            &DECORATION_SPRITES[kind],
            (1.0, 1.0),
            [0.0, 1.0, 1.0, -1.0],
            [-1.0, -1.0, 2.0, 2.0],
            0xffff_ffff,
        );
        cx.gui.transform_since(mark, m);
        if let Some(name) = dec.name.as_ref().and_then(rc_text::from_nbt) {
            let chars = crate::special::chars(cx.gui, &name);
            let w = rc_text::width(cx.gui, &chars) as f32;
            let sc = (25.0 / w).clamp(0.0, 6.0 / 9.0);
            let m = affine_mul(base, affine_mul(affine_translate(px - w * sc / 2.0, py + 4.0), affine_scale(sc)));
            let mark = cx.gui.mark();
            // The game asks for a dark background too, but lays it behind the far end of the depth: it is never seen.
            cx.gui.text(cx.queue, &chars, 0.0, 0.0, 0xffff_ffff, false, 0);
            cx.gui.transform_since(mark, m);
        }
    }
}

fn draw_cartography(cx: &mut Ctx<'_, '_>, c: &Container) {
    let (gx, gy) = (cx.gx, cx.gy);
    let f = |v: i32| v as f32;
    let add = c.slots.get(1).and_then(Option::as_ref).map(|s| name_of(cx.it, s));
    let (dup, scaling, locking) = (add == Some("map"), add == Some("paper"), add == Some("glass_pane"));
    // Map known to the client: locked, or paper impossible (cannot be expanded, scale ≥ 4)
    // → error icon and "normal" preview instead of the expanded one.
    let map = c.slots.first().and_then(Option::as_ref);
    let mut locked = false;
    let mut id = None;
    if let Some(m) = map
        && let Some(map_id) = crate::maps::map_id(cx.it.ids, m)
        && let Some((d_locked, d_scale)) = crate::maps::store().get(map_id).map(|d| (d.locked, d.scale))
    {
        id = Some(map_id);
        let error = |g: &mut crate::gui::Gui| {
            g.sprite("container/cartography_table/error", f(gx + 35), f(gy + 31), 28.0, 21.0, 0xffff_ffff);
        };
        if d_locked {
            locked = true;
            if scaling || locking {
                error(cx.gui);
            }
        }
        let extendable = crate::menu_special::in_tag("minecraft:extendable_maps", m.item)
            .unwrap_or_else(|| name_of(cx.it, m) == "filled_map");
        if scaling && (!extendable || d_scale >= 4) {
            locked = true;
            error(cx.gui);
        }
    }
    let frame = |cx: &mut Ctx<'_, '_>, name: &str, x: i32, y: i32, w: f32| {
        cx.gui.sprite(name, f(x), f(y), w, 66.0, 0xffff_ffff);
    };
    if scaling && !locked {
        frame(cx, "container/cartography_table/scaled_map", gx + 67, gy + 13, 66.0);
        if let Some(id) = id {
            draw_map_preview(cx, id, gx + 85, gy + 31, 0.226);
        }
    } else if dup {
        frame(cx, "container/cartography_table/duplicated_map", gx + 83, gy + 13, 50.0);
        if let Some(id) = id {
            draw_map_preview(cx, id, gx + 86, gy + 16, 0.34);
        }
        cx.gui.next_layer();
        frame(cx, "container/cartography_table/duplicated_map", gx + 67, gy + 29, 50.0);
        if let Some(id) = id {
            draw_map_preview(cx, id, gx + 70, gy + 32, 0.34);
        }
    } else {
        frame(cx, "container/cartography_table/map", gx + 67, gy + 13, 66.0);
        if let Some(id) = id {
            draw_map_preview(cx, id, gx + 71, gy + 17, 0.45);
        }
        if locking {
            cx.gui.sprite("container/cartography_table/locked", f(gx + 118), f(gy + 60), 10.0, 14.0, 0xffff_ffff);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Smithing table (§ 3.6).

fn smithing_icons(template: Option<&str>) -> [Icons; 3] {
    const TEMPLATES: Icons =
        &["container/slot/smithing_template_armor_trim", "container/slot/smithing_template_netherite_upgrade"];
    const TRIM_BASE: Icons =
        &["container/slot/helmet", "container/slot/chestplate", "container/slot/leggings", "container/slot/boots"];
    const TRIM_ADD: Icons = &[
        "container/slot/ingot",
        "container/slot/redstone_dust",
        "container/slot/lapis_lazuli",
        "container/slot/quartz",
        "container/slot/diamond",
        "container/slot/emerald",
        "container/slot/amethyst_shard",
    ];
    const UP_BASE: Icons = &[
        "container/slot/helmet",
        "container/slot/sword",
        "container/slot/chestplate",
        "container/slot/pickaxe",
        "container/slot/leggings",
        "container/slot/axe",
        "container/slot/boots",
        "container/slot/hoe",
        "container/slot/shovel",
        "container/slot/nautilus_armor",
        "container/slot/spear",
    ];
    match template {
        Some("netherite_upgrade_smithing_template") => [TEMPLATES, UP_BASE, &["container/slot/ingot"]],
        Some(t) if t.ends_with("_armor_trim_smithing_template") => [TEMPLATES, TRIM_BASE, TRIM_ADD],
        _ => [TEMPLATES, &[], &[]],
    }
}

fn draw_smithing(cx: &mut Ctx<'_, '_>, c: &Container) {
    let (gx, gy) = (cx.gx, cx.gy);
    let f = |v: i32| v as f32;
    let w = &c.extra.work;
    for (i, cyc) in w.icons.iter().enumerate() {
        if c.slots.get(i).is_some_and(Option::is_some) || cyc.list.is_empty() {
            continue;
        }
        let d = crate::menu_special::slot_def(Sp::Smithing, i, c.slots.len());
        let cur = cyc.list[cyc.index % cyc.list.len()];
        if cyc.list.len() > 1 && cyc.ticks >= 30 {
            let a = ((cyc.ticks % 30) as f32 + cx.it.pt).min(4.0) / 4.0;
            let old = cyc.list[(cyc.index + cyc.list.len() - 1) % cyc.list.len()];
            let alpha = |a: f32| ((a.clamp(0.0, 1.0) * 255.0) as u32) << 24 | 0x00ff_ffff;
            cx.gui.sprite(old, f(gx + d.x), f(gy + d.y), 16.0, 16.0, alpha(1.0 - a));
            cx.gui.sprite(cur, f(gx + d.x), f(gy + d.y), 16.0, 16.0, alpha(a));
        } else {
            cx.gui.sprite(cur, f(gx + d.x), f(gy + d.y), 16.0, 16.0, 0xffff_ffff);
        }
    }
    if c.props[0] == 1 {
        cx.gui.sprite("container/smithing/error", f(gx + 65), f(gy + 46), 28.0, 21.0, 0xffff_ffff);
    }
    // Mannequin: equipment from the result (§ 3.6).
    let mut equipment = Vec::new();
    if let Some(r) = c.slots.get(3).and_then(Option::as_ref) {
        let info = usize::try_from(r.item).ok().and_then(|i| cx.it.infos.get(i));
        let e = crate::stack::equip_code(r, info, cx.it.ids.equippable);
        let slot = match e {
            2..=5 => usize::from(e),
            _ => 1,
        };
        equipment.push((slot, r.clone()));
    }
    let rect = [f(gx + 121), f(gy + 20), f(gx + 161), f(gy + 80)];
    crate::special::request_model(cx.gui, ModelReq::Stand { rect, equipment });
}

// ---------------------------------------------------------------------------------------------
// Enchanting table (`inventories.md` § 5.8, § 3.7).

/// Fixed list of "galactic" words (`minecraft:alt` font); the order matters for the draws.
const GALACTIC_WORDS: [&str; 62] = [
    "the",
    "elder",
    "scrolls",
    "klaatu",
    "berata",
    "niktu",
    "xyzzy",
    "bless",
    "curse",
    "light",
    "darkness",
    "fire",
    "air",
    "earth",
    "water",
    "hot",
    "dry",
    "cold",
    "wet",
    "ignite",
    "snuff",
    "embiggen",
    "twist",
    "shorten",
    "stretch",
    "fiddle",
    "destroy",
    "imbue",
    "galvanize",
    "enchant",
    "free",
    "limited",
    "range",
    "of",
    "towards",
    "inside",
    "sphere",
    "cube",
    "self",
    "other",
    "ball",
    "mental",
    "physical",
    "grow",
    "shrink",
    "demon",
    "elemental",
    "spirit",
    "animal",
    "creature",
    "beast",
    "humanoid",
    "undead",
    "fresh",
    "stale",
    "phnglui",
    "mglwnafh",
    "cthulhu",
    "rlyeh",
    "wgahnagl",
    "fhtagn",
    "baguette",
];

/// Name of an option: 3 or 4 words drawn from the Java generator reseeded on every frame with the
/// enchantment seed (data 3); successive options consume the same generator.
fn galactic(rng: &mut rc_audio::JavaRandom) -> String {
    let words = rng.next_int_bounded(2) + 3;
    (0..words)
        .map(|_| GALACTIC_WORDS[rng.next_int_bounded(GALACTIC_WORDS.len() as i32) as usize])
        .collect::<Vec<_>>()
        .join(" ")
}

/// Longest prefix whose cumulated width fits in `max` (cuts at the character, one line).
fn head_by_width(m: &dyn rc_text::Metrics, chars: &[StyledChar], max: i32) -> Vec<StyledChar> {
    let mut left = max as f32;
    let mut n = 0;
    for s in chars {
        let (a, bold) = m.advance(&s.style.font, s.c);
        left -= if s.style.bold { a + bold } else { a };
        if left < 0.0 {
            break;
        }
        n += 1;
    }
    chars[..n].to_vec()
}

fn enchant_available(c: &Container, i: usize) -> bool {
    let w = &c.extra.work;
    let cost = c.props[i];
    let lapis = c.slots.get(1).and_then(Option::as_ref).map_or(0, |s| s.count);
    let item = c.slots.first().is_some_and(Option::is_some);
    if w.creative {
        return cost > 0 && item;
    }
    cost > 0 && item && lapis > i as i32 && w.level > i as i32 && w.level >= cost
}

/// Texts of an enchanting option: its cost and the width of it, its name cut to what is left.
struct OptionText {
    cost: Vec<StyledChar>,
    cost_width: i32,
    name: Vec<Vec<StyledChar>>,
}

/// Texts of the three options (`None` without an offer) from the costs (data 0 to 2) and the
/// seed (data 3).
fn option_texts(gui: &Gui, data: &[i32; 4]) -> [Option<OptionText>; 3] {
    let mut rng = rc_audio::JavaRandom::new(i64::from(data[3]));
    std::array::from_fn(|i| {
        if data[i] == 0 {
            return None;
        }
        let cost = crate::gui::plain(&data[i].to_string());
        let cost_width = rc_text::width(gui, &cost);
        let mut name = rc_text::Component::text(galactic(&mut rng));
        name.style.font = Some("minecraft:alt".into());
        let name = head_by_width(gui, &crate::special::chars(gui, &name), 86 - cost_width);
        let name = rc_text::wrap(gui, &name, (86 - cost_width) as f32);
        Some(OptionText { cost, cost_width, name })
    })
}

/// Level icon of each option: available, disabled.
const LEVEL_ICONS: [[&str; 2]; 3] = [
    ["container/enchanting_table/level_1", "container/enchanting_table/level_1_disabled"],
    ["container/enchanting_table/level_2", "container/enchanting_table/level_2_disabled"],
    ["container/enchanting_table/level_3", "container/enchanting_table/level_3_disabled"],
];

fn draw_enchant(cx: &mut Ctx<'_, '_>, c: &Container) {
    let (gx, gy) = (cx.gx, cx.gy);
    let f = |v: i32| v as f32;
    let w = &c.extra.work;
    // Animated book (interpolated values).
    let pt = cx.it.pt;
    let open = w.book.open_o + (w.book.open - w.book.open_o) * pt;
    let flip = w.book.flip_o + (w.book.flip - w.book.flip_o) * pt;
    let frac = |v: f32| v - v.floor();
    let p1 = (frac(flip + 0.25) * 1.6 - 0.3).clamp(0.0, 1.0);
    let p2 = (frac(flip + 0.75) * 1.6 - 0.3).clamp(0.0, 1.0);
    let rect = [f(gx + 14), f(gy + 14), f(gx + 52), f(gy + 45)];
    crate::special::request_model(cx.gui, ModelReq::Book { rect, open, flip: [p1, p2] });
    let [cost_1, cost_2, cost_3, seed, ..] = c.props;
    let data = [cost_1, cost_2, cost_3, seed];
    let mut kept = w.option_texts.borrow_mut();
    let texts = kept.get(cx.gui, data, |g| option_texts(g, &data));
    for (i, text) in texts.iter().enumerate() {
        let (x, y) = (gx + 60, gy + 14 + 19 * i as i32);
        let Some(text) = text else {
            cx.gui.sprite("container/enchanting_table/enchantment_slot_disabled", f(x), f(y), 108.0, 19.0, 0xffff_ffff);
            continue;
        };
        let [icon, icon_disabled] = LEVEL_ICONS[i];
        let (bg, icon, name_color, cost_color) = if !enchant_available(c, i) {
            ("container/enchanting_table/enchantment_slot_disabled", icon_disabled, 0xff34_2f25u32, 0xff40_7f10u32)
        } else if inside(cx.mouse, x, y, 108, 19) {
            crate::widgets::button_cursor(true, true);
            ("container/enchanting_table/enchantment_slot_highlighted", icon, 0xffff_ff80, 0xff80_ff20)
        } else {
            ("container/enchanting_table/enchantment_slot", icon, 0xff68_5e4a, 0xff80_ff20)
        };
        cx.gui.sprite(bg, f(x), f(y), 108.0, 19.0, 0xffff_ffff);
        cx.gui.sprite(icon, f(x + 1), f(y), 16.0, 16.0, 0xffff_ffff);
        for (k, l) in text.name.iter().enumerate() {
            cx.gui.text(cx.queue, l, f(gx + 80), f(gy + 16 + 19 * i as i32 + 9 * k as i32), name_color, false, 0);
        }
        let cost_x = gx + 80 + 86 - text.cost_width;
        cx.gui.text(cx.queue, &text.cost, f(cost_x), f(gy + 23 + 19 * i as i32), cost_color, true, 0);
    }
}

fn enchant_tooltip(cx: &mut Ctx<'_, '_>, c: &Container, m: (f32, f32)) {
    for i in 0..3usize {
        let r @ (x, y, bw, bh) = enchant_line((cx.gx, cx.gy), i);
        if !inside(Some(m), x, y, bw, bh) {
            continue;
        }
        let Some(texts) = enchant_lines(c, i, cx.enchantments) else { return };
        let mut lines: Vec<_> = texts.iter().map(|l| crate::special::chars(cx.gui, l)).collect();
        if lines.len() > 1 {
            // Between the enchantment and its cost.
            lines.insert(1, Vec::new());
        }
        widget_tooltip(cx, &lines, r, m);
        return;
    }
}

/// The enchantment offered on line `i`, then what it costs (nothing in creative mode); `None`: no offer.
fn enchant_lines(c: &Container, i: usize, enchantments: &[String]) -> Option<Vec<rc_text::Component>> {
    let w = &c.extra.work;
    let (cost, ench, lvl) = (c.props[i], c.props[4 + i], c.props[7 + i]);
    if cost <= 0 || ench < 0 {
        return None;
    }
    // Full name: grey (red if curse), level omitted for a single-level enchantment.
    let name = crate::tooltips::enchantment_line(ench, lvl, enchantments, &crate::screens::SINGLE_LEVEL)?;
    let line = |key: &str, arg: rc_text::Arg, colour: u32| {
        let mut l = rc_text::Component::translate(key, vec![arg]);
        l.style.color = Some(colour);
        l
    };
    let mut lines = vec![line("container.enchant.clue", rc_text::Arg::Component(name), 0xff_ffff)];
    let need = i as i32 + 1;
    let number = |n: i32| rc_text::Arg::Text(n.to_string());
    if w.creative {
        return Some(lines);
    }
    if w.level < cost {
        lines.push(line("container.enchant.level.requirement", number(cost), 0xff_5555));
    } else {
        let lapis = c.slots.get(1).and_then(Option::as_ref).map_or(0, |s| s.count);
        let key = if need == 1 { "container.enchant.lapis.one" } else { "container.enchant.lapis.many" };
        lines.push(line(key, number(need), if lapis >= need { 0xaa_aaaa } else { 0xff_5555 }));
        let key = if need == 1 { "container.enchant.level.one" } else { "container.enchant.level.many" };
        lines.push(line(key, number(need), 0xaa_aaaa));
    }
    Some(lines)
}

/// Button of the enchantment `i`, for the image's corner.
fn enchant_line((gx, gy): (i32, i32), i: usize) -> Rect {
    (gx + 60, gy + 14 + 19 * i as i32, 108, 19)
}

// ---------------------------------------------------------------------------------------------
// Anvil (`inventories.md` § 5.9).

/// Name field for the image's corner.
fn anvil_field((gx, gy): (i32, i32)) -> [i32; 4] {
    [gx + 62, gy + 24, 103, 12]
}

/// Press of button `b`: true if it is a left one in the name field, an item in the anvil or not. The
/// cursor goes there (Shift extends, `double` takes the word), then the selection follows the mouse.
pub(crate) fn anvil_press(w: &mut Work, corner: (i32, i32), m: (f32, f32), b: u8, shift: bool, double: bool) -> bool {
    let [x, y, fw, fh] = anvil_field(corner);
    w.dragging = b == 0 && w.name.is_some() && inside(Some(m), x, y, fw, fh);
    if w.dragging
        && let Some(t) = &mut w.name
    {
        t.click(m.0.floor() as i32 - x, fw, shift, double);
        w.typing = true;
    }
    w.dragging
}

fn draw_anvil(cx: &mut Ctx<'_, '_>, c: &Container) {
    let (gx, gy) = (cx.gx, cx.gy);
    let f = |v: i32| v as f32;
    let w = &c.extra.work;
    let has = c.slots.first().is_some_and(Option::is_some);
    let bg = if has { "container/anvil/text_field" } else { "container/anvil/text_field_disabled" };
    cx.gui.sprite(bg, f(gx + 59), f(gy + 20), 110.0, 16.0, 0xffff_ffff);
    if let Some(t) = &w.name {
        let edited = has && w.typing;
        let blink = edited && (cx.it.env.tick / 6) % 2 == 0;
        let r @ [x, y, fw, fh] = anvil_field((gx, gy));
        crate::widgets::draw_field_blink(cx.gui, cx.queue, t, r, edited, blink);
        crate::widgets::text_cursor(inside(cx.mouse, x, y, fw, fh), has);
    }
    // Cost.
    let cost = c.props[0];
    if cost > 0 {
        let result = c.slots.get(2).is_some_and(Option::is_some);
        let takeable = w.creative || w.level >= cost;
        if cost >= 40 && !w.creative {
            let line = cx.gui.translated("container.repair.expensive");
            draw_cost_line(cx, &line, 0xffff_6060);
        } else if result {
            let mut kept = w.cost_text.borrow_mut();
            let line = kept.get(cx.gui, cost, |g| {
                let cost = vec![rc_text::Arg::Text(cost.to_string())];
                crate::special::chars(g, &rc_text::Component::translate("container.repair.cost", cost))
            });
            draw_cost_line(cx, line, if takeable { 0xff80_ff20 } else { 0xffff_6060 });
        }
    }
}

fn draw_cost_line(cx: &mut Ctx<'_, '_>, line: &[StyledChar], color: u32) {
    let (gx, gy) = (cx.gx, cx.gy);
    let f = |v: i32| v as f32;
    let tx = 176 - 8 - rc_text::width(cx.gui, line) - 2;
    cx.gui.fill(f(gx + tx - 2), f(gy + 67), f(gx + 168), f(gy + 79), 0x4f00_0000);
    cx.gui.text(cx.queue, line, f(gx + tx), f(gy + 69), color, true, 0);
}

// ---------------------------------------------------------------------------------------------
// Beacon (§ 3.8).

const BEACON_RANKS: [&[&str]; 4] =
    [&["speed", "haste"], &["resistance", "jump_boost"], &["strength"], &["regeneration"]];

/// Beacon button: position, effect, primary (true) or secondary, "level II".
struct BeaconButton {
    x: i32,
    y: i32,
    effect: Option<i32>,
    name: &'static str,
    primary: bool,
    upgrade: bool,
}

fn effect_id(w: &Work, name: &str) -> Option<i32> {
    w.effects.iter().position(|e| e.strip_prefix("minecraft:").unwrap_or(e) == name).map(|i| i as i32)
}

fn effect_name(w: &Work, id: i32) -> &str {
    w.effects.get(id as usize).map_or("", |e| e.strip_prefix("minecraft:").unwrap_or(e))
}

/// Sprite of an effect, named without its namespace; ready made for those of the beacon.
fn effect_sprite(name: &str) -> std::borrow::Cow<'static, str> {
    match name {
        "speed" => "mob_effect/speed".into(),
        "haste" => "mob_effect/haste".into(),
        "resistance" => "mob_effect/resistance".into(),
        "jump_boost" => "mob_effect/jump_boost".into(),
        "strength" => "mob_effect/strength".into(),
        "regeneration" => "mob_effect/regeneration".into(),
        _ => format!("mob_effect/{name}").into(),
    }
}

fn beacon_buttons(w: &Work, gx: i32, gy: i32) -> impl Iterator<Item = BeaconButton> {
    let primaries = BEACON_RANKS.iter().take(3).enumerate().flat_map(move |(t, rank)| {
        let k = rank.len() as i32;
        let l = 22 * k + 2 * (k - 1);
        rank.iter().enumerate().map(move |(c, name)| BeaconButton {
            x: gx + 76 + 24 * c as i32 - l / 2,
            y: gy + 22 + 25 * t as i32,
            effect: effect_id(w, name),
            name,
            primary: true,
            upgrade: false,
        })
    });
    let regeneration = BeaconButton {
        x: gx + 144,
        y: gy + 47,
        effect: effect_id(w, "regeneration"),
        name: "regeneration",
        primary: false,
        upgrade: false,
    };
    let upgrade = w.primary.map(|p| BeaconButton {
        x: gx + 168,
        y: gy + 47,
        effect: Some(p),
        name: "",
        primary: false,
        upgrade: true,
    });
    primaries.chain([regeneration]).chain(upgrade)
}

/// Name of the effect of a button.
fn beacon_effect(w: &Work, b: &BeaconButton) -> rc_text::Component {
    let name = if b.upgrade { b.effect.map_or("", |e| effect_name(w, e)) } else { b.name };
    let mut c = rc_text::Component::translate(format!("effect.minecraft.{name}"), vec![]);
    if b.upgrade {
        c.extra.push(rc_text::Component::text(" II"));
    }
    c
}

fn beacon_state(w: &Work, levels: i32, b: &BeaconButton, rank: usize) -> (bool, bool) {
    if b.primary {
        (rank < levels as usize, b.effect.is_some() && w.primary == b.effect)
    } else {
        (levels > 3, b.effect.is_some() && w.secondary == b.effect)
    }
}

/// Buttons under the beacon's effects, numbered after them.
const BEACON_CONFIRM: usize = 7;
const BEACON_CANCEL: usize = 8;

/// The button `i` of the beacon answers to clicks.
fn beacon_active(c: &Container, i: usize) -> bool {
    let w = &c.extra.work;
    match i {
        BEACON_CONFIRM => w.primary.is_some() && c.slots.first().is_some_and(Option::is_some),
        BEACON_CANCEL => true,
        _ => beacon_buttons(w, 0, 0).nth(i).is_some_and(|b| beacon_state(w, c.props[0], &b, beacon_rank(i)).0),
    }
}

/// Active buttons of the beacon and where they are.
fn beacon_rects(c: &Container, (gx, gy): (i32, i32)) -> impl Iterator<Item = (usize, Rect)> {
    let powers = beacon_buttons(&c.extra.work, gx, gy).enumerate().map(|(i, b)| (i, (b.x, b.y)));
    let below = [(BEACON_CONFIRM, (gx + 164, gy + 107)), (BEACON_CANCEL, (gx + 190, gy + 107))];
    powers.chain(below).filter(|&(i, _)| beacon_active(c, i)).map(|(i, (x, y))| (i, (x, y, 22, 22)))
}

fn beacon_rank(i: usize) -> usize {
    [0, 0, 1, 1, 2, 3, 3].get(i).copied().unwrap_or(3)
}

fn draw_beacon(cx: &mut Ctx<'_, '_>, c: &Container) {
    let (gx, gy) = (cx.gx, cx.gy);
    let f = |v: i32| v as f32;
    let w = &c.extra.work;
    let levels = c.props[0];
    for (i, name) in ["netherite_ingot", "emerald", "diamond", "gold_ingot", "iron_ingot"].iter().enumerate() {
        if let Some(id) = item_id(cx.it, name) {
            let x = [20, 41, 63, 86, 108][i];
            crate::special::item(cx.gui, cx.it, &simple(id), f(gx + x), f(gy + 109));
        }
    }
    for l in [("block.minecraft.beacon.primary", 62), ("block.minecraft.beacon.secondary", 169)] {
        let t = cx.gui.translated(l.0);
        let tw = rc_text::width(cx.gui, &t);
        cx.gui.text(cx.queue, &t, f(gx + l.1 - tw / 2), f(gy + 10), 0xffe0_e0e0, true, 0);
    }
    let frame = |g: &mut crate::gui::Gui, x: i32, y: i32, active: bool, selected: bool, hover: bool| {
        let s = if !active {
            "container/beacon/button_disabled"
        } else if selected {
            "container/beacon/button_selected"
        } else if hover {
            "container/beacon/button_highlighted"
        } else {
            "container/beacon/button"
        };
        g.sprite(s, f(x), f(y), 22.0, 22.0, 0xffff_ffff);
    };
    for (i, b) in beacon_buttons(w, gx, gy).enumerate() {
        let (active, selected) = beacon_state(w, levels, &b, beacon_rank(i));
        let hovered = inside(cx.mouse, b.x, b.y, 22, 22);
        frame(cx.gui, b.x, b.y, active, selected, hovered);
        crate::widgets::button_cursor(hovered, active);
        let name = if b.upgrade { b.effect.map_or("", |e| effect_name(w, e)) } else { b.name };
        cx.gui.sprite(&effect_sprite(name), f(b.x + 2), f(b.y + 2), 18.0, 18.0, 0xffff_ffff);
    }
    let pay = c.slots.first().is_some_and(Option::is_some);
    let confirm = pay && w.primary.is_some();
    let (x, y) = (gx + 164, gy + 107);
    frame(cx.gui, x, y, confirm, false, inside(cx.mouse, x, y, 22, 22));
    crate::widgets::button_cursor(inside(cx.mouse, x, y, 22, 22), confirm);
    cx.gui.sprite("container/beacon/confirm", f(x + 2), f(y + 2), 18.0, 18.0, 0xffff_ffff);
    let (x, y) = (gx + 190, gy + 107);
    frame(cx.gui, x, y, true, false, inside(cx.mouse, x, y, 22, 22));
    crate::widgets::button_cursor(inside(cx.mouse, x, y, 22, 22), true);
    cx.gui.sprite("container/beacon/cancel", f(x + 2), f(y + 2), 18.0, 18.0, 0xffff_ffff);
}

fn beacon_tooltip(cx: &mut Ctx<'_, '_>, c: &Container, m: (f32, f32)) {
    let (gx, gy) = (cx.gx, cx.gy);
    let w = &c.extra.work;
    let widget_tip =
        |cx: &mut Ctx<'_, '_>, l: Vec<StyledChar>, x: i32, y: i32| widget_tooltip(cx, &[l], (x, y, 22, 22), m);
    if inside(Some(m), gx + 164, gy + 107, 22, 22) {
        let l = crate::special::tr(cx.gui, "gui.done");
        widget_tip(cx, l, gx + 164, gy + 107);
        return;
    }
    if inside(Some(m), gx + 190, gy + 107, 22, 22) {
        let l = crate::special::tr(cx.gui, "gui.cancel");
        widget_tip(cx, l, gx + 190, gy + 107);
        return;
    }
    for b in beacon_buttons(w, gx, gy) {
        if !inside(Some(m), b.x, b.y, 22, 22) {
            continue;
        }
        let l = crate::special::chars(cx.gui, &beacon_effect(w, &b));
        widget_tip(cx, l, b.x, b.y);
        return;
    }
}

// ---------------------------------------------------------------------------------------------
// Application side: inputs and tick.

/// What changed in the input slots since the last tick.
#[derive(Debug, PartialEq, Eq)]
struct InputChanges {
    changed: bool,
    first_changed: bool,
    /// The first slot holds the same item with the same components as before, whatever its count.
    same_item: bool,
}

/// Compares the input slots (the first three of `slots`) with those `seen` at the last tick, copied
/// again only when one of them changed.
fn see_inputs(seen: &mut Vec<Option<ItemStack>>, slots: &[Option<ItemStack>]) -> InputChanges {
    let inputs = &slots[..slots.len().min(3)];
    let first = |list: &[Option<ItemStack>]| list.first().cloned().flatten();
    let same_first = |a: Option<ItemStack>, b: Option<ItemStack>| match (a, b) {
        (Some(a), Some(b)) => crate::menu::same(&a, &b),
        (a, b) => a.is_none() && b.is_none(),
    };
    let changes = InputChanges {
        changed: inputs != seen.as_slice(),
        first_changed: inputs.first() != seen.first(),
        same_item: inputs.first() == seen.first() || same_first(first(inputs), first(seen)),
    };
    if changes.changed {
        seen.clear();
        seen.extend_from_slice(inputs);
    }
    changes
}

/// What a press on a work screen does.
#[derive(Debug, PartialEq, Eq)]
enum Pressed {
    /// Nothing there: the press goes on to the slots.
    Nothing,
    /// This button of the menu goes to the server, after this sound.
    Button(i32, Option<&'static str>),
    /// This button of the beacon has been chosen.
    Beacon(usize),
    /// The press changes nothing and goes no further.
    Done,
}

/// Press of the mouse button `b` at `m` on the screen `s` whose corner is `corner`, its local
/// effects applied. The buttons and the bars answer to the left one; a grabbed bar lets the press go
/// on to the slots (nothing underneath).
fn press_at(c: &mut Container, s: Sp, corner: (i32, i32), m: (f32, f32), b: u8) -> Pressed {
    if b != 0 {
        return Pressed::Nothing;
    }
    let over = |&(x, y, w, h): &Rect| inside(Some(m), x, y, w, h);
    let hit = match s {
        Sp::Stonecutter | Sp::Loom => {
            let list = list_of(c, s, corner);
            let scroll = &mut c.extra.work.scroll;
            if list.grab(scroll, m) { None } else { list.hit(scroll, Some(m)) }
        }
        Sp::Enchant => (0..3).find(|&i| over(&enchant_line(corner, i))),
        Sp::Beacon => beacon_rects(c, corner).find(|(_, r)| over(r)).map(|(i, _)| i),
        _ => None,
    };
    hit.map_or(Pressed::Nothing, |i| activate(c, s, i))
}

/// Button `i` of the screen `s` is activated, by the mouse or the keyboard.
fn activate(c: &mut Container, s: Sp, i: usize) -> Pressed {
    let chosen = c.props[0] == i as i32;
    match s {
        // Chosen at once, without waiting for the server, which alone knows the result.
        Sp::Stonecutter if i < c.extra.work.recipes.len() && !chosen => {
            c.props[0] = i as i32;
            c.slots[1] = None;
            Pressed::Button(i as i32, Some("minecraft:ui.stonecutter.select_recipe"))
        }
        Sp::Stonecutter if chosen => Pressed::Done,
        // The pattern already chosen is sent again, without a sound.
        Sp::Loom if i < c.extra.work.patterns.len() => {
            c.props[0] = i as i32;
            Pressed::Button(i as i32, (!chosen).then_some("minecraft:ui.loom.select_pattern"))
        }
        Sp::Enchant if enchant_available(c, i) => Pressed::Button(i as i32, None),
        Sp::Beacon => beacon_activate(c, i).map_or(Pressed::Nothing, Pressed::Beacon),
        _ => Pressed::Nothing,
    }
}

/// What the keyboard reaches on the screen `s`, besides its slots.
pub(crate) fn nodes(c: &Container, s: Sp, corner: (i32, i32)) -> Vec<Node> {
    let w = &c.extra.work;
    let button = |i: usize| Target::Button(i as u32);
    match s {
        Sp::Stonecutter | Sp::Loom => vec![list_of(c, s, corner).node(BETWEEN_TAB, &w.scroll)],
        Sp::Enchant => {
            let lines = (0..3).filter(|&i| enchant_available(c, i));
            vec![Node::group(BETWEEN_TAB, lines.map(|i| (button(i), enchant_line(corner, i))).collect())]
        }
        Sp::Anvil => {
            let [x, y, fw, fh] = anvil_field(corner);
            vec![Node::button(0, ANVIL_FIELD, (x, y, fw, fh))]
        }
        Sp::Beacon => beacon_rects(c, corner)
            .map(|(i, r)| Node::button(if i < BEACON_CONFIRM { BEFORE_INPUT_TAB } else { BETWEEN_TAB }, i as u32, r))
            .collect(),
        _ => Vec::new(),
    }
}

/// Number of the anvil's name field among the buttons of its screen.
pub(crate) const ANVIL_FIELD: u32 = 0;

/// Button `i` of the beacon, its choice of effects made; `None` if it is not active.
fn beacon_activate(c: &mut Container, i: usize) -> Option<usize> {
    if !beacon_active(c, i) {
        return None;
    }
    let w = &mut c.extra.work;
    let chosen = beacon_buttons(w, 0, 0).nth(i).map(|b| (b.primary, b.effect));
    if let Some((primary, effect)) = chosen {
        if !primary {
            w.secondary = effect;
        } else if w.primary != effect {
            w.primary = effect;
            if w.secondary != w.primary {
                w.secondary = None;
            }
        }
    }
    Some(i)
}

impl crate::App {
    fn work_origin(&self, s: Sp) -> Option<(i32, i32)> {
        let r = self.renderer.as_ref()?;
        let (w, h) = crate::menu_special::image_size(s);
        Some(((r.gui.width as i32 - w) / 2, (r.gui.height as i32 - h) / 2))
    }

    fn send_button(&self, button: i32) {
        let Some(c) = &self.inventory.container else { return };
        let link = &self.session.link;
        let w = c.window;
        let _ = link
            .send_raw(link.ids.container_button_click, |b| rc_packets::special::write_button_click(b, w, button));
    }

    pub(crate) fn work_press(&mut self, s: Sp, m: (f32, f32), b: u8) -> bool {
        let Some(corner) = self.work_origin(s) else { return false };
        let Some(c) = &mut self.inventory.container else { return false };
        if s == Sp::Anvil {
            let (shift, double) = (self.mods.shift_key(), self.screens.clicks.quick);
            return anvil_press(&mut c.extra.work, corner, m, b, shift, double);
        }
        let pressed = press_at(c, s, corner, m, b);
        self.work_pressed(pressed)
    }

    /// The keyboard activates button `i` of the screen `s`.
    pub(crate) fn work_activate(&mut self, s: Sp, i: usize) {
        if let Some(c) = &mut self.inventory.container {
            let pressed = activate(c, s, i);
            self.work_pressed(pressed);
        }
    }

    /// The keyboard goes to button `i` of the screen `s`: a list shows it.
    pub(crate) fn work_reveal(&mut self, s: Sp, i: usize) {
        if let (Some(corner), Some(c)) = (self.work_origin(s), &mut self.inventory.container)
            && matches!(s, Sp::Stonecutter | Sp::Loom)
        {
            list_of(c, s, corner).reveal(&mut c.extra.work.scroll, i);
        }
    }

    fn work_pressed(&mut self, pressed: Pressed) -> bool {
        match pressed {
            Pressed::Nothing => false,
            Pressed::Done => true,
            Pressed::Button(i, sound) => {
                if let Some(sound) = sound {
                    self.play_ui(sound, 1.0);
                }
                self.send_button(i);
                true
            }
            Pressed::Beacon(i) => self.beacon_chosen(i),
        }
    }

    /// Button `i` of the beacon has been activated.
    fn beacon_chosen(&mut self, i: usize) -> bool {
        let Some(c) = &self.inventory.container else { return false };
        let (p, s) = (c.extra.work.primary, c.extra.work.secondary);
        self.play_ui(crate::widgets::CLICK_SOUND, 1.0);
        if i == BEACON_CONFIRM {
            let link = &self.session.link;
            let _ = link.send_raw(link.ids.set_beacon, |b| rc_packets::special::write_set_beacon(b, p, s));
        }
        if i == BEACON_CONFIRM || i == BEACON_CANCEL {
            self.close_screen();
        }
        true
    }

    /// Any button coming up lets the bar go; the release then reaches the slots like any other.
    pub(crate) fn work_release(&mut self) -> bool {
        if let Some(c) = &mut self.inventory.container {
            c.extra.work.dragging = false;
            c.extra.work.scroll.release();
        }
        false
    }

    pub(crate) fn work_motion(&mut self, s: Sp, m: (f32, f32)) {
        let Some((gx, gy)) = self.work_origin(s) else { return };
        // Over a slot or with a stack on the cursor, the motion is the slots', not the anvil field's.
        let of_slots = s == Sp::Anvil
            && (self.inventory.carried.is_some()
                || (self.renderer.as_ref())
                    .is_some_and(|r| self.screens.hovered_slot(&r.gui, &self.inventory, m).is_some()));
        let Some(c) = &mut self.inventory.container else { return };
        if matches!(s, Sp::Stonecutter | Sp::Loom) {
            return list_of(c, s, (gx, gy)).drag(&mut c.extra.work.scroll, m);
        }
        let w = &mut c.extra.work;
        if s == Sp::Anvil
            && w.dragging
            && !of_slots
            && let Some(t) = &mut w.name
        {
            let [x, _, fw, _] = anvil_field((gx, gy));
            t.drag(m.0.floor() as i32 - x, fw);
        }
    }

    pub(crate) fn work_wheel(&mut self, s: Sp, m: (f32, f32), dy: f64) -> bool {
        let (Some(corner), Some(c)) = (self.work_origin(s), &mut self.inventory.container) else { return false };
        matches!(s, Sp::Stonecutter | Sp::Loom) && list_of(c, s, corner).wheel(&mut c.extra.work.scroll, m, dy)
    }

    /// Screen tick: input changes, animations, anvil field, beacon.
    pub(crate) fn work_tick(&mut self, s: Sp) {
        if matches!(s, Sp::Anvil | Sp::Enchant) {
            self.hud.more.force_xp();
        }
        let level = self.hud.experience_level();
        let creative = self.env.game_mode == 1;
        let effects = &self.hud_extra.effect_names;
        let it_names = &self.item_names;
        let Some(c) = &mut self.inventory.container else { return };
        let w = &mut c.extra.work;
        w.level = level;
        w.creative = creative;
        if w.effects.is_empty() {
            w.effects = effects.clone();
        }
        let InputChanges { changed, first_changed, same_item } = see_inputs(&mut w.seen, &c.slots);
        match s {
            Sp::Stonecutter => {
                // Another item: nothing chosen any more, without waiting for the server.
                if !same_item {
                    stonecutter_input(w, c.slots[0].as_ref());
                    self.screens.focus = self.screens.focus.filter(|f| matches!(f, Target::Slot(_)));
                    c.props[0] = -1;
                    c.slots[1] = None;
                }
            }
            Sp::Smithing => {
                let template = c.slots[0].as_ref().map(|s| {
                    let n = usize::try_from(s.item).ok().and_then(|i| it_names.get(i)).map_or("", String::as_str);
                    n.strip_prefix("minecraft:").unwrap_or(n)
                });
                for (cycle, icons) in w.icons.iter_mut().zip(smithing_icons(template)) {
                    cycle.set(icons);
                    cycle.tick();
                }
            }
            Sp::Enchant => {
                let offers = c.props[..3].iter().any(|&v| v != 0);
                if w.book.seed == 0 {
                    w.book.seed = 0x9e37_79b9;
                }
                w.book.tick(first_changed, offers);
            }
            Sp::Beacon => {
                let p = [c.props[0], c.props[1], c.props[2]];
                if p != w.beacon_props {
                    w.beacon_props = p;
                    w.primary = (p[1] > 0).then_some(p[1] - 1);
                    w.secondary = (p[2] > 0).then_some(p[2] - 1);
                }
            }
            _ => {}
        }
        if s == Sp::Anvil {
            // The screen has just opened: its field is created (slot changes are caught earlier).
            let naming = AnvilNaming::new(&self.data, &self.component_ids, &self.renderer);
            anvil_watch_first_slot(&mut self.inventory, &naming, &self.session.link);
        }
        if s == Sp::Loom {
            self.loom_refresh(changed);
        }
    }

    fn loom_refresh(&mut self, changed: bool) {
        if !changed {
            return;
        }
        let Some(c) = &self.inventory.container else { return };
        let (banner, dye, pat) = (c.slots[0].clone(), c.slots[1].clone(), c.slots[2].clone());
        let env = crate::stack::HudEnv::empty();

        let it = crate::hud::HotbarItems {
            inv: &self.inventory,
            ids: &self.component_ids,
            data: &self.data,
            infos: &self.data.items,
            names: &self.item_names,
            env: &env,
            pt: 0.0,
        };
        let layers = banner.as_ref().map_or(0, |b| banner_layer_count(&it, b));
        let list = if banner.is_some() && dye.is_some() { loom_patterns(&it, pat.as_ref()) } else { Vec::new() };
        let show = banner.is_some() && dye.is_some() && layers < 6 && !list.is_empty();
        if let Some(c) = &mut self.inventory.container {
            loom_list_changed(c, list, show);
            self.screens.focus = self.screens.focus.filter(|f| matches!(f, Target::Slot(_)));
            // A single proposal: chosen by default, locally (the server does the same on its side).
            if show && c.extra.work.patterns.len() == 1 {
                c.props[0] = 0;
            }
        }
    }

    /// Anvil name field, while it has the focus: true if the key was used.
    pub(crate) fn anvil_key(&mut self, k: KeyCode, text: Option<&str>) -> bool {
        let mods: ModifiersState = self.mods;
        let Some(c) = &mut self.inventory.container else { return false };
        if k == KeyCode::Escape || !c.extra.work.typing || c.slots.first().is_none_or(Option::is_none) {
            return false;
        }
        let w = &mut c.extra.work;
        let Some(t) = &mut w.name else { return false };
        let (used, edited) = t.key(k, mods);
        let mut values = if edited { vec![t.value()] } else { Vec::new() };
        if !used && let Some(s) = text {
            values.extend(anvil_typed(t, s));
        }
        if !values.is_empty() {
            let Some(st) = &c.slots[0] else { return true };
            let naming = AnvilNaming::new(&self.data, &self.component_ids, &self.renderer);
            let (display, custom) = naming.name_of(st);
            for v in values {
                if let Some(name) = anvil_rename(&v, &display, custom, &mut w.sent_name) {
                    send_anvil_rename(&self.session.link, &name);
                }
            }
        }
        // As long as slot 0 is filled, the field keeps all the keys except Escape.
        true
    }
}

/// Types `text` in the anvil's name field and gives each value the field takes. Text committed at
/// once by an input method is so many keystrokes for the game: each character renames the item.
pub(crate) fn anvil_typed(field: &mut crate::widgets::TextField, text: &str) -> Vec<String> {
    let mut values = Vec::new();
    let mut before = field.value();
    for c in text.chars() {
        field.insert(c.encode_utf8(&mut [0; 4]));
        let now = field.value();
        if now != before {
            values.push(now.clone());
            before = now;
        }
    }
    values
}

/// What naming the item of the anvil's slot 0 reads.
pub(crate) struct AnvilNaming<'a> {
    data: &'a rc_data::VersionData,
    ids: &'a crate::stack::ComponentIds,
    lang: Option<&'a rc_text::Lang>,
}

impl<'a> AnvilNaming<'a> {
    pub(crate) fn new(
        data: &'a rc_data::VersionData,
        ids: &'a crate::stack::ComponentIds,
        renderer: &'a Option<crate::Renderer>,
    ) -> Self {
        AnvilNaming { data, ids, lang: renderer.as_ref().map(|r| &*r.gui.lang) }
    }

    /// Displayed name of a stack (plain text), and whether it carries a custom name.
    fn name_of(&self, st: &ItemStack) -> (String, bool) {
        let info = usize::try_from(st.item).ok().and_then(|i| self.data.items.get(i));
        let view =
            crate::stack::StackRef { stack: st, info, ids: self.ids, data: self.data, hold: crate::stack::Hold::NONE };
        let display = self.lang.map_or_else(String::new, |l| rc_text::plain_string(&view.display_name(), l));
        let custom = self.ids.of("minecraft:custom_name").is_some_and(|id| st.component(id).is_some());
        (display, custom)
    }
}

/// The game's anvil listens to its slot 0: when the slot holds another stack than last seen, or
/// the screen has just opened, the name field takes the item's name and, like typing, the name
/// the server must use goes out. Called wherever slot 0 can change: during a click between the
/// prediction and the click packet (the game's prediction fires the listener, so the server gets
/// the name first and never answers with a nameless result), on slots received, at the screen tick.
pub(crate) fn anvil_watch_first_slot(
    inv: &mut crate::inventory::PlayerInventory,
    naming: &AnvilNaming<'_>,
    link: &rc_client::link::Link,
) {
    let Some(c) = &mut inv.container else { return };
    if c.kind != crate::menu::Kind::Special(Sp::Anvil) {
        return;
    }
    let first = c.slots.first().cloned().flatten();
    let w = &mut c.extra.work;
    if w.name.is_some() && w.anvil_first_seen == first {
        return;
    }
    let item = first.as_ref().map(|st| naming.name_of(st));
    let mut field = crate::widgets::TextField::new(Vec::new());
    field.max_len = 50;
    field.bordered = false;
    field.text_color = 0xffff_ffff;
    field.uneditable_color = 0xffff_ffff;
    field.invert_highlight = false;
    // Empty when it is only the item's own name.
    field.set_value(item.as_ref().map_or("", |(display, _)| display.as_str()));
    let rename = item.and_then(|(display, custom)| anvil_rename(&display, &display, custom, &mut w.sent_name));
    w.name = Some(field);
    // An item put in gives the focus to the field, unless the keyboard is on a slot.
    w.typing = if first.is_some() { !crate::input_mode::keyboard() || w.typing } else { false };
    w.anvil_first_seen = first;
    if let Some(name) = rename {
        send_anvil_rename(link, &name);
    }
}

fn send_anvil_rename(link: &rc_client::link::Link, name: &str) {
    let _ = link.send_raw(link.ids.rename_item, |w| rc_packets::special::write_rename_item(w, name));
}

/// Longest anvil name the menu accepts, in UTF-16 units like the game's string length.
const ANVIL_NAME_MAX: usize = 50;

/// Name the anvil sends for the field's `value` (typed, or the name of an item just put in slot 0):
/// empty when it only repeats the item's own `display` name, characters the chat refuses removed,
/// nothing when it is longer than the menu accepts or equal to the last name sent (`last_sent`,
/// updated). `None` before any name, so the first item always sends.
fn anvil_rename(value: &str, display: &str, custom_name: bool, last_sent: &mut Option<String>) -> Option<String> {
    let name = if !custom_name && value == display { "" } else { value };
    let filtered: String = name.chars().filter(|&c| rc_text::allowed_chat_char(c)).collect();
    if filtered.encode_utf16().count() > ANVIL_NAME_MAX || last_sent.as_deref() == Some(filtered.as_str()) {
        return None;
    }
    *last_sent = Some(filtered.clone());
    Some(filtered)
}

/// Crafter (§ 3.9): a click about to be sent on an empty cell of the grid switches the cell first
/// (local state, then `container_slot_state_changed`), and the click follows. Returns the pitch of
/// the button sound to play. The rule goes with the click SENT, not with the button pressed: an item
/// put down switches its cell when the button comes up. A `spectator` only clicks.
pub(crate) fn crafter_switch_cell(
    inv: &mut crate::inventory::PlayerInventory,
    click: crate::screens::Click,
    spectator: bool,
    link: &rc_client::link::Link,
) -> Option<f32> {
    let i = usize::try_from(click.slot).ok().filter(|i| *i < 9 && !spectator)?;
    let key_slot_filled = match click.button {
        40 => inv.offhand().is_some(),
        n => usize::try_from(n).ok().filter(|n| *n < 9).is_some_and(|n| inv.hotbar(n).is_some()),
    };
    let carried = inv.carried.is_some();
    let c = inv.container.as_mut().filter(|c| c.kind == crate::menu::Kind::Special(Sp::Crafter))?;
    let disabled = c.props[i] == 1;
    if !crafter_click_switches(click.mode, c.slots[i].is_some(), disabled, carried, key_slot_filled) {
        return None;
    }
    c.props[i] = i32::from(!disabled);
    let window = c.window;
    let _ = link.send_raw(link.ids.container_slot_state_changed, |w| {
        rc_packets::special::write_slot_state(w, i as i32, window, disabled)
    });
    Some(if disabled { 1.0 } else { 0.75 })
}

/// Whether a click of `mode` on a cell of the crafter grid switches it. Only an empty cell does: a
/// pickup click (either button) enables a disabled cell and disables an enabled one unless an item
/// is on the cursor; a swap key enables a disabled cell when its inventory slot holds something. A
/// Shift-click never does.
fn crafter_click_switches(mode: i32, occupied: bool, disabled: bool, carried: bool, key_slot_filled: bool) -> bool {
    !occupied
        && match mode {
            0 => disabled || !carried,
            2 => disabled && key_slot_filled,
            _ => false,
        }
}

#[cfg(test)]
mod click_tests;
#[cfg(test)]
pub(crate) mod drawing_tests;

#[cfg(test)]
mod tests {
    use super::*;

    /// Unchanged inputs keep the copy seen at the last tick (nothing is copied at every tick); any
    /// change copies them again and says what changed.
    #[test]
    fn inputs_are_copied_only_when_they_change() {
        let stack = |item: i32, count: i32| {
            Some(ItemStack { item, count, added: vec![(1, vec![7u8; 16].into_boxed_slice())], removed: Vec::new() })
        };
        let copy = |seen: &[Option<ItemStack>]| seen[0].as_ref().map(|s| s.added[0].1.as_ptr());
        let mut slots = vec![stack(1, 5), None, stack(2, 1), stack(3, 1)];
        let mut seen = Vec::new();
        let changes = |changed, first_changed, same_item| InputChanges { changed, first_changed, same_item };
        assert_eq!(see_inputs(&mut seen, &slots), changes(true, true, false), "screen opened");
        let first_copy = copy(&seen);
        assert_eq!(see_inputs(&mut seen, &slots), changes(false, false, true));
        assert_eq!(copy(&seen), first_copy, "nothing copied again");
        slots[3] = None;
        assert_eq!(see_inputs(&mut seen, &slots), changes(false, false, true), "not an input");
        slots[2] = None;
        assert_eq!(see_inputs(&mut seen, &slots), changes(true, false, true));
        slots[0] = stack(1, 4);
        assert_eq!(see_inputs(&mut seen, &slots), changes(true, true, true), "another count of the same item");
        slots[0] = stack(2, 4);
        assert_eq!(see_inputs(&mut seen, &slots), changes(true, true, false));
        slots[0].as_mut().expect("stack").added[0].0 = 9;
        assert_eq!(see_inputs(&mut seen, &slots), changes(true, true, false), "other components");
        assert_eq!(seen, slots[..3]);
        assert_eq!(see_inputs(&mut Vec::new(), &[]), changes(false, false, true), "no slot yet");
    }

    /// Banner layers from the component's bytes: a resource unknown to the registry has no
    /// pattern, a colour out of range is clamped, reading stops at the first cut entry.
    #[test]
    fn banner_layers_are_read_up_to_the_first_cut_one() {
        let read = |b: &[u8]| {
            let mut out = Vec::new();
            read_banner_layers(b, |pattern, dye| out.push((pattern, dye)));
            out
        };
        let unknown = [0, 1, b'?', 1, b'k'];
        let whole = [&[3, 5, 14][..], &unknown, &[3, 1, 99]].concat();
        assert_eq!(read(&whole), [(Some(4), 14), (None, 3), (Some(0), 15)]);
        assert_eq!(read(&whole[..whole.len() - 1]), [(Some(4), 14), (None, 3)]);
        assert_eq!(read(&[]), []);
    }

    /// Putting an item in the anvil sends its name at once, like the game: a renamed sword keeps
    /// its name on repair (nothing was sent before, so the server cleared it and charged a rename).
    #[test]
    fn anvil_item_put_in_sends_its_custom_name() {
        let mut last = None;
        assert_eq!(anvil_rename("Excalibur", "Excalibur", true, &mut last).as_deref(), Some("Excalibur"));
        // The same item again: nothing new to send.
        assert_eq!(anvil_rename("Excalibur", "Excalibur", true, &mut last), None);
    }

    /// A click that puts an item in the anvil sends its name BEFORE the click, like the game, whose
    /// prediction fires the slot listener. Sent at the next screen tick, after the click, the name
    /// reached the server late: it answered the click with a result made without it (custom name
    /// dropped, cost + 1), then corrected it. The same slot seen again sends nothing.
    #[test]
    fn anvil_name_goes_out_before_the_click_that_fills_slot_zero() {
        let data = std::sync::Arc::new(rc_testdata::version_data().expect("version data missing (extraction)"));
        let names = data.registry("minecraft:item").expect("item registry").entries.clone();
        let ids = crate::stack::ComponentIds::new(&data);
        let rules = crate::screens::ItemRules { infos: &data.items, names: &names, ids: &ids, data: &data };
        let (session, peer) = rc_client::memory::session(data.clone(), 1).expect("in-memory link");
        let link = &session.link;
        let packet_ids = || -> Vec<i32> {
            let varint = |p: &[u8]| {
                let mut v = 0;
                for (i, b) in p.iter().take(5).enumerate() {
                    v |= i32::from(b & 0x7f) << (7 * i);
                    if b & 0x80 == 0 {
                        break;
                    }
                }
                v
            };
            peer.packets.try_iter().map(|p| varint(&p)).collect()
        };
        let mut inv = crate::inventory::PlayerInventory::default();
        inv.open(1, crate::menu::Kind::Special(Sp::Anvil), None);
        let naming = AnvilNaming { data: &data, ids: &ids, lang: None };
        let mut watch = |inv: &mut crate::inventory::PlayerInventory| anvil_watch_first_slot(inv, &naming, link);
        watch(&mut inv);
        assert_eq!(packet_ids(), [0; 0], "screen opened on an empty slot: nothing to send");
        let sword = names.iter().position(|n| n == "minecraft:iron_sword").expect("iron sword") as i32;
        inv.carried = Some(ItemStack { item: sword, count: 1, added: Vec::new(), removed: Vec::new() });
        let components = data.registry("minecraft:data_component_type").map(|r| r.entries.clone()).unwrap_or_default();
        let hasher =
            rc_packets::container::ComponentHasher { components, enchantments: Vec::new(), potions: Vec::new() };
        let mut screens = crate::screens::Screens::new(hasher);
        let put_in_slot_zero = crate::screens::Click { slot: 0, button: 0, mode: 0 };
        screens.perform(&mut inv, &rules, false, link, put_in_slot_zero, &mut watch);
        assert_eq!(packet_ids(), [link.ids.rename_item, link.ids.container_click_out]);
        // Typing, then the screen tick: the same slot 0 keeps what was typed and sends nothing.
        let field = |inv: &mut crate::inventory::PlayerInventory| {
            inv.container.as_mut().and_then(|c| c.extra.work.name.as_mut()).expect("anvil field").value()
        };
        let set_field = |inv: &mut crate::inventory::PlayerInventory, text: &str| {
            inv.container.as_mut().and_then(|c| c.extra.work.name.as_mut()).expect("anvil field").set_value(text);
        };
        set_field(&mut inv, "Typed");
        watch(&mut inv);
        assert_eq!(packet_ids(), [0; 0], "screen tick after the click: already sent");
        assert_eq!(field(&mut inv), "Typed", "the field is not reset by the tick");
    }

    /// The first item without a custom name sends an empty name; replacing a renamed item "Foo" by
    /// another one sends "" again, so the new item is not renamed "Foo".
    #[test]
    fn anvil_item_replaced_sends_an_empty_name() {
        let mut last = None;
        assert_eq!(anvil_rename("Iron Sword", "Iron Sword", false, &mut last).as_deref(), Some(""));
        assert_eq!(anvil_rename("Foo", "Iron Sword", false, &mut last).as_deref(), Some("Foo"), "typed");
        assert_eq!(anvil_rename("Diamond Sword", "Diamond Sword", false, &mut last).as_deref(), Some(""));
        assert_eq!(last.as_deref(), Some(""));
    }

    /// Typed names: the item's own name is sent empty, characters the chat refuses are dropped,
    /// a name over 50 UTF-16 units sends nothing (the menu refuses it).
    #[test]
    fn anvil_typed_names_follow_the_menu_rules() {
        let mut last = Some("x".to_owned());
        assert_eq!(anvil_rename("Stick", "Stick", false, &mut last).as_deref(), Some(""));
        // A custom name equal to the field is sent as is (it is the item's name, not the default).
        assert_eq!(anvil_rename("Stick", "Stick", true, &mut last).as_deref(), Some("Stick"));
        assert_eq!(anvil_rename("a§b\u{7f}c", "Stick", false, &mut last).as_deref(), Some("abc"));
        let long = "é".repeat(51);
        assert_eq!(anvil_rename(&long, "Stick", false, &mut last), None, "over 50 units");
        assert_eq!(last.as_deref(), Some("abc"), "a refused name is not remembered");
        let surrogates = "\u{1F600}".repeat(26);
        assert_eq!(anvil_rename(&surrogates, "Stick", false, &mut last), None, "52 UTF-16 units");
    }

    /// Loom open with `patterns` offered.
    fn loom(patterns: usize) -> crate::inventory::PlayerInventory {
        let mut inv = crate::inventory::PlayerInventory::default();
        inv.open(1, crate::menu::Kind::Special(Sp::Loom), None);
        loom_list_changed(inv.container.as_mut().expect("loom"), (0..patterns).collect(), true);
        inv
    }

    /// Loom: the list keeps its place, to the pixel, over new inputs and over inputs that offer
    /// nothing; a shorter list brings it back to its end.
    #[test]
    fn loom_keeps_its_place_between_two_lists() {
        let mut inv = loom(43);
        let c = inv.container.as_mut().expect("loom");
        c.extra.work.scroll = Scroll::at(61.0);
        loom_list_changed(c, Vec::new(), false);
        assert_eq!(c.extra.work.scroll.amount(), 0.0, "nothing to scroll");
        loom_list_changed(c, (0..40).collect(), true);
        assert_eq!(c.extra.work.scroll.amount(), 61.0, "10 rows: 84 pixels hidden");
        loom_list_changed(c, (0..20).collect(), true);
        assert_eq!(c.extra.work.scroll.amount(), 14.0, "5 rows");
        loom_list_changed(c, (0..40).collect(), true);
        assert_eq!(c.extra.work.scroll.amount(), 14.0);
    }

    #[test]
    fn book_flip_moves_toward_target_and_opens() {
        let mut b = BookAnim { seed: 1, ..Default::default() };
        b.tick(true, true);
        assert!((b.flip - b.target).abs() > 0.0);
        for _ in 0..10 {
            b.tick(false, true);
        }
        assert_eq!(b.open, 1.0);
        for _ in 0..10 {
            b.tick(false, false);
        }
        assert_eq!(b.open, 0.0);
    }

    #[test]
    fn smithing_icons_follow_template() {
        let [_, b, a] = smithing_icons(Some("netherite_upgrade_smithing_template"));
        assert_eq!((b.len(), a.len()), (11, 1));
        let [_, b, a] = smithing_icons(Some("coast_armor_trim_smithing_template"));
        assert_eq!((b.len(), a.len()), (4, 7));
    }

    #[test]
    fn cycle_keeps_tick_count_across_list_changes() {
        let mut c = Cycle::default();
        c.set(&["a", "b"]);
        for _ in 0..17 {
            c.tick();
        }
        // New list: the index restarts at 0, the cadence does not (switch at tick 30, not 47).
        c.set(&["c", "d", "e"]);
        assert_eq!((c.index, c.ticks), (0, 17));
        for _ in 0..13 {
            c.tick();
        }
        assert_eq!(c.index, 1);
    }

    #[test]
    fn galactic_names_match_reference() {
        // Outputs of the reference Java generator (enchantment seed, 3 options in a row).
        let cases: [(i32, [&str; 3]); 3] = [
            (0, ["scrolls humanoid fire earth", "elder niktu bless", "cold spirit imbue curse"]),
            (12345, ["mglwnafh shorten undead", "snuff grow shrink fiddle", "cold physical darkness"]),
            (-987_654_321, ["air physical scrolls shrink", "range ball scrolls", "curse fhtagn enchant"]),
        ];
        for (seed, want) in cases {
            let mut rng = rc_audio::JavaRandom::new(i64::from(seed));
            let got: Vec<String> = (0..3).map(|_| galactic(&mut rng)).collect();
            assert_eq!(got, want, "seed {seed}");
        }
    }

    #[test]
    fn map_preview_affine_composes_like_a_pose_stack() {
        // Translation then scale: the point (1, 0) goes to (x + s, y).
        let m = affine_mul(affine_translate(10.0, 20.0), affine_scale(0.5));
        assert_eq!(m, [0.5, 0.0, 0.0, 0.5, 10.0, 20.0]);
        let m = affine_mul(m, affine_translate(4.0, 2.0));
        assert_eq!((m[4], m[5]), (12.0, 21.0));
    }
}

#[cfg(test)]
#[path = "tests_ecarts_m30/screens_work.rs"]
mod tests_ecarts_m30;
