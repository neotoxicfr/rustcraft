//! Narrator of the guests: the messages of the players reach them with their chat type, the name and the
//! text, so that their client marks them as messages of a player and says "Ann says hello" instead of
//! the line as it is written. The packets are read back the way our client does.

use rc_client::ChatTag;
use rc_client::chat::{chat_type, decorate, player_message};
use rc_client::chat_verify::Verdict;
use rc_proto::Reader;
use rc_packets::play::{ChatType, read_disguised_chat, read_player_chat, read_system_chat};
use rc_text::{Component, Lang, plain_string};

use super::tests_g3f05::{G, HOST_NAME, T, body, guest_packets, id_of, ids, join, open, publish};

/// What a guest reads, and the number its client expects on the next message of a player.
struct Guest {
    packets: G,
    next: i32,
}

struct Lan {
    t: T,
    guests: [Guest; 2],
    types: Vec<ChatType>,
    lang: Lang,
}

impl Lan {
    /// The host, then Ann and Bob, all three free to use commands.
    fn new(tag: &str) -> Lan {
        let mut t = open(tag);
        t.s.level.allow_commands = true;
        t.s.cmd.op = 4;
        publish(&mut t, true);
        let guests = ["Ann", "Bob"].map(|name| Guest { packets: join(&mut t, name, 2), next: 0 });
        let types = t.s.regs.entries("minecraft:chat_type").iter().map(|n| chat_type(n, None)).collect();
        let table = br#"{"chat.type.text": "<%s> %s", "chat.type.text.narrate": "%s says %s",
            "chat.type.emote": "* %s %s", "chat.type.announcement": "[%s] %s",
            "commands.message.display.outgoing": "To %s: %s", "commands.message.display.incoming": "%s whispers %s",
            "chat.type.team.text": "%s <%s> %s", "chat.type.team.sent": "-> %s <%s> %s", "chat.square_brackets": "[%s]"}"#;
        let mut lan = Lan { t, guests, types, lang: Lang::load(table, None, None) };
        lan.read();
        lan
    }

    fn host(&mut self, command: &str) {
        self.t.s.player_command(command);
    }

    /// Chat lines received by Ann and by Bob since the last call: written | said.
    fn read(&mut self) -> [Vec<String>; 2] {
        let ids = ids(&self.t);
        let plain = |c: &Component| plain_string(c, &self.lang);
        let types = &self.types;
        self.guests.each_mut().map(|g| {
            let mut lines = Vec::new();
            for p in guest_packets(&g.packets) {
                let (id, r) = (id_of(&p), &mut Reader::new(body(&p)));
                if id == ids.system_chat {
                    let (content, _) = read_system_chat(r).expect("system message");
                    let c = content.as_ref().and_then(rc_text::from_nbt).expect("text");
                    lines.push(format!("system {}", plain(&c)));
                } else if id == ids.disguised_chat {
                    let (content, kind, name, target) = read_disguised_chat(r).expect("disguised message");
                    let content = content.as_ref().and_then(rc_text::from_nbt).expect("text");
                    let (line, told) = decorate(&kind, types, content, name.as_ref(), target.as_ref());
                    lines.push(format!("nobody {} | {}", plain(&line), plain(&told)));
                } else if id == ids.player_chat {
                    let m = read_player_chat(r).expect("message of a player");
                    // A client leaves the server on any other number.
                    assert_eq!(m.global_index, g.next, "number of the message");
                    g.next += 1;
                    let known = [HOST_NAME, "Ann", "Bob"].map(rc_client::offline_uuid);
                    let from = known.iter().position(|u| *u == m.sender).expect("sender in the list");
                    let now = m.timestamp_ms;
                    let l = player_message(&m, types, Verdict::Accepted { signed: false }, true, now).0.expect("shown");
                    assert_eq!(l.tag, ChatTag::NotSecure);
                    let from = ["host", "Ann", "Bob"][from];
                    lines.push(format!("{from} {} | {}", plain(&l.component), plain(&l.told)));
                } else {
                    continue;
                }
                assert_eq!(r.remaining(), 0, "packet read to its end");
            }
            lines
        })
    }

    /// The same line for both.
    fn both(&mut self, line: &str) {
        assert_eq!(self.read(), [vec![line.to_owned()], vec![line.to_owned()]]);
    }
}

#[test]
fn guests_are_told_who_says_what() {
    let mut lan = Lan::new("m41-lan-chat");
    lan.t.s.player_chat("hello");
    lan.both(&format!("host <{HOST_NAME}> hello | {HOST_NAME} says hello"));
    lan.t.s.as_player(Some(0), |s| s.player_chat("hi"));
    lan.both("Ann <Ann> hi | Ann says hi");
    lan.host("say all");
    lan.both(&format!("host [{HOST_NAME}] all | {HOST_NAME} says all"));
    lan.host("me waves");
    lan.both(&format!("host * {HOST_NAME} waves | * {HOST_NAME} waves"));
    // The names a selector stands for are shown and said.
    lan.host("say you @a[name=Bob]!");
    lan.both(&format!("host [{HOST_NAME}] you Bob! | {HOST_NAME} says you Bob!"));
    // Said by no player: the server, a command block.
    let server = lan.t.s.server_reply_source();
    let name = plain_string(&server.display, &lan.lang);
    assert!(lan.t.s.perform(server, "say stop").0);
    lan.both(&format!("nobody [{name}] stop | {name} says stop"));
    // What is no message of a player stays a system message.
    lan.host("tellraw @a \"plain\"");
    lan.both("system plain");
}

