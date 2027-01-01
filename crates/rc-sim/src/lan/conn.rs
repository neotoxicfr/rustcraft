//! LAN TCP connections (S9): handshake, status (server list), authenticated and encrypted login
//! like the game's integrated server (`auth.rs`), compression (threshold
//! 256), configuration (known packs, registries, tags), then play: one thread reads the
//! client's packets, another writes the server's.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender};
use rc_client::ids::Ids;
use rc_client::login_keys;
use rc_data::{Bound, Phase, VersionData};
use rc_net::{FrameDecoder, FrameEncoder};
use rc_proto::varint::{read_varint, write_varint};
use rc_proto::{Decode, Encode, Reader, read_str, write_str};

/// Compression threshold of the integrated server.
pub const COMPRESSION: i32 = 256;

/// Options of a connection the login puts in force, by bit.
const OPTION_ENCRYPTION: u8 = 1;
const OPTION_COMPRESSION: u8 = 2;

/// Longest address in a handshake: the one the client looked up may follow the host's name.
const HANDSHAKE_ADDRESS: usize = 1024;

/// Silence after which a connection not yet in game is dropped.
const READ_TIMEOUT: Duration = Duration::from_secs(30);

/// A login lasts 600 server ticks at most, whatever the client sent meanwhile.
const LOGIN_LIMIT: Duration = Duration::from_secs(30);

/// What the connection threads know about the open world.
pub struct Shared {
    pub data: Arc<VersionData>,
    pub ids: Ids,
    pub motd: String,
    pub max_players: usize,
    /// Connected players (host included): count and names (status sample), in order of
    /// arrival, with their choice to appear in server lists.
    pub online: AtomicUsize,
    pub names: std::sync::Mutex<Vec<(String, u128, bool)>>,
    pub synced: Vec<(String, Vec<String>)>,
    /// Where each synchronised entry comes from: its contents for a client that may not know it.
    pub contents: crate::registries::RegistryContents,
    /// Known packs asked of each guest (the current selection's); replaced by a data reload.
    pub known_packs: std::sync::Mutex<Vec<String>>,
    /// Registry tags sent during configuration; replaced by a data reload.
    pub tags: std::sync::Mutex<rc_packets::play::Tags>,
    pub stop: AtomicBool,
    /// World icon (`data:image/png;base64,…`, 64 × 64) for the status.
    pub icon: Option<String>,
    /// The guests' accounts are asked for and their connections encrypted, as in a world opened to
    /// the local network; not in the scenes compared with an official server in offline mode.
    pub authenticated: bool,
    /// Host profile (name, UUID).
    pub host: (String, u128),
    /// Last status built and its time.
    pub status: std::sync::Mutex<Option<(std::time::Instant, String)>>,
    /// Enabled features of the world (`enabled_features`), sent at configuration.
    pub features: Vec<String>,
    /// Session identifier closing every login of this opening: the game draws one at random for
    /// the integrated server's connections, which the host's own connection keeps alive for the
    /// whole session.
    pub session_id: u128,
}

/// A random identifier (version 4 UUID layout, like the game's draw).
pub(crate) fn random_session_id() -> u128 {
    let mut b = [0u8; 16];
    let _ = getrandom::fill(&mut b);
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    u128::from_be_bytes(b)
}

/// Body of the login's last packet, as the game reads it: the profile (UUID, name, properties),
/// then the session identifier and the options it puts in force. Without them an official client reads
/// past the end of the packet and drops the connection before the configuration.
pub(crate) fn write_login_finished(w: &mut Vec<u8>, profile: &super::auth::Profile, session_id: u128) {
    profile.uuid.encode(w);
    write_str(w, &profile.name);
    super::encode::properties(w, &profile.properties);
    session_id.encode(w);
    w.push(OPTION_COMPRESSION);
}

/// Player arrived in game, passed to the server.
pub struct Joined {
    pub name: String,
    pub uuid: u128,
    /// Properties of the verified profile (signed skin); empty offline.
    pub properties: Vec<rc_packets::players::Property>,
    /// Smoothed latency (ms) measured during the configuration.
    pub latency: i32,
    pub info: rc_packets::play::ClientInformation,
    /// Server packets (identifier + body) to the client.
    pub out: Sender<Vec<u8>>,
    /// Client packets (identifier + body); closed on disconnection.
    pub inp: Receiver<Vec<u8>>,
}

fn pid(data: &VersionData, phase: Phase, bound: Bound, name: &str) -> i32 {
    data.packet_id(phase, bound, &format!("minecraft:{name}")).unwrap_or(-1)
}

