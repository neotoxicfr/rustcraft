//! Narrator in singleplayer: what is said of the messages of the players, and the action bar text of
//! `/title`, never said. Fresh flat world; the 26.3 data cache and the client jar are required
//! (absent: FAILURE).

use rc_client::Event;
use rc_text::{Arg, Component, Content};

use crate::blocks::probe::Probe;
use crate::other_dimension_send_tests::{new_world, run};

/// Keys of the lines written, each followed by what is said of it: its key and its two texts.
fn heard(p: &mut Probe) -> Vec<String> {
    fn text(c: &Component) -> String {
        match &c.content {
            Content::Text(t) => t.clone() + &c.extra.iter().map(text).collect::<String>(),
            Content::Translate { key, with, .. } => {
                let args = with.iter().map(|a| match a {
                    Arg::Component(c) => text(c),
                    Arg::Text(t) => t.clone(),
                });
                format!("{key}({})", args.collect::<Vec<_>>().join(","))
            }
            _ => String::new(),
        }
    }
    let line = |e: Event| match e {
        Event::Chat { component, .. } => Some(format!("written {}", text(&component))),
        Event::ChatNarration(c) => Some(format!("said {}", text(&c))),
        Event::ActionBar(_) => Some("bar, said".to_owned()),
        Event::SilentActionBar(_) => Some("bar".to_owned()),
        _ => None,
    };
    p.take_events().into_iter().filter_map(line).collect()
}

#[test]
fn messages_of_the_player_are_followed_by_what_is_said() {
    let (mut p, _dir) = new_world("m41-chat");
    p.take_events();
    p.s.player_chat("hello");
    let lines = heard(&mut p);
    let name = lines[0].strip_prefix("written chat.type.text(").and_then(|l| l.strip_suffix(",hello)"));
    let name = name.unwrap_or_else(|| panic!("{lines:?}")).to_owned();
    let said = |text: &str| format!("said chat.type.text.narrate({name},{text})");
    assert_eq!(lines[1..], [said("hello")]);

    p.s.player_command("say hi");
    assert_eq!(heard(&mut p), [format!("written chat.type.announcement({name},hi)"), said("hi")]);
    p.s.player_command("me waves");
    let emote = format!("chat.type.emote({name},waves)");
    assert_eq!(heard(&mut p), [format!("written {emote}"), format!("said {emote}")]);
    // Whispered to oneself: one line sent, one received.
    p.s.player_command("msg @s psst");
    let whisper = |way: &str| format!("written commands.message.display.{way}({name},psst)");
    assert_eq!(heard(&mut p), [whisper("outgoing"), said("psst"), whisper("incoming"), said("psst")]);
    run(&mut p, "team add red");
    run(&mut p, "team join red @a");
    heard(&mut p);
    p.s.player_command("teammsg go");
    assert_eq!(heard(&mut p)[1..], [said("go")]);
}

#[test]
fn the_action_bar_of_a_title_is_not_said() {
    let (mut p, _dir) = new_world("m41-bar");
    p.take_events();
    p.s.player_command("title @a actionbar \"text\"");
    let bars: Vec<String> = heard(&mut p).into_iter().filter(|l| l.starts_with("bar")).collect();
    assert_eq!(bars, ["bar"]);
}
