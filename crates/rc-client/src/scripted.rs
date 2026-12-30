//! A player of the scenes which compare Rustcraft with the official game (`tools/compare/README.md`):
//! our own connection, driven packet by packet by a server which plays tick by tick, without
//! socket, thread or clock, so that two runs send and receive the same bytes. Rustcraft's side of a
//! scene calls it directly, the official one through `examples/scripted.rs`. The client delivered
//! does not use it.

use std::fmt::Write;
use std::sync::OnceLock;

use crossbeam_channel::Receiver;
use hashbrown::{HashMap, HashSet};
use rc_data::Bound;
use rc_net::FrameEncoder;
use rc_proto_v777::play::relative;

use super::*;
use crate::link::Sink;
use crate::sync::PositionSync;

/// Our connection without a socket, and what comes out of it.
struct Wired {
    conn: Connection<'static>,
    out: Emit<'static>,
    events: Receiver<Event>,
    sent: Receiver<Vec<u8>>,
    dec: FrameDecoder,
}

/// A clock which stands still: the rate of chunks asked of the server comes from the time spent.
fn still() -> Instant {
    static START: OnceLock<Instant> = OnceLock::new();
    *START.get_or_init(Instant::now)
}

impl Wired {
    /// What the connection borrows is never freed: a scene has a few players, and its program ends.
    fn new(name: &str, data: &Arc<VersionData>) -> Result<Wired, String> {
        let data: &'static VersionData = Box::leak(Box::new(data.clone()));
        let cfg = Config { host: "127.0.0.1".into(), port: 25565, name: name.into(), ..Default::default() };
        let (tx, sent) = crossbeam_channel::unbounded();
        let names = crate::protolog::Names::new(data);
        let ids = Ids::resolve(data).map_err(|e| e.to_string())?;
        let link = Arc::new(Link::with_sink(Some(Sink::Memory(tx)), ids, names, Default::default()));
        let (tx, events) = crossbeam_channel::unbounded();
        let seq = Arc::new(Sequencer::new(tx, |e| matches!(e, Event::Disconnected(_))));
        let mut conn = Connection::new(Box::leak(Box::new(cfg)), Box::leak(Box::new(link)), data, true, Arc::default);
        (conn.now, conn.batch_start) = (still, still());
        Ok(Wired { conn, out: Emit::new(Box::leak(Box::new(seq))), events, sent, dec: FrameDecoder::new() })
    }

    fn phase(&self) -> rc_data::Phase {
        match self.conn.phase {
            Phase::Login => rc_data::Phase::Login,
            Phase::Configuration => rc_data::Phase::Configuration,
            Phase::Play => rc_data::Phase::Play,
        }
    }

    fn read(&mut self, packet: &[u8]) -> Result<Flow, String> {
        self.conn.handle(packet, &mut self.out, &mut self.dec, &mut None).map_err(|e| e.to_string())
    }
}

/// Names of the packets, without their `minecraft:`.
struct Names(HashMap<(rc_data::Phase, Bound, i32), String>);

impl Names {
    fn new(data: &VersionData) -> Names {
        let short = |n: &str| n.strip_prefix("minecraft:").unwrap_or(n).to_owned();
        Names(data.packets.iter().map(|p| ((p.phase, p.bound, p.id), short(&p.name))).collect())
    }

    /// A packet as a record writes it: way, phase, name, identifier and body.
    fn line(&self, phase: rc_data::Phase, bound: Bound, packet: &[u8]) -> String {
        let name = packet_id(packet).and_then(|id| self.0.get(&(phase, bound, id))).map_or("?", String::as_str);
        let way = if bound == Bound::ToClient { '<' } else { '>' };
        let mut line = format!("{way} {} {name} ", phase.report_key());
        packet.iter().for_each(|b| _ = write!(line, "{b:02x}"));
        line.push('\n');
        line
    }
}

fn packet_id(packet: &[u8]) -> Option<i32> {
    read_varint(&mut Reader::new(packet)).ok()
}

/// A player who comes by the network and does what the lines of a scene say.
pub struct Player {
    wired: Wired,
    names: Names,
    enc: FrameEncoder,
    /// Phase of the next packet sent.
    sending: rc_data::Phase,
    /// The server has ended the session.
    gone: bool,
    in_world: bool,
    positioned: bool,
    chunks: HashSet<(i32, i32)>,
    pos: [f64; 3],
    yaw: f32,
    pitch: f32,
    /// Blocks a tick.
    walk: [f64; 3],
    on_ground: bool,
    keys: u8,
    keys_sent: u8,
    sprint: bool,
    sprint_sent: bool,
    sync: PositionSync,
}

