//! Groups of the F3 screen (`debug-f3.md` § 2): what the entries write in them, the column each one
//! goes to, their drawing.

use std::borrow::Cow;
use std::sync::Arc;

use rc_sim::debug_chunks::ChunkView;
use rc_text::StyledChar;

use crate::gui::Gui;

const LEFT: usize = 0;
const RIGHT: usize = 1;

/// Place of the first group, and empty space under each one.
const TOP: i32 = 2;
const GAP: i32 = 9;
/// Between the edge of the screen and a group.
const MARGIN: i32 = 3;

const TITLE_BACK: u32 = 0x9030_3030;
const BACK: u32 = 0x9050_5050;
const TEXT: u32 = 0xFFE0_E0E0;
const VALUE: u32 = 0xFFD0_D0D0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Group {
    /// Version and frames: at the top of the columns.
    Priority,
    Help,
    Misc,
    Light,
    TargetedBlock,
    TargetedFluid,
    TargetedEntity,
    Memory,
    Position,
    ChunkRendering,
    Impactors,
    System,
    Heightmap,
    ChunkGeneration,
    SpawnCounts,
}

impl Group {
    /// Title, colour of its stroke at the edge of the screen, column it prefers.
    fn look(self) -> (&'static str, Option<u32>, Option<usize>) {
        match self {
            Group::Priority | Group::Misc => ("", None, None),
            Group::Help => ("Help", None, None),
            Group::Light => ("Light", Some(0xFF_FF00), None),
            Group::TargetedBlock => ("Looking At Block", Some(0xCC_00FF), None),
            Group::TargetedFluid => ("Looking At Fluid", Some(0xFF_CC00), None),
            Group::TargetedEntity => ("Looking At Entity", Some(0x00_FFCC), None),
            Group::Memory => ("Memory", Some(0xFF_9B00), Some(RIGHT)),
            Group::Position => ("Position", Some(0xFF_FFFF), Some(LEFT)),
            Group::ChunkRendering => ("Chunk Rendering", Some(0xF0_B0A0), None),
            Group::Impactors => ("Performance Impactors", Some(0x00_FF00), Some(RIGHT)),
            Group::System => ("System Specs", Some(0xFF_0000), Some(RIGHT)),
            Group::Heightmap => ("Heightmap", Some(0x00_AAFF), None),
            Group::ChunkGeneration => ("Chunk Generation", Some(0x99_FFAA), None),
            Group::SpawnCounts => ("Entity Spawn Counts", Some(0xFF_4444), None),
        }
    }
}

const WHITE_MARK: char = '\x01';
const RED_MARK: char = '\x02';
const GREEN_MARK: char = '\x03';

/// The part of a fact that stands out from its light grey text.
pub(crate) fn white(value: impl std::fmt::Display) -> String {
    format!("{WHITE_MARK}{value}{WHITE_MARK}")
}

pub(crate) fn red(value: &str) -> String {
    format!("{RED_MARK}{value}{RED_MARK}")
}

pub(crate) fn green(value: &str) -> String {
    format!("{GREEN_MARK}{value}{GREEN_MARK}")
}

/// `text` without its marks.
#[cfg(test)]
pub(crate) fn unmarked(text: &str) -> String {
    text.chars().filter(|c| ![WHITE_MARK, RED_MARK, GREEN_MARK].contains(c)).collect()
}

/// Characters of a text holding parts made by [`white`], [`red`] and [`green`].
fn styled(text: &str) -> Vec<StyledChar> {
    let color_of = |mark| match mark {
        WHITE_MARK => Some(0xFF_FFFF),
        RED_MARK => Some(0xFF_0000),
        GREEN_MARK => Some(0x00_FF00),
        _ => None,
    };
    let mut chars = Vec::new();
    let mut color = None;
    for part in text.split_inclusive(|c| color_of(c).is_some()) {
        let mark = part.chars().next_back().and_then(color_of);
        // A mark is one byte long.
        let body = &part[..part.len() - usize::from(mark.is_some())];
        chars.extend(crate::gui::plain(body).into_iter().map(|mut c| {
            c.style.color = c.style.color.or(color);
            c
        }));
        if mark.is_some() {
            color = if color.is_some() { None } else { mark };
        }
    }
    chars
}

/// Square of columns around the camera, for the `chunk_section_status` entry: colour of each one, and
/// whether it is in view. By x, then by z.
#[derive(Debug, PartialEq)]
pub struct SectionMap {
    pub radius: i32,
    pub cells: Vec<(u32, bool)>,
}