/// Listens on `port` (all interfaces, like the game); one thread per connection.
pub fn listen(port: u16, sh: Arc<Shared>, joined: Sender<Joined>) -> std::io::Result<u16> {
    let l = TcpListener::bind((super::announce::bind_addr(), port))?;
    let port = l.local_addr()?.port();
    l.set_nonblocking(true)?;
    std::thread::Builder::new().name("lan-listen".into()).spawn(move || {
        while !sh.stop.load(Ordering::Acquire) {
            match l.accept() {
                Ok((s, addr)) => {
                    let (sh, joined) = (sh.clone(), joined.clone());
                    let _ = std::thread::Builder::new().name("lan-connection".into()).spawn(move || {
                        if let Err(e) = handle(s, &sh, &joined, LOGIN_LIMIT, super::KEEP_ALIVE) {
                            eprintln!("lan: {addr}: {e}");
                        }
                    });
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
                Err(e) => {
                    eprintln!("lan: listen: {e}");
                    std::thread::sleep(std::time::Duration::from_millis(200));
                }
            }
        }
    })?;
    Ok(port)
}

/// What ends a connection not yet in game.
enum Limit {
    /// Its silence alone (the socket's own timeout).
    Silence,
    /// The end of the login, whatever the client sends.
    Login(Instant),
    /// The keep-alive of the configuration.
    Configuration(KeepAlive),
}

/// Keep-alive of the configuration, the game's: a challenge every `every`, the connection cut
/// when the previous one is still unanswered, and once the end of the configuration is announced
/// no more challenges, but as long to acknowledge it.
struct KeepAlive {
    every: Duration,
    start: Instant,
    /// Last challenge sent (at first, the start of the configuration).
    sent: Instant,
    /// Challenge awaiting its answer.
    pending: Option<i64>,
    /// When the end of the configuration was announced.
    finished: Option<Instant>,
    /// Smoothed latency (ms): (old × 3 + measurement) / 4.
    latency: i32,
}

/// What the keep-alive asks for at a given time.
#[derive(Debug, PartialEq)]
enum Due {
    Wait(Duration),
    Challenge(i64),
    Cut,
}

impl KeepAlive {
    fn new(every: Duration, start: Instant) -> Self {
        Self { every, start, sent: start, pending: None, finished: None, latency: 0 }
    }

    fn due(&mut self, now: Instant) -> Due {
        let from = match (self.pending, self.finished) {
            (None, Some(f)) => self.sent.max(f),
            _ => self.sent,
        };
        let left = (from + self.every).saturating_duration_since(now);
        if !left.is_zero() {
            return Due::Wait(left);
        }
        if self.pending.is_some() || self.finished.is_some() {
            return Due::Cut;
        }
        let challenge = now.duration_since(self.start).as_millis() as i64;
        self.pending = Some(challenge);
        self.sent = now;
        Due::Challenge(challenge)
    }

    /// Answer to a challenge; false if it is not the one awaited, which ends the connection.
    fn answer(&mut self, challenge: i64, now: Instant) -> bool {
        if self.pending != Some(challenge) {
            return false;
        }
        let ms = now.saturating_duration_since(self.sent).as_millis() as i32;
        self.latency = (self.latency * 3 + ms) / 4;
        self.pending = None;
        true
    }

    /// When a client that takes in nothing any more is cut: the next challenge could not reach
    /// it, nor be answered.
    fn end(&self) -> Instant {
        let spare = if self.pending.is_some() || self.finished.is_some() { 1 } else { 2 };
        self.sent + self.every * spare
    }
}

/// What a client of another version reads: only one older than 1.16.5 is called outdated.
pub(super) fn wrong_version(protocol: i32) -> &'static str {
    if protocol < 754 { "multiplayer.disconnect.outdated_client" } else { "multiplayer.disconnect.incompatible" }
}

fn timed_out(why: &str) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::TimedOut, why)
}

struct Io {
    s: TcpStream,
    dec: FrameDecoder,
    enc: FrameEncoder,
    buf: Vec<u8>,
    ids: Ids,
    limit: Limit,
}

impl Io {
    fn send(&mut self, packet: &[u8]) -> std::io::Result<()> {
        let mut out = Vec::with_capacity(packet.len() + 8);
        self.enc.encode(packet, &mut out).map_err(std::io::Error::other)?;
        let Limit::Configuration(k) = &self.limit else { return self.s.write_all(&out) };
        // A client that reads nothing any more would block the write for good.
        let end = k.end();
        let mut rest = &out[..];
        loop {
            let left = end.saturating_duration_since(Instant::now());
            self.s.set_write_timeout(Some(left.max(Duration::from_millis(1))))?;
            rest = &rest[self.s.write(rest)?..];
            if rest.is_empty() {
                return Ok(());
            }
            if left.is_zero() {
                return Err(timed_out("configuration not read by the client"));
            }
        }
    }

    fn send_with(&mut self, id: i32, f: impl FnOnce(&mut Vec<u8>)) -> std::io::Result<()> {
        let mut w = Vec::new();
        write_varint(&mut w, id);
        f(&mut w);
        self.send(&w)
    }