impl Player {
    pub fn new(name: &str, data: &Arc<VersionData>) -> Result<Player, String> {
        let wired = Wired::new(name, data)?;
        wired.conn.greet().map_err(|e| e.to_string())?;
        Ok(Player {
            wired,
            names: Names::new(data),
            enc: FrameEncoder::new(),
            sending: rc_data::Phase::Handshake,
            gone: false,
            in_world: false,
            positioned: false,
            chunks: HashSet::new(),
            pos: [0.0; 3],
            yaw: 0.0,
            pitch: 0.0,
            walk: [0.0; 3],
            on_ground: true,
            keys: 0,
            keys_sent: 0,
            sprint: false,
            sprint_sent: false,
            sync: PositionSync::default(),
        })
    }

    /// Reads what the server has sent, answers what the connection answers by itself; gives the
    /// packets received, a line each. The answers go out with the next [`Self::tick`].
    pub fn receive(&mut self, bytes: &[u8]) -> Result<String, String> {
        self.wired.dec.push(bytes);
        let (mut lines, mut packet) = (String::new(), Vec::new());
        while !self.gone && self.wired.dec.next_packet(&mut packet).map_err(|e| e.to_string())? {
            let phase = self.wired.phase();
            let line = self.names.line(phase, Bound::ToClient, &packet);
            lines.push_str(&line);
            if phase == rc_data::Phase::Login && packet_id(&packet) == Some(self.wired.conn.link.ids.login_compression)
            {
                self.enc.set_compression(read_varint(&mut Reader::new(&packet[1..])).map_err(|e| e.to_string())?);
            }
            let short = |line: &str| line.chars().take(200).collect::<String>();
            self.gone = self.wired.read(&packet).map_err(|e| format!("{e}: {}", short(&line)))? != Flow::Next;
            for e in self.wired.events.try_iter().collect::<Vec<_>>() {
                self.on_event(e);
            }
        }
        Ok(lines)
    }

    fn on_event(&mut self, e: Event) {
        match e {
            Event::Bundle(all) => all.into_iter().for_each(|e| self.on_event(e)),
            Event::Joined { .. } | Event::Respawn { .. } => {
                self.in_world = true;
                self.chunks.clear();
                self.wired.conn.link.expect_load();
            }
            Event::Chunk(c) => _ = self.chunks.insert((c.x, c.z)),
            Event::ForgetChunk { x, z } => _ = self.chunks.remove(&(x, z)),
            Event::Teleport(p) => {
                let kept = |flag: i32| p.relative & flag != 0;
                for (i, flag) in [relative::X, relative::Y, relative::Z].into_iter().enumerate() {
                    self.pos[i] = p.pos[i] + if kept(flag) { self.pos[i] } else { 0.0 };
                }
                self.yaw = p.yaw + if kept(relative::YAW) { self.yaw } else { 0.0 };
                self.pitch = (p.pitch + if kept(relative::PITCH) { self.pitch } else { 0.0 }).clamp(-90.0, 90.0);
                self.positioned = true;
                let _ = self.wired.conn.link.send_accept_teleport(p.id, self.pos, self.yaw, self.pitch);
            }
            _ => {}
        }
    }

    /// One tick of the client; gives the packets sent since the last one, a line each, and their
    /// bytes. Before the player is in a world, only what the connection answers.
    pub fn tick(&mut self) -> Result<(String, Vec<u8>), String> {
        if self.in_world && !self.gone {
            self.world_tick().map_err(|e| e.to_string())?;
        }
        let (mut lines, mut wire) = (String::new(), Vec::new());
        for p in self.wired.sent.try_iter() {
            lines.push_str(&self.names.line(self.sending, Bound::ToServer, &p));
            self.enc.encode(&p, &mut wire).map_err(|e| e.to_string())?;
            let ids = &self.wired.conn.link.ids;
            let turns = [
                (rc_data::Phase::Handshake, ids.intention, rc_data::Phase::Login),
                (rc_data::Phase::Login, ids.login_acknowledged, rc_data::Phase::Configuration),
                (rc_data::Phase::Configuration, ids.cfg_finish_out, rc_data::Phase::Play),
                (rc_data::Phase::Play, ids.configuration_acknowledged, rc_data::Phase::Configuration),
            ];
            if let Some(t) = turns.iter().find(|t| t.0 == self.sending && packet_id(&p) == Some(t.1)) {
                self.sending = t.2;
            }
        }
        Ok((lines, wire))
    }

    /// Like the game's client: nothing of the player before its world is shown, the end of the tick
    /// in any case.
    fn world_tick(&mut self) -> std::io::Result<()> {
        let link = self.wired.conn.link;
        let chunk = (self.pos[0].floor() as i32 >> 4, self.pos[2].floor() as i32 >> 4);
        if self.positioned && self.chunks.contains(&chunk) {
            link.send_player_loaded()?;
        }
        if link.is_loaded() {
            for i in 0..3 {
                self.pos[i] += self.walk[i];
            }
            if self.keys != self.keys_sent {
                link.send_input(self.keys)?;
                self.keys_sent = self.keys;
            }
            if self.sprint != self.sprint_sent {
                link.send_player_command(if self.sprint { 1 } else { 2 })?;
                self.sprint_sent = self.sprint;
            }
            if let Some(m) = self.sync.tick(self.pos, self.yaw, self.pitch, self.on_ground, false) {
                link.send_move(m, self.on_ground, false)?;
            }
        }
        link.send_tick_end()
    }

