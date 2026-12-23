//! Chat lines held while the account's block list is being read: the network thread goes on with
//! the other packets, and the lines come out as if it had waited.

use std::cell::Cell;

use rc_proto_v777::players::{InfoEntry, InfoUpdate, action};

use super::*;
use crate::chat_verify::Verdict;
use crate::link::Sink;

thread_local! {
    /// Block list settled, for the test of the current thread.
    static SETTLED: Cell<bool> = const { Cell::new(false) };
}

/// One play session on an in-memory link, the block list being read.
struct Bench<'a> {
    conn: Connection<'a>,
    out: Emit<'a>,
    link: &'a Link,
    events: &'a crossbeam_channel::Receiver<Event>,
    sent: &'a crossbeam_channel::Receiver<Vec<u8>>,
    next_index: i32,
}

impl Bench<'_> {
    fn packet(&mut self, id: i32, body: impl FnOnce(&mut Vec<u8>)) {
        let mut packet = Vec::new();
        write_varint(&mut packet, id);
        body(&mut packet);
        let flow = self.conn.handle(&packet, &mut self.out, &mut FrameDecoder::new(), &mut None).expect("packet read");
        assert_eq!(flow, Flow::Next);
    }

    fn system(&mut self, text: &str) {
        self.packet(self.link.ids.system_chat, |w| {
            nbt_text(w, text);
            false.encode(w);
        });
    }

    /// Unsigned message of a player of the list.
    fn player(&mut self, sender: u128, text: &str) {
        let index = self.next_index;
        self.next_index += 1;
        self.packet(self.link.ids.player_chat, |w| {
            write_varint(w, index);
            sender.encode(w);
            write_varint(w, 0);
            false.encode(w);
            rc_proto::write_str(w, text);
            0i64.encode(w);
            0i64.encode(w);
            write_varint(w, 0); // last seen
            false.encode(w);
            write_varint(w, 0); // not filtered
            write_varint(w, 1); // first chat type
            nbt_text(w, "Somebody");
            false.encode(w);
        });
    }

    /// Signed and verified message of another player, as `player_chat` hands it over.
    fn signed(&mut self, text: &str, signature: crate::signing::Sig) {
        let message = play::PlayerChat {
            global_index: 0,
            sender: 0xA1,
            session_index: 0,
            signature: Some(Box::new(signature)),
            content: text.into(),
            timestamp_ms: 0,
            salt: 0,
            last_seen: Vec::new(),
            unsigned: None,
            filter: (0, Vec::new()),
            chat_type: play::ChatTypeRef::Registry(0),
            sender_name: None,
            target_name: None,
        };
        let line = ChatLine::Player(Box::new(message), Verdict::Accepted { signed: true }, 0);
        assert_eq!(self.conn.chat_line(line, &mut self.out).expect("line"), Flow::Next);
    }

    /// What came out since the last call.
    fn shown(&self) -> Vec<String> {
        self.events
            .try_iter()
            .filter(|e| !matches!(e, Event::ChatNarration(_)))
            .map(|e| match e {
                Event::Chat { component, .. } => format!("chat {}", last_text(&component)),
                Event::DeleteChat(_) => "deleted".into(),
                Event::ChatSignature(_) => "signature".into(),
                Event::ChatSender(_) => "sender".into(),
                Event::HeldSlot(slot) => format!("slot {slot}"),
                Event::Reconfiguring => "configuration".into(),
                _ => "other".into(),
            })
            .collect()
    }

    /// Identifiers of the packets sent since the last call.
    fn sent(&self) -> Vec<i32> {
        self.sent.try_iter().map(|p| read_varint(&mut Reader::new(&p)).expect("identifier")).collect()
    }

    fn keep_alive(&mut self) {
        self.packet(self.link.ids.keep_alive, |w| 5i64.encode(w));
    }

    fn slot(&mut self, slot: i32) {
        self.packet(self.link.ids.set_held_slot, |w| write_varint(w, slot));
    }
}

/// Text as a nameless network NBT string tag.
fn nbt_text(w: &mut Vec<u8>, s: &str) {
    w.push(8);
    w.extend_from_slice(&(s.len() as u16).to_be_bytes());
    w.extend_from_slice(s.as_bytes());
}

/// Text of a plain component, or the content (last parameter) of a decorated player message.
fn last_text(c: &rc_text::Component) -> String {
    match &c.content {
        rc_text::Content::Text(t) => t.clone(),
        rc_text::Content::Translate { with, .. } => match with.last() {
            Some(rc_text::Arg::Component(c)) => last_text(c),
            _ => String::new(),
        },
        _ => String::new(),
    }
}

