//! What the narrator reads of the slots and of the lists of buttons of a screen
//! (`docs/specs/narrator.md` § 7): each group is an element of the screen, read by its slot or button
//! with the focus or under the mouse.

use rc_packets::item::ItemStack;

use crate::dialog::NameOf;
use crate::menu::{self, Kind, Rules};
use crate::menu_special::{MountKind, Sp};
use crate::narrator::{Part, Priority, Reader, Trigger};
use crate::slot_focus::{Node, Section, Target};
use crate::widgets::tr;

/// What the reading of a screen with slots depends on.
pub(crate) struct Around<'a> {
    pub focus: Option<Target>,
    pub mouse: Option<(f32, f32)>,
    pub name_of: NameOf<'a>,
    /// Lines of the tooltip of a stack below its name.
    pub tooltip_of: NameOf<'a>,
    /// Names of the enchantments, by number.
    pub enchantments: &'a [String],
    /// A spectator does nothing with the slots.
    pub spectator: bool,
}

/// What a slot gives to read.
#[derive(Default, Debug, Clone, PartialEq)]
pub(crate) struct Told {
    pub title: String,
    pub usage: Option<String>,
    pub hint: Option<String>,
}

/// The tooltip of `stack` below its name, if there is something.
pub(crate) fn hint(stack: Option<&ItemStack>, around: &Around<'_>) -> Option<String> {
    stack.map(around.tooltip_of).filter(|lines| !lines.is_empty())
}

/// A group of slots, one element of the screen.
pub(crate) struct Group {
    /// Place in the Tab order.
    pub tab: i32,
    pub priority: Priority,
    told: Told,
    /// Place of what is read in the group, when its title does not say it.
    position: Option<String>,
    /// How to go through the group, when it has the focus.
    usage: Option<String>,
}

impl Group {
    pub(crate) fn narrate(&self, out: &mut Reader<'_>) {
        if let Some(usage) = &self.usage {
            out.add(Part::Usage, usage.clone());
        }
        if let Some(position) = &self.position {
            out.add(Part::Position, position.clone());
        }
        let mut out = out.nest();
        out.add(Part::Title, self.told.title.clone());
        if let Some(hint) = &self.told.hint {
            out.add(Part::Hint, hint.clone());
        }
        if let Some(usage) = &self.told.usage {
            out.add(Part::Usage, usage.clone());
        }
    }
}

/// The groups of slots among `nodes`. `read` tells slot `.0`, at `.1` in its group (`None`: alone),
/// `.2` being whether it has the focus.
pub(crate) fn groups(
    nodes: &[Node],
    around: &Around<'_>,
    out: &Reader<'_>,
    read: &dyn Fn(usize, Option<String>, bool) -> Told,
) -> Vec<Group> {
    let group = |n: &Node| {
        let slots = n.slots()?;
        let (priority, one) = read_in(n, around, out);
        let told = one.and_then(|(target, focused)| {
            let k = slots.iter().position(|s| Target::Slot(s.0) == target)?;
            Some(read(slots[k].0, position(out.lang, &slots, k), focused))
        });
        let usage = usage_of_group(out.lang, &slots).filter(|_| priority == Priority::Focused);
        Some(Group { tab: n.tab, priority, told: told.unwrap_or_default(), position: None, usage })
    };
    nodes.iter().filter_map(group).collect()
}

/// Whether `n` holds the focus or the mouse, and its element to read, with whether it has the focus.
fn read_in(n: &Node, around: &Around<'_>, out: &Reader<'_>) -> (Priority, Option<(Target, bool)>) {
    let focused = around.focus.filter(|&f| n.holds(f));
    let hovered = around.mouse.and_then(|m| crate::slot_focus::at(std::slice::from_ref(n), m));
    let priority = match (focused, hovered) {
        (Some(_), _) => Priority::Focused,
        (_, Some(_)) => Priority::Hovered,
        _ => Priority::None,
    };
    let one = hovered.filter(|_| out.trigger != Trigger::Keyboard).or(focused);
    (priority, one.map(|t| (t, Some(t) == focused)))
}