/// What an entry draws under the texts of its group.
pub enum Drawing {
    Lightmap,
    LoadedChunks(Arc<ChunkView>),
    Sections(SectionMap),
}

impl Drawing {
    /// Side of the square it takes.
    fn side(&self) -> i32 {
        match self {
            Drawing::Lightmap => 64,
            Drawing::LoadedChunks(map) => crate::debug_render::server_chunks::map_side(map.radius),
            Drawing::Sections(map) => (2 * map.radius + 1) * 5 - 2,
        }
    }

    fn draw(&self, gui: &mut Gui, x: i32, y: i32, lightmap: Option<&[u8]>) {
        match self {
            Drawing::Lightmap => crate::debug_charts::draw_lightmap(gui, x, y, lightmap),
            Drawing::LoadedChunks(map) => crate::debug_render::server_chunks::draw_map(gui, x, y, map),
            Drawing::Sections(map) => {
                let mut square = |x: i32, y: i32, side: i32, color: u32| {
                    gui.fill(x as f32, y as f32, (x + side) as f32, (y + side) as f32, color);
                };
                let across = 2 * map.radius + 1;
                for (i, &(color, in_view)) in (0..).zip(&map.cells) {
                    let (cx, cy) = (x + i / across * 5, y + i % across * 5);
                    if in_view {
                        square(cx - 1, cy - 1, 5, 0xFFFF_FFFF);
                    }
                    square(cx, cy, 3, color);
                }
            }
        }
    }
}

/// What the entries wrote in a group.
#[derive(Default)]
pub struct Contents {
    pub facts: Vec<(Cow<'static, str>, String)>,
    pub lines: Vec<String>,
    pub drawings: Vec<Drawing>,
}

impl Contents {
    fn is_empty(&self) -> bool {
        self.facts.is_empty() && self.lines.is_empty() && self.drawings.is_empty()
    }

    fn height(&self, group: Group) -> i32 {
        let rows = self.facts.len() + self.lines.len() + usize::from(!group.look().0.is_empty());
        9 * rows as i32 + self.drawings.iter().map(Drawing::side).sum::<i32>()
    }
}

/// Groups collected for a frame, in the order of their first appearance.
#[derive(Default)]
pub struct Collector {
    /// Version and frames, left then right.
    pub priority: [Contents; 2],
    pub groups: Vec<(Group, Contents)>,
}

impl Collector {
    pub fn clear(&mut self) {
        *self = Collector::default();
    }

    /// Priority line: on the left as long as the left is not longer.
    pub fn priority(&mut self, line: String) {
        let [left, right] = &mut self.priority;
        let side = if left.lines.len() > right.lines.len() { right } else { left };
        side.lines.push(line);
    }

    pub fn group(&mut self, group: Group) -> &mut Contents {
        let i = self.groups.iter().position(|g| g.0 == group).unwrap_or_else(|| {
            self.groups.push((group, Contents::default()));
            self.groups.len() - 1
        });
        &mut self.groups[i].1
    }

    pub fn fact(&mut self, group: Group, name: impl Into<Cow<'static, str>>, value: String) {
        self.group(group).facts.push((name.into(), value));
    }

    /// All the entries have written: the untitled group goes last (only the help comes after).
    pub fn misc_last(&mut self) {
        if let Some(i) = self.groups.iter().position(|g| g.0 == Group::Misc) {
            let misc = self.groups.remove(i);
            self.groups.push(misc);
        }
    }
}

/// Place of a group: its rank in the list given, its column, its top.
type Placed = (usize, usize, i32);

/// Groups each column showed on the last frame: they stay there, so that a group that grows does not
/// make the others jump from one side to the other.
#[derive(Default)]
pub struct Columns {
    shown: [Vec<Group>; 2],
}

impl Columns {
    /// Nothing shown any more, or other entries: the next groups are placed anew.
    pub fn clear(&mut self) {
        self.shown = Default::default();
    }