    /// How long the next read may last (`None`: the socket's own timeout). A connection past its
    /// limit is told so and ends in an error; a keep-alive challenge that is due is sent.
    fn time_left(&mut self) -> std::io::Result<Option<Duration>> {
        loop {
            let now = Instant::now();
            match &mut self.limit {
                Limit::Silence => return Ok(None),
                Limit::Login(end) => {
                    let left = end.saturating_duration_since(now);
                    if !left.is_zero() {
                        return Ok(Some(left));
                    }
                    let msg = serde_json::json!({ "translate": "multiplayer.disconnect.slow_login" }).to_string();
                    self.send_with(self.ids.login_disconnect, |w| write_str(w, &msg))?;
                    return Err(timed_out("login too slow"));
                }
                Limit::Configuration(k) => match k.due(now) {
                    Due::Wait(left) => return Ok(Some(left)),
                    Due::Challenge(c) => self.send_with(self.ids.cfg_keep_alive, |w| c.encode(w))?,
                    Due::Cut => return Err(self.cut_configuration()),
                },
            }
        }
    }

    /// Keep-alive failed during the configuration: the client is told, unless the end of the
    /// configuration was announced (nothing of that phase can follow it).
    fn cut_configuration(&mut self) -> std::io::Error {
        if matches!(&self.limit, Limit::Configuration(k) if k.finished.is_none()) {
            let msg = rc_text::Component::translate("disconnect.timeout", Vec::new());
            if let Err(e) = self.send_with(self.ids.cfg_disconnect, |w| super::encode::text(w, &msg)) {
                return e;
            }
        }
        timed_out("keep-alive not answered during the configuration")
    }

    /// During the configuration, takes in the answer to a keep-alive challenge; true if `p` was
    /// one.
    fn keep_alive_answer(&mut self, p: &[u8]) -> std::io::Result<bool> {
        let Limit::Configuration(k) = &mut self.limit else { return Ok(false) };
        let mut r = Reader::new(p);
        if read_varint(&mut r).ok() != Some(self.ids.cfg_keep_alive_out) {
            return Ok(false);
        }
        let challenge = i64::decode(&mut r).map_err(std::io::Error::other)?;
        if k.answer(challenge, Instant::now()) { Ok(true) } else { Err(self.cut_configuration()) }
    }

    /// Next packet (blocking, no longer than the connection's limit).
    fn next(&mut self) -> std::io::Result<Vec<u8>> {
        let mut p = Vec::new();
        loop {
            if self.dec.next_packet(&mut p).map_err(std::io::Error::other)? {
                if self.keep_alive_answer(&p)? {
                    continue;
                }
                return Ok(p);
            }
            let left = self.time_left()?;
            if left.is_some() {
                self.s.set_read_timeout(left)?;
            }
            let n = match self.s.read(&mut self.buf) {
                // Something is due: seen to above.
                Err(e)
                    if left.is_some()
                        && matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) =>
                {
                    continue;
                }
                n => n?,
            };
            if n == 0 {
                return Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "connection closed"));
            }
            self.dec.push(&self.buf[..n]);
        }
    }
}