/// The list `n` of `count` buttons in `columns`, numbered from 0: a single element too. `what`: what
/// they are, in the key that says how to go to another one; `read`: title and tooltip of a button.
pub(crate) fn of_buttons(
    n: &Node,
    (count, columns, what): (usize, usize, &str),
    around: &Around<'_>,
    out: &Reader<'_>,
    read: &dyn Fn(usize) -> (String, Option<String>),
) -> Group {
    let lang = out.lang;
    let (priority, one) = read_in(n, around, out);
    let mut group = Group { tab: n.tab, priority, told: Told::default(), position: None, usage: None };
    if let Some((Target::Button(k), focused)) = one {
        let (title, hint) = read(k as usize);
        let by = if focused { "focused" } else { "hovered" };
        let usage = Some(tr(lang, &format!("narration.button.usage.{by}"), &[]));
        group.told = Told { title, usage, hint };
        if count > 1 {
            group.position = Some(match columns {
                1 => tr(lang, "narrator.position.list", &[k as usize + 1, count].map(|v| v.to_string())),
                _ => in_grid(lang, k as usize, count, columns),
            });
        }
    }
    if priority == Priority::Focused && count > 1 {
        group.usage = Some(go_to_another(lang, what, if columns == 1 { "vertical" } else { "any" }));
    }
    group
}

pub(crate) fn go_to_another(lang: &rc_text::Lang, what: &str, direction: &str) -> String {
    let direction = tr(lang, &format!("narration.group_navigation.usage.direction.{direction}"), &[]);
    tr(lang, &format!("narration.group_navigation.usage.{what}"), &[direction])
}

type Placed = (usize, crate::slot_focus::Rect);

/// Numbers of distinct abscissas and ordinates.
fn columns_and_rows(slots: &[Placed]) -> (usize, usize) {
    let distinct = |of: fn(&Placed) -> i32| {
        let mut all: Vec<i32> = slots.iter().map(of).collect();
        all.sort_unstable();
        all.dedup();
        all.len()
    };
    (distinct(|s| s.1.0), distinct(|s| s.1.1))
}

fn position(lang: &rc_text::Lang, slots: &[Placed], k: usize) -> Option<String> {
    let (columns, rows) = columns_and_rows(slots);
    match slots.len() {
        0 | 1 => None,
        n if columns > 1 && rows > 1 && columns * rows == n => Some(in_grid(lang, k, n, columns)),
        n => Some(tr(lang, "narrator.position.slot", &[k + 1, n].map(|v| v.to_string()))),
    }
}

/// Column and row of place `k` in a grid of `n` places.
pub(crate) fn in_grid(lang: &rc_text::Lang, k: usize, n: usize, columns: usize) -> String {
    let at = [k % columns + 1, columns.min(n), k / columns + 1, n.div_ceil(columns)];
    tr(lang, "narrator.position.grid", &at.map(|v| v.to_string()))
}

fn usage_of_group(lang: &rc_text::Lang, slots: &[Placed]) -> Option<String> {
    let direction = match columns_and_rows(slots) {
        _ if slots.len() < 2 => return None,
        (_, 1) => "horizontal",
        (1, _) => "vertical",
        _ => "any",
    };
    Some(go_to_another(lang, "slot", direction))
}

/// A stack in words: its name, after its number of items if there are several.
fn words(lang: &rc_text::Lang, stack: &ItemStack, name_of: NameOf<'_>) -> String {
    match stack.count {
        1 => name_of(stack),
        n => tr(lang, "narration.count_and_item", &[n.to_string(), name_of(stack)]),
    }
}

pub(crate) fn contents(lang: &rc_text::Lang, stack: Option<&ItemStack>, name_of: NameOf<'_>) -> String {
    stack.map_or_else(|| tr(lang, "narration.slot.empty", &[]), |s| words(lang, s, name_of))
}

/// Key of what Enter or the left button does to a slot.
fn usage_key(focused: bool, does: &str) -> String {
    format!("narration.slot.usage.{}.{does}", if focused { "focused" } else { "hovered" })
}

pub(crate) fn destroys(lang: &rc_text::Lang, carried: &ItemStack, focused: bool, name_of: NameOf<'_>) -> String {
    tr(lang, &usage_key(focused, "destroy"), &[words(lang, carried, name_of)])
}

pub(crate) fn picks_up(lang: &rc_text::Lang, focused: bool) -> String {
    tr(lang, &usage_key(focused, "pick_up"), &[])
}