    /// Places the `groups` (with their heights) under the priority lines, `priority` high (0: none),
    /// on a screen `height` high. First those of the last frame, where they were; then those that
    /// prefer a side; then the others, on the shorter column. A column past the bottom of the screen
    /// takes nothing more: what finds no place is not shown.
    pub fn place(&mut self, priority: [i32; 2], groups: &[(Group, i32)], height: i32) -> Vec<Placed> {
        let before = std::mem::take(&mut self.shown);
        let mut ends = priority.map(|h| if h > 0 { TOP + h + GAP } else { TOP });
        let mut waiting: Vec<usize> = (0..groups.len()).collect();
        let mut placed = Vec::with_capacity(groups.len());
        let mut add = |ends: &mut [i32; 2], side: usize, i: usize| {
            placed.push((i, side, ends[side]));
            ends[side] += groups[i].1 + GAP;
            self.shown[side].push(groups[i].0);
        };
        for side in [LEFT, RIGHT] {
            for group in &before[side] {
                if ends[side] < height
                    && let Some(k) = waiting.iter().position(|&i| groups[i].0 == *group)
                {
                    add(&mut ends, side, waiting.remove(k));
                }
            }
        }
        waiting.retain(|&i| {
            let side = groups[i].0.look().2.filter(|&side| ends[side] < height);
            if let Some(side) = side {
                add(&mut ends, side, i);
            }
            side.is_none()
        });
        for i in waiting {
            if ends[LEFT] < ends[RIGHT] && ends[LEFT] < height {
                add(&mut ends, LEFT, i);
            } else if ends[RIGHT] < height {
                add(&mut ends, RIGHT, i);
            }
        }
        placed
    }
}

/// Formatted text kept from one frame to the next.
#[derive(Default)]
struct Kept {
    text: String,
    chars: Vec<StyledChar>,
    width: i32,
}

/// Texts of the last frame, in the order they were drawn: only those that changed are formatted.
#[derive(Default)]
pub struct Texts {
    kept: Vec<Kept>,
    next: usize,
}

impl Texts {
    /// Rank of the characters of `text`, for this frame.
    fn keep(&mut self, text: &str, gui: &Gui) -> usize {
        if self.next == self.kept.len() {
            self.kept.push(Kept::default());
        }
        let kept = &mut self.kept[self.next];
        if kept.text != text || (kept.chars.is_empty() && !text.is_empty()) {
            text.clone_into(&mut kept.text);
            kept.chars = styled(text);
            kept.width = rc_text::width(gui, &kept.chars);
        }
        self.next += 1;
        self.next - 1
    }
}

/// Draws the groups collected; `lightmap`: 16 × 16 texels, for its drawing.
pub fn draw(
    (c, columns, texts): (&Collector, &mut Columns, &mut Texts),
    gui: &mut Gui,
    q: &wgpu::Queue,
    (width, height): (f32, f32),
    lightmap: Option<&[u8]>,
) {
    texts.next = 0;
    let tops = [&c.priority[0], &c.priority[1]].map(|p| p.height(Group::Priority));
    let filled: Vec<&(Group, Contents)> = c.groups.iter().filter(|g| !g.1.is_empty()).collect();
    let heights: Vec<(Group, i32)> = filled.iter().map(|(g, c)| (*g, c.height(*g))).collect();
    let placed = columns.place(tops, &heights, height as i32);
    let mut one = |group, contents, side, top| {
        draw_group(gui, q, texts, (group, contents), (side, top, width as i32), lightmap);
    };
    for (side, contents) in c.priority.iter().enumerate().filter(|p| !p.1.is_empty()) {
        one(Group::Priority, contents, side, TOP);
    }
    for (i, side, top) in placed {
        one(filled[i].0, &filled[i].1, side, top);
    }
    texts.kept.truncate(texts.next);
}

fn draw_group(
    gui: &mut Gui,
    q: &wgpu::Queue,
    texts: &mut Texts,
    (group, c): (Group, &Contents),
    (side, top, screen): (usize, i32, i32),
    lightmap: Option<&[u8]>,
) {
    let (title, accent, _) = group.look();
    let title = texts.keep(title, gui);
    let facts: Vec<(usize, usize)> =
        c.facts.iter().map(|(name, value)| (texts.keep(name, gui), texts.keep(value, gui))).collect();
    let lines: Vec<usize> = c.lines.iter().map(|line| texts.keep(line, gui)).collect();
    let wide = |i: usize| texts.kept[i].width;
    // The names end on the same column, their values start 5 px further.
    let names = facts.iter().map(|&(name, _)| wide(name)).max().unwrap_or(0);
    let width = facts.iter().map(|&(_, value)| names + 5 + wide(value));
    let width = width.chain(lines.iter().map(|&line| wide(line))).chain(c.drawings.iter().map(Drawing::side));
    let width = width.fold(wide(title) + 3, i32::max);
    let height = c.height(group);
    let x = if side == LEFT { MARGIN } else { screen - MARGIN - width };
    let mut fill = |x0: i32, y0: i32, x1: i32, y1: i32, color: u32| {
        gui.fill(x0 as f32, y0 as f32, x1 as f32, y1 as f32, color);
    };
    let mut y = top;
    if wide(title) > 0 {
        fill(x - 1, y - 1, x + width + 1, y + 8, TITLE_BACK);
        y += 9;
    }
    fill(x - 1, y - 1, x + width + 1, top + height + 1, BACK);
    if let Some(rgb) = accent {
        let edge = if side == LEFT { 0 } else { screen - 1 };
        fill(edge, top - 1, edge + 1, top + height + 1, 0xFF00_0000 | rgb);
    }
    let mut text = |i: usize, x: i32, y: i32, color: u32| {
        gui.text(q, &texts.kept[i].chars, x as f32, y as f32, color, false, 0);
    };
    text(title, x + 3, top, 0xFFFF_FFFF);
    let colon = crate::gui::plain(":");
    for &(name, value) in &facts {
        text(name, x + names - wide(name), y, TEXT);
        text(value, x + names + 5, y, VALUE);
        y += 9;
    }
    for k in 0..facts.len() as i32 {
        gui.text(q, &colon, (x + names) as f32, (y - 9 * (k + 1)) as f32, TEXT, false, 0);
    }
    if !facts.is_empty() && !lines.is_empty() {
        y += 2;
    }
    for &line in &lines {
        gui.text(q, &texts.kept[line].chars, x as f32, y as f32, TEXT, false, 0);
        y += 9;
    }
    for drawing in &c.drawings {
        drawing.draw(gui, x, y, lightmap);
        y += drawing.side();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Version and frames alternate, starting on the left; the untitled group is read last.
    #[test]
    fn priority_lines_alternate_and_the_untitled_group_is_last() {
        let mut c = Collector::default();
        for line in ["fps", "version", "third"] {
            c.priority(line.into());
        }
        assert_eq!((&c.priority[0].lines[..], &c.priority[1].lines[..]), (&["fps".into(), "third".into()][..], &["version".into()][..]));
        c.fact(Group::Misc, "Day", white(3));
        c.fact(Group::Memory, "Used", String::new());
        c.fact(Group::Misc, "Light", String::new());
        c.misc_last();
        assert_eq!(c.groups.iter().map(|g| (g.0, g.1.facts.len())).collect::<Vec<_>>(), [(Group::Memory, 1), (Group::Misc, 2)]);
    }

    /// Height of a group: 9 px per fact and per line, one more row for a title, then its drawings.
    #[test]
    fn group_heights() {
        let mut c = Contents { lines: vec!["a".into(), "b".into()], ..Contents::default() };
        c.facts.push(("n".into(), "v".into()));
        assert_eq!((c.height(Group::Misc), c.height(Group::Light)), (27, 36));
        c.drawings.push(Drawing::Lightmap);
        assert_eq!(c.height(Group::Light), 100);
        c.drawings = vec![Drawing::Sections(SectionMap { radius: 2, cells: Vec::new() })];
        assert_eq!(c.height(Group::Light), 36 + 23);
        c.drawings = vec![Drawing::LoadedChunks(Arc::new(ChunkView::new((0, 0), 27, |_| None)))];
        assert_eq!(c.height(Group::Light), 36 + 274);
    }

    /// First frame: the groups that prefer a side, then the others on the shorter column, the right
    /// one on a tie.
    #[test]
    fn groups_go_to_their_side_then_to_the_shorter_column() {
        let groups =
            [(Group::Light, 18), (Group::Memory, 36), (Group::Position, 63), (Group::Heightmap, 63), (Group::Misc, 27), (Group::Help, 36)];
        let mut columns = Columns::default();
        let placed = columns.place([9, 9], &groups, 400);
        let expected = [(1, RIGHT, 20), (2, LEFT, 20), (0, RIGHT, 65), (3, RIGHT, 92), (4, LEFT, 92), (5, LEFT, 128)];
        assert_eq!(placed, expected);
        let mut tie = Columns::default();
        assert_eq!(tie.place([0, 0], &[(Group::Misc, 9)], 400), [(0, RIGHT, 2)]);
    }

    /// Next frames: every group stays in its column, whatever the heights became, until the entries
    /// change; one that disappears loses its place.
    #[test]
    fn groups_stay_in_their_column() {
        let mut columns = Columns::default();
        let side = |columns: &mut Columns, groups: &[(Group, i32)]| {
            columns.place([0, 0], groups, 400).iter().map(|&(i, side, _)| (groups[i].0, side)).collect::<Vec<_>>()
        };
        let (light, misc) = (Group::Light, Group::Misc);
        assert_eq!(side(&mut columns, &[(light, 90), (misc, 9)]), [(light, RIGHT), (misc, LEFT)]);
        assert_eq!(side(&mut columns, &[(light, 9), (misc, 200)]), [(misc, LEFT), (light, RIGHT)]);
        assert_eq!(side(&mut columns, &[(misc, 200)]), [(misc, LEFT)]);
        assert_eq!(side(&mut columns, &[(light, 9), (misc, 200)]), [(misc, LEFT), (light, RIGHT)]);
        columns.clear();
        assert_eq!(side(&mut columns, &[(misc, 9)]), [(misc, RIGHT)]);
    }

    /// Low screen: a column that starts past the bottom takes nothing, a group with no place left is
    /// not shown, even on the side it prefers.
    #[test]
    fn a_full_column_takes_no_group() {
        let groups = [(Group::Position, 90), (Group::Memory, 90), (Group::System, 90), (Group::Light, 9)];
        let mut columns = Columns::default();
        assert_eq!(columns.place([0, 0], &groups, 100), [(0, LEFT, 2), (1, RIGHT, 2)]);
        // The side preferred is full, the other one is not.
        let mut columns = Columns::default();
        let groups = [(Group::Memory, 90), (Group::System, 9)];
        assert_eq!(columns.place([0, 0], &groups, 100), [(0, RIGHT, 2), (1, LEFT, 2)]);
    }

    /// Parts that stand out: their own colour, the rest takes that of the value.
    #[test]
    fn marked_parts_have_their_colour() {
        let text = format!("{} of {}, {}{}", white(12), red("b"), green("c"), "d");
        let chars = styled(&text);
        assert_eq!(chars.iter().map(|c| c.c).collect::<String>(), "12 of b, cd");
        let colors: Vec<Option<u32>> = [0, 1, 2, 6, 7, 9, 10].iter().map(|&i| chars[i].style.color).collect();
        let (white, red, green) = (Some(0xFF_FFFF), Some(0xFF_0000), Some(0x00_FF00));
        assert_eq!(colors, [white, white, None, red, None, green, None]);
    }

    /// Group drawn on each side: title bar, background, stroke at the edge of the screen, the colons
    /// of the names on one column. Without a GPU or the game: skipped.
    #[test]
    fn a_group_is_drawn_against_its_edge() {
        use crate::gui::tests_opt;
        let Some(env) = tests_opt::env() else { return };
        let mut gui = tests_opt::gui(&env, tests_opt::ALL);
        for (side, group, rgb) in [(LEFT, Group::Position, 0xFFFF_FFFF), (RIGHT, Group::System, 0xFFFF_0000)] {
            gui.begin(tests_opt::W, tests_opt::H);
            let mut c = Collector::default();
            c.fact(group, "l", String::new());
            c.group(group).drawings.push(Drawing::Lightmap);
            let (mut columns, mut texts) = (Columns::default(), Texts::default());
            draw((&c, &mut columns, &mut texts), &mut gui, &env.queue, (300.0, 200.0), None);
            let bounds = |argb: u32| {
                let [shapes, _] = tests_opt::corners_of_colour(&gui, argb);
                let bound = |axis: usize, pick: fn(f32, f32) -> f32| shapes.iter().map(|p| p[axis]).reduce(pick);
                [bound(0, f32::min), bound(1, f32::min), bound(0, f32::max), bound(1, f32::max)]
                    .map(Option::unwrap_or_default)
            };
            let title = texts.kept[0].width + 3;
            let width = title.max(64);
            let x = if side == LEFT { 3 } else { 297 - width } as f32;
            let right = x + width as f32;
            assert_eq!(bounds(TITLE_BACK), [x - 1.0, 1.0, right + 1.0, 10.0], "title of {group:?}");
            // 9 for the title, 9 for the fact, 64 for the drawing.
            assert_eq!(bounds(BACK), [x - 1.0, 10.0, right + 1.0, 85.0], "background of {group:?}");
            let edge = if side == LEFT { 0.0 } else { 299.0 };
            assert_eq!(bounds(rgb), [edge, 1.0, edge + 1.0, 85.0], "stroke of {group:?}");
        }
    }
}
