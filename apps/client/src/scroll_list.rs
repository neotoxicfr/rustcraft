//! Scrolled lists of buttons of the screens with slots (trades, loom patterns, stonecutter recipes):
//! moved by the pixel, by the wheel, the bar or the keyboard, and cut at the edges of their area.

use crate::gui::Gui;
use crate::slot_focus::{Node, Rect, Target};
use crate::special::inside;

/// Where a list is, and how the bar is held.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Scroll {
    /// Pixels scrolled, fractions included.
    amount: f64,
    /// Height of the mouse at its last move with the bar held.
    held: Option<f32>,
}

impl Scroll {
    pub(crate) fn at(amount: f64) -> Scroll {
        Scroll { amount, held: None }
    }

    /// The bar held, at the top.
    #[cfg(test)]
    pub(crate) fn grabbed() -> Scroll {
        Scroll { amount: 0.0, held: Some(0.0) }
    }

    pub(crate) fn amount(&self) -> f64 {
        self.amount
    }

    pub(crate) fn release(&mut self) {
        self.held = None;
    }

    fn pixels(&self) -> i32 {
        self.amount as i32
    }
}

/// Geometry of a list: buttons in columns, then a gap and the bar on their right.
#[derive(Clone, Copy, Debug)]
pub(crate) struct List {
    /// Area of the buttons.
    pub area: Rect,
    pub gap: i32,
    /// Size of the bar's handle.
    pub handle: (i32, i32),
    pub columns: i32,
    /// Size of a button. A notch of the wheel moves the list by one row.
    pub cell: (i32, i32),
    pub count: usize,
}

impl List {
    /// Height of all the rows.
    fn height(&self) -> i32 {
        self.count.div_ceil(self.columns as usize) as i32 * self.cell.1
    }

    /// Pixels hidden under the area.
    fn max(&self) -> i32 {
        (self.height() - self.area.3).max(0)
    }

    pub(crate) fn scrolls(&self) -> bool {
        self.max() > 0
    }

    fn set(&self, s: &mut Scroll, amount: f64) {
        s.amount = amount.clamp(0.0, f64::from(self.max()));
    }

    /// The list has changed: a position past its end comes back to it.
    pub(crate) fn refresh(&self, s: &mut Scroll) {
        self.set(s, s.amount);
    }

    /// The buttons, the gap and the bar.
    fn whole(&self) -> Rect {
        let (x, y, w, h) = self.area;
        (x, y, w + self.gap + self.handle.0, h)
    }

    fn bar_x(&self) -> i32 {
        self.area.0 + self.area.2 + self.gap
    }

    fn over_bar(&self, m: (f32, f32)) -> bool {
        let (x, y, h) = (self.bar_x() as f32, self.area.1 as f32, self.area.3 as f32);
        m.0 >= x && m.0 <= x + self.handle.0 as f32 && m.1 >= y && m.1 < y + h
    }

    /// Button `i` on the screen, even out of the area.
    pub(crate) fn cell(&self, s: &Scroll, i: usize) -> Rect {
        let (i, (w, h)) = (i as i32, self.cell);
        (self.area.0 + i % self.columns * w, self.area.1 + i / self.columns * h - s.pixels(), w, h)
    }

    /// Button under the mouse.
    pub(crate) fn hit(&self, s: &Scroll, m: Option<(f32, f32)>) -> Option<usize> {
        let (x, y, w, h) = self.area;
        inside(m, x, y, w, h).then_some(())?;
        (0..self.count).find(|&i| {
            let (x, y, w, h) = self.cell(s, i);
            inside(m, x, y, w, h)
        })
    }

    /// Buttons that show in the area.
    pub(crate) fn shown(&self, s: &Scroll) -> std::ops::Range<usize> {
        let (rows, columns) = (|y: i32| (y / self.cell.1).max(0) as usize, self.columns as usize);
        let first = rows(s.pixels()) * columns;
        let end = rows(s.pixels() + self.area.3 + self.cell.1 - 1) * columns;
        first.min(self.count)..end.min(self.count)
    }

    /// Wheel, one notch being 1: true if the list took it.
    pub(crate) fn wheel(&self, s: &mut Scroll, m: (f32, f32), notches: f64) -> bool {
        let (x, y, w, h) = self.whole();
        if !self.scrolls() || !inside(Some(m), x, y, w, h) {
            return false;
        }
        self.set(s, s.amount - notches * f64::from(self.cell.1));
        true
    }

    /// Left press: true if it grabs the bar, which moves only with the mouse afterwards.
    pub(crate) fn grab(&self, s: &mut Scroll, m: (f32, f32)) -> bool {
        s.held = (self.scrolls() && self.over_bar(m)).then_some(m.1);
        s.held.is_some()
    }

    /// Mouse moved: the bar held follows it, and jumps to an end once the mouse is past the area.
    pub(crate) fn drag(&self, s: &mut Scroll, m: (f32, f32)) {
        let Some(from) = s.held.replace(m.1) else { return s.release() };
        let (top, h) = (self.area.1 as f32, self.area.3);
        let max = f64::from(self.max());
        if m.1 < top {
            self.set(s, 0.0);
        } else if m.1 > top + h as f32 {
            self.set(s, max);
        } else {
            let scale = max.max(1.0) / f64::from((h - self.handle.1).max(1));
            self.set(s, s.amount + f64::from(m.1 - from) * scale);
        }
    }

    /// The keyboard gives the focus to button `i`: scrolled until it shows, and one row further.
    pub(crate) fn reveal(&self, s: &mut Scroll, i: usize) {
        let (_, y, _, h) = self.cell(s, i);
        let (above, below) = (y - self.area.1, y + h - self.area.1 - self.area.3);
        let row = self.cell.1;
        if above < 0 {
            self.set(s, s.amount + f64::from(above - row));
        } else if below > 0 {
            self.set(s, s.amount + f64::from(below + row));
        }
    }

