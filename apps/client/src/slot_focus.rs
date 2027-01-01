//! Keyboard navigation of the screens with slots: the slots grouped by role, the buttons between
//! the groups, and the way Tab and the arrows go from one to the other.
//!
//! Tab goes from group to group, always by the first element of the group it enters; the arrows go
//! from element to element inside a group, then to the next group in their direction.

use crate::menu::{self, Kind};
use crate::menu_special::Sp;

/// Left, top, width, height in interface units.
pub(crate) type Rect = (i32, i32, i32, i32);

/// What can hold the focus.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Target {
    Slot(usize),
    /// Button, tab, list row or field of the screen, by the screen's own number.
    Button(u32),
}

/// Role of a slot; the order is the one the groups are drawn and visited in when nothing else
/// tells them apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Section {
    Equipment,
    Container,
    Input,
    SecondInput,
    Fuel,
    Result,
    Inventory,
    Hotbar,
    Destroy,
}

/// Places of the buttons in the Tab order, among the slot groups.
pub(crate) const BOOK_TAB: i32 = 0;
pub(crate) const BEFORE_INPUT_TAB: i32 = 3;
pub(crate) const BETWEEN_TAB: i32 = 7;
pub(crate) const AFTER_RESULT_TAB: i32 = 9;

/// Role of slot `i` of a menu of `n` slots.
pub(crate) fn section(kind: Kind, i: usize, n: usize) -> Section {
    use Section::{Container, Equipment, Fuel, Hotbar, Input, Inventory, Result, SecondInput};
    let start = match kind {
        Kind::Player => {
            return match i {
                0 => Result,
                1..=4 => Input,
                5..=8 | 45 => Equipment,
                36..=44 => Hotbar,
                _ => Inventory,
            };
        }
        Kind::Special(s) => crate::menu_special::player_start(s, n),
        _ => n.saturating_sub(36),
    };
    if i >= start && i < start + 27 {
        return Inventory;
    }
    if i >= start && i < start + 36 {
        return Hotbar;
    }
    match (kind, i) {
        (Kind::Crafting, 0) | (Kind::Furnace(_), 2) | (Kind::Brewing, 0..=2) => Result,
        (Kind::Crafting, _) | (Kind::Furnace(_), 0) | (Kind::Brewing, 3) => Input,
        (Kind::Furnace(_) | Kind::Brewing, _) => Fuel,
        (Kind::Special(s), _) => match (s, i) {
            (Sp::Mount(_), 0 | 1) => Equipment,
            (Sp::Mount(_) | Sp::Lectern, _) => Container,
            (Sp::Anvil | Sp::Cartography, 1) => SecondInput,
            (Sp::Merchant | Sp::Grindstone | Sp::Anvil | Sp::Cartography, 2)
            | (Sp::Loom | Sp::Smithing, 3)
            | (Sp::Stonecutter, 1)
            | (Sp::Crafter, 45) => Result,
            _ => Input,
        },
        _ => Container,
    }
}

/// Place of a slot group in the Tab order.
fn slot_tab(kind: Kind, section: Section) -> i32 {
    match section {
        Section::Equipment => 1,
        Section::Container => 2,
        Section::Input => 4,
        Section::SecondInput => 5,
        // The powder of the brewing stand comes before the ingredient.
        Section::Fuel if kind == Kind::Brewing => BEFORE_INPUT_TAB,
        Section::Fuel => 6,
        Section::Result => 8,
        Section::Inventory => 10,
        Section::Hotbar | Section::Destroy => 11,
    }
}

/// Element of the navigation tree.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Node {
    /// Place in the Tab order; equal places keep the order of the list.
    pub tab: i32,
    pub rect: Rect,
    kind: NodeKind,
}

#[derive(Clone, Debug, PartialEq)]
enum NodeKind {
    One(Target),
    /// `tab_inside`: Tab visits every child, not only the first one.
    /// `entry`: rectangle whose edge the arrows start from when they enter without a starting point.
    /// `chosen`: tabs, entered by the chosen one; a row that does not hold it is passed over by Tab.
    Group { children: Vec<Node>, tab_inside: bool, entry: Rect, chosen: Option<Option<Target>> },
}

