//! Opening the world to the local network (mission S9, `docs/specs/integrated-server.md` § 10):
//! TCP listening (real protocol, compression, offline), multicast announcement, guests handled by
//! the same game code as the host (player state swapped, `ctx.rs`), events routed to
//! the host (memory link) and the guests (encoded packets, `encode.rs`).

pub mod announce;
pub mod auth;
#[cfg(test)]
mod bench_guest_worlds; // server tick with a guest by the host, in the Nether, a forced chunk there
#[cfg(test)]
mod bench_player_tracking; // pose of the tick, own entity data, tracking pass between players
pub mod conn;
pub mod ctx;
pub mod encode;
pub(crate) mod player_message;
pub(crate) mod entity_data;
pub mod recipes;
pub mod rights;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_piglins_angry_at_guests; // the piglins' anger names a guest, then lets go of them
#[cfg(test)]
mod tests_g3f05;
#[cfg(test)]
mod tests_command_relay;
#[cfg(test)]
mod tests_dimensions; // players of different worlds: presence, cracks, tracking and world events
#[cfg(test)]
mod tests_ecarts_m24; // a chunk read late reaches every player of its world
#[cfg(test)]
mod tests_commands_reach_guests; // selectors, player commands, whispers, bars, chat tags, arrival scoreboard
#[cfg(test)]
mod tests_shared_vehicles; // host and guest on one camel, in one boat: an entry and a seat each
#[cfg(test)]
mod tests_player_attackers; // a player as another player's attacker: `damage … by`, kill credit
#[cfg(test)]
mod tests_guest_worlds; // guests in their own worlds: portals, respawn, commands, worlds ticked
#[cfg(test)]
mod tests_basic_commands;
#[cfg(test)]
pub(crate) mod tests_ecarts_m09; // what each player is told by its own view: blocks, light, tracked entities
#[cfg(test)]
mod tests_guest_play; // a guest's pickups, bobber and mobs tracked around it
#[cfg(test)]
mod tests_creatures_see_guests; // mobs that target, sense and hurt the guests
#[cfg(test)]
mod tests_leads_of_players; // a guest's lead stays the guest's; a guest's mount pulls with the guest
#[cfg(test)]
mod tests_aquatic_mobs; // drowned and guardians: whom they aim at, whom the elder guardian curses
#[cfg(test)]
mod tests_allays_and_axolotls; // the allay serves the guest it likes, the axolotl rewards the killer
#[cfg(test)]
mod tests_surface_animals; // bat, polar bear, parrot, mooshroom and turtle around the players
#[cfg(test)]
mod tests_mobs_tempted_by_guests; // food in a guest's hands tempts a mob
#[cfg(test)]
mod tests_projectiles_reach_guests; // a guest's projectiles are its own; projectiles hit guests
#[cfg(test)]
mod tests_player_tracking;
#[cfg(test)]
mod tests_placing_and_breaking; // what the other players see of a block placed or broken
#[cfg(test)]
mod tests_sounds_for_others;
#[cfg(test)]
mod tests_waypoints;
#[cfg(test)]
mod tests_ecarts_m23; // frames read with their chunk as a guest arrives
#[cfg(test)]
mod tests_ecarts_m26; // steps of the improved minecarts
#[cfg(test)]
mod tests_ecarts_m27; // vehicles pushed and boarded by a guest
#[cfg(test)]
mod tests_ecarts_m28; // a guest's tamed animals
#[cfg(test)]
mod tests_ecarts_m39; // a respawn at once: what the player no longer sees
#[cfg(test)]
mod tests_ecarts_m40;
#[cfg(test)]
mod tests_ecarts_m43; // the player hurt named to a criterion
#[cfg(test)]
mod tests_ecarts_m41; // the messages of the players as the guests read and hear them
#[cfg(test)]
mod tests_ecarts_cp09; // a guest under a falling block, a dead one
#[cfg(test)]
mod tests_ecarts_m12; // thorns, fire and credits between players
#[cfg(test)]
mod tests_ecarts_m14; // the arm swing of a player as the others see it
#[cfg(test)]
mod tests_ecarts_m11; // a guest saved asleep
#[cfg(test)]
mod tests_ecarts_m05; // a guest on a mount that takes a portal
#[cfg(test)]
mod tests_ecarts_m16; // riders and vehicles of every kind with a guest: tracking, portals, pushes
#[cfg(test)]
mod tests_ecarts_cp06; // what a guest is told as it arrives, and the players of each other's moves
#[cfg(test)]
mod tests_ecarts_m10; // rights and modes, arrivals and departures, waypoints of every world
#[cfg(test)]
mod tests_world_events_reach_guests; // spawners, fight and raid bars, roar, summons, projectile owners

use hashbrown::{HashMap, HashSet};
use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use crossbeam_channel::{Receiver, Sender};
use rc_client::{ChatTag, EntityEvent, Event};
use rc_proto::varint::write_varint;
use rc_packets::entity::Meta;
use rc_packets::players::{InfoEntry, InfoUpdate, action};
use smallvec::SmallVec;

use crate::mobs::track::{PlayerPlace, PlayerTracker};
use crate::player::Stack;
use crate::server::Server;

/// Connected guest.
pub struct Guest {
    pub name: String,
    pub uuid: u128,
    pub out: Sender<Vec<u8>>,
    pub inp: Receiver<Vec<u8>>,
    /// Player state; during a swap, the host's (readable by the guest's code).
    pub ctx: Option<Box<ctx::PlayerCtx>>,
    pub enc: RefCell<encode::EncState>,
    pub gone: bool,
    pub joined: bool,
    /// Verified profile and connection keep-alive.
    pub net: GuestNet,
    /// Requested view distance (`client_information`), before the host's cap.
    pub req_view: i32,
    /// Chunk throughput (client acknowledgements).
    pub chunks: ChunkFlow,
    /// Speed check: position at the start of the tick, movement packets received in total and
    /// at the start of the tick.
    pub moves: ([f64; 3], i32, i32),
}

/// Chunk throughput of a network connection, like the game: batches capped by the client's
/// wanted rate (acknowledgement of each batch), a single batch without acknowledgement at the start, ten after.
#[derive(Debug, Clone, Copy)]
pub struct ChunkFlow {
    pub desired: f32,
    pub quota: f32,
    pub unacked: i32,
    pub max_unacked: i32,
}

impl Default for ChunkFlow {
    fn default() -> Self {
        ChunkFlow { desired: 9.0, quota: 0.0, unacked: 0, max_unacked: 1 }
    }
}

impl ChunkFlow {
    /// Size of this tick's batch (0: nothing to send).
    pub fn batch(&mut self) -> usize {
        if self.unacked >= self.max_unacked {
            return 0;
        }
        self.quota = (self.quota + self.desired).min(self.desired.max(1.0));
        if self.quota < 1.0 { 0 } else { self.quota.floor() as usize }
    }

    /// Batch of `n` chunks sent.
    pub fn sent(&mut self, n: usize) {
        self.unacked += 1;
        self.quota -= n as f32;
    }

    /// Client acknowledgement with its wanted rate (chunks per tick).
    pub fn acked(&mut self, desired: f32) {
        self.unacked = (self.unacked - 1).max(0);
        self.desired = if desired.is_nan() { 0.01 } else { desired.clamp(0.01, 64.0) };
        if self.unacked == 0 {
            self.quota = 1.0;
        }
        self.max_unacked = 10;
    }
}

/// Profile and connection keep-alive of a guest.
#[derive(Default)]
pub struct GuestNet {
    /// Profile properties (signed skin); empty offline.
    pub properties: Vec<rc_packets::players::Property>,
    /// Smoothed latency (ms), like the game: (old × 3 + measurement) / 4.
    pub latency: i32,
    /// Last keep-alive send (`None`: not yet counted).
    pub keep_time: Option<std::time::Instant>,
    /// Keep-alive challenge awaiting a reply.
    pub pending: Option<i64>,
    /// The player's choice to appear in server lists.
    pub allow_listing: bool,
    /// World where the guest arrived and the chunks around it whose entities were not read yet.
    pub arrival: (String, Vec<(i32, i32)>),
    /// A position received since the end of its client's last tick: it sends one per tick at most.
    pub position_this_client_tick: bool,
}

/// Players put in the player list of a client: all there is to say of them.
pub(crate) fn new_in_player_list(entries: Vec<InfoEntry>) -> InfoUpdate {
    let actions = action::ADD_PLAYER
        | action::INITIALIZE_CHAT
        | action::UPDATE_GAME_MODE
        | action::UPDATE_LISTED
        | action::UPDATE_LATENCY
        | action::UPDATE_DISPLAY_NAME
        | action::UPDATE_LIST_ORDER
        | action::UPDATE_HAT;
    InfoUpdate { actions, entries }
}

/// Interval of the connection keep-alive (and reply timeout) of the game.
const KEEP_ALIVE: std::time::Duration = std::time::Duration::from_secs(15);

/// The clock of the keep-alives.
fn now() -> std::time::Instant {
    // That of the scene compared with the official game, if one plays on this thread.
    #[cfg(test)]
    if let Some(t) = crate::compare_probe::now() {
        return t;
    }
    std::time::Instant::now()
}

/// Ticks between two sends of the latencies to everyone.
const LATENCY_INTERVAL: u64 = 600;

/// Permission level of a guest of the integrated server: game master (2) when the world allows
/// commands and the opening grants them to the guests, otherwise none (a world without commands
/// only reads the operator list, empty for a singleplayer world).
pub(crate) fn guest_level(allow_commands: bool, guest_commands: bool) -> u8 {
    if allow_commands && guest_commands { 2 } else { 0 }
}

/// Other player seen from the current player: their seat (`None`: the host), position, the box of
/// their pose, dead, game mode.
pub(crate) type OtherPlayer = (Option<usize>, [f64; 3], rc_physics::Aabb, bool, i32);

/// Another living player of the world, as an area effect sees it (`lan_peers`).
pub(crate) struct Peer {
    pub who: Option<usize>,
    pub id: i32,
    pub pos: [f64; 3],
    pub bbox: rc_physics::Aabb,
    pub game_mode: i32,
}

/// Entity event that announces a permission level (24 + level).
pub(crate) fn op_event(op: u8) -> i8 {
    24 + op.min(4) as i8
}

/// Guests an open world takes (the host makes the eighth player, `Shared::max_players`); the
/// mobs' tracking tells them apart by seat in one byte (`mobs::track::Tracker`). The join refuses
/// a guest beyond them (`Server::refuse_guest_beyond_seats`).
pub(crate) const GUEST_SEATS: usize = 7;

/// Guest seats `guests` (bit k: seat k) once seat `seat` is freed: the seats above it move down.
pub(crate) fn without_seat(guests: u32, seat: usize) -> u32 {
    if seat >= 32 {
        return guests;
    }
    let below = guests & ((1u64 << seat) - 1) as u32;
    let above = guests.checked_shr(seat as u32 + 1).unwrap_or(0) << seat;
    below | above
}

/// Players the events being sent are meant for, instead of the usual routing: the observers of
/// a tracked entity, or the one player being paired with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Audience {
    pub host: bool,
    /// Guest seats (bit k: seat k).
    pub guests: u32,
}

impl Audience {
    pub(crate) const HOST: Audience = Audience { host: true, guests: 0 };

    pub(crate) fn guest(seat: usize) -> Audience {
        Audience { host: false, guests: 1u32.checked_shl(seat as u32).unwrap_or(0) }
    }

    /// The players holding a tracked entity.
    pub(crate) fn of(held: crate::mobs::track::Observers) -> Audience {
        Audience { host: held.host(), guests: u32::from(held.guests()) }
    }

    /// Its players one by one, the host first.
    pub(crate) fn each(self) -> impl Iterator<Item = Audience> {
        let guests = (0..GUEST_SEATS).map(Audience::guest).filter(move |one| self.guests & one.guests != 0);
        self.host.then_some(Audience::HOST).into_iter().chain(guests)
    }

    pub(crate) fn and(self, other: Audience) -> Audience {
        Audience { host: self.host && other.host, guests: self.guests & other.guests }
    }

    pub(crate) fn or(self, other: Audience) -> Audience {
        Audience { host: self.host || other.host, guests: self.guests | other.guests }
    }

    pub(crate) fn without(self, other: Audience) -> Audience {
        Audience { host: self.host && !other.host, guests: self.guests & !other.guests }
    }

    /// Nobody: nothing is to be sent.
    pub(crate) fn is_empty(self) -> bool {
        !self.host && self.guests == 0
    }
}

/// Open world.
pub struct Lan {
    pub port: u16,
    pub shared: Arc<conn::Shared>,
    joined: Receiver<conn::Joined>,
    pub guests: Vec<Guest>,
    /// Guest whose state is installed (`None`: the host).
    pub active: Option<usize>,
    /// What the others were last told of the moves of each player (entity id).
    trackers: HashMap<i32, PlayerTracker>,
    /// Last broadcast equipment of each player.
    equip: HashMap<i32, Vec<Option<Stack>>>,
    /// Paired players: (observer, player shown), entity ids.
    pairs: HashSet<(i32, i32)>,
    /// The tracking pass's working buffers, kept from one tick to the next (emptied, never
    /// dropped): the pairs it finds.
    pairs_next: HashSet<(i32, i32)>,
    /// Departed guests whose files the write thread may not have written yet: their profile, and
    /// the counter it raises to 1 once it has.
    left_saves: Vec<(u128, Arc<std::sync::atomic::AtomicU64>)>,
    /// Some players' clients show another world than the others' (`lan_note_client_worlds`).
    split_worlds: bool,
    /// Command trees per level (packet body), former path only (`RUSTCRAFT_OPT_CMDPACKETBYTES=0`:
    /// read again from the file at publication; otherwise the levels' own bytes are sent).
    commands: Vec<Arc<[u8]>>,
    /// Stop of the multicast announcement.
    announce_stop: Arc<std::sync::atomic::AtomicBool>,
    /// Origin of the keep-alive challenges (milliseconds since opening).
    pub(crate) epoch: std::time::Instant,
    /// Ticks since the last send of the latencies.
    latency_ticks: u64,
    /// Players the events sent now are meant for (`Server::to_audience`); `None`: usual routing.
    audience: std::cell::Cell<Option<Audience>>,
}

