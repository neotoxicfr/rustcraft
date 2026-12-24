//! What the narrator reads of the world options and of the screens next to them
//! (`docs/specs/narrator.md` § 7).

use super::*;
use crate::narrator::Reader;

/// Reads one of these screens, `title` being the one drawn at the top.
pub(crate) fn narrate(id: Id, gui: &Gui, w: &World, panel: &mut Panel, title: &str, out: &mut Reader<'_>) {
    match id {
        Id::Confirm(Confirm::LockDifficulty) => {
            let name =
                t(gui, &format!("options.difficulty.{}", DIFFICULTIES[w.wanted.difficulty.clamp(0, 3) as usize]));
            let question = tr(&gui.lang, "difficulty.lock.question", &[name]);
            out.title(&[&t(gui, "difficulty.lock.title"), &question]);
        }
        Id::Confirm(Confirm::DiscardRules) => out.title(&[
            &t(gui, "editGamerule.inGame.discardChanges.title"),
            &t(gui, "editGamerule.inGame.discardChanges.message"),
        ]),
        Id::Confirm(Confirm::Link) => out.title(&[&t(gui, "chat.link.confirmTrusted"), &w.url]),
        Id::Social => out.title(&[title, &w.server_label(gui)]),
        _ => out.title(&[title]),
    }
    if id == Id::WorldOptions {
        name_world_options(gui, w, panel);
    }
    panel.narrate(out, true);
}

/// Buttons with values: the label of the next one. Lock: whether it is closed.
fn name_world_options(gui: &Gui, w: &World, panel: &mut Panel) {
    let next = |n: i32| (n + 1).rem_euclid(4) as usize;
    let mode = |k: &str, n: i32| gv(gui, k, &t(gui, &format!("selectWorld.gameMode.{}", MODES[next(n)])));
    let switch = |k: &str, on: bool| gv(gui, k, &on_off(gui, !on));
    for x in &mut panel.widgets {
        let label = match x.id {
            W_DEFAULT_MODE => mode("options.worldOptions.game_mode", w.shown_default_mode),
            W_MODE => mode("options.worldOptions.personal_game_mode", w.shown_mode),
            W_COMMANDS => switch("selectWorld.allowCommands", w.wanted.commands),
            W_DIFF => {
                let name = t(gui, &format!("options.difficulty.{}", DIFFICULTIES[next(w.shown_difficulty)]));
                gv(gui, "options.difficulty", &name)
            }
            W_LAN => switch("menu.multiplayerOptions.lan", w.wanted.lan),
            W_GUEST => switch("options.worldOptions.guest.command_access", w.wanted.guest),
            W_FORCE => switch("options.worldOptions.guest.force_game_mode", w.wanted.force),
            W_LOCK => {
                let state = if w.wanted.locked { "locked" } else { "unlocked" };
                let state = t(gui, &format!("narrator.button.difficulty_lock.{state}"));
                x.say(|s| s.after = format!(". {state}"));
                continue;
            }
            W_PORT => {
                x.say(|s| s.label = Some(t(gui, "lanServer.port")));
                continue;
            }
            _ => continue,
        };
        x.say(|s| s.next = Some(label));
    }
}

/// Control of a rule: its name, its description if it has one and its default value, a line each.
pub(super) fn name_rule(control: &mut Widget, gui: &Gui, name_key: &str, value: &str, default: &str) {
    let name = t(gui, name_key);
    let mut about = tr(&gui.lang, "editGamerule.default", &[default.to_owned()]);
    let description = format!("{name_key}.description");
    if gui.lang.map.contains_key(&description) {
        about = format!("{}\n{about}", t(gui, &description));
    }
    let on = value == "true";
    let full = tr(&gui.lang, "options.generic_value", &[name.clone(), on_off(gui, on)]);
    let button = matches!(control.kind, Kind::Cycle);
    control.say(|s| {
        if button {
            s.title = Some(format!("{}\n{about}", tr(&gui.lang, "gui.narrate.button", &[full])));
            s.next = Some(on_off(gui, !on));
        } else {
            s.label = Some(format!("{name}\n{about}\n"));
        }
    });
}

/// Before the buttons of a player: the name, then the state if there is one.
pub(super) fn player_row(gui: &Gui, w: &World, player: u128, is_hidden: bool) -> String {
    let online = w.players.iter().any(|x| x.uuid == player);
    let status = social_status(rc_client::session::is_blocked_last_known(player), is_hidden, online);
    let status = status.map_or_else(String::new, |k| format!("{}, ", t(gui, k)));
    format!("{}, {status}", w.name_of(player))
}

/// Said when a page of players shown has none: nobody found (unless the text is being typed), or
/// nobody hidden or blocked. Hidden counts whoever was hidden since the start, gone or not: the page then
/// shows its text without a word; blocked only counts the players online.
pub(super) fn empty_page(gui: &Gui, w: &World, search: &str, typing: bool) -> Option<String> {
    let hidden = rc_client::chat::hidden_players();
    let all = w.social_players(w.social_page, &hidden);
    let needle = search.to_lowercase();
    let found = all.iter().any(|p| p.name.to_lowercase().contains(&needle));
    let key = match w.social_page {
        _ if !needle.is_empty() && !found && !typing => "gui.socialInteractions.search_empty",
        1 if hidden.is_empty() => "gui.socialInteractions.empty_hidden",
        2 if all.is_empty() => "gui.socialInteractions.empty_blocked",
        _ => return None,
    };
    Some(t(gui, key))
}