/// Smallest rectangle holding all of `rects`.
fn bounds(rects: impl Iterator<Item = Rect>) -> Rect {
    let edges = rects.map(|(x, y, w, h)| (x, y, x + w, y + h));
    let all = edges.reduce(|a, b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)));
    all.map_or((0, 0, 0, 0), |(l, t, r, b)| (l, t, r - l, b - t))
}

impl Node {
    /// A lone button.
    pub(crate) fn button(tab: i32, id: u32, rect: Rect) -> Node {
        Node { tab, rect, kind: NodeKind::One(Target::Button(id)) }
    }

    /// Elements Tab crosses in one step, as large as they are together.
    pub(crate) fn group(tab: i32, children: Vec<(Target, Rect)>) -> Node {
        let rect = bounds(children.iter().map(|c| c.1));
        Node::area(tab, rect, rect.3, children)
    }

    /// Scroll area showing `rect` of a content `height` tall; the rows' rectangles are those of
    /// the scrolled screen.
    pub(crate) fn area(tab: i32, rect: Rect, height: i32, children: Vec<(Target, Rect)>) -> Node {
        let children = children.into_iter().map(|(t, rect)| Node { tab: 0, rect, kind: NodeKind::One(t) }).collect();
        let entry = (rect.0, rect.1, rect.2, height);
        Node { tab, rect, kind: NodeKind::Group { children, tab_inside: false, entry, chosen: None } }
    }

    /// Row or column of tabs, entered by the chosen one if it holds it.
    pub(crate) fn tabs(tab: i32, chosen: Option<Target>, children: Vec<(Target, Rect)>) -> Node {
        let mut node = Node::group(tab, children);
        if let NodeKind::Group { chosen: c, .. } = &mut node.kind {
            *c = Some(chosen);
        }
        node
    }

    /// Panel of its own (the recipe book) whose elements Tab visits one after the other.
    pub(crate) fn panel(tab: i32, rect: Rect, children: Vec<Node>) -> Node {
        Node { tab, rect, kind: NodeKind::Group { children, tab_inside: true, entry: rect, chosen: None } }
    }

    /// The slots of a group of them, in order.
    pub(crate) fn slots(&self) -> Option<Vec<(usize, Rect)>> {
        let NodeKind::Group { children, .. } = &self.kind else { return None };
        let slot = |c: &Node| if let NodeKind::One(Target::Slot(i)) = c.kind { Some((i, c.rect)) } else { None };
        children.iter().map(slot).collect::<Option<Vec<_>>>().filter(|s| !s.is_empty())
    }

    /// First button of the element.
    pub(crate) fn first_button(&self) -> Option<u32> {
        match &self.kind {
            NodeKind::One(Target::Button(id)) => Some(*id),
            NodeKind::One(_) => None,
            NodeKind::Group { children, .. } => children.iter().find_map(Node::first_button),
        }
    }

    pub(crate) fn holds(&self, target: Target) -> bool {
        self.find(target).is_some()
    }

    /// Rectangle of an element.
    fn find(&self, target: Target) -> Option<Rect> {
        match &self.kind {
            NodeKind::One(t) => (*t == target).then_some(self.rect),
            NodeKind::Group { children, .. } => children.iter().find_map(|c| c.find(target)),
        }
    }
}

/// Slot groups of a menu whose slots start at `(gx, gy)`, without the slots kept off the screen (the
/// saddle slot of a mount without one).
pub(crate) fn slot_nodes(kind: Kind, n: usize, (gx, gy): (i32, i32)) -> Vec<Node> {
    let slots = (0..n).map(|i| (i, menu::slot_def(kind, i, n))).filter(|(_, d)| d.x > -1000);
    grouped(kind, slots.map(|(i, d)| (section(kind, i, n), Target::Slot(i), (gx + d.x - 1, gy + d.y - 1, 18, 18))))
}

