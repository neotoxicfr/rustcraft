//! Players who come by the network in a scene of `compare_probe`: the login and the configuration are
//! those of a real connection (`lan::conn`), then their packets pass from hand to hand, so that nothing
//! depends on the machine. Same client as on the official side (`rc_client::scripted`).

use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender};
use rc_client::scripted::Player;
use rc_net::{FrameDecoder, FrameEncoder};

use crate::lan::conn;
use crate::server::Server;

/// Anti-hang guard of a login.
const LIMIT: Duration = Duration::from_secs(120);

/// The world open to guests, and those who are there, in the order in which they came.
#[derive(Default)]
pub(crate) struct Guests {
    door: Option<(Arc<conn::Shared>, Sender<conn::Joined>)>,
    list: Vec<Guest>,
}

struct Guest {
    name: String,
    player: Player,
    /// Lines of its packets not yet in the record.
    lines: String,
    to_server: Sender<Vec<u8>>,
    from_server: Receiver<Vec<u8>>,
    enc: FrameEncoder,
    dec: FrameDecoder,
}

impl Guests {
    /// `guest NAME WORDS`: a guest comes, does what its client understands or leaves.
    pub(crate) fn play(&mut self, s: &mut Server, line: &str) -> Result<(), String> {
        let mut words = line.splitn(3, char::is_whitespace).skip(1);
        let (Some(name), Some(what)) = (words.next(), words.next().map(str::trim)) else {
            return Err("guest NAME join, leave or what it does expected".into());
        };
        let there = self.list.iter().position(|g| g.name == name);
        match (what, there) {
            ("join", None) => {
                let (shared, joined) = self.door.get_or_insert_with(|| {
                    let start = crate::compare_probe::publish(s);
                    // The session identifier is drawn at random by both games.
                    let shared = Arc::new(conn::Shared { session_id: 0, authenticated: false, ..s.lan_shared() });
                    let (tx, rx) = crossbeam_channel::unbounded();
                    s.lan_open(0, shared.clone(), rx, Arc::default());
                    if let Some(l) = &mut s.lan {
                        l.epoch = start;
                    }
                    (shared, tx)
                });
                // The game draws the challenge of the login.
                crate::compare_probe::next_seed();
                let (guest, arrival) = enter(name, shared)?;
                joined.send(arrival).map_err(|e| e.to_string())?;
                self.list.push(guest);
            }
            ("join", Some(_)) => return Err("already there".into()),
            (_, None) => return Err("not there".into()),
            ("leave", Some(i)) => drop(self.list.remove(i)),
            (_, Some(i)) => self.list[i].player.act(what)?,
        }
        Ok(())
    }

    /// One tick of the clients, whose packets reach the server; before its own.
    pub(crate) fn act(&mut self) -> Result<(), String> {
        let mut packet = Vec::new();
        for g in &mut self.list {
            let (lines, bytes) = g.player.tick()?;
            g.lines.push_str(&lines);
            g.dec.push(&bytes);
            while g.dec.next_packet(&mut packet).map_err(|e| e.to_string())? {
                // A guest the server has let go of talks to nobody.
                let _ = g.to_server.send(std::mem::take(&mut packet));
            }
        }
        Ok(())
    }

    /// The clients read what the server has sent; writes the packets of the tick, both ways.
    pub(crate) fn receive(&mut self, tick: u32, out: &mut String) -> Result<(), String> {
        for g in &mut self.list {
            let mut bytes = Vec::new();
            for p in g.from_server.try_iter().filter(|p| *p != conn::MARK) {
                g.enc.encode(&p, &mut bytes).map_err(|e| e.to_string())?;
            }
            g.lines.push_str(&g.player.receive(&bytes)?);
            for line in g.lines.lines() {
                out.push_str(&format!("{tick} n {} {line}\n", g.name));
            }
            g.lines.clear();
        }
        Ok(())
    }
}

/// The login and the configuration, the world standing still; then the ends of the connection held
/// here. The player comes into the world with the next tick.
fn enter(name: &str, shared: &Arc<conn::Shared>) -> Result<(Guest, conn::Joined), String> {
    let told = |e: std::io::Error| e.to_string();
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(told)?;
    let mut wire = TcpStream::connect(listener.local_addr().map_err(told)?).map_err(told)?;
    let (server_end, _) = listener.accept().map_err(told)?;
    wire.set_read_timeout(Some(Duration::from_millis(5))).map_err(told)?;
    let (tx, arrived) = crossbeam_channel::unbounded();
    let data = shared.data.clone();
    let shared = shared.clone();
    // The scene's clock stands still meanwhile: no keep-alive.
    let served = std::thread::spawn(move || conn::handle(server_end, &shared, &tx, LIMIT, LIMIT));
    let mut player = Player::new(name, &data)?;
    let (mut lines, mut buffer, started) = (String::new(), vec![0; 1 << 16], Instant::now());
    let arrival = loop {
        let (sent, bytes) = player.tick()?;
        lines.push_str(&sent);
        wire.write_all(&bytes).map_err(told)?;
        if let Ok(j) = arrived.try_recv() {
            break j;
        }
        match wire.read(&mut buffer) {
            Ok(0) => return Err(format!("does not come into the world: {:?}", served.join())),
            Ok(n) => lines.push_str(&player.receive(&buffer[..n])?),
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
            Err(e) => return Err(told(e)),
        }
        if started.elapsed() > LIMIT {
            return Err("does not come into the world".into());
        }
    };
    let (out, from_server) = crossbeam_channel::unbounded();
    let (to_server, inp) = crossbeam_channel::unbounded();
    let (mut enc, mut dec) = (FrameEncoder::new(), FrameDecoder::new());
    enc.set_compression(conn::COMPRESSION);
    dec.set_compression(conn::COMPRESSION);
    let guest = Guest { name: name.into(), player, lines, to_server, from_server, enc, dec };
    Ok((guest, conn::Joined { out, inp, ..arrival }))
}