/// A connection from its first byte to its last.
pub(crate) fn handle(
    s: TcpStream,
    sh: &Shared,
    joined: &Sender<Joined>,
    login_limit: Duration,
    keep_alive: Duration,
) -> std::io::Result<()> {
    s.set_nodelay(true)?;
    s.set_nonblocking(false)?; // Windows: the accepted socket inherits the listener's mode.
    s.set_read_timeout(Some(READ_TIMEOUT))?;
    s.set_write_timeout(Some(READ_TIMEOUT))?;
    let ids = sh.ids;
    let mut io = Io {
        s,
        dec: FrameDecoder::new(),
        enc: FrameEncoder::new(),
        buf: vec![0u8; 64 * 1024],
        ids,
        limit: Limit::Silence,
    };
    let d = &sh.data;
    // Handshake: protocol, address, port, intent.
    let p = io.next()?;
    let mut r = Reader::new(&p);
    let _id = read_varint(&mut r).map_err(std::io::Error::other)?;
    let protocol = read_varint(&mut r).map_err(std::io::Error::other)?;
    let _host = read_str(&mut r, HANDSHAKE_ADDRESS).map_err(std::io::Error::other)?;
    let _port = u16::decode(&mut r).map_err(std::io::Error::other)?;
    let intent = read_varint(&mut r).map_err(std::io::Error::other)?;
    if intent == 1 {
        return status(io, sh);
    }
    io.limit = Limit::Login(Instant::now() + login_limit);
    // Login: `hello` (name, proposed UUID).
    let p = io.next()?;
    let mut r = Reader::new(&p);
    let _ = read_varint(&mut r);
    let name = read_str(&mut r, 16).map_err(std::io::Error::other)?.to_owned();
    if protocol != rc_packets::PROTOCOL {
        let msg = serde_json::json!({ "translate": wrong_version(protocol), "with": [rc_data::game::VERSION] }).to_string();
        io.send_with(ids.login_disconnect, |w| write_str(w, &msg))?;
        return Ok(());
    }
    // Profile: the host's if it is their name (case-insensitive), otherwise encrypted
    // authentication (the integrated server requires authentication).
    let profile = if name.eq_ignore_ascii_case(&sh.host.0) {
        super::auth::Profile { name: sh.host.0.clone(), uuid: sh.host.1, properties: Vec::new() }
    } else if sh.authenticated {
        let verify = super::auth::VERIFY.load(Ordering::Relaxed);
        let own = login_keys::KeyPair::generate().map_err(std::io::Error::other)?;
        let mut salt = [0; 8];
        let _ = getrandom::fill(&mut salt);
        let opening = login_keys::Opening {
            salt: i64::from_be_bytes(salt),
            server_name: login_keys::SERVER_NAME.into(),
            public_key: own.public.clone(),
            authenticate: verify,
        };
        io.send_with(ids.login_encryption_request, |w| opening.write(w))?;
        let refused = || std::io::Error::other("protocol error (encryption response)");
        let p = io.next()?;
        let mut r = Reader::new(&p);
        if read_varint(&mut r).ok() != Some(ids.login_key) {
            return Err(refused());
        }
        let (guest_key, signature) = login_keys::read_answer(&mut r).map_err(|_| refused())?;
        let keys = login_keys::as_server(own, &opening, &name, &guest_key, &signature).map_err(|_| refused())?;
        let found = if verify { super::auth::has_joined(&name, &keys.digest) } else { None };
        if found.is_none() && verify {
            eprintln!("lan: {name} not verified by the session services, offline entry (singleplayer)");
        }
        // Encrypted from the client's acknowledgement on, in both directions.
        io.send_with(ids.login_apply_options, |w| w.push(OPTION_ENCRYPTION))?;
        let p = io.next()?;
        if read_varint(&mut Reader::new(&p)).ok() != Some(ids.login_options_applied) {
            return Err(refused());
        }
        io.enc.enable_encryption(&keys.to_client);
        io.dec.enable_encryption(&keys.to_server);
        super::auth::verified_or_offline(&name, found)
    } else {
        super::auth::offline(&name)
    };
    let (name, uuid) = (profile.name.clone(), profile.uuid);
    // The host's profile is already in game: the game would send it back (and close the world); we
    // refuse the guest instead.
    if uuid == sh.host.1 {
        let msg = serde_json::json!({ "translate": "multiplayer.disconnect.name_taken" }).to_string();
        io.send_with(ids.login_disconnect, |w| write_str(w, &msg))?;
        return Ok(());
    }
    if sh.online.load(Ordering::Acquire) >= sh.max_players {
        let msg = serde_json::json!({ "translate": "multiplayer.disconnect.server_full" }).to_string();
        io.send_with(ids.login_disconnect, |w| write_str(w, &msg))?;
        return Ok(());
    }
    io.send_with(ids.login_setup_compression, |w| write_varint(w, COMPRESSION))?;
    io.send_with(ids.login_finished, |w| write_login_finished(w, &profile, sh.session_id))?;
    // Login acknowledgement, then configuration.
    loop {
        let p = io.next()?;
        let mut r = Reader::new(&p);
        if read_varint(&mut r).ok() == Some(ids.login_acknowledged) {
            break;
        }
    }
    io.enc.set_compression(COMPRESSION);
    io.dec.set_compression(COMPRESSION);
    io.limit = Limit::Configuration(KeepAlive::new(keep_alive, Instant::now()));
    let cfg_brand = pid(d, Phase::Configuration, Bound::ToClient, "custom_payload");
    io.send_with(cfg_brand, |w| {
        write_str(w, "minecraft:brand");
        write_str(w, "vanilla");
    })?;
    let features = pid(d, Phase::Configuration, Bound::ToClient, "update_enabled_features");
    io.send_with(features, |w| write_features(w, &sh.features))?;
    let asked = sh.known_packs.lock().unwrap_or_else(|e| e.into_inner()).clone();
    io.send_with(ids.cfg_select_known_packs, |w| write_known_packs(w, &asked, &d.version))?;
    let mut info = rc_packets::play::ClientInformation::default();
    let reply = loop {
        let p = io.next()?;
        let mut r = Reader::new(&p);
        let Ok(id) = read_varint(&mut r) else { continue };
        if id == ids.cfg_client_information {
            if let Some(i) = read_info(&mut r) {
                info = i;
            }
        } else if id == ids.cfg_select_known_packs_out {
            break read_known_packs_reply(&mut r);
        }
    };
    let known = negotiated_known_packs(&asked, &d.version, &reply);
    for (i, (reg, entries)) in sh.synced.iter().enumerate() {
        io.send_with(ids.cfg_registry_data, |w| write_registry_data(w, reg, entries, &sh.contents, i, known))?;
    }
    io.send_with(ids.cfg_update_tags, |w| {
        super::encode::tags(w, &sh.tags.lock().unwrap_or_else(|e| e.into_inner()));
    })?;
    io.send_with(ids.cfg_finish, |_| {})?;
    if let Limit::Configuration(k) = &mut io.limit {
        k.finished = Some(Instant::now());
    }
    loop {
        let p = io.next()?;
        let mut r = Reader::new(&p);
        let Ok(id) = read_varint(&mut r) else { continue };
        if id == ids.cfg_client_information {
            if let Some(i) = read_info(&mut r) {
                info = i;
            }
        } else if id == ids.cfg_finish_out {
            break;
        }
    }
    // Play: reading and writing on two threads.
    let latency = if let Limit::Configuration(k) = &io.limit { k.latency } else { 0 };
    io.limit = Limit::Silence;
    io.s.set_read_timeout(None)?;
    io.s.set_write_timeout(None)?;
    let (otx, orx) = crossbeam_channel::unbounded::<Vec<u8>>();
    let (itx, irx) = crossbeam_channel::unbounded::<Vec<u8>>();
    let mut ws = io.s.try_clone()?;
    let mut enc = std::mem::take(&mut io.enc);
    std::thread::Builder::new().name("lan-write".into()).spawn(move || {
        let _ = write_packets(&mut ws, &mut enc, &orx);
        let _ = ws.shutdown(std::net::Shutdown::Both);
    })?;
    joined
        .send(Joined { name: name.clone(), uuid, properties: profile.properties, latency, info, out: otx, inp: irx })
        .map_err(|_| std::io::Error::other("server stopped"))?;
    while let Ok(p) = io.next() {
        if itx.send(p).is_err() {
            break;
        }
    }
    Ok(())
}