/// The slots of each section together, in the order of the sections.
pub(crate) fn grouped(kind: Kind, slots: impl Iterator<Item = (Section, Target, Rect)>) -> Vec<Node> {
    let mut groups: Vec<(Section, Vec<(Target, Rect)>)> = Vec::new();
    for (s, target, rect) in slots {
        let slot = (target, rect);
        match groups.iter_mut().find(|g| g.0 == s) {
            Some(g) => g.1.push(slot),
            None => groups.push((s, vec![slot])),
        }
    }
    groups.sort_by_key(|g| g.0);
    groups.into_iter().map(|(s, slots)| Node::group(slot_tab(kind, s), slots)).collect()
}

/// Rectangle of the element that has the focus.
pub(crate) fn rect_of(nodes: &[Node], target: Target) -> Option<Rect> {
    nodes.iter().find_map(|n| n.find(target))
}

/// Element under the mouse, which a press gives the focus to.
pub(crate) fn at(nodes: &[Node], (mx, my): (f32, f32)) -> Option<Target> {
    let over = |(x, y, w, h): Rect| {
        let (dx, dy) = (mx.floor() as i32 - x, my.floor() as i32 - y);
        (0..w).contains(&dx) && (0..h).contains(&dy)
    };
    nodes.iter().find_map(|n| match &n.kind {
        NodeKind::One(t) => over(n.rect).then_some(*t),
        // The rows of a scroll area do not show outside it; the tabs of a panel do.
        NodeKind::Group { tab_inside: false, .. } if !over(n.rect) => None,
        NodeKind::Group { children, .. } => at(children, (mx, my)),
    })
}

/// The tabs, in order, of the row of tabs that holds `focus`.
pub(crate) fn tabs_around(nodes: &[Node], focus: Target) -> Option<Vec<Target>> {
    nodes.iter().filter(|n| n.holds(focus)).find_map(|n| match &n.kind {
        NodeKind::One(_) => None,
        NodeKind::Group { children, chosen: Some(_), .. } => Some(
            children.iter().filter_map(|c| if let NodeKind::One(t) = c.kind { Some(t) } else { None }).collect(),
        ),
        NodeKind::Group { children, .. } => tabs_around(children, focus),
    })
}

#[derive(Clone, Copy)]
enum Move {
    /// Tab, forward or not.
    Tab(bool),
    /// Arrow, as a unit step, and the rectangle it left (`None`: nothing had the focus).
    Arrow((i32, i32), Option<Rect>),
}

/// Element Tab (Shift+Tab: `back`) goes to; past the last one it starts again from the other end.
pub(crate) fn tab(nodes: &[Node], focus: Option<Target>, back: bool) -> Option<Target> {
    let step = |focus| tab_among(nodes, focus, !back);
    step(focus).or_else(|| step(None))
}

/// Element an arrow goes to on a screen of size `screen`; `None`: the focus stays where it is.
pub(crate) fn arrow(
    nodes: &[Node],
    focus: Option<Target>,
    screen: (i32, i32),
    direction: (i32, i32),
) -> Option<Target> {
    arrow_among(nodes, focus, (0, 0, screen.0, screen.1), direction, None)
}

fn step_into(node: &Node, focus: Option<Target>, m: Move) -> Option<Target> {
    let inside = focus.filter(|&f| node.holds(f));
    match (&node.kind, m) {
        (NodeKind::One(t), _) => inside.is_none().then_some(*t),
        (NodeKind::Group { chosen: Some(Some(c)), .. }, _) if inside.is_none() => Some(*c),
        (NodeKind::Group { chosen: Some(None), .. }, Move::Tab(_)) => None,
        (NodeKind::Group { tab_inside: false, children, .. }, Move::Tab(_)) => match inside {
            Some(_) => None,
            None => tab_among(children, None, true),
        },
        (NodeKind::Group { children, .. }, Move::Tab(forward)) => tab_among(children, inside, forward),
        (NodeKind::Group { children, entry, .. }, Move::Arrow(d, from)) => arrow_among(children, inside, *entry, d, from),
    }
}