/// Event to broadcast to all players (otherwise: to the current player only).
fn is_world(sv: &Server, e: &Event) -> bool {
    match e {
        Event::BlockUpdate { .. }
        | Event::SectionUpdate { .. }
        | Event::BlockDestruction { .. }
        | Event::BlockEvent { .. }
        | Event::BlockEntityData { .. }
        | Event::LightUpdate { .. }
        // Encoded as nothing: it reaches the host's own client only.
        | Event::BlocksAheadOfLight { .. }
        | Event::Sound(_)
        | Event::Particles(_)
        | Event::LevelEvent { .. }
        | Event::Explode(_)
        | Event::Score(_)
        | Event::Boss(_)
        | Event::Border(_)
        | Event::PlayerInfo(_)
        | Event::PlayersRemoved(_)
        | Event::TickingState { .. }
        | Event::TickingStep(_)
        | Event::Time { .. }
        | Event::Difficulty { .. }
        | Event::SpawnPosition { .. }
        | Event::ChunkBiomes(_)
        | Event::TabList { .. } => true,
        // A player's own screen effects, disk warning and server data reach that player only.
        Event::Misc(m) => !matches!(
            m,
            rc_client::misc::Misc::PostEffects(_)
                | rc_client::misc::Misc::LowDiskSpace
                | rc_client::misc::Misc::ServerData { .. }
        ),
        Event::Entity(ee) => match ee {
            EntityEvent::Event { id, event } => !(*id == sv.player_id && (22..=28).contains(event)),
            EntityEvent::Effect { id, .. } | EntityEvent::RemoveEffect { id, .. } => *id != sv.player_id,
            _ => true,
        },
        // Rain, thunder; immediate respawn and limited crafting (world rules, to everyone).
        Event::GameEvent { kind, .. } => matches!(kind, 1 | 2 | 7 | 8 | 11 | 12),
        Event::Attributes { entity, .. } => *entity != sv.player_id,
        // The messages of the players take their own way (`player_message.rs`).
        Event::Chat { component, .. } => world_key(component),
        _ => false,
    }
}

/// System messages broadcast by the game to all players (connections, advancements, deaths).
fn world_key(c: &rc_text::Component) -> bool {
    match &c.content {
        rc_text::Content::Translate { key, .. } => {
            key.starts_with("multiplayer.player.")
                || key.starts_with("chat.type.advancement.")
                || key.starts_with("death.")
        }
        _ => false,
    }
}

/// Body of the `commands` packet of permission level `op`, as the extractor wrote it: the bytes the
/// level keeps (`RUSTCRAFT_OPT_CMDPACKETBYTES`, or a world without the speed rule of the improved
/// minecarts: the file has it), or else a copy read from the file.
pub(crate) fn commands_body(sv: &Server, op: u8) -> Option<Arc<[u8]>> {
    let level = usize::from(op.min(4));
    if crate::commands::packet_kept_as_bytes() || !sv.minecart_improvements {
        return sv.cmd.levels.get(level).map(|l| Arc::clone(l.packet_bytes()));
    }
    if let Some(l) = &sv.lan {
        return l.commands.get(level).cloned();
    }
    let bytes = std::fs::read(rc_data::commands_path(&sv.data.version)).ok()?;
    split_levels(&bytes).get(level).cloned()
}

pub(crate) fn split_levels(bytes: &[u8]) -> Vec<Arc<[u8]>> {
    let mut out = Vec::new();
    let mut i = 0usize;
    while i + 4 <= bytes.len() {
        let n = u32::from_be_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]) as usize;
        i += 4;
        let Some(body) = bytes.get(i..i + n) else { break };
        out.push(Arc::from(body));
        i += n;
    }
    out
}

/// Advancement and statistics packets.
pub(crate) fn progress_packets(
    sv: &Server,
    ids: &rc_client::ids::Ids,
    p: &rc_client::progress::Progress,
    out: &mut Vec<Vec<u8>>,
) {
    use rc_client::progress::Progress;
    use rc_proto::Encode;
    let _ = sv;
    let mut w = Vec::new();
    match p {
        Progress::Advancements(u) => {
            write_varint(&mut w, ids.update_advancements);
            u.reset.encode(&mut w);
            write_varint(&mut w, u.added.len() as i32);
            for a in &u.added {
                rc_proto::write_str(&mut w, &a.id);
                a.parent.is_some().encode(&mut w);
                if let Some(p) = &a.parent {
                    rc_proto::write_str(&mut w, p);
                }
                a.display.is_some().encode(&mut w);
                if let Some(d) = &a.display {
                    rc_proto::nbt::write(&mut w, d.title.as_ref());
                    rc_proto::nbt::write(&mut w, d.description.as_ref());
                    encode::write_template(&mut w, &d.icon);
                    write_varint(&mut w, i32::from(d.frame));
                    let flags = i32::from(d.background.is_some()) | i32::from(d.toast) << 1 | i32::from(d.hidden) << 2;
                    flags.encode(&mut w);
                    if let Some(b) = &d.background {
                        rc_proto::write_str(&mut w, b);
                    }
                }
                write_varint(&mut w, a.requirements.len() as i32);
                for g in &a.requirements {
                    write_varint(&mut w, g.len() as i32);
                    for n in g {
                        rc_proto::write_str(&mut w, n);
                    }
                }
                false.encode(&mut w); // telemetry
                // 26.3: position out of the display, after the telemetry.
                a.x.encode(&mut w);
                a.y.encode(&mut w);
            }
            write_varint(&mut w, u.removed.len() as i32);
            for r in &u.removed {
                rc_proto::write_str(&mut w, r);
            }
            write_varint(&mut w, u.progress.len() as i32);
            for (id, crits) in &u.progress {
                rc_proto::write_str(&mut w, id);
                write_varint(&mut w, crits.len() as i32);
                for (n, at) in crits {
                    rc_proto::write_str(&mut w, n);
                    at.is_some().encode(&mut w);
                    if let Some(t) = at {
                        t.encode(&mut w);
                    }
                }
            }
            u.show.encode(&mut w);
        }
        Progress::SelectTab(t) => {
            write_varint(&mut w, ids.select_advancements_tab);
            t.is_some().encode(&mut w);
            if let Some(t) = t {
                rc_proto::write_str(&mut w, t);
            }
        }
        Progress::Stats(list) => {
            write_varint(&mut w, ids.award_stats);
            write_varint(&mut w, list.len() as i32);
            for (t, v, n) in list {
                write_varint(&mut w, *t);
                write_varint(&mut w, *v);
                write_varint(&mut w, *n);
            }
        }
    }
    out.push(w);
}

impl Server {
    /// Routing of an event when the world is open: host (memory link) and guests.
    pub(crate) fn lan_route(&self, e: Event) -> bool {
        let Some(l) = &self.lan else { return self.peer.send(e) };
        if let Some(audience) = l.audience.get() {
            return self.send_to_audience(l, audience, e);
        }
        // What a guest is told of the world while it comes into it is for itself alone.
        let coming = l.active.is_some_and(|i| !l.guests[i].joined);
        if coming || !is_world(self, &e) {
            return self.lan_send_current(l, e);
        }
        let mut packets = Vec::new();
        self.encode_event(&mut encode::EncState::default(), &e, &mut packets);
        // What happens in a world reaches only the players whose client shows it; checked only
        // once a dimension change has split them (otherwise every client shows this one).
        let world_event = l.split_worlds && self.belongs_to_world(&e);
        let shows_this_world = |w: Option<&str>| w == Some(self.dim.name.as_str());
        for (i, g) in l.guests.iter().enumerate() {
            if !g.joined && Some(i) != l.active {
                continue;
            }
            if world_event && !shows_this_world(self.seat_client_world(l, i)) {
                continue;
            }
            for p in &packets {
                let _ = g.out.send(p.clone());
            }
        }
        if world_event && !shows_this_world(Some(self.host_client_world(l))) {
            return false;
        }
        self.peer.send(e)
    }

    /// Runs `f` with the events it sends going to `audience` alone (an open world; closed, the
    /// host is the only player anyway).
    pub(crate) fn to_audience<R>(&self, audience: Audience, f: impl FnOnce() -> R) -> R {
        let Some(l) = &self.lan else { return f() };
        let before = l.audience.replace(Some(audience));
        let r = f();
        l.audience.set(before);
        r
    }

    /// Whether the events sent now go to players chosen by the caller ([`Server::to_audience`]).
    pub(crate) fn audience_chosen(&self) -> bool {
        self.lan.as_ref().is_some_and(|l| l.audience.get().is_some())
    }

    /// The players chosen by the caller for the events sent now; `None`: every player concerned.
    pub(crate) fn chosen_audience(&self) -> Option<Audience> {
        self.lan.as_ref().and_then(|l| l.audience.get())
    }

    /// Event to the players who see the current player (paired with it at the last tracking
    /// pass), not to the current player itself: what the game sends to the trackers of an entity.
    pub(crate) fn send_to_observers_of_current_player(&self, e: Event) {
        let Some(l) = &self.lan else { return };
        let mut audience = Audience { host: false, guests: 0 };
        for (k, g) in l.guests.iter().enumerate().take(GUEST_SEATS) {
            let Some(c) = &g.ctx else { continue };
            if !l.pairs.contains(&(c.player_id, self.player_id)) {
                continue;
            }
            // During a swap, the active guest's seat holds the host's state.
            if Some(k) == l.active {
                audience.host = true;
            } else {
                audience.guests |= 1 << k;
            }
        }
        if audience.host || audience.guests != 0 {
            self.send_to_audience(l, audience, e);
        }
    }

    /// Event to the players of `audience`, encoded once for the guests among them.
    fn send_to_audience(&self, l: &Lan, audience: Audience, e: Event) -> bool {
        let mut packets = Vec::new();
        for (k, g) in l.guests.iter().enumerate().take(GUEST_SEATS) {
            if audience.guests & (1 << k) == 0 {
                continue;
            }
            if packets.is_empty() {
                self.encode_event(&mut encode::EncState::default(), &e, &mut packets);
            }
            for p in &packets {
                let _ = g.out.send(p.clone());
            }
        }
        audience.host && self.peer.send(e)
    }

    /// Event to the current player only (host or installed guest).
    fn lan_send_current(&self, l: &Lan, e: Event) -> bool {
        let Some(i) = l.active else { return self.peer.send(e) };
        let mut packets = Vec::new();
        self.encode_event(&mut l.guests[i].enc.borrow_mut(), &e, &mut packets);
        let g = &l.guests[i];
        for p in packets {
            let _ = g.out.send(p);
        }
        true
    }

    /// Event to the current player only, even of a kind usually broadcast to everyone (team
    /// message). From a parked world, its own events reach nobody (like `send`).
    pub(crate) fn send_to_current(&self, e: Event) -> bool {
        if self.muted && self.belongs_to_world(&e) {
            return false;
        }
        match &self.lan {
            Some(l) => self.lan_send_current(l, e),
            None => self.peer.send(e),
        }
    }

    /// Event to the player of entity `player_id` only: the current player, or another player in
    /// game (host or guest); nobody when no player has that entity.
    pub(crate) fn send_to_player_entity(&self, player_id: i32, e: Event) {
        if player_id == self.player_id {
            let _ = self.send_to_current(e);
            return;
        }
        if let Some((seat, _)) = self.kept_players().find(|(_, c)| c.player_id == player_id) {
            self.send_to(seat, e);
        }
    }