/// Among a guest's packets, no packet but the start of a server tick, then its end: what stands
/// between the two is written in one piece.
pub(crate) const MARK: Vec<u8> = Vec::new();

/// Writes a guest's packets until the server lets go of them: at once, those already waiting
/// together, and the ones of a tick at its end (or when the guest is let go during the tick).
pub(super) fn write_packets(
    w: &mut impl Write,
    enc: &mut FrameEncoder,
    packets: &Receiver<Vec<u8>>,
) -> std::io::Result<()> {
    let mut out = Vec::new();
    let mut in_tick = false;
    loop {
        let next = if in_tick { packets.recv().ok() } else { packets.try_recv().ok() };
        if next.is_none() || (!in_tick && next.as_ref().is_some_and(Vec::is_empty)) {
            w.write_all(&out)?;
            out.clear();
            out.shrink_to(1 << 20);
        }
        let Some(p) = next.or_else(|| packets.recv().ok()) else { return Ok(()) };
        if p.is_empty() {
            in_tick = !in_tick;
        } else {
            enc.encode(&p, &mut out).map_err(std::io::Error::other)?;
        }
    }
}

/// Body of `select_known_packs`: the known packs asked, each of the game's namespace and version.
fn write_known_packs(w: &mut Vec<u8>, pack_ids: &[String], version: &str) {
    write_varint(w, pack_ids.len() as i32);
    for id in pack_ids {
        write_str(w, "minecraft");
        write_str(w, id);
        write_str(w, version);
    }
}

/// The client's answer to `select_known_packs`: (namespace, id, version) of each pack it knows,
/// 64 at most like the game's reading.
fn read_known_packs_reply(r: &mut Reader<'_>) -> Vec<(String, String, String)> {
    let n = read_varint(r).unwrap_or(0);
    let mut field = || read_str(r, 32767).unwrap_or("").to_owned();
    (0..n.clamp(0, 64)).map(|_| (field(), field(), field())).collect()
}

/// The known packs both sides agree on, like the game: all those asked when the client names
/// exactly them, in the same order; none otherwise, and every entry then carries its contents.
pub(crate) fn negotiated_known_packs<'a>(
    asked: &'a [String],
    version: &str,
    reply: &[(String, String, String)],
) -> &'a [String] {
    let same = reply.len() == asked.len()
        && reply.iter().zip(asked).all(|((ns, id, v), a)| ns == "minecraft" && id == a && v == version);
    if same { asked } else { &[] }
}

/// Body of `registry_data` for synchronised registry `index`: each entry, with its contents (its
/// stacked JSON as NBT) when the client does not know the pack that placed it.
pub(crate) fn write_registry_data(
    w: &mut Vec<u8>,
    name: &str,
    entries: &[String],
    contents: &crate::registries::RegistryContents,
    index: usize,
    known: &[String],
) {
    write_str(w, name);
    write_varint(w, entries.len() as i32);
    for (e, id) in entries.iter().enumerate() {
        write_str(w, id);
        match contents.contents_for(index, e, known) {
            Some(n) => {
                true.encode(w);
                rc_proto::nbt::write(w, Some(&n));
            }
            None => false.encode(w),
        }
    }
}

/// Body of `update_enabled_features`: the enabled features of the world (experiments included).
pub(crate) fn write_features(w: &mut Vec<u8>, features: &[String]) {
    write_varint(w, features.len() as i32);
    for f in features {
        write_str(w, f);
    }
}

