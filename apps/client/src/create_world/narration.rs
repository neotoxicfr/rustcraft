//! What the narrator reads of the world creation screens (`docs/specs/narrator.md` § 7).

use super::*;
use crate::narrator::{Part, Reader};
use crate::widgets::{Extra, text_of};

impl CreateWorld {
    /// Screens open above the creation, and which one is shown.
    pub(crate) fn narrated(&self) -> (u8, &'static str) {
        let name = match self.sub.last() {
            None => "create",
            Some(Sub::Rules(_)) => "rules",
            Some(Sub::Experiments(_)) => "experiments",
            Some(Sub::Packs(p)) if p.drop_confirm.is_some() => return (self.sub.len() as u8 + 1, "drop"),
            Some(Sub::Packs(_)) => "packs",
            Some(Sub::Flat(_)) => "flat",
            Some(Sub::Presets(_)) => "presets",
            Some(Sub::Buffet(_)) => "biome",
            Some(Sub::Confirm(..)) => "warning",
            Some(Sub::ExpConfirm(e)) if e.details.is_some() => return (self.sub.len() as u8 + 1, "details"),
            Some(Sub::ExpConfirm(_)) => "experimental",
        };
        (self.sub.len() as u8, name)
    }

    pub(crate) fn narrate(&mut self, gui: &Gui, out: &mut Reader<'_>) {
        let c = creation_data(&self.data);
        match self.sub.last_mut() {
            Some(Sub::Rules(r)) => r.narrate(gui, out),
            Some(Sub::Experiments(e)) => e.narrate(gui, out),
            Some(Sub::Packs(p)) => p.narrate(gui, out),
            Some(Sub::Flat(f)) => f.narrate(gui, out),
            Some(Sub::Presets(p)) => p.narrate(gui, out, c.as_deref().map_or(&[][..], |c| &c.flat_presets[..])),
            Some(Sub::Buffet(b)) => b.narrate(gui, out, c.as_deref().map_or(&[][..], |c| &c.biomes[..])),
            Some(Sub::Confirm(c, _)) => {
                c.layout(gui);
                c.narrate(out);
            }
            Some(Sub::ExpConfirm(e)) => e.narrate(gui, out),
            None => {
                self.layout(gui);
                out.title(&[&t(gui, "selectWorld.create")]);
                let tabs = Extra::Tabs {
                    names: TABS.map(|k| t(gui, k)).to_vec(),
                    shown: self.tab,
                    hovered: self.tab_hover,
                    focused: self.tabs.get(&self.panel).is_some(),
                    hint: String::new(),
                };
                self.panel.narrate_among(out, true, &[tabs], &|_, _| {});
            }
        }
    }

    /// What the labels of the open tab do not say: names of the fields and of the switches, values
    /// the buttons go to.
    pub(super) fn name_components(&self, gui: &Gui, v: &mut [Widget]) {
        let next = |kind: i32| match kind {
            0 => {
                let mode = match self.mode {
                    Mode::Survival => Mode::Hardcore,
                    Mode::Hardcore => Mode::Creative,
                    Mode::Creative => Mode::Survival,
                };
                gv(gui, "selectWorld.gameMode", &t(gui, &format!("selectWorld.gameMode.{}", mode.key())))
            }
            1 => {
                let k = DIFFICULTIES[(self.difficulty() + 1) % DIFFICULTIES.len()];
                gv(gui, "options.difficulty", &t(gui, &format!("options.difficulty.{k}")))
            }
            2 => gv(gui, "selectWorld.allowCommands", &on_off(gui, !self.commands())),
            _ => {
                let p = PRESETS[cycle_preset(self.preset, 1, false)];
                gv(gui, "selectWorld.mapType", &t(gui, &format!("generator.minecraft.{p}")))
            }
        };
        for w in v {
            match w.id {
                NAME => w.say(|s| s.label = Some(t(gui, "selectWorld.enterName"))),
                MODE => w.say(|s| s.next = Some(next(0))),
                DIFFICULTY => w.say(|s| s.next = Some(next(1))),
                COMMANDS => w.say(|s| s.next = Some(next(2))),
                TYPE => w.say(|s| s.next = Some(next(3))),
                SEED => w.say(|s| {
                    s.label = Some(t(gui, "selectWorld.enterSeed"));
                    s.after = format!(". {}", t(gui, "selectWorld.seedInfo"));
                }),
                STRUCTURES => name_switch(gui, w, &t(gui, "selectWorld.mapFeatures"), "", !self.structures()),
                BONUS => name_switch(gui, w, &t(gui, "selectWorld.bonusItems"), "", !self.bonus()),
                _ => {}
            }
        }
    }
}