    /// The kept states of the players in game other than the current player, in seat order,
    /// each with its seat in the form `as_player` expects: the installed guest's seat holds the
    /// host's state (`None`), any other seat counts once its guest joined and until it is gone
    /// (disconnected or kicked: out of the game's list at once, though its seat is freed only at
    /// the departures of the poll). The one place that says which seat holds a player in game:
    /// every walk of the other players goes through it.
    pub(crate) fn kept_players(&self) -> impl Iterator<Item = (Option<usize>, &ctx::PlayerCtx)> + '_ {
        let lan = self.lan.as_deref();
        let active = lan.and_then(|l| l.active);
        lan.into_iter().flat_map(|l| l.guests.iter().enumerate()).filter_map(move |(k, g)| {
            let c = g.ctx.as_deref()?;
            if Some(k) == active {
                Some((None, c))
            } else {
                (g.joined && !g.gone).then_some((Some(k), c))
            }
        })
    }

    /// Seats of the players in game other than the current player, in player-list order (the
    /// host, then the guests by arrival), for `as_player` (`None`: the host).
    pub(crate) fn other_player_seats(&self) -> Vec<Option<usize>> {
        let mut seats: Vec<Option<usize>> = self.kept_players().map(|(seat, _)| seat).collect();
        // Stable: the host first, the guests keep their arrival order.
        seats.sort_by_key(Option::is_some);
        seats
    }

    /// Opening to the local network: listening, announcement; returns the port (`port` 0: a free
    /// one chosen by the system). The guests' rights are the session's (`rights.rs`).
    pub(crate) fn lan_publish(&mut self, port: u16) -> Result<u16, String> {
        if self.lan.is_some() {
            return Err("already open".into());
        }
        let shared = Arc::new(self.lan_shared());
        if rc_data::env_str!("RUSTCRAFT_LAN_AUTH") == Some("0") {
            auth::VERIFY.store(false, Ordering::Relaxed);
        }
        let (tx, rx) = crossbeam_channel::unbounded();
        let port = conn::listen(port, shared.clone(), tx).map_err(|e| e.to_string())?;
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        announce::start(shared.motd.clone(), port, stop.clone());
        self.lan_open(port, shared, rx, stop);
        eprintln!("singleplayer: world opened to the local network on port {port}");
        Ok(port)
    }

    /// What the connections of the guests need of the world.
    pub(crate) fn lan_shared(&self) -> conn::Shared {
        let level_name = self.level.name.clone();
        let motd = format!("{} - {}", self.name, level_name);
        let tags = std::sync::Mutex::new(self.regs.tags.clone());
        conn::Shared {
            data: self.data.clone(),
            ids: *self.peer.ids(),
            motd,
            max_players: 1 + GUEST_SEATS,
            online: std::sync::atomic::AtomicUsize::new(1),
            names: std::sync::Mutex::new(vec![(self.name.clone(), self.uuid, true)]),
            synced: self.regs.synced.clone(),
            contents: self.regs.contents.clone(),
            known_packs: std::sync::Mutex::new(self.regs.known_packs.clone()),
            tags,
            stop: std::sync::atomic::AtomicBool::new(false),
            icon: conn::world_icon(&self.world),
            authenticated: true,
            host: (self.name.clone(), self.uuid),
            status: std::sync::Mutex::new(None),
            features: self.features.clone(),
            session_id: conn::random_session_id(),
        }
    }

    /// The world takes in the guests who come through `joined`.
    pub(crate) fn lan_open(
        &mut self,
        port: u16,
        shared: Arc<conn::Shared>,
        joined: Receiver<conn::Joined>,
        announce_stop: Arc<std::sync::atomic::AtomicBool>,
    ) {
        let commands = if crate::commands::packet_kept_as_bytes() {
            Vec::new()
        } else {
            std::fs::read(rc_data::commands_path(&self.data.version)).map(|b| split_levels(&b)).unwrap_or_default()
        };
        self.lan = Some(Box::new(Lan {
            port,
            shared,
            joined,
            guests: Vec::new(),
            active: None,
            trackers: HashMap::new(),
            equip: HashMap::new(),
            pairs: HashSet::new(),
            pairs_next: HashSet::new(),
            left_saves: Vec::new(),
            split_worlds: false,
            commands,
            announce_stop,
            epoch: now(),
            latency_ticks: 0,
            audience: std::cell::Cell::new(None),
        }));
    }

    /// Runs `f` with the state of guest `i` installed, in the guest's own world (the one its
    /// client shows), like the game where each player acts in its own world; the world the
    /// server worked in comes back afterwards, also when the guest went to another one (portal,
    /// respawn, `execute in … tp`): it goes there alone.
    pub(crate) fn as_guest<T>(&mut self, i: usize, f: impl FnOnce(&mut Server) -> T) -> T {
        if !self.install_guest(i) {
            return f(self);
        }
        let worked_in = self.dim.name.clone();
        let r = self.in_players_world(f);
        if self.dim.name != worked_in {
            // Muted: the exchange must not take the players of that world out of its boss bars.
            let muted = std::mem::replace(&mut self.muted, true);
            self.enter_world(&worked_in);
            self.muted = muted;
        }
        self.uninstall_guest(i);
        r
    }

    /// Runs `f` with the state of player `who` installed (`None`: the host), in its own world,
    /// whatever the current player, who is restored afterwards (a hit from one player on
    /// another).
    pub(crate) fn as_player<T>(&mut self, who: Option<usize>, f: impl FnOnce(&mut Server) -> T) -> T {
        let cur = self.lan.as_ref().and_then(|l| l.active);
        if cur == who {
            return f(self);
        }
        if let Some(i) = cur {
            self.uninstall_guest(i);
        }
        let r = match who {
            None => self.in_players_world(f),
            Some(k) => self.as_guest(k, f),
        };
        if let Some(i) = cur {
            self.install_guest(i);
        }
        r
    }

    /// Installs player `who` (`None`: the host) in place of the current one, without going to
    /// its world: it must stand in the world the server works in. The caller puts the player it
    /// found back the same way (a mob of the entity walk ticking with the player it fights).
    pub(crate) fn switch_installed_player(&mut self, who: Option<usize>) {
        let current = self.installed_seat();
        if current == who {
            return;
        }
        if let Some(i) = current {
            self.uninstall_guest(i);
        }
        if let Some(k) = who {
            self.install_guest(k);
        }
    }

    /// Installs the state of guest `i` (the current host); false if it has no state.
    fn install_guest(&mut self, i: usize) -> bool {
        let Some(mut c) = self.lan.as_mut().and_then(|l| l.guests.get_mut(i)).and_then(|g| g.ctx.take()) else {
            return false;
        };
        self.swap_player(&mut c);
        // During the swap, the guest's seat keeps the host's state.
        if let Some(l) = &mut self.lan {
            l.guests[i].ctx = Some(c);
            l.active = Some(i);
        }
        true
    }

    /// Restores the host after `install_guest(i)`.
    fn uninstall_guest(&mut self, i: usize) {
        let Some(mut c) = self.lan.as_mut().and_then(|l| l.guests.get_mut(i)).and_then(|g| g.ctx.take()) else {
            return;
        };
        if let Some(l) = &mut self.lan {
            l.active = None;
        }
        self.swap_player(&mut c);
        if let Some(g) = self.lan.as_mut().and_then(|l| l.guests.get_mut(i)) {
            g.ctx = Some(c);
        }
    }

    /// Seat of the player with this profile, in the form expected by `as_player` (`None`: the
    /// host); `None` if they are not (or no longer) in the world.
    pub(crate) fn seat_of_uuid(&self, uuid: u128) -> Option<Option<usize>> {
        if self.uuid == uuid {
            return Some(self.lan.as_ref().and_then(|l| l.active));
        }
        self.kept_players().find(|(_, c)| c.uuid == uuid).map(|(seat, _)| seat)
    }

    /// Seat of the player of entity `id`, in the form expected by `as_player` (`None`: the host);
    /// `None` if no player has that id. Every seat holding a state counts, a guest still joining
    /// included (it may come back seated in its saved vehicle).
    pub(crate) fn seat_holding_player(&self, id: i32) -> Option<Option<usize>> {
        let active = self.lan.as_ref().and_then(|l| l.active);
        if self.player_id == id {
            return Some(active);
        }
        let l = self.lan.as_ref()?;
        let k = l.guests.iter().position(|g| g.ctx.as_ref().is_some_and(|c| c.player_id == id))?;
        // While guest `k` is installed, its seat holds the host's state.
        Some(if Some(k) == active { None } else { Some(k) })
    }

    /// Runs `f` with the player of entity `id` installed (directly when it is the installed one):
    /// a passenger named in a vehicle's list, the player credited with a death; `None` when no
    /// player has that id any more.
    pub(crate) fn on_player_by_id<T>(&mut self, id: i32, f: impl FnOnce(&mut Server) -> T) -> Option<T> {
        let seat = self.seat_holding_player(id)?;
        Some(self.as_player(seat, f))
    }

    /// Player of entity `id` other than the current player: their seat (`None`: the host), their
    /// position, box, dead, game mode.
    pub(crate) fn lan_player(&self, id: i32) -> Option<OtherPlayer> {
        let (who, c) = self.kept_players().find(|(_, c)| c.player_id == id)?;
        Some((who, c.pos, crate::mobs::guest_box(c), c.vit.dead, c.game_mode))
    }

    /// Living players in game other than the current player, in player-list order: their seat
    /// for `as_player` (`None`: the host), entity id, position, box, game mode. Read without
    /// installing anyone (empty outside the local network, and in a parked world, where they do
    /// not stand: an explosion there does not reach them).
    pub(crate) fn lan_peers(&self) -> Vec<Peer> {
        let living_here = |c: &ctx::PlayerCtx| !c.vit.dead && self.stands_here(&c.client_world);
        let mut v: Vec<Peer> = self
            .kept_players()
            .filter(|(_, c)| living_here(c))
            .map(|(who, c)| Peer { who, id: c.player_id, pos: c.pos, bbox: crate::mobs::guest_box(c), game_mode: c.game_mode })
            .collect();
        // Stable: the host first, like the player list, the guests in their arrival order.
        v.sort_by_key(|p| p.who.is_some());
        v
    }

    /// Network loop: new guests, guest packets, departures.
    pub(crate) fn lan_poll(&mut self) {
        self.lan_poll_with(now);
    }

    /// [`Self::lan_poll`] reading the time of each keep-alive reply from `now` (tests give a
    /// fixed instant instead of the machine's clock).
    pub(crate) fn lan_poll_with(&mut self, now: impl Fn() -> std::time::Instant) {
        let Some(l) = &self.lan else { return };
        let mut new = Vec::new();
        while let Ok(j) = l.joined.try_recv() {
            new.push(j);
        }
        for j in new {
            // Everything of its arrival goes out in one piece.
            let out = j.out.clone();
            let _ = out.send(conn::MARK);
            self.lan_join(j);
            let _ = out.send(conn::MARK);
        }
        let n = self.lan.as_ref().map_or(0, |l| l.guests.len());
        for i in 0..n {
            let mut packets = Vec::new();
            let mut gone = false;
            if let Some(g) = self.lan.as_ref().and_then(|l| l.guests.get(i)) {
                loop {
                    match g.inp.try_recv() {
                        Ok(p) => packets.push(p),
                        Err(crossbeam_channel::TryRecvError::Empty) => break,
                        Err(crossbeam_channel::TryRecvError::Disconnected) => {
                            gone = true;
                            break;
                        }
                    }
                }
            }
            // Keep-alive replies, chunk acknowledgements, echo: handled by the connection.
            packets.retain(|p| !self.lan_keep_alive_answer(i, p, &now) && !self.lan_connection_packet(i, p));
            if !packets.is_empty() {
                self.as_guest(i, |sv| {
                    for p in packets {
                        sv.dispatch_packet(&p);
                    }
                });
            }
            if gone && let Some(g) = self.lan.as_mut().and_then(|l| l.guests.get_mut(i)) {
                g.gone = true;
            }
        }
        // Departures.
        let gone: Vec<usize> = self
            .lan
            .as_ref()
            .map(|l| l.guests.iter().enumerate().filter(|(_, g)| g.gone).map(|(i, _)| i).collect())
            .unwrap_or_default();
        for i in gone.into_iter().rev() {
            self.lan_leave(i);
        }
    }

    /// Start, then end, of what one tick sends the guests ([`conn::MARK`]).
    pub(crate) fn lan_tick_mark(&self) {
        for g in self.lan.iter().flat_map(|l| &l.guests) {
            let _ = g.out.send(conn::MARK);
        }
    }

    /// Packet from a client (host or current guest).
    pub(crate) fn dispatch_packet(&mut self, p: &[u8]) {
        if self.progress_packet(p) || self.life_packet(p) || self.mobs_packet(p) || self.commands_packet(p) {
            return;
        }
        match crate::input::decode(self.peer.ids(), p) {
            Ok(i) => self.handle(i),
            Err(e) => eprintln!("singleplayer: unreadable packet: {e}"),
        }
    }

    pub(crate) fn lan_join(&mut self, j: conn::Joined) {
        // Same profile already in game: the game kicks the old connection, then lets the
        // new one in.
        if let Some(old) = self.lan.as_ref().and_then(|l| l.guests.iter().position(|g| g.uuid == j.uuid)) {
            self.lan_kick(old, "multiplayer.disconnect.duplicate_login");
            self.lan_leave(old);
        }
        if self.lan.as_ref().is_some_and(|l| l.guests.len() >= GUEST_SEATS) {
            // The login's own check reads the player count before the players still in configuration
            // are counted, so two guests arriving together can both pass it; the game would then
            // take a ninth player, but the tracking has seven guest seats (`GUEST_SEATS`), and a
            // guest without a seat would see no mob at all.
            eprintln!("lan: {} refused, every guest seat is taken", j.name);
            self.refuse_guest(&j, rc_text::Component::translate("multiplayer.disconnect.server_full", Vec::new()));
            return;
        }
        let (op, imposed) = (self.level_of_seat(Some(0)), self.mode_imposed_on_arrival());
        // Requested view capped by the server's (the host's).
        let req_view = i32::from(j.info.view_distance);
        let view = req_view.clamp(2, self.lan_server_view());
        self.await_left_save(Some(j.uuid));
        let mut ctx = match self.new_player_ctx(&j.name, j.uuid, view, op, imposed) {
            Ok(ctx) => ctx,
            Err(e) => {
                eprintln!("lan: {} refused, {e}", j.name);
                self.refuse_guest(&j, e.told());
                return;
            }
        };
        ctx.model = (j.info.skin_parts, j.info.main_hand);
        // Saved asleep: the bed is freed in its world, seen by the players already in the game.
        if let Some(bed) = ctx.vit.sleeping.take() {
            ctx.vit.sleep_timer = 0;
            self.in_world(&ctx.client_world, |sv| sv.free_bed_of_saved_sleeper(bed, ctx.pos, ctx.yaw));
        }
        let id = ctx.player_id;
        let ctx_pos = ctx.pos;
        let Some(l) = &mut self.lan else { return };
        l.guests.push(Guest {
            name: j.name.clone(),
            uuid: j.uuid,
            out: j.out,
            inp: j.inp,
            ctx: Some(Box::new(ctx)),
            enc: RefCell::new(encode::EncState::default()),
            gone: false,
            joined: false,
            net: GuestNet {
                properties: j.properties,
                latency: j.latency,
                allow_listing: j.info.allow_listing,
                keep_time: Some(now()),
                ..Default::default()
            },
            req_view,
            chunks: ChunkFlow::default(),
            moves: (ctx_pos, 0, 0),
        });
        l.shared.online.fetch_add(1, Ordering::AcqRel);
        if let Ok(mut n) = l.shared.names.lock() {
            n.push((j.name.clone(), j.uuid, j.info.allow_listing));
        }
        let i = l.guests.len() - 1;
        eprintln!("lan: {} joined the game (entity {id})", j.name);
        // Guest enters the game: like the host, then the items and orbs already there. The other
        // players and the mobs: by their tracking (`lan_show_players`, `update_mob_observers`),
        // once the guest's chunks have reached it.
        self.as_guest(i, |sv| {
            sv.note_arrival();
            sv.join();
            sv.reannounce_items_to_current_client();
            sv.reannounce_orbs();
        });
        if let Some(g) = self.lan.as_mut().and_then(|l| l.guests.get_mut(i)) {
            g.joined = true;
        }
        self.lan_note_client_worlds();
        self.as_guest(i, |sv| {
            sv.load_root_vehicle(); // F04: remounts the saved vehicle, seen by the others
            // One more player in its world: that world's sleepers list refreshed.
            sv.update_sleeping_list();
        });
    }

    /// The installed guest arrives: the game reads the chunks around it (7 × 7) before it is in the
    /// world, so it hears nothing of their reading. Ours come in the next ticks: remembered here
    /// until each one is read.
    fn note_arrival(&mut self) {
        let (x, z) = self.chunk_pos();
        let around = (x - 3..=x + 3).flat_map(|x| (z - 3..=z + 3).map(move |z| (x, z)));
        let unread = around.filter(|p| !self.deco.adopted.contains(p)).collect();
        let world = self.dim.name.clone();
        if let Some(g) = self.lan.as_mut().and_then(|l| l.active.and_then(|i| l.guests.get_mut(i))) {
            g.net.arrival = (world, unread);
        }
    }

    /// Whether chunk `p` of this world is one player `seat` (`None`: the host) waits for to arrive.
    pub(crate) fn arrives_with_chunk(&self, seat: Option<usize>, p: (i32, i32)) -> bool {
        let guest = self.lan.as_ref().and_then(|l| l.guests.get(seat?));
        guest.is_some_and(|g| g.net.arrival.0 == self.dim.name && g.net.arrival.1.contains(&p))
    }

    /// The entities of chunk `p` of this world are read: no arrival waits for it any more.
    pub(crate) fn arrival_chunk_read(&mut self, p: (i32, i32)) {
        for g in self.lan.iter_mut().flat_map(|l| &mut l.guests) {
            if g.net.arrival.0 == self.dim.name {
                g.net.arrival.1.retain(|q| *q != p);
            }
        }
    }

    /// A profile back while the save of its departure may still be queued on the write thread
    /// (a quick reconnection, or the same profile logging in again, which makes the old
    /// connection leave just before): the thread finishes its queue first, so that the files read
    /// for the return are that save's, like the game, which writes a departing player's files
    /// before anyone can join. Otherwise the return read the files of before the departure.
    /// `None`: any profile (the world closes to the network and may be opened again at once).
    fn await_left_save(&mut self, uuid: Option<u128>) {
        let Some(l) = &mut self.lan else { return };
        l.left_saves.retain(|(_, w)| w.load(Ordering::Acquire) == 0);
        if !l.left_saves.iter().any(|(u, _)| uuid.is_none_or(|id| id == *u)) {
            return;
        }
        l.left_saves.clear();
        if let Some(w) = self.writer.take() {
            // Like the closing save: what this thread could not write goes away with it.
            let failed = w.failed.clone();
            w.finish();
            self.tell_storage_failures(failed.take());
        }
    }

    /// The newcomer does not enter the game, and is told why.
    fn refuse_guest(&self, j: &conn::Joined, why: rc_text::Component) {
        let mut out = Vec::new();
        self.encode_event(&mut encode::EncState::default(), &Event::Kicked(Box::new(why)), &mut out);
        for p in out {
            let _ = j.out.send(p);
        }
    }

    pub(crate) fn lan_leave(&mut self, i: usize) {
        let Some(name) = self.lan.as_ref().and_then(|l| l.guests.get(i)).map(|g| g.name.clone()) else { return };
        // Told first, before anything of the player goes away.
        let shown = self.as_guest(i, |sv| sv.player_display_name());
        let mut left = rc_text::Component::translate("multiplayer.player.left", vec![rc_text::Arg::Component(shown)]);
        left.style.color = Some(0xFFFF55);
        let _ = self.send(Event::Chat { component: Box::new(left), tag: ChatTag::System });
        // Forced wake-up of the sleeper (bed freed, list refreshed after the removal), save of the
        // player, then removal for the others.
        let left = self.as_guest(i, |sv| {
            sv.stop_sleep_in_bed(true, false);
            let written = sv.write_leaving_guest();
            (sv.uuid, sv.player_id, sv.pos, sv.dim.name.clone(), written)
        });
        let (uuid, id, pos, world, written) = left;
        // A test run started by them keeps laying its grid around where they were.
        self.tests_player_left(uuid, pos);
        let Some(l) = &mut self.lan else { return };
        l.left_saves.retain(|(_, w)| w.load(Ordering::Acquire) == 0);
        l.left_saves.push((uuid, written));
        l.guests.remove(i);
        l.shared.online.fetch_sub(1, Ordering::AcqRel);
        if let Ok(mut n) = l.shared.names.lock() {
            n.retain(|x| x.1 != uuid);
        }
        l.trackers.remove(&id);
        l.equip.remove(&id);
        l.pairs.retain(|&(a, b)| a != id && b != id);
        self.mobs_forget_guest_seat(i);
        self.lan_note_client_worlds();
        // Its entity leaves the world it stood in: the players standing there are told.
        self.in_world(&world, |s| {
            let _ = s.send(Event::Entity(EntityEvent::Remove(vec![id])));
            s.waypoints_sync();
            s.life.sign_editors.retain(|_, u| *u != uuid);
        });
        let _ = self.send(Event::PlayersRemoved(vec![uuid]));
        // One player less in the world it stood in: that world's sleepers list refreshed.
        self.in_world(&world, Server::update_sleeping_list);
        self.generation_follows_players_left_in(&world);
        eprintln!("lan: {name} left the game");
    }

    /// The installed guest leaves the game: counted, written to its file, then its vehicle and its
    /// pearls leave with it. Returns the number that becomes 1 once the file is written.
    fn write_leaving_guest(&mut self) -> Arc<std::sync::atomic::AtomicU64> {
        self.maps_forget_player();
        self.award_custom("leave_game", 1);
        let mut jobs = vec![crate::save::Job::Dat {
            path: self.pdata.path.clone(),
            nbt: crate::nbtio::encode_root(&self.player_nbt()),
            backup: true,
        }];
        self.progress_save_jobs(&mut jobs);
        let written = Arc::new(std::sync::atomic::AtomicU64::new(0));
        jobs.push(crate::save::Job::Ack(written.clone(), 1));
        self.writer.get_or_insert_with(crate::save::Writer::new).send(jobs);
        self.close_menu(true);
        self.unload_with_leaving_player();
        written
    }

    /// The host closes the world: the guests in game leave first, in their order. Unlike one who
    /// leaves by itself, a guest in bed stays there: its file keeps the bed, freed when it is back.
    pub(crate) fn lan_leave_at_closing(&mut self) {
        while let Some(i) = self.lan.as_ref().and_then(|l| l.guests.iter().position(|g| g.joined)) {
            self.as_guest(i, |sv| sv.write_leaving_guest());
            if let Some(l) = &mut self.lan {
                l.guests.remove(i);
            }
            self.mobs_forget_guest_seat(i);
        }
    }

    /// Guest seat `seat` freed: the entities of every world forget that guest, and the guests
    /// seated above it move down one seat in their tracking.
    fn mobs_forget_guest_seat(&mut self, seat: usize) {
        let parked = self.dims.parked.iter_mut().flat_map(|w| w.mobs.list.iter_mut());
        for m in parked.chain(self.mobs.list.iter_mut()) {
            m.track.guest_seat_freed(seat);
        }
        for held in self.dims.parked.iter_mut().flat_map(|w| w.observers_by_distance()) {
            held.guest_seat_freed(seat);
        }
        for (_, held) in self.held_by_distance() {
            held.guest_seat_freed(seat);
        }
    }

    /// Player `uuid` as the player lists show it.
    pub(crate) fn player_list_entry(&self, uuid: u128, name: &str, game_mode: i32, skin: u8) -> InfoEntry {
        InfoEntry {
            uuid,
            profile: Some((name.to_owned(), self.profile_properties(uuid))),
            chat_session: Some(false),
            chat_key: None,
            game_mode: Some(game_mode),
            listed: Some(true),
            latency: Some(self.lan_latency(uuid)),
            display_name: Some(None),
            list_order: Some(0),
            show_hat: Some(skin & crate::play::HAT != 0),
        }
    }

    /// To an arriving guest: what the server list says of this world (name and icon).
    pub(crate) fn lan_server_data(&self) {
        let Some(l) = self.lan.as_ref().filter(|l| l.active.is_some()) else { return };
        let motd = Box::new(rc_text::Component::text(&l.shared.motd));
        let icon = l.shared.icon.as_deref().and_then(conn::icon_bytes);
        self.send_personal(Event::Misc(rc_client::misc::Misc::ServerData { motd, icon }));
    }

    /// To an arriving guest: the players already there, in its player list.
    pub(crate) fn lan_list_others(&self) {
        let Some(l) = self.lan.as_ref().filter(|l| l.active.is_some()) else { return };
        let me = l.active;
        let mut players: Vec<(u128, String, i32, u8)> = Vec::new();
        // The host first: their state is in the guest's seat during the swap.
        for k in me.into_iter().chain((0..l.guests.len()).filter(|k| Some(*k) != me)) {
            let g = &l.guests[k];
            if Some(k) != me && !g.joined {
                continue;
            }
            let Some(c) = &g.ctx else { continue };
            players.push((c.uuid, c.name.clone(), c.game_mode, c.model.0));
        }
        let entries = players
            .iter()
            .map(|(uuid, name, game_mode, skin)| self.player_list_entry(*uuid, name, *game_mode, *skin))
            .collect();
        self.send_personal(Event::PlayerInfo(new_in_player_list(entries)));
    }

    /// Event to the current player only.
    pub(crate) fn send_personal(&self, e: Event) {
        let Some(l) = &self.lan else {
            let _ = self.peer.send(e);
            return;
        };
        match l.active {
            None => {
                let _ = self.peer.send(e);
            }
            Some(i) => {
                let mut out = Vec::new();
                self.encode_event(&mut l.guests[i].enc.borrow_mut(), &e, &mut out);
                for p in out {
                    let _ = l.guests[i].out.send(p);
                }
            }
        }
    }

    /// Event to the players other than the current player whose feet are within
    /// `radius` of `at` (closed world: nobody else). Only players of the world the server works
    /// in count, like the game (from a parked world: nobody).
    pub(crate) fn send_others_near(&self, at: [f64; 3], radius: f64, e: Event) {
        let Some(l) = &self.lan else { return };
        let near = |c: &ctx::PlayerCtx| {
            let p = c.pos;
            let d = [at[0] - p[0], at[1] - p[1], at[2] - p[2]];
            self.stands_here(&c.client_world) && d[0] * d[0] + d[1] * d[1] + d[2] * d[2] < radius * radius
        };
        let mut out = Vec::new();
        for (k, g) in l.guests.iter().enumerate() {
            // During a swap, the active guest's context holds the host's state.
            if Some(k) == l.active || !g.joined || !g.ctx.as_deref().is_some_and(near) {
                continue;
            }
            if out.is_empty() {
                self.encode_event(&mut encode::EncState::default(), &e, &mut out);
            }
            for p in &out {
                let _ = g.out.send(p.clone());
            }
        }
        if let Some(i) = l.active
            && l.guests[i].ctx.as_deref().is_some_and(near)
        {
            let _ = self.peer.send(e);
        }
    }

    /// Whether a player whose client shows `client_world` stands in the world the server works
    /// in: never while it works in a parked one (`in_world`, parked tick), where what happens must
    /// not reach or touch the players.
    pub(crate) fn stands_here(&self, client_world: &str) -> bool {
        !self.muted && client_world == self.dim.name
    }

    /// Whether the current player stands in the world the server works in (its client shows it):
    /// a guest's own packets, tick and commands run in its world (`as_guest`), so this is false
    /// only during a visit to another world (`execute in`, a world ticked without the player).
    pub(crate) fn player_stands_here(&self) -> bool {
        self.stands_here(&self.client_world)
    }

    /// Whether a player in game (the current one, the host or a guest) stands in world `name`.
    pub(crate) fn someone_stands_in(&self, name: &str) -> bool {
        self.client_world == name || self.others_stand_in(name)
    }

    /// Whether a player in game other than the current one stands in world `name`.
    pub(crate) fn others_stand_in(&self, name: &str) -> bool {
        self.lan_others().any(|c| c.client_world == name)
    }

    /// The first joined guest standing in world `name` (outside a swap): its seat.
    pub(crate) fn first_guest_standing_in(&self, name: &str) -> Option<usize> {
        let l = self.lan.as_ref()?;
        l.guests.iter().position(|g| g.joined && !g.gone && g.ctx.as_ref().is_some_and(|c| c.client_world == name))
    }

    /// Whether the server works in the host's world (the one `game_tick` simulates with the
    /// server-wide parts), whoever is installed.
    pub(crate) fn works_in_host_world(&self) -> bool {
        match &self.lan {
            Some(l) => self.host_client_world(l) == self.dim.name,
            None => self.client_world == self.dim.name,
        }
    }

    /// The guest of seat `seat` stands in a world ticked away from the host's this tick: its own
    /// phases ran in that world's entity walk (`dims_tick`), its own tick skips them.
    pub(crate) fn note_world_part_ticked(&mut self, seat: usize) {
        if let Some(c) = self.lan.as_mut().and_then(|l| l.guests.get_mut(seat)).and_then(|g| g.ctx.as_mut()) {
            c.world_part_ticked = true;
        }
    }

    /// Whether the installed guest's phases already ran this tick in its world's walk (read once).
    fn take_world_part_ticked(&mut self) -> bool {
        let seat = self.lan.as_mut().and_then(|l| l.active.and_then(|i| l.guests.get_mut(i)));
        seat.and_then(|g| g.ctx.as_mut()).is_some_and(|c| std::mem::take(&mut c.world_part_ticked))
    }

    /// The other players standing in the world the server works in: their state. One removed from
    /// the world after its death stands nowhere until it respawns.
    pub(crate) fn lan_others_here(&self) -> impl Iterator<Item = &ctx::PlayerCtx> {
        self.lan_others().filter(|c| self.stands_here(&c.client_world) && !c.vit.removed_after_death())
    }

    /// The same for the current player: it stands in the world the server works in.
    pub(crate) fn player_present_here(&self) -> bool {
        self.player_stands_here() && !self.life.vit.removed_after_death()
    }

    /// The joined guests standing in the world the server works in, with their seat: only they
    /// count among its players (spawners, natural spawns, simulated chunks), like the game's
    /// per-world player list.
    pub(crate) fn joined_guests_here(&self) -> impl Iterator<Item = (usize, &ctx::PlayerCtx)> {
        self.lan.iter().flat_map(|l| l.guests.iter().enumerate()).filter_map(move |(k, g)| {
            g.ctx.as_deref().filter(|c| g.joined && !g.gone && self.stands_here(&c.client_world)).map(|c| (k, c))
        })
    }

    /// The world the client of seat `k` shows: during a swap the active seat holds the host's
    /// state, the guest's own being installed.
    pub(crate) fn seat_client_world<'a>(&'a self, l: &'a Lan, k: usize) -> Option<&'a str> {
        if Some(k) == l.active {
            return Some(&self.client_world);
        }
        l.guests[k].ctx.as_ref().map(|c| c.client_world.as_str())
    }

    /// The world the host's client shows (kept in the active seat during a swap).
    fn host_client_world<'a>(&'a self, l: &'a Lan) -> &'a str {
        match l.active.and_then(|i| l.guests[i].ctx.as_ref()) {
            Some(host) => &host.client_world,
            None => &self.client_world,
        }
    }

    /// The current player's client now shows the active world (a dimension change or a respawn
    /// elsewhere, its `respawn` packet on the way): the others' tracking and the world events
    /// follow it from now on.
    pub(crate) fn player_enters_active_world(&mut self) {
        self.client_world.clone_from(&self.dim.name);
        self.lan_note_client_worlds();
    }

    /// Notes whether the players' clients show different worlds: only then is each world event
    /// checked against each player's world (one comparison per event would cost every send).
    fn lan_note_client_worlds(&mut self) {
        let Some(l) = &self.lan else { return };
        let mine = self.client_world.as_str();
        let split = l.guests.iter().filter_map(|g| g.ctx.as_ref()).any(|c| c.client_world != mine);
        if let Some(l) = &mut self.lan {
            l.split_worlds = split;
        }
    }

    /// The other players in game than the current player (host included during a swap):
    /// their state, whatever world the server works in. Closed world: none.
    pub(crate) fn lan_others(&self) -> impl Iterator<Item = &ctx::PlayerCtx> {
        self.lan.iter().flat_map(|l| {
            l.guests
                .iter()
                .enumerate()
                .filter(move |(k, g)| g.joined || Some(*k) == l.active)
                .filter_map(|(_, g)| g.ctx.as_deref())
        })
    }

    /// Event specific to each player (built with its entity id), sent to
    /// each: host and guests in game (closed world: the current player only).
    pub(crate) fn send_each_player(&self, f: impl Fn(i32) -> Event) {
        if self.muted && self.belongs_to_world(&f(self.player_id)) {
            return;
        }
        let Some(l) = &self.lan else {
            let _ = self.peer.send(f(self.player_id));
            return;
        };
        // During a swap, the active guest's seat holds the host's state.
        let id_of = |k: usize| if Some(k) == l.active { Some(self.player_id) } else { l.guests[k].ctx.as_ref().map(|c| c.player_id) };
        let host = match l.active {
            None => Some(self.player_id),
            Some(i) => l.guests[i].ctx.as_ref().map(|c| c.player_id),
        };
        if let Some(id) = host {
            let _ = self.peer.send(f(id));
        }
        for (k, g) in l.guests.iter().enumerate() {
            if !g.joined && Some(k) != l.active {
                continue;
            }
            let Some(id) = id_of(k) else { continue };
            let mut out = Vec::new();
            self.encode_event(&mut g.enc.borrow_mut(), &f(id), &mut out);
            for p in out {
                let _ = g.out.send(p);
            }
        }
    }

    /// Event to everyone except guest `skip` (host included).
    pub(crate) fn send_others(&self, skip: usize, e: Event) {
        let Some(l) = &self.lan else { return };
        let mut out = Vec::new();
        self.encode_event(&mut encode::EncState::default(), &e, &mut out);
        for (k, g) in l.guests.iter().enumerate() {
            if k == skip || !g.joined {
                continue;
            }
            for p in &out {
                let _ = g.out.send(p.clone());
            }
        }
        let _ = self.peer.send(e);
    }

    /// Players of the world in order of entry: (game mode, position) of the current player
    /// (the host outside a swap), then of the guests who entered (none in a parked world).
    pub(crate) fn world_players(&self) -> Vec<(i32, [f64; 3])> {
        let mut out = vec![(self.game_mode, self.pos)];
        if let Some(l) = &self.lan {
            for (k, g) in l.guests.iter().enumerate() {
                if Some(k) != l.active && (!g.joined || g.gone) {
                    continue;
                }
                if let Some(c) = g.ctx.as_ref().filter(|c| self.stands_here(&c.client_world)) {
                    out.push((c.game_mode, c.pos));
                }
            }
        }
        out
    }

    /// Event built for each player from their position (feet) and whether they stand in the world
    /// the server works in, sent to them alone: host and guests who entered.
    pub(crate) fn send_each_player_at(&self, f: impl Fn([f64; 3], bool) -> Event) {
        let Some(l) = &self.lan else {
            let _ = self.peer.send(f(self.pos, self.player_stands_here()));
            return;
        };
        // During a swap, the current guest's seat keeps the host's state.
        let at = |c: &ctx::PlayerCtx| (c.pos, self.stands_here(&c.client_world));
        let current = (self.pos, self.player_stands_here());
        let host = l.active.and_then(|i| l.guests[i].ctx.as_deref()).map_or(current, at);
        for (k, g) in l.guests.iter().enumerate() {
            if Some(k) != l.active && (!g.joined || g.gone) {
                continue;
            }
            let (pos, here) = if Some(k) == l.active {
                current
            } else {
                g.ctx.as_deref().map_or((self.pos, false), at)
            };
            let mut out = Vec::new();
            self.encode_event(&mut g.enc.borrow_mut(), &f(pos, here), &mut out);
            for p in out {
                let _ = g.out.send(p);
            }
        }
        let _ = self.peer.send(f(host.0, host.1));
    }

    /// Event specific to each player (action bar...) sent to everyone: host and guests who entered
    /// (the current player included during a swap).
    pub(crate) fn send_all_players(&self, e: Event) {
        let Some(l) = &self.lan else {
            let _ = self.peer.send(e);
            return;
        };
        for (k, g) in l.guests.iter().enumerate() {
            if Some(k) != l.active && (!g.joined || g.gone) {
                continue;
            }
            let mut out = Vec::new();
            self.encode_event(&mut g.enc.borrow_mut(), &e, &mut out);
            for p in out {
                let _ = g.out.send(p);
            }
        }
        let _ = self.peer.send(e);
    }

    /// Event specific to each player (action bar...) sent to the players in game standing in the
    /// world the server works in (the current player included during a swap), like the game's
    /// messages to a world's own players. Closed world: the host.
    pub(crate) fn send_to_players_here(&self, e: Event) {
        let Some(l) = &self.lan else {
            let _ = self.peer.send(e);
            return;
        };
        let here = Some(self.dim.name.as_str());
        for (k, g) in l.guests.iter().enumerate() {
            let in_game = Some(k) == l.active || (g.joined && !g.gone);
            if !in_game || self.seat_client_world(l, k) != here {
                continue;
            }
            let mut out = Vec::new();
            self.encode_event(&mut g.enc.borrow_mut(), &e, &mut out);
            for p in out {
                let _ = g.out.send(p);
            }
        }
        if Some(self.host_client_world(l)) == here {
            let _ = self.peer.send(e);
        }
    }

    /// The guests' own ticks, after the worlds, then what the players show each other at once.
    pub(crate) fn lan_guests_tick(&mut self) {
        self.lan_keep_alive();
        let n = self.lan.as_ref().map_or(0, |l| l.guests.len());
        for i in 0..n {
            self.as_guest(i, |sv| sv.guest_tick());
        }
        self.lan_end_of_players_tick();
    }

    /// The guests' ticks and the tracking the next tick begins with, for the tests which tick no world.
    #[cfg(test)]
    pub(crate) fn lan_tick(&mut self) {
        self.lan_guests_tick();
        self.lan_broadcast_players();
    }

    fn guest_tick(&mut self) {
        // Standing alone first in a world away from the host's, its phases ran in that world's
        // entity walk, like the host's in its own.
        if !self.take_world_part_ticked() {
            self.guest_phases_tick();
        }
        self.maps_tick(); // S8: held maps
        self.frame_maps_for_player(); // the maps its own world's frames show this tick
        // Portals, like the host's after the world: through one, it reaches its own world.
        self.dims_read_player();
        self.player_portal_tick();
        // Whatever changed it in this tick, a change of world included.
        self.send_health();
        // Its own tick checks the open menu again (changes broadcast by its world part).
        if self.life.menu.is_some() && !self.menu_valid() {
            self.close_menu(true);
        }
        if let Some((tx, text)) = self.cmd.pending_suggest.take() {
            self.answer_suggestions(tx, &text);
        }
        self.progress_tick();
        if let Some(a) = self.ack.take() {
            let _ = self.send(Event::BlockChangedAck(a));
        }
        self.update_tracking();
        self.send_chunks();
        self.load_zone();
        // Speed check: new starting point and packet count of the next tick.
        let pos = self.pos;
        if let Some(g) = self.lan.as_mut().and_then(|l| l.active.and_then(|i| l.guests.get_mut(i))) {
            g.moves = (pos, g.moves.1, g.moves.1);
        }
        // Read now, installed: the waypoint pass at the end of the tick does not install it again.
        self.note_guest_waypoint_view();
    }

    /// A guest's own phases, outside the world's entity walk: its world part (in the game at its
    /// rank in the walk; here at the start of its tick), then its own tick.
    fn guest_phases_tick(&mut self) {
        // The pearls of its file, put back on entry (the host's: before its world's walk).
        self.proj_restore_pearls();
        self.tick_mining();
        self.demo_tick();
        self.life.vit.warden_tracker.tick(); // F14
        self.player_world_rest();
        self.vitals_tick();
        self.sign_editors_tick();
        self.sync_attributes(); // changed by its equipment, its mode or a command
        self.mobs_player_tick(); // S4: hand, memory, parrots, swimming, darts
        if self.player_stands_here() {
            self.rec_world_tick(); // Sensors and shriekers stepped on
        }
        self.proj_player_tick(); // S8: crossbow, reloads, stuck arrows, gliding
        self.mobs_player_touch(); // S4: mount, push, slimes, pufferfish
        self.proj_player_touch(); // S8: arrows picked up
        // Items and orbs it touches, in the world its client shows (the host's after the walk;
        // in a world ticked away from the host, the first guest's in that world's walk).
        if self.player_stands_here() {
            self.pick_up_touched_drops();
            self.remove_gone_drops();
        }
        self.spin_attack_tick(); // S8: spin attack
        self.update_player_pose(); // last part of its own tick, like the host's
    }

    /// The game's speed check for a guest (skipped for the world owner): the
    /// movement packet is counted; returns true if the wanted position (`None`: rotation
    /// only) strays too far from the tick's starting point (squared, minus the server's speed
    /// squared: more than 100 per tick packet, 300 when gliding), world rules permitting.
    pub(crate) fn lan_move_too_fast(&mut self, target: Option<[f64; 3]>) -> bool {
        // Passenger (mob, minecart, cushion): handled separately by the game, neither counted nor checked.
        let passenger =
            self.mobs.mounts.riding.vehicle.is_some() || self.pcart.vehicle.is_some() || self.deco.seat.is_some();
        if !self.cmd.ticking.runs() || passenger {
            return false;
        }
        let Some(g) = self.lan.as_mut().and_then(|l| l.active.and_then(|i| l.guests.get_mut(i))) else {
            return false;
        };
        g.moves.1 += 1;
        let mut packets = g.moves.1 - g.moves.2;
        if packets > 5 {
            packets = 1;
        }
        let start = g.moves.0;
        let gliding = self.proj_player.fall_flying;
        if !self.rule("minecraft:player_movement_check", true)
            || (gliding && !self.rule("minecraft:elytra_movement_check", true))
        {
            return false;
        }
        let t = target.unwrap_or(self.pos);
        let d = [t[0] - start[0], t[1] - start[1], t[2] - start[2]];
        let moved = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
        let v = self.mobs.player_vel;
        let expected = v[0] * v[0] + v[1] * v[1] + v[2] * v[2];
        let per_packet = if gliding { 300.0 } else { 100.0 };
        moved - expected > per_packet * f64::from(packets)
    }

    /// Tracking of players among themselves, like the game's entity tracking: a player is shown to
    /// another if they are in range (32 chunks capped by the observer's view, horizontal
    /// distance), in a chunk the observer has received, and visible to them (a spectator
    /// is only seen by spectators; a spectator sees every player who is not looking through
    /// another entity; a player removed from the world, dead for 20 ticks, neither is seen nor
    /// sees). Pairing: add, data that differ from the defaults, attributes, equipment
    /// (`pair_player`); then, to every observer, the moves since the last send
    /// (`PlayerTracker::tick`), the changed data in one packet and the changed attributes, which a
    /// guest is told of itself too. A player entity replaced by a respawn is removed from its
    /// observers and paired again as the new entity; as an observer, it is told every player it saw
    /// again.
    ///
    /// This part, the pairing, comes before anything of the world moves, like the game's: the players as
    /// their packets have just left them and as their own ticks left them the tick before. The changes
    /// go once the world has ticked ([`Self::tell_players_changes`]).
    pub(crate) fn lan_show_players(&mut self) {
        self.lan_tell_changed_effects();
        // The trackers, and the working buffer of the last pass, emptied, taken out while the players
        // are borrowed: a pass where nothing changes allocates nothing.
        let Some((mut pairs, mut trackers)) =
            self.lan.as_mut().map(|l| (std::mem::take(&mut l.pairs_next), std::mem::take(&mut l.trackers)))
        else {
            return;
        };
        let Some(l) = &self.lan else { return };
        let mut list: SmallVec<[Shown<'_>; 1 + GUEST_SEATS]> = SmallVec::new();
        list.push(self.shown_host());
        for (k, g) in l.guests.iter().enumerate() {
            if !g.joined {
                continue;
            }
            let Some(c) = &g.ctx else { continue };
            list.push(Shown::guest(k, c));
        }
        let replaced: SmallVec<[i32; 1 + GUEST_SEATS]> =
            list.iter().filter(|t| t.entity_data.borrow_mut().take_replaced()).map(|t| t.id).collect();
        // Who sees whom only changes when one of the two sends a movement packet, goes to another
        // section or comes into the world, like the game's.
        let mut stirred: SmallVec<[i32; 1 + GUEST_SEATS]> = SmallVec::new();
        for t in &list {
            if replaced.contains(&t.id) {
                trackers.remove(&t.id);
            }
            if t.track_in_its_world(&mut trackers) || t.moved || trackers[&t.id].changes_section(&t.place) {
                stirred.push(t.id);
            }
            // Set by the player's packets, and what a blow or a command between two ticks changed.
            let mut data = t.entity_data.borrow_mut();
            data.set_shared_flags(entity_data::BY_PACKET, t.shared_flags);
            data.record(&t.changed_at_once, true);
        }
        let mut out: Vec<(Option<usize>, Event)> = Vec::new();
        let blocks = self.shown_blocks(PLAYER_TRACKING);
        for v in &list {
            for t in list.iter().filter(|t| t.id != v.id) {
                let was = l.pairs.contains(&(v.id, t.id));
                // The old entity leaves the observer's world: a fresh one is paired below. A
                // replaced observer was removed from the world with all its tracking, so the new
                // one is told each player again too.
                let renewed = was && (replaced.contains(&t.id) || replaced.contains(&v.id));
                if renewed {
                    out.push((v.who, Event::Entity(EntityEvent::Remove(vec![t.id]))));
                }
                let looked_at = stirred.contains(&v.id) || stirred.contains(&t.id);
                if if looked_at { v.sees(t, blocks) } else { was && v.shares_world_with(t) } {
                    pairs.insert((v.id, t.id));
                    if !was || renewed {
                        out.push((v.who, Event::Bundle(self.pair_player(t, &trackers[&t.id]))));
                    }
                } else if was && !renewed {
                    out.push((v.who, Event::Entity(EntityEvent::Remove(vec![t.id]))));
                }
            }
        }
        drop(list);
        if let Some(l) = &mut self.lan {
            l.pairs_next = std::mem::replace(&mut l.pairs, pairs);
            l.pairs_next.clear();
            l.trackers = trackers;
        }
        for (who, e) in out {
            self.send_to(who, e);
        }
    }

    /// End of the tick of the world the server works in, before the own tick of its players: their
    /// changes since its last one, then the velocities their hurts asked for. Those of the players of the
    /// other worlds wait for the end of theirs.
    pub(crate) fn tell_players_changes(&mut self) {
        // The guest a world away from the host's ticks with is told of like the others, from its seat.
        let seat = self.installed_seat();
        self.switch_installed_player(None);
        self.sync_guests_reaches();
        self.lan_tell_players_moves();
        self.send_requested_velocities();
        self.switch_installed_player(seat);
    }

    /// The reaches of the mode of this world's guests, which their world part gives them before the
    /// changes of the tick are told: ours comes with their own tick, after them.
    fn sync_guests_reaches(&mut self) {
        let Some(reach) = self.data.registry_id("minecraft:attribute", "minecraft:block_interaction_range") else {
            return;
        };
        let world = self.dim.name.as_str();
        let waits = |g: &Guest| {
            g.joined
                && g.ctx.as_deref().is_some_and(|c| {
                    c.client_world == world
                        && !c.vit.removed_after_death()
                        && c.attrs.reaches_wait(c.game_mode == 1, reach as i32)
                })
        };
        let Some(l) = &self.lan else { return };
        let waiting: SmallVec<[usize; GUEST_SEATS]> =
            l.guests.iter().enumerate().filter(|(_, g)| waits(g)).map(|(k, _)| k).collect();
        for i in waiting {
            self.as_guest(i, Server::sync_reaches);
        }
    }

    /// Changes of the players of this world since its last tick, to those who see them. An observer
    /// paired at the head of the tick was given the state last told to the others: it hears of them too.
    fn lan_tell_players_moves(&mut self) {
        let Some(mut trackers) = self.lan.as_mut().map(|l| std::mem::take(&mut l.trackers)) else { return };
        let Some(l) = &self.lan else { return };
        let pairs = &l.pairs;
        let mut list: SmallVec<[Shown<'_>; 1 + GUEST_SEATS]> = SmallVec::new();
        list.push(self.shown_host());
        list.extend(
            l.guests
                .iter()
                .enumerate()
                .filter(|(_, g)| g.joined)
                .filter_map(|(k, g)| Some(Shown::guest(k, g.ctx.as_deref()?))),
        );
        let mut out: Vec<(Option<usize>, Event)> = Vec::new();
        // One removed from the world after its death is tracked no more, not even for itself.
        let mut told: SmallVec<[i32; 1 + GUEST_SEATS]> = SmallVec::new();
        // Those of this world, and those who left it during its tick.
        let mut gone_by: SmallVec<[i32; 1 + GUEST_SEATS]> = SmallVec::new();
        let world = self.dim.name.as_str();
        for t in &list {
            if t.world == world || trackers.get(&t.id).is_some_and(|tracker| tracker.world() == world) {
                gone_by.push(t.id);
            }
        }
        for t in list.iter().filter(|t| !t.removed && t.world == world) {
            let id = t.id;
            // Gone to another world since: its tracking begins there at the end of the players' ticks.
            let Some(tracker) = trackers.get_mut(&id).filter(|tracker| tracker.world() == t.world) else { continue };
            // What the tick of the world changed at once.
            let mut data = t.entity_data.borrow_mut();
            data.set_shared_flags(entity_data::BY_PACKET, t.shared_flags);
            data.record(&t.changed_at_once, true);
            drop(data);
            // Every value written since the last send, in one packet like the game's tracker, then
            // the attributes changed since.
            let values = t.entity_data.borrow_mut().take_unsent();
            let Some(moves) = tracker.tick(id, &t.place, !values.is_empty()) else { continue };
            told.push(id);
            // The velocity asked for goes to the player itself elsewhere; its moves never do.
            let mut tell = |event: &dyn Fn() -> Event, to_itself: bool| {
                let observers = list.iter().filter(|v| pairs.contains(&(v.id, id)));
                let itself = (to_itself && t.who.is_some()).then_some(t);
                out.extend(observers.chain(itself).map(|v| (v.who, event())));
            };
            for step in moves.steps.into_iter().flatten() {
                tell(&|| Event::Entity(step.clone()), false);
            }
            if !values.is_empty() {
                tell(&|| Event::Entity(EntityEvent::Data { id, values: values.clone() }), true);
            }
            let attributes = t.entity_data.borrow_mut().take_unsent_attributes();
            if !attributes.is_empty() {
                tell(&|| Event::Attributes { entity: id, attributes: attributes.clone() }, true);
            }
            if let Some(head) = moves.head {
                tell(&|| Event::Entity(head.clone()), false);
            }
        }
        drop(list);
        if gone_by.contains(&self.player_id) {
            self.life.attrs.motion.tracked(told.contains(&self.player_id));
        }
        if let Some(l) = &mut self.lan {
            l.trackers = trackers;
            for c in l.guests.iter_mut().filter_map(|g| g.ctx.as_deref_mut()) {
                if gone_by.contains(&c.player_id) {
                    c.attrs.motion.tracked(told.contains(&c.player_id));
                }
            }
        }
        for (who, e) in out {
            self.send_to(who, e);
        }
    }

    /// The whole tracking of the players at once, nothing moving in between.
    #[cfg(test)]
    pub(crate) fn lan_broadcast_players(&mut self) {
        self.lan_show_players();
        self.lan_tell_players_moves();
    }

    /// The particles and flags of the effects changed since the last pass, for the one that begins.
    fn lan_tell_changed_effects(&mut self) {
        if self.lan.is_none() {
            return;
        }
        self.tell_changed_effects();
        for i in 0..self.lan.as_ref().map_or(0, |l| l.guests.len()) {
            let changed = |g: &Guest| g.joined && g.ctx.as_ref().is_some_and(|c| c.fx.dirty);
            if self.lan.as_ref().is_some_and(|l| changed(&l.guests[i])) {
                self.as_guest(i, Server::tell_changed_effects);
            }
        }
    }

    /// After the players' own ticks, what the game tells at once, outside its tracking: who left a
    /// world or came into another one, and the worn equipment that changed.
    fn lan_end_of_players_tick(&mut self) {
        let Some((mut pairs, mut trackers)) =
            self.lan.as_mut().map(|l| (std::mem::take(&mut l.pairs), std::mem::take(&mut l.trackers)))
        else {
            return;
        };
        let Some(l) = &self.lan else { return };
        let mut list: SmallVec<[Shown<'_>; 1 + GUEST_SEATS]> = SmallVec::new();
        list.push(self.shown_host());
        list.extend(
            l.guests
                .iter()
                .enumerate()
                .filter(|(_, g)| g.joined)
                .filter_map(|(k, g)| Some(Shown::guest(k, g.ctx.as_deref()?))),
        );
        let mut out: Vec<(Option<usize>, Event)> = Vec::new();
        for v in &list {
            for t in list.iter().filter(|t| t.id != v.id && !v.shares_world_with(t)) {
                if pairs.remove(&(v.id, t.id)) {
                    out.push((v.who, Event::Entity(EntityEvent::Remove(vec![t.id]))));
                }
            }
        }
        let blocks = self.shown_blocks(PLAYER_TRACKING);
        for t in &list {
            if trackers.contains_key(&t.id) && t.track_in_its_world(&mut trackers) {
                for v in list.iter().filter(|v| v.id != t.id && v.sees(t, blocks)) {
                    pairs.insert((v.id, t.id));
                    out.push((v.who, Event::Bundle(self.pair_player(t, &trackers[&t.id]))));
                }
            }
        }
        let mut new_equipment: Vec<(i32, Vec<Option<Stack>>)> = Vec::new();
        for t in &list {
            let id = t.id;
            let mut evs = Vec::new();
            // Only the changed slots are sent; two hands simply exchanged go out as one event 55
            // (the observer swaps them itself), before the other slots.
            let before = l.equip.get(&id).map_or(&[][..], Vec::as_slice);
            let equipment_changed = !same_equipment(before, &t.equip);
            if equipment_changed {
                let was = |i: usize| before.get(i).and_then(Option::as_ref);
                let mut changed: Vec<usize> = (0..t.equip.len()).filter(|&i| t.equip[i] != was(i)).collect();
                if changed.starts_with(&[0, 1]) && t.equip[0] == was(1) && t.equip[1] == was(0) {
                    evs.push(EntityEvent::Event { id, event: 55 });
                    changed.drain(..2);
                }
                if !changed.is_empty() {
                    let slots: rc_packets::entity::Equipment =
                        changed.iter().map(|&i| (i as u8, self.net(t.equip[i]))).collect();
                    evs.push(EntityEvent::Equipment { id, slots });
                }
            }
            for v in list.iter().filter(|v| pairs.contains(&(v.id, id))) {
                out.extend(evs.iter().map(|change| (v.who, Event::Entity(change.clone()))));
            }
            // Kept only when it changed: an unchanged one is not copied again every tick.
            if equipment_changed {
                new_equipment.push((id, t.equip.iter().map(|s| s.cloned()).collect()));
            }
        }
        drop(list);
        if let Some(l) = &mut self.lan {
            (l.pairs, l.trackers) = (pairs, trackers);
            for (id, e) in new_equipment {
                l.equip.insert(id, e);
            }
        }
        for (who, e) in out {
            self.send_to(who, e);
        }
    }

    /// Pairing of a player at an observer: add, then in index order every synced value that
    /// differed from the entity defaults at the last packet (`PlayerEntityData`: health, flags, pose,
    /// effect particles, stuck arrows, air, freezing, skin parts…), its synced attributes (scale,
    /// step height…; none before its first tick), worn equipment. The observer was not there when
    /// those went out: each one only goes out again when it changes.
    fn pair_player(&self, t: &Shown<'_>, tracker: &PlayerTracker) -> Vec<Event> {
        let (pos, yaw, pitch, head_yaw, velocity) = tracker.last_told();
        let add = Event::Entity(EntityEvent::Add(Box::new(rc_packets::entity::AddEntity {
            id: t.id,
            uuid: t.uuid,
            kind: self.entity_kind_id("minecraft:player"),
            pos,
            velocity,
            pitch,
            yaw,
            head_yaw,
            data: 0,
        })));
        let mut evs = vec![add];
        let values = t.entity_data.borrow().pairing_values().to_vec();
        if !values.is_empty() {
            evs.push(Event::Entity(EntityEvent::Data { id: t.id, values }));
        }
        let attributes = t.attributes.synced_attributes();
        if !attributes.is_empty() {
            evs.push(Event::Attributes { entity: t.id, attributes });
        }
        let slots: rc_packets::entity::Equipment =
            t.equip.iter().enumerate().filter_map(|(i, s)| Some((i as u8, self.net(Some((*s)?))))).collect();
        if !slots.is_empty() {
            evs.push(Event::Entity(EntityEvent::Equipment { id: t.id, slots }));
        }
        evs
    }

    /// Event to a single player: the host (`None`) or guest `k`.
    pub(crate) fn send_to(&self, who: Option<usize>, e: Event) {
        match who {
            None => {
                let _ = self.peer.send(e);
            }
            Some(k) => {
                let Some(g) = self.lan.as_ref().and_then(|l| l.guests.get(k)) else { return };
                let mut out = Vec::new();
                self.encode_event(&mut encode::EncState::default(), &e, &mut out);
                for p in out {
                    let _ = g.out.send(p);
                }
            }
        }
    }

    /// Guest files written with the save.
    pub(crate) fn lan_save_jobs(&mut self, jobs: &mut Vec<crate::save::Job>) {
        let n = self.lan.as_ref().map_or(0, |l| l.guests.len());
        for i in 0..n {
            let mut j = self.as_guest(i, |sv| {
                let mut v = vec![crate::save::Job::Dat {
                    path: sv.pdata.path.clone(),
                    nbt: crate::nbtio::encode_root(&sv.player_nbt()),
                    backup: true,
                }];
                sv.progress_save_jobs(&mut v);
                v
            });
            jobs.append(&mut j);
        }
    }

    /// Requests of the world options screen, then the guests' network.
    pub(crate) fn lan_requests(&mut self) {
        let asked = std::mem::take(&mut *self.world_options_req.lock().unwrap_or_else(|e| e.into_inner()));
        for changes in &asked {
            self.apply_world_options(changes);
        }
        if self.lan.is_some() {
            self.lan_poll();
        }
    }

    /// Local network closed, opened, or moved to another port by the world options screen, whose
    /// messages these are.
    pub(crate) fn change_local_network(&mut self, to: rights::Lan) {
        // Guests receive chunks and their light as soon as the world opens.
        self.join_light(crate::light_async::Site::Lan);
        if self.lan.is_some() {
            self.lan_unpublish();
            self.publish_message(rc_text::Component::translate("menu.multiplayerOptions.publish.stopped", Vec::new()));
        }
        let rights::Lan::Open(port) = to else { return };
        let msg = match self.lan_publish(port) {
            Ok(port) => rc_text::Component::translate(
                "menu.multiplayerOptions.publish.started.lan",
                vec![rc_text::Arg::Component(crate::commands::text::copy_text(&port.to_string()))],
            ),
            Err(e) => {
                eprintln!("lan: cannot open to the local network: {e}");
                rc_text::Component::translate("commands.publish.failed", Vec::new())
            }
        };
        self.publish_message(msg);
    }

    fn publish_message(&self, c: rc_text::Component) {
        let _ = self.send(Event::Chat { component: Box::new(c), tag: ChatTag::System });
    }

    /// Close requested in game: guests kicked and saved, world back to singleplayer.
    pub(crate) fn lan_unpublish(&mut self) {
        self.lan_close();
        // Departures in order of arrival, for the players who entered the game only; a
        // connection that is not yet in it is closed without a "left" message.
        while let Some(i) = self.lan.as_ref().and_then(|l| l.guests.iter().position(|g| g.joined)) {
            self.lan_leave(i);
        }
        self.await_left_save(None);
        self.lan = None;
    }

    /// `/publish [allowCommands] [port]`: reserved to the host; free port by default.
    #[allow(clippy::result_large_err)]
    pub(crate) fn cmd_publish(
        &mut self,
        s: &crate::commands::src::Src,
        p: &crate::commands::Parsed,
        seg: &crate::commands::Seg,
    ) -> crate::commands::R {
        use crate::commands::src::Fail;
        if let Some(l) = &self.lan {
            let port = rc_text::Arg::Text(l.port.to_string());
            return Err(Fail(rc_text::Component::translate("commands.publish.alreadyPublished.lan", vec![port])));
        }
        let guest_commands = p.arg(seg, "allowCommands").is_some_and(|b| b == "true");
        let port = p.arg(seg, "port").and_then(|x| x.parse().ok()).unwrap_or(0);
        self.set_guest_commands(guest_commands);
        match self.lan_publish(port) {
            Ok(port) => {
                let c = rc_text::Component::translate(
                    "commands.publish.started.lan",
                    vec![rc_text::Arg::Component(crate::commands::text::copy_text(&port.to_string()))],
                );
                self.ok(s, c);
                Ok(i32::from(port))
            }
            Err(_) => Err(Fail(rc_text::Component::translate("commands.publish.failed", Vec::new()))),
        }
    }

    /// View distance of the server: the host's (closed world: the player's), capped
    /// to 2..32 for an open world.
    pub(crate) fn lan_server_view(&self) -> i32 {
        let Some(l) = &self.lan else { return self.view };
        let host = l.active.and_then(|i| l.guests[i].ctx.as_ref()).map_or(self.view, |c| c.view);
        host.clamp(2, 32)
    }

    /// View distance requested by the current player. Guest: capped by the server's,
    /// without a packet (the server announces its own). Host: it is the server's, announced to
    /// everyone; each guest's view is recomputed.
    pub(crate) fn on_view_request(&mut self, view: i32) {
        if let Some(i) = self.lan.as_ref().and_then(|l| l.active) {
            if let Some(g) = self.lan.as_mut().and_then(|l| l.guests.get_mut(i)) {
                g.req_view = view;
            }
            let v = view.clamp(2, self.lan_server_view());
            if v != self.view {
                self.view = v;
                self.center = None;
                self.update_tracking();
            }
            return;
        }
        let v = view.max(2);
        if v == self.view {
            return;
        }
        self.view = v;
        let _ = self.send(Event::ViewDistance(v));
        self.center = None;
        self.update_tracking();
        let server = self.lan_server_view();
        let reqs: Vec<i32> = self.lan.as_ref().map(|l| l.guests.iter().map(|g| g.req_view).collect()).unwrap_or_default();
        for (i, req) in reqs.into_iter().enumerate() {
            self.as_guest(i, |sv| {
                let _ = sv.send(Event::ViewDistance(server));
                let nv = req.clamp(2, server);
                if nv != sv.view {
                    sv.view = nv;
                    sv.center = None;
                    sv.update_tracking();
                }
            });
        }
    }

    /// Sending of the pending chunks of the current guest `i`, like a network connection of the
    /// game: a batch (start, nearest chunks, end with their count) capped by the rate
    /// the client acknowledges, the nearest among those that are there; a chunk being generated
    /// stays pending and holds back none of the others. One leaves once the eight around it are there
    /// too: those of a newly generated edge follow a tick later, with the light of their neighbours.
    pub(crate) fn lan_send_chunks(&mut self, i: usize) {
        let Some(n) = self.lan.as_mut().and_then(|l| l.guests.get_mut(i)).map(|g| g.chunks.batch()) else { return };
        if n == 0 || self.queue.is_empty() {
            return;
        }
        let (cx, cz) = self.chunk_pos();
        let mut q = std::mem::take(&mut self.queue);
        q.sort_by_key(|&(x, z)| (x - cx) * (x - cx) + (z - cz) * (z - cz));
        // A spectator may load nothing (`spectators_generate_chunks` false): like the host's, its
        // client only gets the chunks already there, with those around them.
        let loads = self.loads_chunks();
        // Whatever the simulation distance: the game loads them for the view alone.
        let waits = crate::zone_loading::loaded_square_on();
        if loads {
            let mut wanted = q[..n.min(q.len())].to_vec();
            for i in 0..if waits { wanted.len() } else { 0 } {
                for a in crate::blocks::ticks::chunk_and_neighbours(wanted[i]) {
                    if !self.chunks.contains_key(&a) && !wanted.contains(&a) {
                        wanted.push(a);
                    }
                }
            }
            self.ensure_loaded(&wanted);
        }
        self.wake_chunks();
        let mut chunks = Vec::new();
        let mut shown = Vec::new();
        for p in q {
            let missing = |a: &(i32, i32)| !self.chunks.contains_key(a) || self.waits_to_be_sent(*a, loads);
            let beside_missing = || waits && crate::blocks::ticks::chunk_and_neighbours(p).any(|a| missing(&a));
            if chunks.len() == n || missing(&p) || beside_missing() {
                self.queue.push(p);
                continue;
            }
            self.sent.insert(p);
            let Some(Some(c)) = self.chunks.get(&p) else { continue };
            chunks.push(self.chunk_packet(c));
            shown.push(p);
        }
        if chunks.is_empty() {
            return;
        }
        let packets = self.chunk_batch(&chunks);
        if let Some(g) = self.lan.as_mut().and_then(|l| l.guests.get_mut(i)) {
            g.chunks.sent(chunks.len());
            for p in packets {
                let _ = g.out.send(p);
            }
        }
        for p in shown {
            self.show_entities(p);
        }
    }

    /// Connection packets handled outside the game for guest `i`: chunk batch acknowledgement
    /// (wanted rate), echo request (immediate reply). Returns true if the packet was one.
    fn lan_connection_packet(&mut self, i: usize, p: &[u8]) -> bool {
        let ids = *self.peer.ids();
        let mut r = rc_proto::Reader::new(p);
        let Ok(id) = rc_proto::varint::read_varint(&mut r) else { return false };
        let Some(g) = self.lan.as_mut().and_then(|l| l.guests.get_mut(i)) else { return false };
        if id == ids.chunk_batch_received {
            if let Ok(d) = <f32 as rc_proto::Decode>::decode(&mut r) {
                g.chunks.acked(d);
            }
            true
        } else if id == ids.ping_request {
            if let Ok(t) = <i64 as rc_proto::Decode>::decode(&mut r) {
                let mut w = Vec::new();
                write_varint(&mut w, ids.pong_response);
                w.extend_from_slice(&t.to_be_bytes());
                let _ = g.out.send(w);
            }
            true
        } else {
            false
        }
    }

    /// Latency of a listed player (0 for the host, like the game's memory link).
    pub(crate) fn lan_latency(&self, uuid: u128) -> i32 {
        self.lan.as_ref().and_then(|l| l.guests.iter().find(|g| g.uuid == uuid)).map_or(0, |g| g.net.latency)
    }

    /// Properties of a guest's verified profile (empty offline or unknown).
    pub(crate) fn lan_properties(&self, uuid: u128) -> Vec<rc_packets::players::Property> {
        self.lan
            .as_ref()
            .and_then(|l| l.guests.iter().find(|g| g.uuid == uuid))
            .map(|g| g.net.properties.clone())
            .unwrap_or_default()
    }

    /// Kicks guest `i` with the message `key`; their departure is handled the next turn.
    pub(crate) fn lan_kick(&mut self, i: usize, key: &str) {
        self.lan_kick_with(i, rc_text::Component::translate(key, Vec::new()));
    }

    /// Kick of guest `i` with any reason: disconnect packet, departure at the
    /// next guest pickup.
    pub(crate) fn lan_kick_with(&mut self, i: usize, msg: rc_text::Component) {
        let mut out = Vec::new();
        self.encode_event(&mut encode::EncState::default(), &Event::Kicked(Box::new(msg)), &mut out);
        if let Some(g) = self.lan.as_mut().and_then(|l| l.guests.get_mut(i)) {
            for p in out {
                let _ = g.out.send(p);
            }
            g.gone = true;
        }
    }

    /// Connection keep-alive of the guests, like the game: a challenge every 15 s; no
    /// reply to the previous challenge → `disconnect.timeout`. Latencies sent to everyone every
    /// 600 ticks.
    fn lan_keep_alive(&mut self) {
        let ids = *self.peer.ids();
        let now = now();
        let mut timeout = Vec::new();
        let Some(l) = &mut self.lan else { return };
        let epoch = l.epoch;
        for (i, g) in l.guests.iter_mut().enumerate() {
            let t = *g.net.keep_time.get_or_insert(now);
            if g.gone || now.duration_since(t) < KEEP_ALIVE {
                continue;
            }
            if g.net.pending.is_some() {
                timeout.push(i);
            } else {
                let challenge = now.duration_since(epoch).as_millis() as i64;
                g.net.pending = Some(challenge);
                g.net.keep_time = Some(now);
                let mut w = Vec::new();
                write_varint(&mut w, ids.keep_alive);
                w.extend_from_slice(&challenge.to_be_bytes());
                let _ = g.out.send(w);
            }
        }
        l.latency_ticks += 1;
        let send_latency = l.latency_ticks > LATENCY_INTERVAL;
        if send_latency {
            l.latency_ticks = 0;
        }
        for i in timeout {
            self.lan_kick(i, "disconnect.timeout");
        }
        if send_latency && let Some(l) = &self.lan {
            let mut entries = vec![InfoEntry { uuid: self.uuid, latency: Some(0), ..Default::default() }];
            entries.extend(l.guests.iter().filter(|g| g.joined && !g.gone).map(|g| InfoEntry {
                uuid: g.uuid,
                latency: Some(g.net.latency),
                ..Default::default()
            }));
            let e = Event::PlayerInfo(InfoUpdate { actions: action::UPDATE_LATENCY, entries });
            self.send_others(usize::MAX, e);
        }
    }

    /// Keep-alive reply of guest `i`, read at the time `now` gives: smoothed latency; unexpected
    /// challenge → kicked. Returns true if the packet was one.
    fn lan_keep_alive_answer(&mut self, i: usize, p: &[u8], now: &impl Fn() -> std::time::Instant) -> bool {
        let ids = *self.peer.ids();
        let mut r = rc_proto::Reader::new(p);
        if rc_proto::varint::read_varint(&mut r).ok() != Some(ids.keep_alive_out) {
            return false;
        }
        let Ok(id) = <i64 as rc_proto::Decode>::decode(&mut r) else { return true };
        let mut bad = false;
        if let Some(g) = self.lan.as_mut().and_then(|l| l.guests.get_mut(i)) {
            match (g.net.pending, g.net.keep_time) {
                (Some(c), Some(t)) if c == id => {
                    let ms = now().saturating_duration_since(t).as_millis() as i32;
                    g.net.latency = (g.net.latency * 3 + ms) / 4;
                    g.net.pending = None;
                }
                _ => bad = true,
            }
        }
        if bad {
            self.lan_kick(i, "disconnect.timeout");
        }
        true
    }

    /// Close: guests disconnected, listening and announcement stopped.
    pub(crate) fn lan_close(&mut self) {
        if let Some(l) = &self.lan {
            l.announce_stop.store(true, Ordering::Release);
            l.shared.stop.store(true, Ordering::Release);
            let msg = rc_text::Component::translate("multiplayer.disconnect.server_shutdown", Vec::new());
            let mut out = Vec::new();
            self.encode_event(&mut encode::EncState::default(), &Event::Kicked(Box::new(msg)), &mut out);
            for g in &l.guests {
                for p in &out {
                    let _ = g.out.send(p.clone());
                }
            }
        }
    }
}

/// Tracking range of a player (chunks), that of the entity type.
const PLAYER_TRACKING: i32 = 32;

/// Player as the tracking of the others sees them (state of this tick).
struct Shown<'a> {
    /// `None`: the host; otherwise the guest.
    who: Option<usize>,
    id: i32,
    uuid: u128,
    place: PlayerPlace,
    spectator: bool,
    /// Removed from the world: dead for 20 ticks, until its respawn (the game removes a dead
    /// living entity then; a removed player also stops tracking the others).
    removed: bool,
    /// Its client has sent a movement since the last tick, even one that changes nothing.
    moved: bool,
    /// Looks through their own eyes (no spectator camera on another entity).
    own_camera: bool,
    view: i32,
    /// Its shared flags ([`entity_data::BY_PACKET`] alone).
    shared_flags: i8,
    /// The values the game writes in its entity as soon as they change (`changed_at_once`).
    changed_at_once: [(u8, Meta); 4],
    /// Synced values of its entity: what pairing tells, what this tick changed.
    entity_data: &'a RefCell<entity_data::PlayerEntityData>,
    /// Its synced attributes as its own client holds them: what pairing tells.
    attributes: &'a crate::attrs::EquipAttrs,
    equip: [Option<&'a Stack>; 8],
    /// Chunks received by this player.
    sent: &'a HashSet<(i32, i32)>,
    /// The world its client shows: players of different worlds never see each other.
    world: &'a str,
}

/// Synced values a player's packets, a blow or a command change between two ticks: the item it uses,
/// its health, its absorption, its score. Its own tick writes them too, after the tracking.
fn changed_at_once(
    vit: &crate::vitals::Vitals,
    fx: &crate::effects::Effects,
    proj: &crate::projectiles::PlayerProj,
) -> [(u8, Meta); 4] {
    [
        (8, Meta::Byte(crate::projectiles::weapons::living_flags_of(vit, proj))),
        (9, Meta::Float(vit.health)),
        (17, Meta::Float(fx.absorption)),
        (18, Meta::Int(vit.score)),
    ]
}

/// Worn equipment as the others see it, in the game's slot order: main hand, off hand, feet,
/// legs, chest, head, body, saddle.
fn worn_equipment(slots: &[Option<Stack>], held: i32) -> [Option<&Stack>; 8] {
    std::array::from_fn(|k| slots.get(crate::player::equipment_slot(held, k)).and_then(Option::as_ref))
}

/// Is the equipment last broadcast the one worn now?
fn same_equipment(kept: &[Option<Stack>], worn: &[Option<&Stack>; 8]) -> bool {
    kept.len() == worn.len() && kept.iter().zip(worn).all(|(k, w)| k.as_ref() == *w)
}

/// Looks through its own eyes (no spectator camera on another entity).
fn looks_through_own_eyes(camera: Option<crate::commands::ents::E>) -> bool {
    camera.is_none_or(|e| e == crate::commands::ents::E::Player)
}

impl<'a> Shown<'a> {
    /// Guest `k` from its kept state.
    fn guest(k: usize, c: &'a ctx::PlayerCtx) -> Shown<'a> {
        Shown {
            moved: c.attrs.motion.moved() || !looks_through_own_eyes(c.prog.cmds.camera),
            who: Some(k),
            id: c.player_id,
            uuid: c.uuid,
            place: PlayerPlace {
                pos: c.pos,
                yaw: c.yaw,
                pitch: c.pitch,
                on_ground: c.on_ground,
                vel: c.player_vel,
                gliding: c.proj_player.fall_flying,
                passenger: c.ride.vehicle.is_some() || c.pcart.vehicle.is_some() || c.seat.is_some(),
                needs_sync: c.attrs.motion.needs_sync(),
                bounced: c.attrs.motion.bounced(),
                replayed: c.attrs.motion.replayed(),
            },
            spectator: c.game_mode == 3,
            removed: c.vit.removed_after_death(),
            own_camera: looks_through_own_eyes(c.prog.cmds.camera),
            view: c.view,
            shared_flags: entity_data::by_packet(c.sneaking, c.vit.sprinting, c.proj_player.fall_flying),
            changed_at_once: changed_at_once(&c.vit, &c.fx, &c.proj_player),
            entity_data: &c.entity_data,
            attributes: &c.attrs,
            equip: worn_equipment(&c.slots, c.held),
            sent: &c.sent,
            world: &c.client_world,
        }
    }

    /// Are both in the same world, neither being dead and removed?
    fn shares_world_with(&self, t: &Shown<'_>) -> bool {
        !self.removed && !t.removed && self.world == t.world
    }

    /// The tracker of this player in the world it is in; whether it had to be made.
    fn track_in_its_world(&self, trackers: &mut HashMap<i32, PlayerTracker>) -> bool {
        let before = trackers.get(&self.id);
        if before.is_some_and(|t| t.world() == self.world) {
            return false;
        }
        // The host's is made when the first guest comes, long after it entered the world: like everyone, it
        // came in with no speed. From another world, a player keeps its own.
        let vel = if before.is_some() { self.place.vel } else { [0.0; 3] };
        self.entity_data.borrow_mut().start_telling();
        trackers.insert(self.id, PlayerTracker::new(&PlayerPlace { vel, ..self.place }, self.world));
        true
    }

    /// Does this player (observer) see `t`, players being shown `blocks` blocks away?
    fn sees(&self, t: &Shown<'_>, blocks: i32) -> bool {
        let shown = if self.spectator { t.own_camera } else { !t.spectator };
        let from = crate::mobs::track::ShownFrom::new(t.place.pos, blocks);
        shown
            && self.shares_world_with(t)
            && from.seen_by(&crate::mobs::track::ObserverView { pos: self.place.pos, view: self.view, sent: self.sent })
    }
}

impl Server {
    /// The host (installed, outside any swap) as the tracking of the others sees it.
    fn shown_host(&self) -> Shown<'_> {
        Shown {
            moved: self.life.attrs.motion.moved() || !looks_through_own_eyes(self.prog.cmds.camera),
            who: None,
            id: self.player_id,
            uuid: self.uuid,
            place: PlayerPlace {
                pos: self.pos,
                yaw: self.yaw,
                pitch: self.pitch,
                on_ground: self.on_ground,
                vel: self.mobs.player_vel,
                gliding: self.proj_player.fall_flying,
                passenger: self.mobs.mounts.riding.vehicle.is_some()
                    || self.pcart.vehicle.is_some()
                    || self.deco.seat.is_some(),
                needs_sync: self.life.attrs.motion.needs_sync(),
                bounced: self.life.attrs.motion.bounced(),
                replayed: self.life.attrs.motion.replayed(),
            },
            spectator: self.game_mode == 3,
            removed: self.life.vit.removed_after_death(),
            own_camera: looks_through_own_eyes(self.prog.cmds.camera),
            view: self.view,
            shared_flags: entity_data::by_packet(
                self.sneaking,
                self.life.vit.sprinting,
                self.proj_player.fall_flying,
            ),
            changed_at_once: changed_at_once(&self.life.vit, &self.life.fx, &self.proj_player),
            entity_data: &self.entity_data,
            attributes: &self.life.attrs,
            equip: worn_equipment(&self.slots, self.held),
            sent: &self.sent,
            world: &self.client_world,
        }
    }
}

/// Raw reply (id + body) for the tests.
#[allow(dead_code)]
fn raw(id: i32, body: &[u8]) -> Vec<u8> {
    let mut w = Vec::new();
    write_varint(&mut w, id);
    w.extend_from_slice(body);
    w
}

/// A player's own state among the others: its screen effects, its files when it comes back, the
/// tracking pass of a still tick.
#[cfg(test)]
mod own_state_tests {
    use rc_client::Event;
    use rc_client::misc::Misc;

    use super::tests_g3f05::{FLOOR, T, drain, guest_packets, id_of, join, open, publish};
    use crate::player::Stack;

    fn stack(id: &str, count: i32) -> Stack {
        Stack { id: id.into(), count, components: None }
    }

    /// A guest's screen effects (its list goes out once after it joins, even empty) reach that
    /// guest alone. Before: every such list was taken for a world event and broadcast, and the
    /// empty list of a guest arriving replaced the host's effects.
    #[test]
    fn a_guests_screen_effects_reach_it_alone() {
        let mut t = open("own-post-effects");
        publish(&mut t, false);
        let mut src = t.s.player_source();
        src.level = 4;
        assert!(t.s.perform(src, "posteffect add @s minecraft:creeper").0);
        t.s.post_effects_tick();
        let _ = drain(&t);
        let guest = join(&mut t, "Guest", 2);
        t.s.lan_tick();
        let lists = drain(&t).into_iter().filter(|e| matches!(e, Event::Misc(Misc::PostEffects(_)))).count();
        assert_eq!(lists, 0, "the guest's screen effects reached the host");
        let id = t.s.peer.ids().post_effects;
        assert_eq!(guest_packets(&guest).iter().filter(|p| id_of(p) == id).count(), 1, "the guest's own list");
    }

    /// The write thread made slow: what it is sent next waits a second before being written.
    fn slow_writer(t: &mut T) {
        if let Some(w) = t.s.writer.take() {
            w.finish();
        }
        crate::save::TEST_WRITER_DELAY_MS.with(|d| d.set(1_000));
        t.s.writer = Some(crate::save::Writer::new());
        crate::save::TEST_WRITER_DELAY_MS.with(|d| d.set(0));
    }

    /// A chunk that could not be written before a guest comes back (a folder in the place of its region
    /// file): the host is told, though the return ends the write thread that knew of it.
    #[test]
    fn a_write_that_failed_before_a_guest_came_back_is_told() {
        let mut t = open("failed-before-return");
        publish(&mut t, false);
        let _first = join(&mut t, "Guest", 2);
        if let Some(w) = t.s.writer.take() {
            w.finish();
        }
        // Written on this thread: the failure is noted before the guest is back.
        crate::save::TEST_WRITER_NO_THREAD.set(true);
        std::fs::create_dir_all(t.s.dim.region_path("entities", (320, 0))).expect("folder");
        t.s.spawn_item([5120.5, 64.0, 0.5], [0.0; 3], stack("minecraft:stone", 1), 0);
        t.s.save(false);
        t.s.lan_leave(0);
        // The save of the departure still queued, as when the disk is slow.
        let queued = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
        let lan = t.s.lan.as_mut().expect("published");
        lan.left_saves.last_mut().expect("just left").1 = queued;
        assert!(t.s.alerts.take_failures().is_empty());
        let _back = join(&mut t, "Guest", 2);
        crate::save::TEST_WRITER_NO_THREAD.set(false);
        let told: Vec<_> = t.s.alerts.take_failures().into_iter().map(|f| (f.load, f.storage, f.chunk)).collect();
        assert_eq!(told, [(false, "entities", (320, 0))]);
    }

    /// The guest seated last: where it stands, what its first hotbar slot holds.
    fn last_guest(t: &T) -> ([f64; 3], Option<Stack>) {
        let c = t.s.lan.as_ref().and_then(|l| l.guests.last()).and_then(|g| g.ctx.as_ref()).expect("a guest");
        (c.pos, c.slots[36].clone())
    }

    /// A guest back while the save of its departure is still queued enters where it left, holding
    /// what it held, whichever way it comes back: a reconnection after leaving, the same profile
    /// logging in again while in game (the old connection leaves just before), the world closed to
    /// the network then opened again. Before: the return read the files of before the departure
    /// (here none: the spawn point, empty hands).
    #[test]
    fn a_guest_back_before_its_save_is_written_finds_its_state() {
        let mut t = open("back-before-save");
        publish(&mut t, false);
        let _first = join(&mut t, "Guest", 2);
        let place = |t: &mut T, pos: [f64; 3], held: Stack| {
            let c = t.s.lan.as_mut().and_then(|l| l.guests.last_mut()).and_then(|g| g.ctx.as_mut()).expect("a guest");
            c.pos = pos;
            c.slots[36] = Some(held);
        };
        let away = [3.5, f64::from(FLOOR + 1), -4.5];
        place(&mut t, away, stack("minecraft:torch", 5));
        slow_writer(&mut t);
        t.s.lan_leave(0);
        let _back = join(&mut t, "Guest", 2);
        assert_eq!(last_guest(&t), (away, Some(stack("minecraft:torch", 5))), "reconnection");

        let further = [-2.5, f64::from(FLOOR + 1), 5.5];
        place(&mut t, further, stack("minecraft:stick", 3));
        slow_writer(&mut t);
        let _again = join(&mut t, "Guest", 2);
        assert_eq!(last_guest(&t), (further, Some(stack("minecraft:stick", 3))), "same profile again");

        place(&mut t, away, stack("minecraft:apple", 7));
        slow_writer(&mut t);
        t.s.lan_unpublish();
        publish(&mut t, false);
        let _reopened = join(&mut t, "Guest", 2);
        assert_eq!(last_guest(&t), (away, Some(stack("minecraft:apple", 7))), "world opened again");
    }

    /// Neither half of the players' tracking allocates anything in a tick where nobody moved or changed
    /// anything, the two players paired and holding and wearing items. Before: every pass copied
    /// each player's equipment twice and built its player list and pair set anew.
    #[test]
    fn a_still_tracking_pass_allocates_nothing() {
        let mut t = open("still-tracking-pass");
        publish(&mut t, false);
        let _guest = join(&mut t, "Guest", 2);
        t.s.slots[36] = Some(stack("minecraft:iron_sword", 1));
        t.s.slots[5] = Some(stack("minecraft:iron_helmet", 1));
        let c = t.s.lan.as_mut().and_then(|l| l.guests[0].ctx.as_mut()).expect("the guest");
        c.slots[36] = Some(stack("minecraft:torch", 5));
        c.sent.insert((0, 0)); // the host's chunk received: each sees the other
        for _ in 0..3 {
            t.s.lan_broadcast_players(); // pairing, first values, working buffers grown
            t.s.lan_end_of_players_tick();
        }
        assert_eq!(t.s.lan.as_ref().map(|l| l.pairs.len()), Some(2), "the two players paired");
        let _ = drain(&t);
        let before = crate::test_alloc::allocations();
        t.s.lan_broadcast_players();
        t.s.lan_end_of_players_tick();
        assert_eq!(crate::test_alloc::allocations() - before, 0, "allocations in a still pass");
    }
}
