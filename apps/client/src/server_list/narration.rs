//! What the narrator reads of the server screens (`docs/specs/narrator.md` § 7).

use super::*;
use crate::narrator::{Part, Reader};
use crate::widgets::text_of;

pub(super) fn next_opening() -> u32 {
    static OPENINGS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    OPENINGS.fetch_add(1, Ordering::Relaxed)
}

/// A LAN world: "LAN World" and its message.
fn lan_world(motd: &str, lang: &rc_text::Lang) -> String {
    format!("{} {motd}", tr(lang, "lanServer.title", &[]))
}

/// A server: its name, then what its row shows.
fn server(row: &Row, lang: &rc_text::Lang) -> String {
    let t = |key: &str, args: &[String]| tr(lang, key, args);
    let motd = |s: &Status| t("multiplayer.status.motd.narration", &[rc_text::plain_string(&s.motd, lang)]);
    let mut pieces = vec![t("narrator.select", std::slice::from_ref(&row.entry.name))];
    match &row.ping {
        Ping::Initial | Ping::Pinging | Ping::NoPong(_) => pieces.push(t("multiplayer.status.pinging", &[])),
        Ping::Failed(_) => pieces.push(t("multiplayer.status.no_connection", &[])),
        Ping::Done(s) if !s.compatible => pieces.extend([
            t("multiplayer.status.incompatible", &[]),
            t("multiplayer.status.version.narration", std::slice::from_ref(&s.version)),
            motd(s),
        ]),
        Ping::Done(s) => {
            pieces.push(t("multiplayer.status.online", &[]));
            pieces.push(t("multiplayer.status.ping.narration", &[s.latency.to_string()]));
            pieces.push(motd(s));
            if let Some((online, max)) = s.players {
                pieces.push(t("multiplayer.status.player_count.narration", &[online.to_string(), max.to_string()]));
                let names: Vec<String> = s.sample.iter().map(|l| text_of(&sample_line_shown(l, lang))).collect();
                pieces.push(names.join(", "));
            }
        }
    }
    pieces.join(". ")
}

impl Multiplayer {
    pub(crate) fn narrate(&self, out: &mut Reader<'_>) {
        out.title(&[&text_of(&self.title)]);
        self.panel.narrate_with(out, true, &|i, out| {
            let (n, lang) = (self.rows.len(), out.lang);
            let text = match i {
                _ if i < n => server(&self.rows[i], lang),
                _ if i == n => tr(lang, "lanServer.scanning", &[]),
                _ => match self.lan_worlds.get(i - n - 1) {
                    Some((motd, _)) => tr(lang, "narrator.select", &[lan_world(motd, lang)]),
                    None => return,
                },
            };
            out.add(Part::Title, text);
        });
    }

    /// Texts for the LAN worlds found since the last call whose row is on screen.
    pub(crate) fn worlds_found(&mut self, gui: &Gui) -> Vec<String> {
        let found = std::mem::take(&mut self.found);
        let Some(l) = &self.panel.list else { return Vec::new() };
        let text = |address: String| {
            let i = self.lan_worlds.iter().position(|w| w.1 == address)?;
            let (_, y, _, h) = l.entry_rect(self.rows.len() + 1 + i)?;
            let text = lan_world(&self.lan_worlds[i].0, &gui.lang);
            (y + h >= l.y && y <= l.y + l.h).then(|| tr(&gui.lang, "multiplayer.lan.server_found", &[text]))
        };
        found.into_iter().filter_map(text).collect()
    }
}

impl EditServer {
    pub(crate) fn narrate(&mut self, out: &mut Reader<'_>) {
        let next = match self.entry.pack_status {
            PackStatus::Enabled => PackStatus::Disabled,
            PackStatus::Disabled => PackStatus::Prompt,
            PackStatus::Prompt => PackStatus::Enabled,
        };
        if let Some(w) = self.panel.get_mut(PACK) {
            w.say(|s| s.next = Some(pack_label(out.lang, next)));
        }
        out.title(&[&text_of(&self.title)]);
        self.panel.narrate(out, true);
    }
}

impl DirectJoin {
    pub(crate) fn narrate(&self, out: &mut Reader<'_>) {
        out.title(&[&text_of(&self.title)]);
        self.panel.narrate(out, true);
    }
}

impl Column {
    /// Title, message and warning if any, then the buttons.
    pub(crate) fn narrate(&self, out: &mut Reader<'_>) {
        let texts = [Some(&self.title), Some(&self.message), self.warning.as_ref()];
        let texts: Vec<String> = texts.into_iter().flatten().map(|c| rc_text::plain_string(c, out.lang)).collect();
        out.title(&texts.iter().map(String::as_str).collect::<Vec<_>>());
        self.panel.narrate(out, true);
    }
}

#[cfg(test)]
pub(crate) mod tests_support {
    use super::*;

    /// A server named "Server" that did not answer yet, or that answered: of this version or not,
    /// with its message "Hello", 2 players out of 20 and a ping of 45 ms.
    pub(crate) fn told_server(lang: &rc_text::Lang, answer: Option<bool>) -> String {
        let mut row = Row::new(ServerEntry::new("Server", "example.test"));
        if let Some(compatible) = answer {
            row.set_ping(Ping::Done(Box::new(super::Status {
                motd: Component::text("Hello"),
                players: Some((2, 20)),
                sample: vec!["Ann".into(), "Bob".into()],
                version: "1.0".into(),
                compatible,
                latency: 45,
            })));
        }
        server(&row, lang)
    }

    pub(crate) fn told_unreachable(lang: &rc_text::Lang) -> String {
        let mut row = Row::new(ServerEntry::new("Server", "example.test"));
        row.set_ping(Ping::Failed("multiplayer.status.cannot_connect"));
        server(&row, lang)
    }

    impl Multiplayer {
        /// A world of the local network answers.
        pub(crate) fn find_world(&mut self, motd: &str, address: &str) {
            self.lan_worlds.push((motd.to_owned(), address.to_owned()));
            self.found.push(address.to_owned());
        }
    }
}