/// What Enter or the left button does to the slot that holds `stack`; `takes`: whether the stack
/// `carried` may go there.
pub(crate) fn usage(
    lang: &rc_text::Lang,
    (stack, carried): (Option<&ItemStack>, Option<&ItemStack>),
    takes: bool,
    focused: bool,
    rules: &dyn Rules,
    name_of: NameOf<'_>,
) -> Option<String> {
    let bundle = |s: &ItemStack| crate::bundle::is_bundle_name(rules.item_name(s));
    let stores = |what: &ItemStack, into: &ItemStack| {
        tr(lang, &usage_key(focused, "store"), &[words(lang, what, name_of), name_of(into)])
    };
    match (stack, carried) {
        (Some(s), Some(c)) if bundle(c) => Some(stores(s, c)),
        (Some(s), Some(c)) if bundle(s) => Some(stores(c, s)),
        (Some(_), None) => Some(picks_up(lang, focused)),
        (_, Some(c)) if takes => Some(tr(lang, &usage_key(focused, "place"), &[words(lang, c, name_of)])),
        _ => None,
    }
}

/// Key of the name of a slot that has one of its own, not that of its group.
fn own_name(kind: Kind, i: usize) -> Option<&'static str> {
    Some(match (kind, i) {
        (Kind::Player, 5) => "head",
        (Kind::Player, 6) => "chest",
        (Kind::Player, 7) => "legs",
        (Kind::Player, 8) => "feet",
        (Kind::Player, 45) => "offhand",
        (Kind::Furnace(_), 0) | (Kind::Brewing, 3) => "ingredient",
        (Kind::Furnace(_), 1) | (Kind::Brewing, 4) => "fuel",
        (Kind::Furnace(_), 2) => "result",
        (Kind::Brewing, 0..=2) => "potion",
        (Kind::Special(Sp::Mount(_)), 0) => "saddle",
        (Kind::Special(Sp::Mount(m)), 1) if m.kind == MountKind::Llama => "carpet",
        (Kind::Special(Sp::Mount(_)), 1) => "body",
        _ => return None,
    })
}

/// `what`, the name of slot `i` or else of its group (`title`: that of the screen), and its place.
pub(crate) fn title(
    lang: &rc_text::Lang,
    what: String,
    (kind, i, n): (Kind, usize, usize),
    title: &str,
    place: Option<String>,
) -> String {
    let t = |key: &str| tr(lang, key, &[]);
    let name = own_name(kind, i).map(|name| t(&format!("narration.slot.name.{name}")));
    let name = name.unwrap_or_else(|| match crate::slot_focus::section(kind, i, n) {
        Section::Container => title.to_owned(),
        Section::Equipment => t("narration.slot_group.equipment"),
        Section::Input => t("narration.slot_group.input"),
        Section::SecondInput => t("narration.slot_group.second_input"),
        Section::Fuel => t("narration.slot_group.fuel"),
        Section::Result => t("narration.slot_group.result"),
        Section::Inventory => t("narration.slot_group.inventory"),
        Section::Hotbar => t("narration.slot_group.hotbar"),
        Section::Destroy => t("inventory.binSlot"),
    });
    match place {
        Some(place) => tr(lang, "narration.slot.title.named.located", &[what, name, place]),
        None => tr(lang, "narration.slot.title.named", &[what, name]),
    }
}

/// Slot `i` of the menu open, whose screen is called `screen`.
pub(crate) fn of_menu(
    lang: &rc_text::Lang,
    menu: &menu::Menu<'_>,
    screen: &str,
    around: &Around<'_>,
    (i, place, focused): (usize, Option<String>, bool),
) -> Told {
    let (stack, carried) = (menu.slots[i].as_ref(), menu.carried.as_ref());
    let crafter = i < 9 && menu.kind == Kind::Special(Sp::Crafter);
    let off = crafter && menu.disabled & 1 << i != 0;
    let what = if off {
        tr(lang, "narration.crafter_slot.disabled", &[])
    } else {
        contents(lang, stack, around.name_of)
    };
    let toggles = |does: &str| {
        let by = if focused { "focused" } else { "hovered" };
        Some(tr(lang, &format!("narration.crafter_slot.usage.{by}.{does}"), &[]))
    };
    let does = if around.spectator {
        None
    } else if off {
        toggles("enable")
    } else if crafter && stack.is_none() && carried.is_none() {
        toggles("disable")
    } else {
        let takes = carried.is_some_and(|c| menu.may_place(i, c));
        usage(lang, (stack, carried), takes, focused, menu.rules, around.name_of)
    };
    Told {
        title: title(lang, what, (menu.kind, i, menu.slots.len()), screen, place),
        usage: does,
        hint: hint(stack, around),
    }
}

#[cfg(test)]
mod tests;
