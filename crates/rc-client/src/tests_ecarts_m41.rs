//! Narrator: what is said of a player message comes from the "narration" half of its chat type, that
//! of the server when it sends one.

use rc_proto::nbt::Nbt;
use rc_packets::play::{ChatTypeRef, PlayerChat};
use rc_text::{Component, Lang, plain_string};

use crate::ChatTag;
use crate::chat::{chat_type, decorate, player_message};
use crate::chat_verify::Verdict;

fn words() -> Lang {
    let table = br#"{"chat.type.text": "<%s> %s", "chat.type.text.narrate": "%s says %s", "chat.type.emote": "* %s %s",
        "chat.type.announcement": "[%s] %s", "commands.message.display.outgoing": "To %s: %s",
        "chat.validation_error": "refused", "hall": "%2$s, to %1$s"}"#;
    Lang::load(table, None, None)
}

/// What is written and what is said of "hello", sent by Ann to Bob, for the type `name`.
fn both(name: &str, registry: Option<&Nbt>) -> [String; 2] {
    let types = [chat_type(name, registry)];
    let (ann, bob) = (Nbt::String("Ann".into()), Nbt::String("Bob".into()));
    let text = Component::text("hello");
    let (written, said) = decorate(&ChatTypeRef::Registry(0), &types, text, Some(&ann), Some(&bob));
    [written, said].map(|c| plain_string(&c, &words()))
}

#[test]
fn a_message_is_said_by_the_narration_of_its_type() {
    assert_eq!(both("minecraft:chat", None), ["<Ann> hello", "Ann says hello"]);
    assert_eq!(both("minecraft:say_command", None), ["[Ann] hello", "Ann says hello"]);
    // The one who whispers hears its own name, not that of the target.
    assert_eq!(both("minecraft:msg_command_outgoing", None), ["To Bob: hello", "Ann says hello"]);
    assert_eq!(both("minecraft:emote_command", None), ["* Ann hello", "* Ann hello"]);
}

#[test]
fn the_type_of_the_server_wins() {
    let compound = |v: Vec<(&str, Nbt)>| Nbt::Compound(v.into_iter().map(|(k, v)| (k.to_owned(), v)).collect());
    let texts = |v: &[&str]| Nbt::List(v.iter().map(|s| Nbt::String((*s).into())).collect());
    let half = |key: &str, params: &[&str]| {
        compound(vec![("translation_key", Nbt::String(key.into())), ("parameters", texts(params))])
    };
    let whole = compound(vec![
        ("chat", half("chat.type.text", &["sender", "content"])),
        ("narration", half("hall", &["target", "content"])),
    ]);
    assert_eq!(both("x:hall", Some(&whole)), ["<Ann> hello", "hello, to Bob"]);
}

#[test]
fn a_message_changed_filtered_or_refused_is_said_as_it_is_shown() {
    let mut m = PlayerChat {
        global_index: 0,
        sender: 0x4101,
        session_index: 0,
        signature: None,
        content: "hello".into(),
        timestamp_ms: 0,
        salt: 0,
        last_seen: Vec::new(),
        unsigned: Some(Nbt::String("HELLO".into())),
        filter: (0, Vec::new()),
        chat_type: ChatTypeRef::Registry(0),
        sender_name: Some(Nbt::String("Ann".into())),
        target_name: None,
    };
    let types = [chat_type("minecraft:chat", None)];
    let told = |m: &PlayerChat, v| {
        let line = player_message(m, &types, v, true, 0).0.expect("shown");
        (line.tag == ChatTag::Error, plain_string(&line.told, &words()))
    };
    let accepted = Verdict::Accepted { signed: false };
    assert_eq!(told(&m, accepted), (false, "Ann says HELLO".into()));
    // Only secure chat: what the player signed is shown, and it is what is said.
    let signed = Verdict::Accepted { signed: true };
    let line = crate::chat::message_line(&m, &types, signed, (true, true), 0).0.expect("shown");
    let texts = [&line.component, &line.told].map(|c| plain_string(c, &words()));
    assert_eq!(texts, ["<Ann> hello", "Ann says hello"]);
    m.filter = (2, vec![0b11]);
    assert_eq!(told(&m, accepted), (false, "Ann says ##llo".into()));
    assert_eq!(told(&m, Verdict::Rejected), (true, "Ann says refused".into()));
}

/// Type sent with the message instead of an index: its "narration" half too is kept.
#[test]
fn a_type_sent_with_its_message_is_said_by_its_narration() {
    use rc_proto::varint::write_varint;
    let mut w = Vec::new();
    let text = |w: &mut Vec<u8>, s: &str| {
        w.push(8);
        w.extend_from_slice(&(s.len() as u16).to_be_bytes());
        w.extend_from_slice(s.as_bytes());
    };
    text(&mut w, "hello");
    write_varint(&mut w, 0);
    for (key, params) in [("chat.type.text", [0, 2]), ("hall", [1, 2])] {
        rc_proto::write_str(&mut w, key);
        write_varint(&mut w, 2);
        params.into_iter().for_each(|p| write_varint(&mut w, p));
        w.extend_from_slice(&[10, 0]); // empty style
    }
    text(&mut w, "Ann");
    w.push(1);
    text(&mut w, "Bob");
    let (message, kind, sender, target) =
        rc_packets::play::read_disguised_chat(&mut rc_proto::Reader::new(&w)).expect("read");
    let content = message.as_ref().and_then(rc_text::from_nbt).expect("text");
    let (written, said) = decorate(&kind, &[], content, sender.as_ref(), target.as_ref());
    assert_eq!([written, said].map(|c| plain_string(&c, &words())), ["<Ann> hello", "hello, to Bob"]);
}
