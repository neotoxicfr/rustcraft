//! What the narrator reads of a [`Panel`] (`docs/specs/narrator.md` § 6): which component, and the
//! rule of each kind. A screen completes a component with a [`Say`] when its label is not enough.

use rc_text::StyledChar;

use super::{Kind, List, Panel, Widget, tr};
use crate::narrator::{Part, Priority, Reader, Trigger};

/// Characters of a styled text, its styles left out.
pub(crate) fn text_of(text: &[StyledChar]) -> String {
    text.iter().map(|c| c.c).collect()
}

/// Elements that a screen draws besides its panel.
pub(crate) enum Extra {
    /// Tab bar, before the other elements of the screen.
    Tabs {
        /// Name of the bar, when the screen has several.
        bar: Option<String>,
        names: Vec<String>,
        shown: usize,
        hovered: Option<usize>,
        /// A tab has the focus, the bar alone is not enough.
        focused: bool,
        /// Text read with the tab (often empty, but still there).
        hint: String,
    },
    /// Text area placed before the component `before`.
    Text { before: u32, text: String, hovered: bool, focused: bool },
    /// Selection list placed before the component `before`.
    Rows { before: u32, rows: Vec<String>, hovered: Option<usize>, selected: Option<usize>, focused: bool },
    /// Group of slots placed before the component `before`, or after all of them.
    Slots { before: Option<u32>, group: crate::slot_narration::Group },
}

impl Extra {
    fn priority(&self) -> Priority {
        match self {
            Extra::Tabs { focused: true, .. }
            | Extra::Rows { focused: true, .. }
            | Extra::Text { focused: true, .. } => Priority::Focused,
            Extra::Tabs { hovered: Some(_), .. }
            | Extra::Rows { hovered: Some(_), .. }
            | Extra::Text { hovered: true, .. } => Priority::Hovered,
            Extra::Slots { group, .. } => group.priority,
            _ => Priority::None,
        }
    }

    pub(crate) fn narrate(&self, out: &mut Reader<'_>) {
        match self {
            Extra::Slots { group, .. } => group.narrate(out),
            // The tab under the mouse, otherwise the one shown.
            Extra::Tabs { bar, names, shown, hovered, focused, hint } => {
                let k = hovered.unwrap_or(*shown);
                let Some(name) = names.get(k) else { return };
                match bar {
                    None => position(&mut out.nest(), "narrator.position.tab", k, names.len()),
                    Some(bar) if names.len() > 1 => {
                        let index = [k + 1, names.len()].map(|n| n.to_string());
                        let index = tr(out.lang, "narrator.position.tab.index", &index);
                        out.nest().tr(Part::Position, "narrator.position.tab.named", &[bar.clone(), index]);
                    }
                    Some(_) => {}
                }
                out.tr(Part::Title, "gui.narrate.tab", std::slice::from_ref(name));
                out.add(Part::Hint, hint.clone());
                if *focused {
                    out.tr(Part::Usage, "narration.tab_navigation.usage", &[]);
                }
            }
            Extra::Text { text, .. } => out.add(Part::Title, text.clone()),
            Extra::Rows { rows, hovered, selected, focused, .. } => {
                if let Some((k, text)) = hovered.or(*selected).and_then(|k| Some((k, rows.get(k)?))) {
                    position(&mut out.nest(), "narrator.position.list", k, rows.len());
                    out.add(Part::Title, text.clone());
                }
                if *focused {
                    out.tr(Part::Usage, "narration.selection.usage", &[]);
                }
            }
        }
    }
}

/// Rank in a list, unless it is alone.
fn position(out: &mut Reader<'_>, key: &str, k: usize, n: usize) {
    if n > 1 {
        out.tr(Part::Position, key, &[(k + 1).to_string(), n.to_string()]);
    }
}

/// What a component gives to read besides the rule of its kind.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Say {
    /// Label, when it is not the message drawn (name of a text field).
    pub label: Option<String>,
    /// Whole title, instead of the one made from the label (a plain text with one is not a button).
    pub title: Option<String>,
    /// Text before and after the title.
    pub before: String,
    pub after: String,
    /// Hint instead of the tooltip.
    pub hint: Option<String>,
    /// Cycle button: its label on the next value.
    pub next: Option<String>,
    /// How to use it, with the focus and under the mouse, instead of the usage of the kind.
    pub usage: Option<[String; 2]>,
}

impl Widget {
    /// Completes what the narrator reads.
    pub(crate) fn say(&mut self, set: impl FnOnce(&mut Say)) {
        set(self.say.get_or_insert_default());
    }