fn read_info(r: &mut Reader<'_>) -> Option<rc_packets::play::ClientInformation> {
    Some(rc_packets::play::ClientInformation {
        language: read_str(r, 16).ok()?.to_owned(),
        view_distance: u8::decode(r).ok()?,
        chat_visibility: read_varint(r).ok()?,
        chat_colors: bool::decode(r).ok()?,
        skin_parts: u8::decode(r).ok()?,
        main_hand: read_varint(r).ok()?,
        text_filtering: bool::decode(r).ok()?,
        allow_listing: bool::decode(r).ok()?,
        particles: read_varint(r).ok()?,
    })
}

/// Simple generator (xorshift) for the status sample.
pub(crate) struct Rng(pub(crate) u64);

impl Rng {
    /// Integer in `[0, n)` (`n` ≥ 1).
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
}

fn seed_rng() -> Rng {
    let mut b = [0u8; 8];
    let _ = getrandom::fill(&mut b);
    Rng(u64::from_le_bytes(b) | 1)
}

/// Status JSON like the game: description as plain text, players (at most 12 from a randomly
/// drawn offset, shuffled, "Anonymous Player" for anyone who refuses to be listed;
/// empty sample omitted), version, world icon if it exists.
pub(crate) fn status_json(sh: &Shared, version: &str, names: &[(String, u128, bool)], rng: &mut Rng) -> String {
    let n = names.len().min(12);
    let offset = rng.below(names.len() - n + 1);
    let mut sample: Vec<serde_json::Value> = names[offset..offset + n]
        .iter()
        .map(|(name, uuid, listed)| {
            if *listed {
                serde_json::json!({ "id": crate::nbtio::uuid_text(*uuid), "name": name })
            } else {
                serde_json::json!({ "id": "00000000-0000-0000-0000-000000000000", "name": "Anonymous Player" })
            }
        })
        .collect();
    // Game shuffle: from the end to the start, swap with a place drawn before.
    for i in (2..=sample.len()).rev() {
        let j = rng.below(i);
        sample.swap(i - 1, j);
    }
    let mut players = serde_json::Map::new();
    players.insert("max".into(), sh.max_players.into());
    players.insert("online".into(), sh.online.load(Ordering::Acquire).into());
    if !sample.is_empty() {
        players.insert("sample".into(), sample.into());
    }
    // Fields in the game's order (description, players, version, favicon); those of the inner objects
    // are already in the alphabetical order of serde_json.
    let version = serde_json::json!({ "name": version, "protocol": rc_packets::PROTOCOL });
    let icon =
        sh.icon.as_ref().map(|i| format!(",\"favicon\":{}", serde_json::Value::from(i.as_str()))).unwrap_or_default();
    format!(
        "{{\"description\":{},\"players\":{},\"version\":{version}{icon}}}",
        serde_json::Value::from(sh.motd.as_str()),
        serde_json::Value::Object(players)
    )
}

/// World icon for the status: `icon.png` 64 × 64 from the world folder, as a `data:` address.
pub(crate) fn world_icon(world: &std::path::Path) -> Option<String> {
    use base64::Engine;
    let png = std::fs::read(world.join("icon.png")).ok()?;
    // PNG header: signature then IHDR (big-endian width and height).
    if png.len() < 24 || &png[..8] != b"\x89PNG\r\n\x1a\n" || &png[12..16] != b"IHDR" {
        eprintln!("lan: world icon unreadable");
        return None;
    }
    let (w, h) = (u32::from_be_bytes(png[16..20].try_into().ok()?), u32::from_be_bytes(png[20..24].try_into().ok()?));
    if (w, h) != (64, 64) {
        eprintln!("lan: world icon of {w} × {h} instead of 64 × 64");
        return None;
    }
    Some(format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(&png)))
}

/// The image itself of an icon as [`world_icon`] gives it.
pub(crate) fn icon_bytes(icon: &str) -> Option<Vec<u8>> {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.decode(icon.strip_prefix("data:image/png;base64,")?).ok()
}