fn tab_among(nodes: &[Node], focus: Option<Target>, forward: bool) -> Option<Target> {
    let mut order: Vec<&Node> = nodes.iter().collect();
    order.sort_by_key(|n| n.tab);
    let at = focus.and_then(|f| order.iter().position(|n| n.holds(f)));
    if let Some(at) = at
        && let Some(next) = step_into(order[at], focus, Move::Tab(forward))
    {
        return Some(next);
    }
    let rest: Vec<&Node> = match (at, forward) {
        (Some(at), true) => order[at + 1..].to_vec(),
        (Some(at), false) => order[..at].iter().rev().copied().collect(),
        (None, true) => order,
        (None, false) => order.into_iter().rev().collect(),
    };
    rest.into_iter().find_map(|n| step_into(n, None, Move::Tab(forward)))
}

/// First and last pixel of a rectangle along an axis.
fn span((x, y, w, h): Rect, horizontal: bool) -> (i32, i32) {
    if horizontal { (x, x + w - 1) } else { (y, y + h - 1) }
}

/// Arrow among `nodes`, whose own rectangle is `area`. The candidates that face the element left on
/// the other axis come first, the nearest then the topmost or leftmost one; then all those further
/// in the direction, by the distance between the facing sides.
fn arrow_among(
    nodes: &[Node],
    focus: Option<Target>,
    area: Rect,
    d: (i32, i32),
    came_from: Option<Rect>,
) -> Option<Target> {
    let (horizontal, positive) = (d.0 != 0, d.0 + d.1 > 0);
    let sign = if positive { 1 } else { -1 };
    let owner = focus.and_then(|f| nodes.iter().position(|n| n.holds(f)));
    if let Some(k) = owner
        && let Some(next) = step_into(&nodes[k], focus, Move::Arrow(d, came_from))
    {
        return Some(next);
    }
    // One-pixel band just past the edge the focus leaves by; without focus, just before the edge
    // of the area the arrow comes in by.
    let band = |r: Rect, leaving: bool| {
        let (lo, hi) = span(r, horizontal);
        let at = if leaving == positive { hi } else { lo };
        let at = if leaving { at + sign } else { at - sign };
        if horizontal { (at, r.1, 1, r.3) } else { (r.0, at, r.2, 1) }
    };
    let (from, passed_on) = match (focus.filter(|_| owner.is_some()), came_from) {
        (Some(f), _) => {
            let from = band(nodes[owner?].find(f)?, true);
            (from, Some(from))
        }
        (None, Some(from)) => (from, came_from),
        (None, None) => (band(area, false), None),
    };
    let start = span(from, horizontal).0;
    let across = span(from, !horizontal);
    // Edges of a candidate met first and last, counted in the direction of the arrow.
    let edges = |r: Rect| {
        let (lo, hi) = span(r, horizontal);
        if positive { (lo - start, hi - start) } else { (start - hi, start - lo) }
    };
    let others = || nodes.iter().enumerate().filter(|(k, _)| Some(*k) != owner).map(|(_, n)| n);
    let mut facing: Vec<(i32, i32, &Node)> = others()
        .filter_map(|n| {
            let (lo, hi) = span(n.rect, !horizontal);
            let (near, far) = edges(n.rect);
            let ahead = near > 0 || near == 0 && far > 0;
            (lo.max(across.0) <= hi.min(across.1) && ahead).then_some((near, lo, n))
        })
        .collect();
    facing.sort_by_key(|c| (c.0, c.1));
    let mut further: Vec<(i64, &Node)> = others()
        .filter_map(|n| {
            let (lo, hi) = span(n.rect, !horizontal);
            let near = edges(n.rect).0;
            let aside = i64::from((lo + hi) / 2 - (across.0 + across.1) / 2);
            (near > 0).then_some((i64::from(near) * i64::from(near) + aside * aside, n))
        })
        .collect();
    further.sort_by_key(|c| c.0);
    let candidates = facing.into_iter().map(|c| c.2).chain(further.into_iter().map(|c| c.1));
    candidates.into_iter().find_map(|n| step_into(n, None, Move::Arrow(d, passed_on)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const RIGHT: (i32, i32) = (1, 0);
    const LEFT: (i32, i32) = (-1, 0);
    const DOWN: (i32, i32) = (0, 1);
    const UP: (i32, i32) = (0, -1);
    const SCREEN: (i32, i32) = (427, 240);

    fn nodes(kind: Kind, n: usize) -> Vec<Node> {
        slot_nodes(kind, n, (100, 40))
    }

    fn walk(nodes: &[Node], from: usize, moves: &[(i32, i32)]) -> Vec<usize> {
        let mut at = Target::Slot(from);
        let step = |&d: &(i32, i32)| {
            at = arrow(nodes, Some(at), SCREEN, d).unwrap_or(at);
            match at {
                Target::Slot(i) => i,
                Target::Button(b) => panic!("button {b}"),
            }
        };
        moves.iter().map(step).collect()
    }

    fn tabs(nodes: &[Node], back: bool, count: usize) -> Vec<Target> {
        let mut at = None;
        (0..count)
            .map(|_| {
                at = tab(nodes, at, back);
                at.expect("target")
            })
            .collect()
    }

    fn slots(v: &[usize]) -> Vec<Target> {
        v.iter().map(|&i| Target::Slot(i)).collect()
    }

    /// Chest of 3 rows: container, inventory, hotbar, each entered by its first slot, both ways.
    #[test]
    fn tab_goes_from_group_to_group_by_the_first_slot() {
        let chest = nodes(Kind::Chest(3), 63);
        assert_eq!(tabs(&chest, false, 4), slots(&[0, 27, 54, 0]));
        assert_eq!(tabs(&chest, true, 4), slots(&[54, 27, 0, 54]));
        // From the middle of a group, Tab leaves it at once.
        assert_eq!(tab(&chest, Some(Target::Slot(40)), false), Some(Target::Slot(54)));
        assert_eq!(tab(&chest, Some(Target::Slot(40)), true), Some(Target::Slot(0)));
    }

    /// Roles of the slots and their order: the armour and the off hand, the grid, the result, the
    /// inventory, the hotbar; ingredient, fuel, result of a furnace; powder first in the brewing
    /// stand; the two inputs of an anvil apart.
    #[test]
    fn groups_follow_the_role_of_the_slots() {
        assert_eq!(tabs(&nodes(Kind::Player, 46), false, 6), slots(&[5, 1, 0, 9, 36, 5]));
        assert_eq!(tabs(&nodes(Kind::Crafting, 46), false, 4), slots(&[1, 0, 10, 37]));
        assert_eq!(tabs(&nodes(Kind::Furnace(0), 39), false, 5), slots(&[0, 1, 2, 3, 30]));
        assert_eq!(tabs(&nodes(Kind::Brewing, 41), false, 5), slots(&[4, 3, 0, 5, 32]));
        assert_eq!(tabs(&nodes(Kind::Special(Sp::Anvil), 39), false, 5), slots(&[0, 1, 2, 3, 30]));
        assert_eq!(tabs(&nodes(Kind::Special(Sp::Smithing), 40), false, 4), slots(&[0, 3, 4, 31]));
        assert_eq!(tabs(&nodes(Kind::Special(Sp::Crafter), 46), false, 4), slots(&[0, 45, 9, 36]));
        assert_eq!(section(Kind::Player, 45, 46), Section::Equipment);
        assert_eq!(section(Kind::Hopper, 4, 41), Section::Container);
    }

    /// Arrows: slot by slot in a group, then to the slot facing in the next one, over the gap
    /// between the inventory and the hotbar; at the edge of the screen the focus stays.
    #[test]
    fn arrows_walk_the_slots_and_cross_the_groups() {
        let chest = nodes(Kind::Chest(3), 63);
        assert_eq!(walk(&chest, 0, &[RIGHT, DOWN, DOWN, DOWN, DOWN]), [1, 10, 19, 28, 37]);
        assert_eq!(walk(&chest, 49, &[DOWN, DOWN, UP, UP]), [58, 58, 49, 40]);
        assert_eq!(walk(&chest, 8, &[RIGHT, UP, LEFT]), [8, 8, 7]);
        // Without focus, an arrow enters by the edge it comes from.
        assert_eq!(arrow(&chest, None, SCREEN, DOWN), Some(Target::Slot(0)));
        assert_eq!(arrow(&chest, None, SCREEN, UP), Some(Target::Slot(54)));
        assert_eq!(arrow(&chest, None, SCREEN, LEFT), Some(Target::Slot(8)));
    }

    /// Tabs are entered by the chosen one from any side; the arrows then go from tab to tab.
    #[test]
    fn a_tab_row_is_entered_by_the_chosen_tab() {
        let row = |x: i32| (Target::Button(x as u32), (100 + 27 * x, 10, 26, 32));
        let mut all = vec![Node::tabs(0, Some(Target::Button(2)), (0..5).map(row).collect())];
        all.extend(nodes(Kind::Chest(3), 63));
        assert_eq!(tab(&all, None, false), Some(Target::Button(2)));
        assert_eq!(arrow(&all, Some(Target::Slot(8)), SCREEN, UP), Some(Target::Button(2)));
        assert_eq!(arrow(&all, Some(Target::Button(2)), SCREEN, RIGHT), Some(Target::Button(3)));
        assert_eq!(tab(&all, Some(Target::Button(2)), false), Some(Target::Slot(0)));
    }

    /// A row of tabs that does not hold the chosen one (the creative screen has two): Tab passes over
    /// it, an arrow enters by the tab it faces.
    #[test]
    fn a_tab_row_without_the_chosen_tab_is_passed_over() {
        let row = |x: i32| (Target::Button(x as u32), (100 + 27 * x, 10, 26, 32));
        let mut all = vec![Node::tabs(0, None, (0..5).map(row).collect())];
        all.extend(nodes(Kind::Chest(3), 63));
        assert_eq!(tab(&all, None, false), Some(Target::Slot(0)));
        assert_eq!(arrow(&all, Some(Target::Slot(8)), SCREEN, UP), Some(Target::Button(4)));
        let row: Vec<Target> = (0..5).map(Target::Button).collect();
        assert_eq!(tabs_around(&all, Target::Button(3)), Some(row));
        assert_eq!(tabs_around(&all, Target::Slot(8)), None);
    }

    /// A slot reacts on its 18 px; a row scrolled out of its area does not.
    #[test]
    fn the_mouse_finds_what_it_is_on() {
        let mut all = nodes(Kind::Chest(3), 63);
        let rows = (0..4).map(|k| (Target::Button(k), (10, 30 + 20 * k as i32, 80, 20))).collect();
        all.push(Node::area(0, (10, 50, 80, 40), 80, rows));
        let (x, y, ..) = rect_of(&all, Target::Slot(1)).expect("slot 1");
        let found = |dx: f32, dy: f32| at(&all, (x as f32 + dx, y as f32 + dy));
        assert_eq!((found(0.0, 0.0), found(17.9, 17.9)), (Some(Target::Slot(1)), Some(Target::Slot(1))));
        assert_eq!((found(18.0, 0.0), found(0.0, -0.1)), (Some(Target::Slot(2)), None));
        let rows = [40.0, 55.0, 89.9, 95.0].map(|y| at(&all, (20.0, y)));
        assert_eq!(rows, [None, Some(Target::Button(1)), Some(Target::Button(2)), None]);
    }

    /// In a panel Tab visits every child, a group of it counting for one.
    #[test]
    fn tab_visits_the_inside_of_a_panel() {
        let grid = Node::group(0, (0..4).map(|k| (Target::Button(10 + k), (k as i32 * 25, 50, 25, 25))).collect());
        let field = Node::button(0, 1, (0, 0, 80, 14));
        let book = Node::panel(0, (0, 0, 147, 166), vec![field, grid, Node::button(0, 2, (0, 100, 12, 17))]);
        let all = [Node::button(4, 9, (200, 0, 10, 10)), book];
        let b = Target::Button;
        assert_eq!(tabs(&all, false, 5), [b(1), b(10), b(2), b(9), b(1)]);
        assert_eq!(tabs(&all, true, 5), [b(9), b(2), b(10), b(1), b(9)]);
    }
}