fn bench(run: impl FnOnce(Bench<'_>)) {
    let Some(data) = rc_testdata::version_data() else { return };
    let ids = Ids::resolve(&data).expect("packet identifiers");
    let (sink, sent) = crossbeam_channel::unbounded();
    let names = crate::protolog::Names::new(&data);
    let link = Arc::new(Link::with_sink(Some(Sink::Memory(sink)), ids, names, Default::default()));
    let (tx, events) = crossbeam_channel::unbounded();
    let seq = Arc::new(Sequencer::new(tx, |e| matches!(e, Event::Disconnected(_))));
    let cfg = Config::default();
    let mut conn = Connection::new(&cfg, &link, &data, true, || Arc::new(Vec::new()));
    conn.phase = Phase::Play;
    link.chat_reset(1, true, false);
    let entries = [0xA1, 0xB2].map(|uuid| InfoEntry { uuid, ..Default::default() }).into();
    conn.remote.apply(&InfoUpdate { actions: action::ADD_PLAYER, entries }).expect("players");
    conn.blocklist_settled = || SETTLED.get();
    run(Bench { conn, out: Emit::new(&seq), link: &link, events: &events, sent: &sent, next_index: 0 });
}

/// Account services that do not answer: the keep-alive is answered and the rest of the game goes on
/// while a message of another player waits for the block list.
#[test]
fn the_network_thread_goes_on_while_a_line_waits() {
    bench(|mut b| {
        b.player(0xA1, "one");
        b.keep_alive();
        b.slot(3);
        assert_eq!(b.sent(), [b.link.ids.keep_alive_out]);
        assert_eq!(b.shown(), ["slot 3"]);
        SETTLED.set(true);
        b.slot(4);
        assert_eq!(b.shown(), ["chat one", "slot 4"]);
        b.player(0xA1, "two");
        assert_eq!(b.shown(), ["chat two"]);
    });
}

/// Lines keep their order behind a held one; a player blocked once the list is known never shows,
/// and one who left meanwhile was still there when they spoke.
#[test]
fn held_lines_come_out_in_order_without_the_blocked_players() {
    const BLOCKED: u128 = 0xB2;
    bench(|mut b| {
        // Nobody is guessed in this one: it needs no list.
        b.system("before");
        assert_eq!(b.shown(), ["chat before"]);
        b.player(0xA1, "one");
        b.player(BLOCKED, "blocked");
        b.system("after");
        b.conn.remote.remove(&[0xA1]);
        assert!(b.shown().is_empty());
        crate::chat::set_hidden(BLOCKED, true);
        SETTLED.set(true);
        b.slot(1);
        crate::chat::set_hidden(BLOCKED, false);
        assert_eq!(b.shown(), ["chat one", "chat after", "slot 1"]);
    });
}

/// A message deleted while it is held is shown then deleted, as if the thread had waited, and the
/// server is not told that it was seen: it would refuse the next message sent.
#[test]
fn a_held_message_can_be_deleted() {
    bench(|mut b| {
        b.signed("kept", [1; 256]);
        b.signed("gone", [2; 256]);
        b.packet(b.link.ids.delete_chat, |w| {
            write_varint(w, 0);
            w.extend_from_slice(&[2; 256]);
        });
        assert!(b.shown().is_empty());
        SETTLED.set(true);
        b.slot(1);
        let of = |text: &str| [format!("chat {text}"), "signature".into(), "sender".into()];
        let want = [of("kept").as_slice(), &of("gone"), &["deleted".into(), "slot 1".into()]].concat();
        assert_eq!(b.shown(), want);
        let update = b.link.chat.lock().unwrap().last_seen.update();
        assert_eq!((update.offset, update.signatures), (2, vec![[1; 256]]));
    });
}

/// Back to configuration: the held lines are shown and acknowledged first, like the game's
/// queue of delayed messages.
#[test]
fn leaving_the_world_shows_the_held_lines_first() {
    bench(|mut b| {
        b.signed("last", [3; 256]);
        assert!(b.shown().is_empty());
        b.packet(b.link.ids.start_configuration, |_| {});
        assert_eq!(b.shown(), ["chat last", "signature", "sender", "configuration"]);
        assert_eq!(b.sent(), [b.link.ids.chat_ack, b.link.ids.configuration_acknowledged]);
    });
}

/// A server that floods the chat meanwhile does not fill the memory.
#[test]
fn held_lines_are_bounded() {
    bench(|mut b| {
        for _ in 0..HELD_CHAT_MAX {
            assert!(b.shown().is_empty());
            b.player(0xA1, "spam");
        }
        assert_eq!(b.shown().len(), HELD_CHAT_MAX);
        assert!(b.conn.held_chat.is_empty());
    });
}
