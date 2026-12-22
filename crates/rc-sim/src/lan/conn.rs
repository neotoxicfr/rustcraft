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
use rc_data::{Bound, Phase, VersionData};
use rc_net::{FrameDecoder, FrameEncoder};
use rc_proto::varint::{read_varint, write_varint};
use rc_proto::{Decode, Encode, Reader, read_str, write_str};

/// Compression threshold of the integrated server.
pub const COMPRESSION: i32 = 256;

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
    pub tags: std::sync::Mutex<rc_proto_v777::play::Tags>,
    pub stop: AtomicBool,
    /// World icon (`data:image/png;base64,…`, 64 × 64) for the status.
    pub icon: Option<String>,
    /// RSA key pair, created by the listening thread before the first connection.
    pub keys: std::sync::OnceLock<super::auth::Keys>,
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
/// then the session identifier. Without the identifier an official client reads past the end of
/// the packet and drops the connection before the configuration.
pub(crate) fn write_login_finished(w: &mut Vec<u8>, profile: &super::auth::Profile, session_id: u128) {
    profile.uuid.encode(w);
    write_str(w, &profile.name);
    super::encode::properties(w, &profile.properties);
    session_id.encode(w);
}

/// Player arrived in game, passed to the server.
pub struct Joined {
    pub name: String,
    pub uuid: u128,
    /// Properties of the verified profile (signed skin); empty offline.
    pub properties: Vec<rc_proto_v777::players::Property>,
    pub info: rc_proto_v777::play::ClientInformation,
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
        // Keys of the open world (the game creates them when the integrated server starts);
        // connections wait in the listen queue meanwhile.
        if sh.keys.get().is_none() {
            match super::auth::Keys::generate() {
                Ok(k) => {
                    let _ = sh.keys.set(k);
                }
                Err(e) => eprintln!("lan: {e} (offline guests)"),
            }
        }
        while !sh.stop.load(Ordering::Acquire) {
            match l.accept() {
                Ok((s, addr)) => {
                    let (sh, joined) = (sh.clone(), joined.clone());
                    let _ = std::thread::Builder::new().name("lan-connection".into()).spawn(move || {
                        if let Err(e) = handle(s, &sh, &joined, LOGIN_LIMIT) {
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

struct Io {
    s: TcpStream,
    dec: FrameDecoder,
    enc: FrameEncoder,
    buf: Vec<u8>,
    /// During the login: when it is cut, and the packet that tells the client why.
    login_end: Option<(Instant, i32)>,
}

impl Io {
    fn send(&mut self, packet: &[u8]) -> std::io::Result<()> {
        let mut out = Vec::with_capacity(packet.len() + 8);
        self.enc.encode(packet, &mut out).map_err(std::io::Error::other)?;
        self.s.write_all(&out)
    }

    fn send_with(&mut self, id: i32, f: impl FnOnce(&mut Vec<u8>)) -> std::io::Result<()> {
        let mut w = Vec::new();
        write_varint(&mut w, id);
        f(&mut w);
        self.send(&w)
    }

    /// Next packet (blocking, during the login no longer than its limit).
    fn next(&mut self) -> std::io::Result<Vec<u8>> {
        let mut p = Vec::new();
        loop {
            if self.dec.next_packet(&mut p).map_err(std::io::Error::other)? {
                return Ok(p);
            }
            if let Some((end, disconnect)) = self.login_end {
                let left = end.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    let msg = serde_json::json!({ "translate": "multiplayer.disconnect.slow_login" }).to_string();
                    self.send_with(disconnect, |w| write_str(w, &msg))?;
                    return Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "login too slow"));
                }
                self.s.set_read_timeout(Some(left))?;
            }
            let n = match self.s.read(&mut self.buf) {
                // The limit was reached while waiting: told above.
                Err(e)
                    if self.login_end.is_some()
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

fn handle(s: TcpStream, sh: &Shared, joined: &Sender<Joined>, login_limit: Duration) -> std::io::Result<()> {
    s.set_nodelay(true)?;
    s.set_nonblocking(false)?; // Windows: the accepted socket inherits the listener's mode.
    s.set_read_timeout(Some(READ_TIMEOUT))?;
    let mut io =
        Io { s, dec: FrameDecoder::new(), enc: FrameEncoder::new(), buf: vec![0u8; 64 * 1024], login_end: None };
    let d = &sh.data;
    // Handshake: protocol, address, port, intent.
    let p = io.next()?;
    let mut r = Reader::new(&p);
    let _id = read_varint(&mut r).map_err(std::io::Error::other)?;
    let protocol = read_varint(&mut r).map_err(std::io::Error::other)?;
    let _host = read_str(&mut r, 255).map_err(std::io::Error::other)?;
    let _port = u16::decode(&mut r).map_err(std::io::Error::other)?;
    let intent = read_varint(&mut r).map_err(std::io::Error::other)?;
    if intent == 1 {
        return status(io, sh);
    }
    let ids = sh.ids;
    io.login_end = Some((Instant::now() + login_limit, ids.login_disconnect));
    // Login: `hello` (name, proposed UUID).
    let p = io.next()?;
    let mut r = Reader::new(&p);
    let _ = read_varint(&mut r);
    let name = read_str(&mut r, 16).map_err(std::io::Error::other)?.to_owned();
    if protocol != rc_proto_v777::PROTOCOL {
        let key = if protocol < rc_proto_v777::PROTOCOL {
            "multiplayer.disconnect.outdated_client"
        } else {
            "multiplayer.disconnect.incompatible"
        };
        let msg = serde_json::json!({ "translate": key, "with": ["26.3"] }).to_string();
        io.send_with(ids.login_disconnect, |w| write_str(w, &msg))?;
        return Ok(());
    }
    // Profile: the host's if it is their name (case-insensitive), otherwise encrypted
    // authentication (the integrated server requires authentication).
    let profile = if name.eq_ignore_ascii_case(&sh.host.0) {
        super::auth::Profile { name: sh.host.0.clone(), uuid: sh.host.1, properties: Vec::new() }
    } else if let Some(keys) = sh.keys.get() {
        let verify = super::auth::VERIFY.load(Ordering::Relaxed);
        let challenge = super::auth::challenge();
        io.send_with(ids.login_encryption_request, |w| {
            super::auth::write_request(w, &keys.public_der, &challenge, verify)
        })?;
        let p = io.next()?;
        let mut r = Reader::new(&p);
        let key = (read_varint(&mut r).ok() == Some(ids.login_key)).then(|| super::auth::read_key(&mut r)).flatten();
        let Some((secret, digest)) = key.and_then(|(s, c)| super::auth::accept_key(keys, &challenge, &s, &c)) else {
            return Err(std::io::Error::other("protocol error (encryption response)"));
        };
        io.enc.enable_encryption(&secret);
        io.dec.enable_encryption(&secret);
        let found = if verify { super::auth::has_joined(&name, &digest) } else { None };
        if found.is_none() && verify {
            eprintln!("lan: {name} not verified by the session services, offline entry (singleplayer)");
        }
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
    io.send_with(ids.login_compression, |w| write_varint(w, COMPRESSION))?;
    io.enc.set_compression(COMPRESSION);
    io.dec.set_compression(COMPRESSION);
    io.send_with(ids.login_finished, |w| write_login_finished(w, &profile, sh.session_id))?;
    // Login acknowledgement, then configuration.
    loop {
        let p = io.next()?;
        let mut r = Reader::new(&p);
        if read_varint(&mut r).ok() == Some(ids.login_acknowledged) {
            break;
        }
    }
    io.login_end = None;
    io.s.set_read_timeout(Some(READ_TIMEOUT))?;
    let cfg_brand = pid(d, Phase::Configuration, Bound::ToClient, "custom_payload");
    io.send_with(cfg_brand, |w| {
        write_str(w, "minecraft:brand");
        write_str(w, "vanilla");
    })?;
    let features = pid(d, Phase::Configuration, Bound::ToClient, "update_enabled_features");
    io.send_with(features, |w| write_features(w, &sh.features))?;
    let asked = sh.known_packs.lock().unwrap_or_else(|e| e.into_inner()).clone();
    io.send_with(ids.cfg_select_known_packs, |w| write_known_packs(w, &asked, &d.version))?;
    let mut info = rc_proto_v777::play::ClientInformation::default();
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
    io.s.set_read_timeout(None)?;
    let (otx, orx) = crossbeam_channel::unbounded::<Vec<u8>>();
    let (itx, irx) = crossbeam_channel::unbounded::<Vec<u8>>();
    let mut ws = io.s.try_clone()?;
    let mut enc = std::mem::take(&mut io.enc);
    std::thread::Builder::new().name("lan-write".into()).spawn(move || {
        let mut out = Vec::new();
        for p in orx {
            out.clear();
            if enc.encode(&p, &mut out).is_err() || ws.write_all(&out).is_err() {
                break;
            }
        }
        let _ = ws.shutdown(std::net::Shutdown::Both);
    })?;
    joined
        .send(Joined { name: name.clone(), uuid, properties: profile.properties, info, out: otx, inp: irx })
        .map_err(|_| std::io::Error::other("server stopped"))?;
    while let Ok(p) = io.next() {
        if itx.send(p).is_err() {
            break;
        }
    }
    Ok(())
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

fn read_info(r: &mut Reader<'_>) -> Option<rc_proto_v777::play::ClientInformation> {
    Some(rc_proto_v777::play::ClientInformation {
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
    let version = serde_json::json!({ "name": version, "protocol": rc_proto_v777::PROTOCOL });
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
        write_varint(&mut handshake, rc_proto_v777::PROTOCOL);
        write_str(&mut handshake, "localhost");
        25565u16.encode(&mut handshake);
        write_varint(&mut handshake, 2);
        let mut sent = Vec::new();
        FrameEncoder::new().encode(&handshake, &mut sent).expect("frame");
        client.write_all(&sent).expect("send");

        let (joined, _arrivals) = crossbeam_channel::unbounded();
        assert!(handle(server, &sh, &joined, Duration::ZERO).is_err(), "the login is cut");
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
}
