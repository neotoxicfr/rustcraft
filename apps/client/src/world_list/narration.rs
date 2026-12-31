//! What the narrator reads of the singleplayer screens (`docs/specs/narrator.md` § 7).

use super::*;
use crate::narrator::{Part, Reader, kind_of};
use crate::widgets::text_of;

impl Solo {
    /// Rank of the screen on top (a world being created has screens of its own), and which one it is.
    pub(crate) fn narrated(&self) -> (u8, u32) {
        let rank = self.stack.len() as u8;
        let kind = |k: &str| (rank, kind_of(&("world", k)));
        match self.stack.last() {
            None => kind("none"),
            Some(Scr::List(_)) => kind("list"),
            Some(Scr::Create(c)) => {
                let (above, kind) = c.narrated();
                (rank + above, kind)
            }
            Some(Scr::Edit(_)) => kind("edit"),
            Some(Scr::Optimize(_)) => kind("optimize"),
            Some(Scr::Backup(_)) => kind("backup"),
            Some(Scr::LoadFailure(_)) => kind("load failure"),
            Some(Scr::Upgrade(_)) => kind("upgrade"),
            Some(Scr::Recover(_)) => kind("recover"),
            Some(Scr::Ask(c, _) | Scr::Alert(c, _)) => (rank, kind_of(&format!("{:?}", c.title))),
            Some(Scr::Message(m)) => kind(m.key),
        }
    }

    /// The rows of the list changed since the last call (read again, or filtered).
    pub(crate) fn rows_changed(&mut self) -> bool {
        let Some(Scr::List(l)) = self.stack.last_mut() else { return false };
        std::mem::take(&mut l.rows_changed)
    }

    /// Reads the screen on top.
    pub(crate) fn narrate(&mut self, gui: &Gui, o: &Options, out: &mut Reader<'_>) {
        let titled = |title: &str, p: &Panel, out: &mut Reader<'_>| {
            out.title(&[title]);
            p.narrate(out, true);
        };
        match self.stack.last_mut() {
            None => {}
            Some(Scr::List(l)) => {
                l.layout(gui);
                l.narrate(gui, out);
            }
            Some(Scr::Create(c)) => c.narrate(gui, out),
            Some(Scr::Edit(e)) => {
                e.layout(gui);
                titled(&t(gui, "selectWorld.edit.title"), &e.panel, out);
            }
            Some(Scr::Optimize(p)) => {
                p.layout(gui);
                titled(&p.shown_title(&gui.lang), &p.panel, out);
            }
            Some(Scr::Backup(b)) => {
                b.layout(gui);
                out.title(&[&text_of(&b.title), &rc_text::plain_string(&b.message, &gui.lang)]);
                b.panel.narrate(out, true);
            }
            Some(Scr::LoadFailure(f)) => {
                f.layout(gui);
                titled(&t(gui, "datapackFailure.title"), &f.panel, out);
            }
            Some(Scr::Upgrade(u)) => {
                u.layout(gui);
                titled(&t(gui, "upgradeWorld.title"), &u.panel, out);
            }
            Some(Scr::Recover(r)) => {
                r.layout(gui, o.s("lang"));
                let message = tr(&gui.lang, "recover_world.message", std::slice::from_ref(&r.id));
                out.title(&[&t(gui, "recover_world.title"), &message]);
                r.panel.narrate(out, true);
            }
            Some(Scr::Ask(c, _) | Scr::Alert(c, _)) => {
                c.layout(gui);
                c.narrate(out);
            }
            Some(Scr::Message(m)) => m.narrate(gui, out),
        }
    }
}

impl Message {
    pub(crate) fn narrate(&self, gui: &Gui, out: &mut Reader<'_>) {
        match &self.detail {
            // A message alone says nothing of the way around the screen.
            None => out.title(&[&t(gui, self.key)]),
            Some(d) => {
                out.title(&[&t(gui, self.key), &text_of(d)]);
                self.panel.narrate(out, true);
            }
        }
    }
}

impl SelectWorld {
    fn narrate(&self, gui: &Gui, out: &mut Reader<'_>) {
        out.title(&[&text_of(&self.title)]);
        self.panel.narrate_with(out, true, &|i, out| {
            let world = self.shown.get(i).and_then(|&w| self.worlds.get(w));
            let text = match world {
                _ if !self.loaded => t(gui, "selectWorld.loading_list"),
                Some(w) => tr(&gui.lang, "narrator.select", &[world_info(&gui.lang, w)]),
                None => return,
            };
            out.add(Part::Title, text);
        });
    }
}

/// A world: name, date it was last played and details, then what is particular about it.
pub(crate) fn world_info(lang: &rc_text::Lang, w: &Summary) -> String {
    let details = text_of(&w.info(lang));
    let mut s = tr(lang, "narrator.select.world_info", &[w.name.clone(), long_date(w.last_played), details]);
    for (on, key) in [(w.locked, "selectWorld.locked"), (w.experimental, "selectWorld.experimental")] {
        if on {
            s.push_str(". ");
            s.push_str(&tr(lang, key, &[]));
        }
    }
    s
}

/// Local date and time as the game gives them to its narrator, always in English; the abbreviation
/// of the time zone, that the system does not give, is left out.
pub(crate) fn long_date(ms: i64) -> String {
    let (y, month, d, h, min, sec) = rc_sim::storage::local_datetime(ms);
    const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    // Day of the week of a Gregorian date, January and February counted with the year before.
    const SHIFTS: [i64; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let m = month as usize - 1;
    let years = if m < 2 { y - 1 } else { y };
    let day = (years + years.div_euclid(4) - years.div_euclid(100) + years.div_euclid(400) + SHIFTS[m] + i64::from(d))
        .rem_euclid(7);
    format!("{} {} {d:02} {h:02}:{min:02}:{sec:02} {y}", DAYS[day as usize], MONTHS[m])
}
