//! What the narrator reads of the screens of the technical blocks (`docs/specs/narrator.md` § 7).

use super::*;
use crate::commands::CommandUi;
use crate::narrator::Reader;
use crate::widgets::{Extra, text_of};

#[cfg(test)]
impl OpScreen {
    /// A command block of the first mode, its command in the field.
    pub(crate) fn command_block(command: &str) -> OpScreen {
        let ed = Ed::Command {
            minecart: None,
            mode: 0,
            conditional: false,
            auto: false,
            track: true,
            ready: true,
            output: String::new(),
        };
        OpScreen::new([0; 3], ed, vec![command.to_owned(), String::new()])
    }
}

/// Name of the component `id`, which is drawn beside it or not at all.
fn name(gui: &Gui, ed: &Ed, id: u32) -> Option<String> {
    const JIGSAW: [&str; 6] = ["pool", "name", "target", "final_state", "selection_priority", "placement_priority"];
    const STRUCTURE: [&str; 10] = [
        "structure_name",
        "position.x",
        "position.y",
        "position.z",
        "size.x",
        "size.y",
        "size.z",
        "integrity.integrity",
        "integrity.seed",
        "custom_data",
    ];
    let key = match (ed, id) {
        (Ed::Command { .. }, 1) => "advMode.command",
        (Ed::Command { .. }, 2) => "advMode.previousOutput",
        (Ed::Command { .. }, TRACK) => "advMode.trackOutput",
        (Ed::Command { .. }, MODE) => "advMode.mode",
        (Ed::Command { .. }, COND) => "advMode.type",
        (Ed::Command { .. }, AUTO) => "advMode.triggering",
        (Ed::Structure { .. }, 1..=10) => {
            return Some(tr(gui, &format!("structure_block.{}", STRUCTURE[id as usize - 1])));
        }
        (Ed::Structure { .. }, MODE) => return Some("MODE".to_owned()),
        (Ed::Structure { .. }, MIRROR) => return Some("MIRROR".to_owned()),
        (Ed::Structure { .. }, ENTITIES) => "structure_block.include_entities",
        (Ed::Structure { .. }, STRICT) => "structure_block.strict",
        (Ed::Structure { .. }, AIR) => "structure_block.show_air",
        (Ed::Structure { .. }, BBOX) => "structure_block.show_boundingbox",
        (Ed::Jigsaw { .. }, 1..=6) => return Some(tr(gui, &format!("jigsaw_block.{}", JIGSAW[id as usize - 1]))),
        (Ed::Jigsaw { .. }, JOINT) => "jigsaw_block.joint_label",
        (Ed::Test { .. }, 1) => "test_block.message",
        (Ed::Test { .. }, MODE) => "block.minecraft.test_block",
        (Ed::TestInstance { .. }, 1) => "test_instance_block.test_id",
        (Ed::TestInstance { .. }, 2) => "structure_block.size.x",
        (Ed::TestInstance { .. }, 3) => "structure_block.size.y",
        (Ed::TestInstance { .. }, 4) => "structure_block.size.z",
        (Ed::TestInstance { .. }, TROT) => "test_instance_block.rotation",
        (Ed::TestInstance { .. }, TENT) => "test_instance_block.entities",
        _ => return None,
    };
    Some(tr(gui, key))
}

impl OpScreen {
    /// Which of the editors it is.
    pub(crate) fn narrated(&self) -> u32 {
        match &self.ed {
            Ed::Command { minecart, .. } => u32::from(minecart.is_some()),
            Ed::Structure { .. } => 2,
            Ed::Jigsaw { .. } => 3,
            Ed::Test { .. } => 4,
            Ed::TestInstance { .. } => 5,
        }
    }

    pub(crate) fn edits_directly(&self) -> bool {
        self.panel.edits_directly()
    }

    /// Names of the components, and what each button with several values shows next.
    fn name_components(&mut self, gui: &Gui) {
        for w in &mut self.panel.widgets {
            let name = name(gui, &self.ed, w.id);
            if !matches!(w.kind, W::Cycle) {
                if name.is_some() {
                    w.say(|s| s.label = name);
                }
                continue;
            }
            let mut next = self.ed.clone();
            step(&mut next, w.id, 1, false);
            let next = label_of(&next, gui, w.id);
            // The name is said even though only the value is drawn.
            let value = label_of(&self.ed, gui, w.id);
            let full = name.map(|n| crate::widgets::tr(&gui.lang, "options.generic_value", &[n, value]));
            w.say(|s| (s.label, s.next) = (full, Some(next)));
        }
    }

    pub(crate) fn narrate(&mut self, gui: &Gui, cmd: &mut CommandUi, mouse: Option<(f32, f32)>, out: &mut Reader<'_>) {
        self.layout(gui);
        self.name_components(gui);
        let mut extras = Vec::new();
        let title = match &self.ed {
            // Neither says what it is, like in the game.
            Ed::Command { .. } => {
                let told = cmd.told_suggestion().map(|c| format!("\n{}", rc_text::plain_string(&c, &gui.lang)));
                if told.is_some() {
                    out.usage = cmd.list_usage();
                }
                if let Some(w) = self.panel.get_mut(1) {
                    w.say(|s| s.after = told.unwrap_or_default());
                }
                String::new()
            }
            Ed::Jigsaw { .. } => String::new(),
            Ed::Structure { .. } => tr(gui, "block.minecraft.structure_block"),
            Ed::Test { .. } => tr(gui, "block.minecraft.test_block"),
            Ed::TestInstance { info, info_focus, .. } => {
                let hovered = mouse.is_some_and(|m| self.over_info(gui, m));
                extras.push(Extra::Text { before: 2, text: text_of(info), hovered, focused: *info_focus });
                tr(gui, "block.minecraft.test_instance_block")
            }
        };
        out.title(&[&title]);
        self.panel.narrate_among(out, true, &extras, &|_, _| {});
    }
}