/// Status (server list): JSON response then ping echo.
fn status(mut io: Io, sh: &Shared) -> std::io::Result<()> {
    let d = &sh.data;
    let resp = pid(d, Phase::Status, Bound::ToClient, "status_response");
    let pong = pid(d, Phase::Status, Bound::ToClient, "pong_response");
    let req = pid(d, Phase::Status, Bound::ToServer, "status_request");
    let ping = pid(d, Phase::Status, Bound::ToServer, "ping_request");
    loop {
        let p = io.next()?;
        let mut r = Reader::new(&p);
        let id = read_varint(&mut r).map_err(std::io::Error::other)?;
        if id == req {
            // The game only redoes its status every 5 s.
            let json = {
                let mut cache = sh.status.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                match &*cache {
                    Some((t, j)) if t.elapsed() < std::time::Duration::from_secs(5) => j.clone(),
                    _ => {
                        let names = sh.names.lock().map(|n| n.clone()).unwrap_or_default();
                        let j = status_json(sh, &d.version, &names, &mut seed_rng());
                        *cache = Some((std::time::Instant::now(), j.clone()));
                        j
                    }
                }
            };
            io.send_with(resp, |w| write_str(w, &json))?;
        } else if id == ping {
            let v = i64::decode(&mut r).map_err(std::io::Error::other)?;
            io.send_with(pong, |w| v.encode(w))?;
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests_g3f05::{open, publish};
    use super::*;

    /// A client that never ends its login is told so and dropped once the login's limit is
    /// reached, like the game after 600 ticks. Before: only a silence of 30 seconds ended it, so
    /// that a client sending a byte now and then kept its connection (and its thread) for good.
    #[test]
    fn a_login_past_its_limit_is_refused() {
        let mut t = open("slow-login");
        publish(&mut t, false);
        let sh = t.s.lan.as_ref().expect("open world").shared.clone();
        let l = TcpListener::bind(("127.0.0.1", 0)).expect("listen");
        let mut client = TcpStream::connect(l.local_addr().expect("address")).expect("connect");
        client.set_read_timeout(Some(Duration::from_secs(120))).expect("timeout");
        let (server, _) = l.accept().expect("accept");
        let mut handshake = Vec::new();
        write_varint(&mut handshake, 0);
        write_varint(&mut handshake, rc_packets::PROTOCOL);
        write_str(&mut handshake, "localhost");
        25565u16.encode(&mut handshake);
        write_varint(&mut handshake, 2);
        let mut sent = Vec::new();
        FrameEncoder::new().encode(&handshake, &mut sent).expect("frame");
        client.write_all(&sent).expect("send");

        let (joined, _arrivals) = crossbeam_channel::unbounded();
        assert!(handle(server, &sh, &joined, Duration::ZERO, super::super::KEEP_ALIVE).is_err(), "the login is cut");
        let mut got = Vec::new();
        client.read_to_end(&mut got).expect("read");
        let mut dec = FrameDecoder::new();
        dec.push(&got);
        let mut p = Vec::new();
        assert!(dec.next_packet(&mut p).expect("frame"), "the client is told why");
        let mut r = Reader::new(&p);
        assert_eq!(read_varint(&mut r).expect("id"), sh.ids.login_disconnect);
        let reason = read_str(&mut r, 262_144).expect("reason");
        assert!(reason.contains("multiplayer.disconnect.slow_login"), "{reason}");
    }

    /// An open world's connection data alone, its guests not asked for their account.
    fn shared() -> Shared {
        let data = rc_testdata::version_data().expect("version data");
        Shared {
            ids: Ids::resolve(&data).expect("packet identifiers"),
            data: Arc::new(data),
            motd: String::new(),
            max_players: 8,
            online: AtomicUsize::new(1),
            names: Default::default(),
            synced: Vec::new(),
            contents: Default::default(),
            known_packs: Default::default(),
            tags: Default::default(),
            stop: Default::default(),
            icon: None,
            authenticated: false,
            host: ("Host".into(), 1),
            status: Default::default(),
            features: Vec::new(),
            session_id: 0,
        }
    }

    /// Two ends of a connection: the client's, then the server's.
    fn pair() -> (TcpStream, TcpStream) {
        let l = TcpListener::bind(("127.0.0.1", 0)).expect("listen");
        let client = TcpStream::connect(l.local_addr().expect("address")).expect("connect");
        client.set_read_timeout(Some(Duration::from_secs(120))).expect("timeout");
        (client, l.accept().expect("accept").0)
    }

    /// A server end in the configuration phase.
    fn configuring(s: TcpStream, ids: Ids, k: KeepAlive) -> Io {
        let (dec, enc) = (FrameDecoder::new(), FrameEncoder::new());
        Io { s, dec, enc, buf: vec![0; 4096], ids, limit: Limit::Configuration(k) }
    }

    fn packet(id: i32, f: impl FnOnce(&mut Vec<u8>)) -> Vec<u8> {
        let mut w = Vec::new();
        write_varint(&mut w, id);
        f(&mut w);
        w
    }

    fn holds(p: &[u8], text: &str) -> bool {
        p.windows(text.len()).any(|w| w == text.as_bytes())
    }

    /// A client that ends its login, then answers nothing, receives one keep-alive challenge and
    /// is dropped with the timeout message at the next. Before: no challenge at all, and a byte
    /// now and then kept the connection (and its thread) for good.
    #[test]
    fn a_configuration_without_keep_alive_answers_is_cut() {
        let sh = shared();
        let ids = sh.ids;
        let (mut client, server) = pair();
        let mut enc = FrameEncoder::new();
        let mut sent = Vec::new();
        let handshake = packet(0, |w| {
            write_varint(w, rc_packets::PROTOCOL);
            write_str(w, "localhost");
            25565u16.encode(w);
            write_varint(w, 2);
        });
        enc.encode(&handshake, &mut sent).expect("frame");
        let hello = packet(0, |w| {
            write_str(w, "Guest");
            0u128.encode(w);
        });
        enc.encode(&hello, &mut sent).expect("frame");
        enc.encode(&packet(ids.login_acknowledged, |_| {}), &mut sent).expect("frame");
        client.write_all(&sent).expect("send");

        let (joined, arrivals) = crossbeam_channel::unbounded();
        let e = handle(server, &sh, &joined, Duration::from_secs(3600), Duration::ZERO).expect_err("cut");
        assert_eq!(e.kind(), std::io::ErrorKind::TimedOut, "{e}");
        assert!(arrivals.try_recv().is_err(), "not in game");

        let mut got = Vec::new();
        client.read_to_end(&mut got).expect("read");
        let mut dec = FrameDecoder::new();
        dec.push(&got);
        let mut p = Vec::new();
        let mut packets = Vec::new();
        while dec.next_packet(&mut p).expect("frame") {
            packets.push(p.clone());
            // The announced threshold, then the end of the login: compressed from there on.
            if packets.len() == 2 {
                dec.set_compression(COMPRESSION);
            }
        }
        let last: Vec<i32> =
            packets.iter().rev().take(3).map(|p| read_varint(&mut Reader::new(p)).expect("id")).collect();
        assert_eq!(last, [ids.cfg_disconnect, ids.cfg_keep_alive, ids.cfg_select_known_packs]);
        assert!(holds(packets.last().expect("packets"), "disconnect.timeout"));
    }

    /// The times of the keep-alive: a challenge every period while they are answered, the cut one
    /// period after a challenge left unanswered, and one period to acknowledge the end.
    #[test]
    fn configuration_keep_alive_times() {
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        let secs = Duration::from_secs;
        let mut k = KeepAlive::new(secs(15), t0);
        assert!(!k.answer(0, at(1)), "nothing asked yet");
        assert_eq!(k.due(at(5)), Due::Wait(secs(10)));
        assert_eq!(k.end(), at(30));
        assert_eq!(k.due(at(15)), Due::Challenge(15_000));
        assert_eq!(k.end(), at(30));
        assert!(!k.answer(1, at(16)), "another challenge");
        assert!(k.answer(15_000, at(17)));
        assert_eq!(k.latency, 500);
        assert!(!k.answer(15_000, at(17)), "answered twice");
        assert_eq!(k.due(at(31)), Due::Challenge(31_000));
        assert_eq!(k.due(at(45)), Due::Wait(secs(1)));
        assert_eq!(k.due(at(46)), Due::Cut);

        let mut k = KeepAlive::new(secs(15), t0);
        k.finished = Some(at(10));
        assert_eq!(k.due(at(15)), Due::Wait(secs(10)), "no challenge after the end");
        assert_eq!(k.due(at(25)), Due::Cut);
    }

    /// The right answer is taken in on the way to the next packet; a wrong one ends the
    /// connection with the timeout message, or without any once the end is announced.
    #[test]
    fn configuration_keep_alive_answers() {
        let ids = shared().ids;
        for (answer, finished) in [(7i64, false), (8, false), (8, true)] {
            let (mut client, server) = pair();
            let now = Instant::now();
            let mut k = KeepAlive::new(Duration::from_secs(3600), now);
            k.pending = Some(7);
            k.finished = finished.then_some(now);
            let mut io = configuring(server, ids, k);
            let mut sent = Vec::new();
            let finish = packet(ids.cfg_finish_out, |_| {});
            let reply = packet(ids.cfg_keep_alive_out, |w| answer.encode(w));
            FrameEncoder::new().encode(&reply, &mut sent).expect("frame");
            if answer == 7 {
                FrameEncoder::new().encode(&finish, &mut sent).expect("frame");
            }
            client.write_all(&sent).expect("send");
            let next = io.next();
            if answer == 7 {
                assert_eq!(next.expect("the packet after the answer"), finish);
                continue;
            }
            assert_eq!(next.expect_err("cut").kind(), std::io::ErrorKind::TimedOut);
            drop(io);
            let mut got = Vec::new();
            client.read_to_end(&mut got).expect("read");
            assert_eq!(holds(&got, "disconnect.timeout"), !finished);
            assert_eq!(got.is_empty(), finished);
        }
    }

    /// A client that reads nothing any more does not hold the server's write past the cut.
    #[test]
    fn a_configuration_nobody_reads_is_cut() {
        let ids = shared().ids;
        let (client, server) = pair();
        let (done, wait) = crossbeam_channel::bounded(1);
        std::thread::spawn(move || {
            let mut io = configuring(server, ids, KeepAlive::new(Duration::ZERO, Instant::now()));
            let big = vec![0u8; 1 << 20];
            let e = loop {
                if let Err(e) = io.send(&big) {
                    break e;
                }
            };
            let _ = done.send(e.kind());
        });
        let kind = wait.recv_timeout(Duration::from_secs(120)).expect("the write ends");
        assert!(matches!(kind, std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock), "{kind:?}");
        drop(client);
    }
}