    /// Takes in what the player does from the next tick on: `walk DX DY DZ` (blocks a tick; nothing
    /// holds the player back), `ground 0` or `ground 1` (whether it says it stands on something: going
    /// up as it stops doing so is a jump), `look YAW PITCH`, `keys N` (`Link::send_input`), `sprint 1`
    /// or `sprint 0` (told, its walk is not changed).
    pub fn act(&mut self, line: &str) -> Result<(), String> {
        let words: Vec<&str> = line.split_whitespace().collect();
        let numbers: Option<Vec<f64>> = words.iter().skip(1).map(|w| w.parse().ok()).collect();
        match (words.first().copied(), numbers.as_deref()) {
            (Some("walk"), Some(&[x, y, z])) => self.walk = [x, y, z],
            (Some("look"), Some(&[yaw, pitch])) => (self.yaw, self.pitch) = (yaw as f32, pitch as f32),
            (Some("keys"), Some(&[keys])) if (0.0..256.0).contains(&keys) => self.keys = keys as u8,
            (Some("sprint"), Some(&[on])) if on == 0.0 || on == 1.0 => self.sprint = on == 1.0,
            (Some("ground"), Some(&[on])) if on == 0.0 || on == 1.0 => self.on_ground = on == 1.0,
            _ => return Err(format!("{line}: walk DX DY DZ, ground 0/1, look YAW PITCH, keys N or sprint 0/1 expected")),
        }
        Ok(())
    }
}

/// Writes the fields of the packets of a record on the lines `wanted` (from 1), as our
/// client reads them: `LINE<tab>FIELD<tab>VALUE`. Only what the server sends has fields; a packet our
/// client ignores has none.
pub fn write_fields(
    record: &str,
    wanted: impl Fn(usize) -> bool,
    data: &Arc<VersionData>,
    out: &mut impl std::io::Write,
) -> Result<(), String> {
    // What a packet means depends on those before it: registries, heights of the worlds...
    let mut players: HashMap<&str, Wired> = HashMap::new();
    for (i, line) in record.lines().enumerate() {
        let words: Vec<&str> = line.split(' ').collect();
        let &[_, "n", name, "<", _, kind, hex] = &words[..] else { continue };
        let failed = |e: String| format!("line {}, {kind}: {e}", i + 1);
        let packet = bytes(hex).ok_or_else(|| failed("not a packet".into()))?;
        if !players.contains_key(name) {
            players.insert(name, Wired::new(name, data)?);
        }
        let player = players.get_mut(name).ok_or("no player")?;
        // Each packet of a bundle is read alone.
        let events = if kind == "bundle_delimiter" {
            Vec::new()
        } else {
            player.read(&packet).map_err(failed)?;
            player.events.try_iter().collect()
        };
        player.sent.try_iter().for_each(drop);
        if wanted(i + 1) {
            for e in &events {
                fields(&format!("{e:#?}"), |path, value| writeln!(out, "{}\t{path}\t{value}", i + 1))
                    .map_err(|e| e.to_string())?;
            }
        }
    }
    out.flush().map_err(|e| e.to_string())
}

fn bytes(hex: &str) -> Option<Vec<u8>> {
    let digit = |b: u8| char::from(b).to_digit(16);
    hex.as_bytes().chunks(2).map(|c| Some((digit(c[0])? * 16 + digit(*c.get(1)?)?) as u8)).collect()
}

/// The values of a `{:#?}` text, each with its path (`login.spawn.seed`, `changes[2]`).
fn fields<E>(text: &str, mut each: impl FnMut(&str, &str) -> Result<(), E>) -> Result<(), E> {
    // Path, and rank of the next child without a name.
    let mut open: Vec<(String, usize)> = Vec::new();
    for line in text.lines() {
        let line = line.trim_start();
        let line = line.strip_suffix(',').unwrap_or(line);
        if matches!(line, "}" | "]" | ")") {
            open.pop();
            continue;
        }
        let named = |s: &str| s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
        let (name, value) = line.split_once(": ").filter(|(n, _)| named(n)).map_or((None, line), |(n, v)| (Some(n), v));
        let path = match (open.last_mut(), name) {
            (None, _) => String::new(),
            (Some((parent, _)), Some(n)) if parent.is_empty() => n.to_owned(),
            (Some((parent, _)), Some(n)) => format!("{parent}.{n}"),
            (Some((parent, rank)), None) => {
                *rank += 1;
                format!("{parent}[{}]", *rank - 1)
            }
        };
        if !value.starts_with('"') && value.ends_with(['{', '[', '(']) {
            // The variant is a value too: `Some(`, `Add(`...
            let variant = value.trim_end_matches(['{', '[', '(', ' ']);
            if !variant.is_empty() {
                each(&path, variant)?;
            }
            open.push((path, 0));
        } else {
            each(&path, value)?;
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "scripted_tests.rs"]
mod tests;