/// Whispers and messages to a team go to their players only: each connection numbers its own.
#[test]
fn private_messages_keep_the_count_of_each_guest() {
    let mut lan = Lan::new("m41-lan-private");
    let none = Vec::<String>::new;
    let one = |line: &str| vec![line.to_owned()];
    lan.host("msg Ann psst");
    assert_eq!(lan.read(), [vec![format!("host {HOST_NAME} whispers psst | {HOST_NAME} says psst")], none()]);
    lan.t.s.as_player(Some(0), |s| s.player_command("msg Bob you"));
    assert_eq!(lan.read(), [one("Ann To Bob: you | Ann says you"), one("Ann Ann whispers you | Ann says you")]);
    for c in ["team add red", "team join red Ann", "team join red Bob"] {
        lan.host(c);
    }
    lan.read();
    lan.t.s.as_player(Some(1), |s| s.player_command("teammsg go"));
    assert_eq!(lan.read(), [one("Bob [red] <Bob> go | Bob says go"), one("Bob -> [red] <Bob> go | Bob says go")]);
    // Ann has read one more than Bob: the next one, for both, follows in each count.
    lan.t.s.player_chat("end");
    lan.both(&format!("host <{HOST_NAME}> end | {HOST_NAME} says end"));
}

/// The whole way, over the network, with our own client as the guest: what it types comes back as a
/// message of a player, shown then said.
#[test]
fn a_real_guest_reads_and_hears_its_own_message() {
    use super::tests::{chat_key, click_value, wait};
    use rc_client::Event;
    let data = std::sync::Arc::new(rc_testdata::version_data().expect("version data missing"));
    crate::registries::client_jar(&data).expect("client jar missing");
    let name = format!("rc-m41-guest-{}", std::process::id());
    let dir = rc_testdata::scratch(std::env::temp_dir().join(name));
    let mut w = crate::newworld::NewWorld::new("m41-guest");
    w.preset = crate::newworld::Preset::Flat;
    crate::newworld::create_world(&dir, &data, &w).expect("world creation");
    super::announce::LOCAL_ONLY.store(true, std::sync::atomic::Ordering::Relaxed);
    super::auth::VERIFY.store(false, std::sync::atomic::Ordering::Relaxed);
    let (host, handle, _) = crate::tests::start_test(&dir, data.clone());
    let to_network = super::rights::WorldOptions { lan: Some(super::rights::Lan::Open(0)), ..Default::default() };
    handle.change_world_options(to_network);
    let opened = wait(&host, 10, |e| chat_key(e, "menu.multiplayerOptions.publish.started.lan")).0;
    let Some(Event::Chat { component, .. }) = opened else { panic!("not opened") };
    let config = rc_client::Config {
        properties: Vec::new(),
        host: "127.0.0.1".into(),
        port: click_value(&component).and_then(|p| p.parse().ok()).expect("port"),
        name: "Guest".into(),
        info: rc_packets::play::ClientInformation { view_distance: 2, ..Default::default() },
        transfer: false,
        cookies: Default::default(),
        uuid: None,
        token: None,
        lan: true,
    };
    rc_client::status::skip_blocked_servers();
    let guest = rc_client::connect(config, data).expect("connection");
    assert!(wait(&guest, 20, |e| matches!(e, Event::Teleport(_))).0.is_some(), "the guest entered");
    for text in ["one", "two"] {
        guest.link.send_chat(text).unwrap();
        let (line, before) = wait(&guest, 20, |e| matches!(e, Event::Chat { tag: ChatTag::NotSecure, .. }));
        let left = before.iter().find(|e| matches!(e, Event::Disconnected(_) | Event::Kicked(_)));
        assert!(left.is_none(), "the guest left: {left:?}");
        assert!(format!("{line:?}").contains(text), "{line:?}");
        // What is said comes right behind the line.
        let (told, before) = wait(&guest, 20, |e| matches!(e, Event::ChatNarration(_)));
        let Some(Event::ChatNarration(told)) = told else { panic!("{text}: nothing said") };
        assert!(before.is_empty(), "{text}: {before:?}");
        let lang = Lang::load(br#"{"chat.type.text.narrate": "%s says %s"}"#, None, None);
        assert_eq!(plain_string(&told, &lang), format!("Guest says {text}"));
    }
    guest.link.disconnect();
    host.link.disconnect();
    handle.wait();
}

/// A `/tellraw` to one player that borrows the text of an announcement or of an emote stays with that
/// player: these messages have their own way, only the arrivals, deaths and advancements are shared.
#[test]
fn a_borrowed_text_is_not_sent_to_everybody() {
    let shared = |key: &str| super::world_key(&Component::translate(key, Vec::new()));
    assert!(!shared("chat.type.announcement") && !shared("chat.type.emote"));
    assert!(shared("multiplayer.player.joined") && shared("death.attack.generic") && shared("chat.type.advancement.task"));
}