    pub(crate) fn saying(mut self, set: impl FnOnce(&mut Say)) -> Widget {
        self.say(set);
        self
    }

    /// The narrator reads this name (text fields, whose message is not drawn).
    pub(crate) fn named(self, name: impl Into<String>) -> Widget {
        let name = name.into();
        self.saying(|s| s.label = Some(name))
    }

    fn label(&self) -> String {
        let named = self.say.as_ref().and_then(|s| s.label.clone());
        named.unwrap_or_else(|| text_of(&self.msg))
    }

    /// Something to read: neither a plain text nor a component of the panel that is not one for the
    /// game.
    fn told(&self) -> bool {
        // A list drawn by its screen only holds the focus here.
        if !self.drawn {
            return false;
        }
        match self.kind {
            Kind::Label { .. } | Kind::Area { .. } => self.say.is_some(),
            _ => true,
        }
    }

    /// Title and usage by the rule of its kind, then its tooltip.
    pub(crate) fn narrate(&self, focused: bool, out: &mut Reader<'_>) {
        let say = self.say.as_deref();
        let lang = out.lang;
        let t = |key: &str, args: &[String]| tr(lang, key, args);
        let label = || self.label();
        let title = say.and_then(|s| s.title.clone()).unwrap_or_else(|| match &self.kind {
            Kind::Slider { .. } => t("gui.narrate.slider", &[label()]),
            Kind::Field(f) => t("gui.narrate.editBox", &[label(), f.value()]),
            Kind::Title | Kind::Area { .. } => label(),
            Kind::TextArea(a) => match say.and_then(|s| s.label.clone()) {
                Some(l) => l,
                None => a.lines.iter().map(|l| text_of(l)).collect::<Vec<_>>().join(" "),
            },
            _ => t("gui.narrate.button", &[label()]),
        });
        match say {
            Some(s) => out.add(Part::Title, format!("{}{title}{}", s.before, s.after)),
            None => out.add(Part::Title, title),
        }
        let by = |focus: &str, hover: &str| if focused { focus.to_owned() } else { hover.to_owned() };
        if !self.active {
        } else if let Some(usage) = say.and_then(|s| s.usage.as_ref()) {
            out.add(Part::Usage, usage[usize::from(!focused)].clone());
        } else {
            match &self.kind {
                Kind::Slider { adjusting: false, .. } if focused => {
                    out.tr(Part::Usage, "narration.slider.usage.focused.keyboard_cannot_change_value", &[]);
                }
                Kind::Slider { .. } => {
                    out.tr(Part::Usage, &by("narration.slider.usage.focused", "narration.slider.usage.hovered"), &[]);
                }
                Kind::Cycle => {
                    let next = say.and_then(|s| s.next.clone()).unwrap_or_else(label);
                    let key = by("narration.cycle_button.usage.focused", "narration.cycle_button.usage.hovered");
                    out.tr(Part::Usage, &key, &[next]);
                }
                Kind::Checkbox { checked, .. } => {
                    let (at, to) = (by("focused", "hovered"), if *checked { "uncheck" } else { "check" });
                    out.tr(Part::Usage, &format!("narration.checkbox.usage.{at}.{to}"), &[]);
                }
                Kind::Label { .. } if say.is_some_and(|s| s.title.is_some()) => {}
                Kind::Button | Kind::Icon(..) | Kind::IconText(..) | Kind::Sprite(_) | Kind::Label { .. } => {
                    out.tr(Part::Usage, &by("narration.button.usage.focused", "narration.button.usage.hovered"), &[]);
                }
                Kind::Field(_) | Kind::Title | Kind::TextArea(_) | Kind::Area { .. } => {}
            }
        }
        match say.and_then(|s| s.hint.as_ref()) {
            Some(hint) => out.add(Part::Hint, hint.clone()),
            None if !self.tip.is_empty() => out.add(Part::Hint, self.tip.clone()),
            None => {}
        }
    }
}

impl List {
    /// A list of rows with components in them, not of entries to choose from.
    fn of_components(&self) -> bool {
        self.entries.is_empty() || !self.rows.is_empty()
    }

    /// Rows holding components, from the first to the last: those given by the screen, otherwise the
    /// components that overlap in height are on one row.
    fn component_rows(&self, widgets: &[Widget]) -> Vec<(i32, i32)> {
        if !self.rows.is_empty() {
            return self.rows.clone();
        }
        let mut rows: Vec<(i32, i32)> = Vec::new();
        for w in widgets.iter().filter(|w| w.in_list) {
            match rows.last_mut() {
                Some((top, h)) if w.y < *top + *h => {
                    let end = (*top + *h).max(w.y + w.h);
                    *top = (*top).min(w.y);
                    *h = end - *top;
                }
                _ => rows.push((w.y, w.h)),
            }
        }
        rows
    }