    /// The bar, by its sprites when the list scrolls and when it does not, and its mouse cursor.
    pub(crate) fn draw_bar(&self, gui: &mut Gui, sprites: [&str; 2], s: &Scroll, mouse: Option<(f32, f32)>) {
        let (x, (w, h)) = (self.bar_x(), self.handle);
        let y = if self.scrolls() { s.pixels() * (self.area.3 - h) / self.max() } else { 0 };
        let sprite = sprites[usize::from(!self.scrolls())];
        gui.sprite(sprite, x as f32, (self.area.1 + y) as f32, w as f32, h as f32, 0xffff_ffff);
        let over = mouse.is_some_and(|m| self.over_bar(m));
        crate::widgets::bar_cursor(over, self.scrolls(), s.held.is_some());
    }

    /// What the buttons are cut to.
    pub(crate) fn clip(&self) -> [f32; 4] {
        let (x, y, w, h) = self.whole();
        [x, y, x + w, y + h].map(|v| v as f32)
    }

    /// The list among the elements of its screen, crossed by Tab in one step.
    pub(crate) fn node(&self, tab: i32, s: &Scroll) -> Node {
        let cells = (0..self.count).map(|i| (Target::Button(i as u32), self.cell(s, i))).collect();
        Node::area(tab, self.whole(), self.height(), cells)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Trades of a villager: 139 pixels for buttons of 20, bar of 6 × 27 one pixel on their right.
    fn trades(count: usize) -> List {
        List { area: (105, 68, 88, 139), gap: 1, handle: (6, 27), columns: 1, cell: (88, 20), count }
    }

    /// Loom patterns: 4 columns of 14 pixels in an area of 56, bar of 12 × 15.
    fn patterns(count: usize) -> List {
        List { area: (160, 63, 56, 56), gap: 3, handle: (12, 15), columns: 4, cell: (14, 14), count }
    }

    /// Six trades fit; from seven on (140 pixels) the list scrolls, by one pixel for the seventh.
    #[test]
    fn the_wheel_moves_by_a_row_within_the_list() {
        let mut s = Scroll::default();
        let over = (110.0, 100.0);
        assert!(!trades(6).wheel(&mut s, over, -1.0));
        assert!(trades(7).wheel(&mut s, over, -1.0));
        assert_eq!(s.amount(), 1.0);
        let ten = trades(10);
        for (notches, amount) in [(-1.0, 21.0), (-0.5, 31.0), (-9.0, 61.0), (2.0, 21.0), (5.0, 0.0)] {
            assert!(ten.wheel(&mut s, over, notches));
            assert_eq!(s.amount(), amount);
        }
        assert!(!ten.wheel(&mut s, (104.0, 100.0), -1.0), "the mouse is beside the list");
        assert!(ten.wheel(&mut s, (199.0, 100.0), -1.0), "over the bar");
    }

    /// The buttons follow the scroll by the pixel, and answer only where they show.
    #[test]
    fn buttons_answer_where_they_show() {
        let list = trades(10);
        let s = Scroll::at(25.0);
        assert_eq!(list.cell(&s, 2), (105, 83, 88, 20));
        assert_eq!(list.hit(&s, Some((110.0, 68.0))), Some(1));
        assert_eq!(list.hit(&s, Some((110.0, 82.9))), Some(1));
        assert_eq!(list.hit(&s, Some((110.0, 83.0))), Some(2));
        assert_eq!(list.hit(&s, Some((110.0, 67.9))), None);
        assert_eq!(list.shown(&s), 1..9);
        assert_eq!(list.shown(&Scroll::default()), 0..7);
        assert_eq!(patterns(43).shown(&Scroll::at(14.0)), 4..20);
        assert_eq!(patterns(43).hit(&Scroll::at(14.0), Some((175.0, 63.0))), Some(5));
    }

    /// The bar does not jump at the press; held, the list moves in proportion, and goes to its ends
    /// once the mouse is out of the area.
    #[test]
    fn the_bar_follows_the_mouse_that_holds_it() {
        let (list, mut s) = (trades(10), Scroll::default());
        assert!(!list.grab(&mut s, (110.0, 100.0)));
        assert!(list.grab(&mut s, (200.0, 100.0)), "right edge included");
        assert_eq!(s.amount(), 0.0);
        list.drag(&mut s, (200.0, 156.0));
        assert_eq!(s.amount(), 56.0 * (61.0 / 112.0));
        list.drag(&mut s, (0.0, 208.0));
        assert_eq!(s.amount(), 61.0);
        list.drag(&mut s, (0.0, 67.0));
        assert_eq!(s.amount(), 0.0);
        s.release();
        list.drag(&mut s, (200.0, 150.0));
        assert_eq!(s, Scroll::default(), "let go");
        assert!(!trades(6).grab(&mut s, (200.0, 100.0)), "nothing to scroll");
    }

    /// The focus brings its button into the area with one more row, on both sides.
    #[test]
    fn the_focused_button_is_scrolled_into_view() {
        let (list, mut s) = (patterns(43), Scroll::default());
        list.reveal(&mut s, 12);
        assert_eq!(s.amount(), 0.0, "already whole");
        list.reveal(&mut s, 16);
        assert_eq!(s.amount(), 28.0);
        list.reveal(&mut s, 4);
        assert_eq!(s.amount(), 0.0, "14 above, 14 more");
        list.reveal(&mut s, 42);
        assert_eq!(s.amount(), 98.0, "stops at the end");
        patterns(8).refresh(&mut s);
        assert_eq!(s.amount(), 0.0, "shorter list");
    }
}