/// Switch whose name, and what it is for, are written beside it.
pub(super) fn name_switch(gui: &Gui, w: &mut Widget, name: &str, info: &str, next: bool) {
    w.say(|s| {
        s.before = format!("{name}. ");
        if !info.is_empty() {
            s.after = format!(". {info}");
        }
        s.next = Some(on_off(gui, next));
    });
}

impl Rules {
    fn narrate(&mut self, gui: &Gui, out: &mut Reader<'_>) {
        self.layout(gui);
        out.title(&[&t(gui, "editGamerule.title")]);
        self.panel.narrate(out, true);
    }
}

impl Experiments {
    fn narrate(&mut self, gui: &Gui, out: &mut Reader<'_>) {
        self.layout(gui);
        out.title(&[&t(gui, "selectWorld.experiments"), &t(gui, "selectWorld.experiments.info")]);
        self.panel.narrate(out, true);
    }
}

impl ExpConfirm {
    fn narrate(&mut self, gui: &Gui, out: &mut Reader<'_>) {
        self.layout(gui);
        let Some(rows) = &self.details else {
            out.title(&[&t(gui, "selectWorld.experimental.title"), &t(gui, "selectWorld.experimental.message")]);
            return self.panel.narrate(out, true);
        };
        out.title(&[&t(gui, "selectWorld.experimental.details.title")]);
        self.panel.narrate_with(out, true, &|i, out| {
            let Some(id) = self.packs.iter().filter(|id| pack_features(id).is_some()).nth(i) else { return };
            let title = rows.get(i).map_or_else(String::new, |r| text_of(&r.0));
            let features = pack_features(id).unwrap_or_default();
            let message = tr(&gui.lang, "selectWorld.experimental.details.entry", &[features]);
            out.tr(Part::Title, "narrator.select", &[format!("{title}. {message}")]);
        });
    }
}

impl PackSelect {
    /// Name of a pack.
    fn pack_name(&self, gui: &Gui, id: &str) -> String {
        match self.folder_pack(id) {
            Some(p) => rc_text::plain_string(&p.title(), &gui.lang),
            None => t(gui, &format!("dataPack.{id}.name")),
        }
    }

    fn narrate(&mut self, gui: &Gui, out: &mut Reader<'_>) {
        if let Some((_, c)) = &mut self.drop_confirm {
            c.layout(gui);
            return c.narrate(out);
        }
        self.layout(gui);
        out.title(&[&t(gui, "dataPack.title")]);
        // Each list starts with its title.
        let list = |right: bool| {
            let ids = if right { self.selected.clone() } else { self.available() };
            let title = t(gui, if right { "pack.selected.title" } else { "pack.available.title" });
            let row = |id: &String| tr(&gui.lang, "narrator.select", &[self.pack_name(gui, id)]);
            Extra::Rows {
                before: P_FOLDER,
                rows: std::iter::once(title).chain(ids.iter().map(row)).collect(),
                hovered: self.hover.filter(|h| h.0 == right).map(|h| h.1 + 1),
                selected: None,
                focused: false,
            }
        };
        self.panel.narrate_among(out, true, &[list(false), list(true)], &|_, _| {});
    }
}

impl FlatEdit {
    fn narrate(&mut self, gui: &Gui, out: &mut Reader<'_>) {
        self.layout(gui);
        out.title(&[&t(gui, "createWorld.customize.flat.title")]);
        let height = t(gui, "createWorld.customize.flat.height");
        let row = |(block, h): &(String, i32)| {
            let block = tr(&gui.lang, "narrator.select", &[block_name(&gui.lang, block)]);
            format!("{block}. {height}. {h}")
        };
        // The titles of the columns are the first row of the list.
        let titles = format!("{}. {height}", t(gui, "createWorld.customize.flat.tile"));
        let rows = std::iter::once(titles).chain(layers(&self.flat).iter().rev().map(row)).collect();
        self.panel.narrate_rows(out, F_REMOVE, rows, self.on_titles);
    }
}

impl FlatPresets {
    fn narrate(&mut self, gui: &Gui, out: &mut Reader<'_>, presets: &[rc_sim::storage::FlatPreset]) {
        self.layout(gui, presets.len());
        out.title(&[&t(gui, "createWorld.customize.presets.title")]);
        self.panel.narrate_with(out, true, &|i, out| {
            let name = presets.get(i).map_or_else(String::new, |p| preset_name(gui, p));
            out.tr(Part::Title, "narrator.select", &[name]);
        });
    }
}

impl Buffet {
    fn narrate(&mut self, gui: &Gui, out: &mut Reader<'_>, biomes: &[String]) {
        self.layout(gui, biomes);
        out.title(&[&t(gui, "createWorld.customize.buffet.title")]);
        self.panel.narrate_with(out, true, &|i, out| {
            let name = self.shown.get(i).map_or_else(String::new, |b| b.1.clone());
            out.tr(Part::Title, "narrator.select", &[name]);
        });
    }
}