    /// Row of components under the mouse, over its whole width.
    pub(super) fn component_row_at(&self, widgets: &[Widget], m: (f32, f32)) -> Option<usize> {
        let left = self.row_left() as f32;
        if !self.of_components() || !self.contains(m) || m.0 < left || m.0 >= left + self.row_width as f32 {
            return None;
        }
        let y = m.1 - self.y as f32 + self.scroll.floor() as f32;
        self.component_rows(widgets).iter().position(|&(top, h)| y >= top as f32 && y < (top + h) as f32)
    }
}

/// Element of the screen as the narrator counts them.
#[derive(Clone, Copy, PartialEq)]
enum Element {
    Widget(usize),
    List,
    Extra(usize),
}

/// What an entry of a selection list gives to read, by rank.
pub(crate) type EntryText<'a> = &'a dyn Fn(usize, &mut Reader<'_>);

impl Panel {
    /// Identity of a component, kept when the panel is built again.
    fn told_id(&self, i: usize) -> u64 {
        match self.widgets[i].id {
            0 => 1 << 40 | i as u64,
            id => u64::from(id),
        }
    }

    /// The component has the focus or is under the mouse: it may be the one read.
    pub(crate) fn may_be_read(&self, i: usize) -> bool {
        self.priority(i) != Priority::None
    }

    fn priority(&self, i: usize) -> Priority {
        if self.focus == Some(i) {
            Priority::Focused
        } else if self.hover == Some(i) {
            Priority::Hovered
        } else {
            Priority::None
        }
    }

    /// The components were made again: none of them is under the mouse before the next draw.
    pub(crate) fn forget_hover(&mut self) {
        (self.hover, self.hover_row) = (None, None);
    }

    /// A one-line field placed on the screen itself (not in a list) takes what is typed.
    pub(crate) fn edits_directly(&self) -> bool {
        let editable = |k: &Kind| matches!(k, Kind::Field(f) if f.editable);
        let field = |w: &Widget| w.visible && w.active && !w.in_list && editable(&w.kind);
        self.focus.and_then(|i| self.widgets.get(i)).is_some_and(field)
    }

    /// The components of its list are elements of the screen (dialogs), not rows of a list.
    fn pane(&self) -> bool {
        self.list.as_ref().is_some_and(|l| l.row_margin.is_none())
    }

    /// Row under the mouse at the last draw, and with the focus.
    fn list_state(&self, l: &List, rows: &[(i32, i32)]) -> (Option<usize>, Option<usize>) {
        if !l.of_components() {
            return (self.hover_row, l.selected);
        }
        let row = |i: usize| {
            let w = &self.widgets[i];
            let middle = w.y + w.h / 2;
            rows.iter().position(|&(top, h)| middle >= top && middle < top + h)
        };
        (self.hover_row, self.focus.filter(|&i| self.widgets[i].in_list).and_then(row))
    }

    /// Elements of the screen in the order of the game: the list comes after the components above it.
    fn elements(&self, extras: &[Extra]) -> Vec<(Element, u64, Priority)> {
        const LIST: u64 = 1 << 41;
        const EXTRA: u64 = 1 << 42;
        let extra = |(k, e): (usize, &Extra)| (Element::Extra(k), EXTRA + k as u64, e.priority());
        let tabs = extras.iter().enumerate().filter(|e| matches!(e.1, Extra::Tabs { .. }));
        let mut out: Vec<_> = tabs.map(extra).collect();
        let pane = self.pane();
        let mut list = self.list.as_ref().filter(|_| !pane).map(|l| {
            let focused = l.focused || self.focus.is_some_and(|i| self.widgets[i].in_list);
            let priority = match (focused, self.hover_row) {
                (true, _) => Priority::Focused,
                (_, Some(_)) => Priority::Hovered,
                _ => Priority::None,
            };
            (l.y + l.h, (Element::List, LIST, priority))
        });
        for (i, w) in self.widgets.iter().enumerate() {
            // The components of the list itself, or the first one below it: the list comes here.
            if (w.in_list && !pane || list.is_some_and(|l| w.y >= l.0))
                && let Some((_, element)) = list.take()
            {
                out.push(element);
            }
            let here = |e: &(usize, &Extra)| match e.1 {
                Extra::Rows { before, .. } | Extra::Text { before, .. } => *before == w.id,
                Extra::Slots { before, .. } => *before == Some(w.id),
                Extra::Tabs { .. } => false,
            };
            out.extend(extras.iter().enumerate().filter(here).map(extra));
            if !w.visible || !w.active || !w.told() || (w.in_list && !pane) {
                continue;
            }
            out.push((Element::Widget(i), self.told_id(i), self.priority(i)));
        }
        out.extend(list.map(|l| l.1));
        let last = |e: &(usize, &Extra)| matches!(e.1, Extra::Slots { before: None, .. });
        out.extend(extras.iter().enumerate().filter(last).map(extra));
        out
    }

    /// Reads the component to read, after the title of the screen. `usage`: with none, how to go
    /// through the screen is said (not on the screens that only wait).
    pub(crate) fn narrate(&self, out: &mut Reader<'_>, usage: bool) {
        self.narrate_with(out, usage, &|i, out| {
            let label = self.list.as_ref().and_then(|l| l.entries.get(i));
            let label = label.map_or_else(String::new, |e| text_of(&e.label));
            out.tr(Part::Title, "narrator.select", &[label]);
        });
    }

    /// [`Self::narrate`], the entries of the list read by `entry`.
    pub(crate) fn narrate_with(&self, out: &mut Reader<'_>, usage: bool, entry: EntryText<'_>) {
        self.narrate_among(out, usage, &[], entry);
    }

    /// [`Self::narrate_with`], the screen having more elements than those of the panel.
    pub(crate) fn narrate_among(&self, out: &mut Reader<'_>, usage: bool, extras: &[Extra], entry: EntryText<'_>) {
        let elements = self.elements(extras);
        let items: Vec<(u64, Priority)> = elements.iter().map(|e| (e.1, e.2)).collect();
        let Some(k) = out.choose(&items, None) else {
            if usage {
                out.screen_usage();
            }
            return;
        };
        let focused = items[k].1 == Priority::Focused;
        out.screen_position(k, items.len(), focused);
        let mut out = out.nest();
        match elements[k].0 {
            Element::Widget(i) => self.widgets[i].narrate(focused, &mut out),
            Element::Extra(k) => extras[k].narrate(&mut out),
            Element::List => self.narrate_list(&mut out, entry),
        }
    }

    /// [`Self::narrate`], the list being read as `rows`, whose first one is its titles, under the
    /// mouse if `on_titles`. It comes before the component `before`.
    pub(crate) fn narrate_rows(&mut self, out: &mut Reader<'_>, before: u32, rows: Vec<String>, on_titles: bool) {
        let Some(l) = self.list.take() else { return self.narrate(out, true) };
        let hovered = if on_titles { Some(0) } else { self.hover_row.map(|k| k + 1) };
        let selected = l.selected.map(|k| k + 1);
        let list = Extra::Rows { before, rows, hovered, selected, focused: l.focused };
        self.narrate_among(out, true, &[list], &|_, _| {});
        self.list = Some(l);
    }

    fn narrate_list(&self, out: &mut Reader<'_>, entry: EntryText<'_>) {
        let Some(l) = &self.list else { return };
        if !l.of_components() {
            let (hovered, selected) = self.list_state(l, &[]);
            if let Some(k) = hovered.or(selected).filter(|&k| k < l.entries.len()) {
                position(&mut out.nest(), "narrator.position.list", k, l.entries.len());
                entry(k, out);
            }
        }
        if l.focused {
            out.tr(Part::Usage, "narration.selection.usage", &[]);
        }
        if !l.of_components() {
            return;
        }
        // Components in rows: after a key only the row with the focus, otherwise the hovered one first.
        let rows = l.component_rows(&self.widgets);
        let (hovered, focused) = self.list_state(l, &rows);
        let Some(row) = hovered.filter(|_| out.trigger != Trigger::Keyboard).or(focused) else { return };
        let Some(&(top, h)) = rows.get(row) else { return };
        let inside = |w: &Widget| w.in_list && w.told() && (top..top + h).contains(&(w.y + w.h / 2));
        let told: Vec<usize> = (0..self.widgets.len()).filter(|&i| inside(&self.widgets[i])).collect();
        let items: Vec<(u64, Priority)> = told.iter().map(|&i| (self.told_id(i), self.priority(i))).collect();
        let mut inner = out.nest();
        if let Some(k) = inner.choose(&items, Some(row)) {
            position(&mut inner, "narrator.position.object_list", k, told.len());
            self.widgets[told[k]].narrate(items[k].1 == Priority::Focused, &mut inner.nest());
        }
        position(out, "narrator.position.list", row, rows.len());
    }
}
