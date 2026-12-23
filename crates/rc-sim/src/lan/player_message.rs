//! Messages of the players (chat, `say`, `me`, `msg`, `teammsg`). The host's own client is handed the
//! line and what the narrator says of it; a guest gets the packet a server sends, with the chat type,
//! the names and the text, and makes both itself (`docs/specs/chat.md` § 1.2 to 1.4).

use rc_client::Event;
use rc_proto::varint::write_varint;
use rc_proto::{Encode, write_str};
use rc_text::Component;

use super::encode::{EncState, pk, text};
use crate::server::Server;

pub(crate) struct PlayerMessage<'a> {
    /// Entry of the `chat_type` registry.
    pub kind: &'static str,
    /// Profile of the player who typed it (`None`: a command block, a function, the server).
    pub sender: Option<u128>,
    pub name: Component,
    /// Player whispered to, or team.
    pub target: Option<Component>,
    /// Text as typed, then with its selectors replaced.
    pub typed: &'a str,
    pub content: Component,
    /// The whole line, as the chat type decorates it.
    pub line: Component,
}

impl Server {
    /// Message broadcast to every player in game.
    pub(crate) fn send_message(&self, m: &PlayerMessage<'_>) {
        if let Some(l) = &self.lan {
            for (i, g) in l.guests.iter().enumerate() {
                if g.joined || Some(i) == l.active {
                    let _ = g.out.send(self.message_packet(&mut g.enc.borrow_mut(), m));
                }
            }
        }
        self.host_reads(m);
    }

    /// Message to the current player only.
    pub(crate) fn send_message_to_current(&self, m: &PlayerMessage<'_>) {
        match self.lan.as_ref().and_then(|l| l.active.map(|i| &l.guests[i])) {
            Some(g) => {
                let _ = g.out.send(self.message_packet(&mut g.enc.borrow_mut(), m));
            }
            None => self.host_reads(m),
        }
    }

    fn host_reads(&self, m: &PlayerMessage<'_>) {
        // An emote is said as it is written, the rest as "<sender> says <text>".
        let told = if m.kind == "minecraft:emote_command" {
            m.line.clone()
        } else {
            crate::tr!("chat.type.text.narrate", m.name.clone(), m.content.clone())
        };
        let _ = self.peer.send(Event::Chat { component: Box::new(m.line.clone()), tag: self.chat_tag_from(m.sender) });
        let _ = self.peer.send(Event::ChatNarration(Box::new(told)));
    }

    /// Unsigned message of a player, numbered for this connection, or a message without a player.
    fn message_packet(&self, st: &mut EncState, m: &PlayerMessage<'_>) -> Vec<u8> {
        let ids = self.peer.ids();
        let kind = self.regs.entries("minecraft:chat_type").iter().position(|n| n == m.kind).unwrap_or(0);
        let bound = |w: &mut Vec<u8>| {
            write_varint(w, kind as i32 + 1);
            text(w, &m.name);
            opt_text(w, m.target.as_ref());
        };
        let Some(sender) = m.sender else {
            return pk(ids.disguised_chat, |w| {
                text(w, &m.content);
                bound(w);
            });
        };
        let index = st.next_message;
        st.next_message += 1;
        pk(ids.player_chat, |w| {
            write_varint(w, index);
            sender.encode(w);
            write_varint(w, 0); // place in the sender's chain: none
            false.encode(w); // signature
            write_str(w, m.typed);
            rc_client::signing::now_ms().encode(w);
            0i64.encode(w); // salt
            write_varint(w, 0); // messages seen
            opt_text(w, Some(&m.content).filter(|c| **c != Component::text(m.typed)));
            write_varint(w, 0); // nothing filtered
            bound(w);
        })
    }
}

fn opt_text(w: &mut Vec<u8>, c: Option<&Component>) {
    c.is_some().encode(w);
    if let Some(c) = c {
        text(w, c);
    }
}
