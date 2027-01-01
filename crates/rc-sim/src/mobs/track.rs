//! Network tracking of a mob, like the official server: pairing
//! (add, metadata, equipment), then each tick the changes: relative position
//! (1/4096 of a block) or full sync, rotation, head, velocity, data.

use rc_client::{EntityEvent, Event};
use rc_packets::entity::{AddEntity, Delta, Move, PositionPath, PositionSync};

use super::mob::{Mob, Passenger};
use super::mth::pack_degrees;
use crate::lan::Audience;
use crate::server::Server;

/// Clients given a tracked entity, one bit each. Bit 0: the host's. Bit k + 1: the LAN guest's of
/// seat k. One byte holds the host and the 7 guests of an open world.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Observers(u8);

impl Observers {
    /// The host's client holds the entity.
    pub(crate) fn host(self) -> bool {
        self.0 & 1 != 0
    }

    /// LAN guests holding it, by seat (bit k: the guest of seat k).
    pub(crate) fn guests(self) -> u8 {
        self.0 >> 1
    }

    /// Some client holds it: the host's or a guest's.
    pub(crate) fn any(self) -> bool {
        self.0 != 0
    }

    /// Whether the player of `seat` (`None`: the host) holds it.
    pub(crate) fn has(self, seat: Option<usize>) -> bool {
        match seat {
            None => self.host(),
            Some(k) => k < crate::lan::GUEST_SEATS && self.guests() & (1 << k) != 0,
        }
    }

    /// Notes whether the player of `seat` holds it (a seat beyond `lan::GUEST_SEATS`: nothing).
    pub(crate) fn set(&mut self, seat: Option<usize>, holds: bool) {
        let bit = match seat {
            None => 1u8,
            Some(k) if k < crate::lan::GUEST_SEATS => 1u8 << (k + 1),
            Some(_) => return,
        };
        self.0 = if holds { self.0 | bit } else { self.0 & !bit };
    }

    /// Guest seat `seat` was freed: the guests above it move down one seat.
    pub(crate) fn guest_seat_freed(&mut self, seat: usize) {
        let guests = crate::lan::without_seat(u32::from(self.guests()), seat) as u8;
        self.0 = self.0 & 1 | guests << 1;
    }
}

/// When the moves of an object are sent as full positions instead of steps of 1/4096 of a block.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Exact {
    /// As any entity: on a change of ground, and every 400 sends.
    Never,
    /// Its last move hit something (primed TNT, falling block).
    Hit,
    /// The last move of an item hit something on these axes: a full position if the step would not
    /// land where the block holds it.
    HitItem { horizontal: bool, vertical: bool },
}

impl Exact {
    /// An item stopped by a block, moving to `pos` by the encoded step `e`: the step is not enough.
    fn step_too_coarse(self, pos: [f64; 3], e: [i16; 3]) -> bool {
        let Exact::HitItem { horizontal, vertical } = self else { return false };
        let lossy = |v: f64| enc(v) as f64 / 4096.0 != v;
        let (dx, dz) = (e[0] != 0, e[2] != 0);
        (vertical && (dx && lossy(pos[0]) || dz && lossy(pos[2])))
            || (horizontal && (dx && lossy(pos[2]) || dz && lossy(pos[0])))
    }
}

/// Where a player is, as its tracker looks at it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PlayerPlace {
    pub pos: [f64; 3],
    pub yaw: f32,
    pub pitch: f32,
    pub on_ground: bool,
    pub vel: [f64; 3],
    /// Flying with an elytra: its velocity is told too.
    pub gliding: bool,
    /// Carried by a vehicle.
    pub passenger: bool,
    /// It jumped, was pushed or knocked back since the last tracking.
    pub needs_sync: bool,
    /// The body its server simulates bounced since the last tracking.
    pub bounced: bool,
    /// The way its packets had the server replay since the last tracking.
    pub replayed: [f64; 3],
}

/// What those who see a player are told of its moves in a tick.
#[derive(Debug, Default)]
pub(crate) struct PlayerMoves {
    /// Its velocity, then its step: before its changed data.
    pub steps: [Option<EntityEvent>; 2],
    /// After them.
    pub head: Option<EntityEvent>,
}

/// How an entity came to where it is told to be: straight there, which the clients spread over the
/// interval of its species, or, a living being, in steps they give the time they took.
#[derive(Debug, Default)]
struct Way {
    /// Where it bounced on the way, the ticks each took; mostly none.
    bounces: Vec<([f64; 3], i16)>,
    /// Ticks of the last step; 0: no step after the bounces, or straight there without any.
    ticks: i16,
    /// Told at once, because it was thrown about: its clients drop the steps they still follow.
    now: bool,
}

impl Way {
    fn straight() -> Way {
        Way::default()
    }

    /// The way to `pos`, in whole places.
    fn path(self, pos: [f64; 3]) -> PositionPath {
        let linear = self.bounces.is_empty() && self.ticks == 0;
        let mut steps: Vec<_> = self.bounces.into_iter().map(|(at, ticks)| (at, ticks.into())).collect();
        if steps.is_empty() || self.ticks > 0 {
            steps.push((pos, self.ticks.into()));
        }
        PositionPath { linear, now: self.now, steps }
    }

    /// The way from `base`, the place last told, to `pos`, each step from the one before; `None`: one of
    /// them is too long to be told so.
    fn delta(&self, base: [f64; 3], pos: [f64; 3]) -> Option<Delta> {
        let step = |from: [f64; 3], to: [f64; 3]| {
            let units: [i64; 3] = std::array::from_fn(|i| enc(to[i]) - enc(from[i]));
            units.iter().all(|v| i16::try_from(*v).is_ok()).then(|| units.map(|v| v as i16))
        };
        if self.bounces.is_empty() {
            let d = step(base, pos)?;
            return Some(if self.ticks == 0 { Delta::Linear(d) } else { Delta::Step(self.ticks.into(), d, self.now) });
        }
        let last = (self.ticks > 0).then_some((pos, self.ticks));
        let mut from = base;
        let steps = self.bounces.iter().copied().chain(last).map(|(to, ticks)| {
            Some((ticks.into(), step(std::mem::replace(&mut from, to), to)?))
        });
        steps.collect::<Option<_>>().map(|steps| Delta::Steps(steps, self.now))
    }
}

/// The count of a tracker that looks every `interval` ticks, set by a bounce to the next of them: an
/// entity that is not alive is told where it is at once.
pub(crate) fn tick_of_next_look(tick: i32, interval: i32) -> i32 {
    tick / interval * interval + interval
}

fn section_of(pos: [f64; 3]) -> [i32; 3] {
    super::mth::block_of(pos).map(|c| c >> 4)
}

/// Ticks between two looks at the changes of a mob.
fn interval_of(m: &Mob) -> i32 {
    if m.kind == super::species::Kind::Allay { 2 } else { 3 }
}

/// The tracker of a player, for the players who see it.
#[derive(Debug, Clone)]
pub(crate) struct PlayerTracker {
    of: Tracker,
    /// Its yaw at the tick before.
    seen_yaw: f32,
    /// The chunk section it was in at the tick before.
    section: [i32; 3],
    /// The world it is tracked in.
    world: Box<str>,
}

impl PlayerTracker {
    /// The tracker of a player who has just come into `world`, or come back to life.
    pub(crate) fn new(p: &PlayerPlace, world: &str) -> PlayerTracker {
        let of = Tracker {
            base: p.pos,
            last_yaw: pack_degrees(p.yaw),
            last_pitch: pack_degrees(p.pitch),
            last_head: pack_degrees(p.yaw),
            last_vel: p.vel,
            was_on_ground: p.on_ground,
            ..Default::default()
        };
        PlayerTracker { of, seen_yaw: p.yaw, section: section_of(p.pos), world: world.into() }
    }

    /// Whether the player has gone to another chunk section since the last tick of the tracker.
    pub(crate) fn changes_section(&self, p: &PlayerPlace) -> bool {
        self.section != section_of(p.pos)
    }

    pub(crate) fn world(&self) -> &str {
        &self.world
    }

    /// Where the players who see it were last told it is, and facing where: position, yaw, pitch,
    /// yaw of the head, velocity.
    pub(crate) fn last_told(&self) -> ([f64; 3], f32, f32, f32, [f64; 3]) {
        let t = &self.of;
        (t.base, unpack(t.last_yaw), unpack(t.last_pitch), unpack(t.last_head), lp_quantize(t.last_vel))
    }

    /// One tick of the tracker of player `id`, who is at `p`: what those who see it are told of its
    /// moves, one tick in two or as soon as its data changed (`data_changed`) or it was thrown about
    /// (`PlayerPlace::needs_sync`). `None`: nothing at all goes out in this tick.
    pub(crate) fn tick(&mut self, id: i32, p: &PlayerPlace, data_changed: bool) -> Option<PlayerMoves> {
        let (yaw, pitch) = (pack_degrees(p.yaw), pack_degrees(p.pitch));
        // The head follows at the end of the player's own tick, after this look in the game.
        let head_yaw = std::mem::replace(&mut self.seen_yaw, p.yaw);
        self.section = section_of(p.pos);
        let t = &mut self.of;
        let tick = t.tick;
        t.tick += 1;
        let pass = tick % 2 == 0 || data_changed || p.needs_sync;
        t.bounced |= p.bounced;
        t.replay(p.replayed);
        t.look(p.pos);
        if !pass {
            return None;
        }
        let way = t.take_way(p.needs_sync);
        let turned = yaw != t.last_yaw || pitch != t.last_pitch;
        let turn = || (unpack(yaw), unpack(pitch));
        let mut told = PlayerMoves::default();
        let mut step = None;
        if p.passenger {
            // Its vehicle carries it: only the way it faces.
            if turned {
                step = Some(EntityEvent::Move(Move { id, on_ground: p.on_ground, delta: None, rot: Some(turn()) }));
            }
            t.base = p.pos;
            t.was_riding = true;
        } else {
            t.teleport_delay += 1;
            let d = [p.pos[0] - t.base[0], p.pos[1] - t.base[1], p.pos[2] - t.base[2]];
            let moved = d[0] * d[0] + d[1] * d[1] + d[2] * d[2] >= f64::from(7.629_394_5e-6f32) || tick % 60 == 0;
            let whole = t.teleport_delay > 400 || t.was_riding || t.was_on_ground != p.on_ground;
            if whole {
                (t.was_on_ground, t.teleport_delay) = (p.on_ground, 0);
            }
            let turned = whole || turned;
            let delta = if moved && !whole { way.delta(t.base, p.pos) } else { None };
            if whole || moved && delta.is_none() {
                step = Some(EntityEvent::Sync(PositionSync {
                    id,
                    path: way.path(p.pos),
                    yaw: p.yaw,
                    pitch: p.pitch,
                    head_yaw,
                    on_ground: p.on_ground,
                }));
                t.last_head = pack_degrees(head_yaw);
            } else if moved || turned {
                step = Some(EntityEvent::Move(Move { id, on_ground: p.on_ground, delta, rot: turned.then(turn) }));
            }
            if (p.gliding || p.needs_sync) && velocity_changed(t.last_vel, p.vel) {
                t.last_vel = p.vel;
                told.steps[0] = Some(EntityEvent::Motion { id, velocity: lp_quantize(p.vel) });
            }
            if whole || moved {
                t.base = p.pos;
            }
            t.was_riding = false;
        }
        if step.is_some() && (turned || matches!(step, Some(EntityEvent::Sync(_)))) {
            (t.last_yaw, t.last_pitch) = (yaw, pitch);
        }
        told.steps[1] = step;
        let head = pack_degrees(head_yaw);
        if head != t.last_head {
            t.last_head = head;
            told.head = Some(EntityEvent::Head { id, yaw: unpack(head) });
        }
        Some(told)
    }
}

/// The bounces of a living being its clients are still to be told.
#[derive(Debug, Clone, Default)]
struct Bounces {
    /// Where each ended a step, the ticks it took.
    steps: Vec<([f64; 3], i16)>,
    /// How far it was moved, since the last tick of the tracker, by what the clients work out by themselves (a
    /// piston, a shulker, the packets of the player it carries or is).
    replayed: [f64; 3],
}

#[derive(Debug, Clone, Default)]
pub struct Tracker {
    /// Clients given the entity. An object not tracked per player (item, orb, decoration) only
    /// uses the host's bit, for every client.
    observers: Observers,
    base: [f64; 3],
    last_yaw: i8,
    last_pitch: i8,
    last_head: i8,
    last_vel: [f64; 3],
    tick: i32,
    teleport_delay: i16,
    /// Ticks since the last step or, failing that, the last time the changes were sent (0: never yet).
    since_step: i16,
    /// A living being: it bounced since the last tick of the tracker.
    pub(crate) bounced: bool,
    /// A living being: its bounces since the changes were last sent, mostly none.
    bounces: Option<Box<Bounces>>,
    was_on_ground: bool,
    /// Velocity to send back to the client and to the owner (hits received).
    pub sync_velocity: bool,
    /// F04: passenger at the last send.
    pub was_riding: bool,
    /// Pushed object (immediate send requested: explosion…): position and velocity sent at the next
    /// tracking, even outside the interval.
    pub needs_sync: bool,
    /// Fingerprints of the syncable attributes at the last send.
    pub attr_hash: super::mob::AttrPrints,
}

impl Tracker {
    /// The first state seen (what the client was given on pairing): later sends compare with it.
    pub(crate) fn begin(&mut self, pos: [f64; 3], vel: [f64; 3], on_ground: bool) {
        if !self.seen() {
            self.set_seen(true);
            self.base = pos;
            self.last_vel = vel;
            self.was_on_ground = on_ground;
        }
    }

    /// The clients were just given the entity at `pos` (a fresh announce): once tracking began,
    /// the next relative move is coded from there.
    pub(crate) fn announced_at(&mut self, pos: [f64; 3]) {
        if self.seen() {
            self.base = pos;
        }
    }

    /// A tick of the tracker of a living being, at `pos`: a bounce since the last one ends a step here.
    /// What the clients moved by themselves meanwhile moves the steps kept, like the game's: those of a
    /// player end up where its packets have taken it since.
    fn look(&mut self, pos: [f64; 3]) {
        if let Some(b) = &mut self.bounces {
            let by = std::mem::take(&mut b.replayed);
            if by[0] * by[0] + by[1] * by[1] + by[2] * by[2] > f64::from(1.0e-5f32) {
                for (at, _) in &mut b.steps {
                    *at = [at[0] + by[0], at[1] + by[1], at[2] + by[2]];
                }
            }
        }
        if std::mem::take(&mut self.bounced) && self.since_step > 0 {
            self.bounces.get_or_insert_default().steps.push((pos, self.since_step));
            self.since_step = 0;
        }
        self.since_step = self.since_step.saturating_add(1);
    }

    /// The way since the last time it was taken, right after [`Self::look`]; `now`: [`Way::now`].
    fn take_way(&mut self, now: bool) -> Way {
        let ticks = std::mem::replace(&mut self.since_step, 1) - 1;
        Way { bounces: self.bounces.take().map_or_else(Vec::new, |b| b.steps), ticks, now }
    }

    /// An entity that is not alive, looked at every `interval` ticks, bounced: the next tick of the tracker
    /// looks at it.
    pub(crate) fn look_next(&mut self, interval: i32) {
        self.tick = tick_of_next_look(self.tick, interval);
    }

    /// Moved by `by` as the clients move it too: that moves the steps kept, if any.
    pub(crate) fn replay(&mut self, by: [f64; 3]) {
        if let Some(b) = &mut self.bounces {
            b.replayed = std::array::from_fn(|i| b.replayed[i] + by[i]);
        }
    }

    /// A tick of an entity that is only sent on demand, with nothing to send: counted alone.
    pub(crate) fn skip_tick(&mut self) {
        self.tick += 1;
    }

    /// The entity rides something: its clients seat it themselves, nothing of its place is sent, and
    /// the first send after it gets off is a full one.
    pub(crate) fn rides_at(&mut self, pos: [f64; 3], vel: [f64; 3]) {
        (self.base, self.last_vel, self.teleport_delay) = (pos, vel, 400);
    }

    /// The entity has just got off its vehicle: its next send is a full one.
    pub(crate) fn got_off(&mut self) {
        self.teleport_delay = 400;
    }

    /// A send on demand of an entity no client holds: no packet, but a newcomer is then given it at
    /// `pos` with velocity `vel`, as after a real one.
    pub(crate) fn sent_to_nobody(&mut self, pos: [f64; 3], vel: [f64; 3]) {
        (self.base, self.last_vel, self.needs_sync) = (pos, vel, false);
        self.tick += 1;
    }

    /// A tick of a moving object no client holds, sent every `interval` ticks and on demand: no
    /// packet, but a newcomer is then given what the others would have been sent.
    pub(crate) fn unseen(&mut self, pos: [f64; 3], vel: [f64; 3], on_ground: bool, interval: i32) {
        self.begin(pos, vel, on_ground);
        self.sync_velocity = false;
        if self.needs_sync || self.tick % interval == 0 {
            self.was_on_ground = on_ground;
            self.sent_to_nobody(pos, vel);
        } else {
            self.skip_tick();
        }
    }

    /// The host's client holds the entity (an object not tracked per player: every client).
    pub(crate) fn seen(&self) -> bool {
        self.observers.host()
    }

    pub(crate) fn set_seen(&mut self, seen: bool) {
        self.observers.set(None, seen);
    }

    /// The clients holding the entity.
    pub(crate) fn observers(&self) -> Observers {
        self.observers
    }

    /// Whether the guest of seat `seat` holds the mob.
    pub(crate) fn has_guest(&self, seat: usize) -> bool {
        self.observers.has(Some(seat))
    }

    /// Some client holds the entity: the host's or a guest's.
    pub(crate) fn paired(&self) -> bool {
        self.observers.any()
    }

    /// Every client forgot the entity (a world left: they clear their entities); whether one held
    /// it.
    pub(crate) fn forget_observers(&mut self) -> bool {
        std::mem::take(&mut self.observers).any()
    }

    /// One player's client forgot the mob (that player changed world): `None` the host's, else
    /// the guest of that seat; the other players' pairings are kept.
    pub(crate) fn forget_player(&mut self, seat: Option<usize>) {
        self.observers.set(seat, false);
    }

    /// Guest seat `seat` was freed: the guests above it move down one seat.
    pub(crate) fn guest_seat_freed(&mut self, seat: usize) {
        self.observers.guest_seat_freed(seat);
    }

    /// Position and velocity to announce the entity with, like the game's add packet built from
    /// its tracking: once tracking began, the last ones sent (the base the next relative move is
    /// coded from, which every client already holds); before, the entity's own.
    pub(crate) fn announce_state(&self, pos: [f64; 3], vel: [f64; 3]) -> ([f64; 3], [f64; 3]) {
        if self.paired() { (self.base, self.last_vel) } else { (pos, vel) }
    }
}

/// Where a tracked entity stands and how far it is shown, as the tracking of every kind of entity
/// (player, mob, vehicle, projectile, crystal) compares it with each player.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ShownFrom {
    pos: [f64; 3],
    chunk: (i32, i32),
    /// Its tracking range in blocks, scaled by the host's entity distance.
    blocks: i32,
}

impl ShownFrom {
    /// An entity at `pos` shown `blocks` blocks away (`Server::shown_blocks`).
    pub(crate) fn new(pos: [f64; 3], blocks: i32) -> ShownFrom {
        ShownFrom { pos, chunk: crate::decoration::chunk_of(pos), blocks }
    }

    /// Whether the player seen as `v` tracks the entity: within its range capped by that player's
    /// view distance, on the horizontal plane, its chunk received.
    pub(crate) fn seen_by(&self, v: &ObserverView) -> bool {
        let range = f64::from(self.blocks.min(v.view * 16));
        let (dx, dz) = (v.pos[0] - self.pos[0], v.pos[2] - self.pos[2]);
        dx * dx + dz * dz <= range * range && v.sent.contains(&self.chunk)
    }
}

/// What the tracking reads of a player: where it stands, its view distance, the chunks its client
/// holds (none once removed after its death).
pub(crate) struct ObserverView<'a> {
    pub pos: [f64; 3],
    pub view: i32,
    pub sent: &'a hashbrown::HashSet<(i32, i32)>,
}

impl ObserverView<'_> {
    /// Chunk `(x, z)` is held and one of its eight neighbours is not: on the border of the view.
    fn has_on_border(&self, (x, z): (i32, i32)) -> bool {
        self.sent.contains(&(x, z))
            && (-1..=1).any(|dx| (-1..=1).any(|dz| !self.sent.contains(&(x + dx, z + dz))))
    }
}

impl Server {
    /// The host as the tracking sees it, if it stands in this world (a world where only a LAN
    /// guest stands ticks with that guest installed): the server's own state, or during a
    /// guest's swap the state kept in that guest's seat.
    fn host_observer_view(&self) -> Option<ObserverView<'_>> {
        let swapped_host = self.lan.as_deref().and_then(|l| l.active.and_then(|i| l.guests[i].ctx.as_deref()));
        let (view, client_world) = match swapped_host {
            Some(c) => (ObserverView { pos: c.pos, view: c.view, sent: &c.sent }, &c.client_world),
            None => (ObserverView { pos: self.pos, view: self.view, sent: &self.sent }, &self.client_world),
        };
        self.stands_here(client_world).then_some(view)
    }

    /// The guest of seat `k` as the tracking sees it, if it stands in this world: its seat's state,
    /// or the server's own while that guest is installed.
    fn guest_observer_view<'a>(&'a self, l: &'a crate::lan::Lan, k: usize) -> Option<ObserverView<'a>> {
        if l.active == Some(k) {
            let view = ObserverView { pos: self.pos, view: self.view, sent: &self.sent };
            return self.stands_here(&self.client_world).then_some(view);
        }
        let c = l.guests[k].ctx.as_deref()?;
        self.stands_here(&c.client_world).then_some(ObserverView { pos: c.pos, view: c.view, sent: &c.sent })
    }

    /// The players of this world whose view passes `test`: the host, then each guest in game.
    fn players_viewing(&self, test: impl Fn(&ObserverView) -> bool) -> Audience {
        let mut to = Audience { host: self.host_observer_view().is_some_and(|v| test(&v)), guests: 0 };
        let Some(l) = self.lan.as_deref() else { return to };
        for (k, g) in l.guests.iter().enumerate() {
            if g.joined && !g.gone && self.guest_observer_view(l, k).is_some_and(|v| test(&v)) {
                to.guests |= Audience::guest(k).guests;
            }
        }
        to
    }

    /// The players holding chunk `chunk` of this world: those a block changed in it, or the data
    /// of one of its block entities, is sent to.
    pub(crate) fn holders_of_chunk(&self, chunk: (i32, i32)) -> Audience {
        self.players_viewing(|v| v.sent.contains(&chunk))
    }

    /// The players sent the light recomputed in chunk `chunk`: like the game, the guests who have
    /// it on the border of their view (inside, a client computes the light itself from the blocks
    /// received); and the host if it holds it, its client linked in memory leaving that work to
    /// the server.
    pub(crate) fn told_the_light_of(&self, chunk: (i32, i32)) -> Audience {
        let host = self.host_observer_view().is_some_and(|v| v.sent.contains(&chunk));
        Audience { host, ..self.players_viewing(|v| v.has_on_border(chunk)) }
    }

    /// Blocks away an entity with a tracking range of `chunks` is shown: scaled by the host's
    /// entity distance setting, then cut to a whole number, like the game's integrated server.
    pub(crate) fn shown_blocks(&self, chunks: i32) -> i32 {
        (self.entity_distance * f64::from(chunks * 16)) as i32
    }

    /// What the tracking reads of an entity standing at `pos` with a range of `chunks`.
    pub(crate) fn shown_from(&self, pos: [f64; 3], chunks: i32) -> ShownFrom {
        ShownFrom::new(pos, self.shown_blocks(chunks))
    }

    /// Players holding an entity (`held`) brought up to date with who sees it now (`at`; `None`:
    /// it left the world), like the game's entity tracking: the host first, then the guests
    /// standing in this world, by seat, each by its own range and chunks, read where its state
    /// lies whichever player is installed. `tell` sends one player the entity (`pair`) or its
    /// removal; `shared`: another player holds it already, the newcomer is given its shared state.
    pub(crate) fn update_observers(
        &self,
        mut held: Observers,
        at: Option<ShownFrom>,
        mut tell: impl FnMut(Audience, bool, bool),
    ) -> Observers {
        let sees = |v: ObserverView| at.is_some_and(|at| at.seen_by(&v));
        let host_sees = self.host_observer_view().is_some_and(sees);
        if host_sees != held.host() {
            tell(Audience::HOST, host_sees, held.any());
            held.set(None, host_sees);
        }
        let Some(l) = self.lan.as_deref() else { return held };
        for (k, g) in l.guests.iter().enumerate().take(crate::lan::GUEST_SEATS) {
            let in_game = g.joined && !g.gone;
            let guest_sees = in_game && self.guest_observer_view(l, k).is_some_and(sees);
            if guest_sees != held.has(Some(k)) {
                // A guest gone or not yet in game no longer has a client to tell.
                if in_game {
                    tell(Audience::guest(k), guest_sees, held.any());
                }
                held.set(Some(k), guest_sees);
            }
        }
        held
    }

    /// The entities of `gone` (removed, or taken to another world) leave each client holding them:
    /// one packet per player.
    pub(crate) fn tell_gone(&self, gone: &[(i32, Observers)]) {
        let seats = std::iter::once(None).chain((0..crate::lan::GUEST_SEATS).map(Some));
        for seat in seats {
            let ids: Vec<i32> = gone.iter().filter(|(_, held)| held.has(seat)).map(|&(id, _)| id).collect();
            if !ids.is_empty() {
                self.to_audience(seat.map_or(Audience::HOST, Audience::guest), || {
                    let _ = self.send(Event::Entity(EntityEvent::Remove(ids)));
                });
            }
        }
    }

    /// The entities tracked by distance (mobs, and those of [`held_by_distance`]) of this world no
    /// longer count the installed player among those holding them; the other players' pairings are
    /// kept. Gives the entities and the wither bars that player's client held.
    pub(crate) fn untrack_installed_player(&mut self) -> (Vec<i32>, Vec<u128>) {
        let seat = self.installed_seat();
        let (mut held, mut bars) = (Vec::new(), Vec::new());
        for m in self.mobs.list.iter_mut().filter(|m| m.track.observers.has(seat)) {
            bars.extend(super::wither::boss::bar_held_by(m, seat));
            m.track.forget_player(seat);
            held.push(m.id);
        }
        for (id, observers) in self.held_by_distance().filter(|(_, o)| o.has(seat)) {
            observers.set(seat, false);
            held.push(id);
        }
        (held, bars)
    }

    /// The installed player's part of [`Server::update_observers`], pairing only, ahead of the
    /// end-of-tick pass (a camera change: the game runs a moved player's entity tracking right
    /// away). The other players keep the end-of-tick pass.
    pub(crate) fn pair_installed_player(
        &self,
        mut held: Observers,
        at: ShownFrom,
        mut tell: impl FnMut(Audience, bool, bool),
    ) -> Observers {
        let seat = self.installed_seat();
        let view = ObserverView { pos: self.pos, view: self.view, sent: &self.sent };
        if !held.has(seat) && self.stands_here(&self.client_world) && at.seen_by(&view) {
            tell(seat.map_or(Audience::HOST, Audience::guest), true, held.any());
            held.set(seat, true);
        }
        held
    }
}

/// Tracking range of the player entity type (chunks).
const PLAYER_TRACKING: i32 = 32;

/// Mobs each thread refreshes at least when the refresh ahead of the tracking is shared with
/// the helper threads. Waking a helper and waiting for it costs about what refreshing a few
/// hundred mobs does: with helpers the tracking pass is slower at 200 to 740 mobs and a third
/// shorter at 4,250 (`docs/perf.md`). Under twice this count the server thread refreshes alone.
const REFRESH_AHEAD_MOBS_PER_THREAD: usize = 512;

/// `RUSTCRAFT_SYNCED_DATA_MOBS_PER_THREAD=<count>`: another count than
/// `REFRESH_AHEAD_MOBS_PER_THREAD`, for the quiet-machine bench that settles it (read once).
fn refresh_ahead_mobs_per_thread() -> usize {
    static COUNT: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *COUNT.get_or_init(|| mobs_per_thread_from(rc_data::env_str!("RUSTCRAFT_SYNCED_DATA_MOBS_PER_THREAD")))
}

/// The count a `setting` asks for; the default without one, or when it is not a count above 0.
pub(super) fn mobs_per_thread_from(setting: Option<&str>) -> usize {
    let asked = setting.and_then(|count| count.trim().parse().ok()).filter(|&count| count > 0);
    asked.unwrap_or(REFRESH_AHEAD_MOBS_PER_THREAD)
}

/// Tests: how the current thread refreshes the synced data, instead of the rule of
/// `refresh_ahead_runs` (equivalence proofs and benches by thread count).
#[cfg(test)]
#[derive(Debug, Clone, Copy)]
pub(crate) enum ForcedRefresh {
    /// By the tracking of each mob (former path).
    InTracking,
    /// Ahead of the tracking, the list cut into `runs` runs, one per thread (one run: the
    /// server thread alone).
    Ahead { runs: usize },
}

#[cfg(test)]
thread_local! {
    static FORCED_REFRESH: std::cell::Cell<Option<ForcedRefresh>> = const { std::cell::Cell::new(None) };
}

/// Tests: forces the refresh of the synced data for the current thread (`None`: the game's rule).
#[cfg(test)]
pub(crate) fn force_refresh(forced: Option<ForcedRefresh>) {
    FORCED_REFRESH.with(|f| f.set(forced));
}

/// Runs the list of `mobs` mobs is cut into for the refresh ahead of the tracking, one per
/// thread (one run: the server thread alone); none when the tracking refreshes each mob itself.
///
/// `RUSTCRAFT_OPT_SYNCED_DATA_AHEAD=0`: refreshed by the tracking (old path).
/// `RUSTCRAFT_OPT_PARALLEL_SYNCED_DATA=0`: never shared with the helper threads.
/// `RUSTCRAFT_OPT_LARGE_CROWD_REFRESHED_AHEAD_ALONE=1`: a large crowd left to a single thread
/// is still refreshed ahead (off by default: by the tracking, see `RefreshAheadRule::runs`).
fn refresh_ahead_runs(mobs: usize) -> Option<usize> {
    #[cfg(test)]
    match FORCED_REFRESH.with(std::cell::Cell::get) {
        Some(ForcedRefresh::InTracking) => return None,
        Some(ForcedRefresh::Ahead { runs }) => return Some(runs),
        None => {}
    }
    if !rc_data::opt_switch!("RUSTCRAFT_OPT_SYNCED_DATA_AHEAD") {
        return None;
    }
    let shared = rc_data::opt_switch!("RUSTCRAFT_OPT_PARALLEL_SYNCED_DATA");
    let rule = RefreshAheadRule {
        threads: if shared { crate::helper_pool::logical_cores() } else { 1 },
        mobs_per_thread: refresh_ahead_mobs_per_thread(),
        large_crowd_alone: rc_data::opt_switch!("RUSTCRAFT_OPT_LARGE_CROWD_REFRESHED_AHEAD_ALONE", default_off),
    };
    rule.runs(mobs)
}

/// What the refresh ahead of the tracking may use (switches and machine).
#[derive(Debug, Clone, Copy)]
pub(super) struct RefreshAheadRule {
    /// Threads allowed to share the refresh (1: the server thread alone).
    pub threads: usize,
    /// Mobs each thread refreshes at least.
    pub mobs_per_thread: usize,
    /// A large crowd left to a single thread is still refreshed ahead.
    pub large_crowd_alone: bool,
}

impl RefreshAheadRule {
    /// Runs for a list of `mobs` mobs: one per `mobs_per_thread` mobs, at most one per thread;
    /// none when the tracking is to refresh each mob.
    ///
    /// A crowd large enough for the helpers but left to a single thread (one core, or the
    /// sharing switched off) goes back to the tracking: walked twice by one thread it no longer
    /// fits the caches, and the loop of its own was equal to 37 % slower from 1,300 mobs up
    /// (`docs/perf.md`).
    pub(super) fn runs(&self, mobs: usize) -> Option<usize> {
        let mobs_per_thread = self.mobs_per_thread.max(1);
        let runs = (mobs / mobs_per_thread).clamp(1, self.threads.max(1));
        // Divided, not doubled: twice a huge asked count would not fit in the integer.
        let large_crowd = mobs / mobs_per_thread >= 2;
        if runs == 1 && large_crowd && !self.large_crowd_alone {
            return None;
        }
        Some(runs)
    }
}

pub(crate) fn unpack(b: i8) -> f32 {
    f32::from(b) * 360.0 / 256.0
}

fn enc(v: f64) -> i64 {
    rc_packets::entity::delta_unit(v)
}

/// The tracking sends a velocity `new` after `sent` if they differ beyond 1e-7 squared, or at
/// all when it fell to zero.
pub fn velocity_changed(sent: [f64; 3], new: [f64; 3]) -> bool {
    let d = [new[0] - sent[0], new[1] - sent[1], new[2] - sent[2]];
    let diff = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
    diff > 1.0e-7 || (diff > 0.0 && new == [0.0; 3])
}

/// Velocity as the client decodes it.
pub fn lp_quantize(v: [f64; 3]) -> [f64; 3] {
    let v = v.map(|x| if x.is_nan() { 0.0 } else { x.clamp(-1.717_986_918_3e10, 1.717_986_918_3e10) });
    let m = v[0].abs().max(v[1].abs()).max(v[2].abs());
    if m < 3.051_944_088_384_301e-5 {
        return [0.0; 3];
    }
    let scale = m.ceil();
    v.map(|x| {
        let q = ((x / scale * 0.5 + 0.5) * 32766.0).round().min(32766.0);
        (q * 2.0 / 32766.0 - 1.0) * scale
    })
}

impl Server {
    /// Pairs or unpairs the mob with each player by that player's own range and chunks
    /// (`update_observers`). The pairing and removal packets go to that player alone.
    fn update_mob_observers(&self, m: &mut Mob) {
        let at = self.mob_shown_from(m);
        m.track.observers =
            self.update_observers(m.track.observers, at, |to, pair, shared| self.pair_or_unpair(m, to, pair, shared));
    }

    /// Pairs the mob with the installed player alone once it stands within that player's range
    /// and chunks, ahead of the end-of-tick pass (a camera change).
    pub(crate) fn pair_mob_with_installed_player(&self, m: &mut Mob) {
        let Some(at) = self.mob_shown_from(m) else { return };
        m.track.observers = self
            .pair_installed_player(m.track.observers, at, |to, pair, shared| self.pair_or_unpair(m, to, pair, shared));
    }

    fn mob_shown_from(&self, m: &Mob) -> Option<ShownFrom> {
        (!m.removed).then(|| self.shown_from(m.pos(), self.effective_tracking(m)))
    }

    /// Pairs (`pair`) or removes the mob for the players of `to`. The first player given the
    /// mob starts its shared tracking state; a later one (`shared`) is given that state as it
    /// stands.
    fn pair_or_unpair(&self, m: &mut Mob, to: Audience, pair: bool, shared: bool) {
        self.to_audience(to, || {
            if !pair {
                super::wither::boss::bar_hidden(self, m); // F16: boss bar
                let _ = self.send(Event::Entity(EntityEvent::Remove(vec![m.id])));
                return;
            }
            if shared {
                self.pair_one_more(m);
            } else {
                self.pair(m);
            }
            super::wither::boss::bar_shown(self, m); // F16: boss bar
        });
    }

    /// Tracking range (chunks): the type's, or that of a direct or indirect passenger if
    /// larger (a mounted player brings its mount to 32 chunks).
    pub(crate) fn effective_tracking(&self, m: &Mob) -> i32 {
        self.tracking_with_passengers(m.kind.info().tracking, &m.mount.passengers)
    }

    /// `base` range (chunks) raised by direct and indirect passengers (mobs, minecarts).
    pub(crate) fn tracking_with_passengers(&self, base: i32, passengers: &[Passenger]) -> i32 {
        let mut range = base;
        self.raise_to_riders_range(passengers, &mut range, &mut 64);
        range
    }

    /// Raises `range` to the tracking range of the riders of `passengers` and of theirs, from the
    /// last of each list, `left` riders at most (lists that loop). Read where they lie: asked for
    /// every mount on every tick.
    fn raise_to_riders_range(&self, passengers: &[Passenger], range: &mut i32, left: &mut u32) {
        for rider in passengers.iter().rev() {
            if *left == 0 {
                return;
            }
            *left -= 1;
            match *rider {
                Passenger::Player(_) => *range = (*range).max(PLAYER_TRACKING),
                Passenger::Mob(id) => {
                    if let Some(o) = self.mob_ref(id) {
                        *range = (*range).max(o.kind.info().tracking);
                        self.raise_to_riders_range(&o.mount.passengers, range, left);
                    }
                }
                Passenger::Other(id) => {
                    let (own, riders) = self.other_rider_range(id);
                    *range = (*range).max(own);
                    self.raise_to_riders_range(riders, range, left);
                }
            }
        }
    }

    /// First pairing: add, non-default data, equipment; the shared tracking state starts from
    /// what was sent. The caller notes who was paired.
    fn pair(&self, m: &mut Mob) {
        m.sync_data();
        let add = AddEntity {
            id: m.id,
            uuid: m.uuid,
            kind: self.entity_kind_id(m.kind.info().name),
            pos: m.pos(),
            velocity: lp_quantize(m.vel),
            pitch: unpack(pack_degrees(m.pitch)),
            yaw: unpack(pack_degrees(m.yaw)),
            head_yaw: unpack(pack_degrees(m.head_yaw)),
            // F14: emerging warden (1).
            data: super::recent::add_entity_data(m),
        };
        let _ = self.send(Event::Entity(EntityEvent::Add(Box::new(add))));
        let values = m.non_default();
        m.discard_changes();
        if !values.is_empty() {
            let _ = self.send(Event::Entity(EntityEvent::Data { id: m.id, values }));
        }
        let slots: rc_packets::entity::Equipment =
            m.equipment.iter().enumerate().filter_map(|(i, s)| Some((i as u8, self.net(Some(s.as_ref()?))))).collect();
        if !slots.is_empty() {
            let _ = self.send(Event::Entity(EntityEvent::Equipment { id: m.id, slots }));
        }
        // Active effects: never sent at pairing (only a rider receives them).
        self.pair_mount(m); // F04: passengers, mount attributes
        self.pair_leash(m.id, m.leash.as_deref()); // G4-F07a: held lead
        let base = m.pos();
        let t = &mut m.track;
        t.base = base;
        t.last_yaw = pack_degrees(m.yaw);
        t.last_pitch = pack_degrees(m.pitch);
        t.last_head = pack_degrees(m.head_yaw);
        t.last_vel = m.vel;
        t.was_on_ground = m.on_ground;
    }

    /// Pairing of one more player while others hold the mob, like the game's shared tracker: the
    /// add carries the state last sent to them (the position the next moves are coded from, the
    /// rotations, the velocity), then the current values and equipment. Nothing the other players
    /// are still to be sent (changed data or attributes) is marked as sent.
    fn pair_one_more(&self, m: &mut Mob) {
        m.sync_data();
        let t = &m.track;
        let add = AddEntity {
            id: m.id,
            uuid: m.uuid,
            kind: self.entity_kind_id(m.kind.info().name),
            pos: t.base,
            velocity: lp_quantize(t.last_vel),
            pitch: unpack(t.last_pitch),
            yaw: unpack(t.last_yaw),
            head_yaw: unpack(t.last_head),
            data: super::recent::add_entity_data(m),
        };
        let _ = self.send(Event::Entity(EntityEvent::Add(Box::new(add))));
        let values = m.non_default();
        if !values.is_empty() {
            let _ = self.send(Event::Entity(EntityEvent::Data { id: m.id, values }));
        }
        let slots: rc_packets::entity::Equipment =
            m.equipment.iter().enumerate().filter_map(|(i, s)| Some((i as u8, self.net(Some(s.as_ref()?))))).collect();
        if !slots.is_empty() {
            let _ = self.send(Event::Entity(EntityEvent::Equipment { id: m.id, slots }));
        }
        // The pairing sends the passengers and attributes as they stand without marking them sent:
        // a change of this tick still reaches the players already paired at the end-of-tick send.
        let attributes_sent = m.track.attr_hash;
        let passengers_sent = std::mem::take(&mut m.mount.sent_passengers);
        self.pair_mount(m); // F04: passengers, mount attributes
        m.track.attr_hash = attributes_sent;
        m.mount.sent_passengers = passengers_sent;
        self.pair_leash(m.id, m.leash.as_deref()); // G4-F07a: held lead
    }

    /// The mob leaves every client that holds it (it changes world).
    pub(crate) fn unpair(&self, m: &mut Mob) {
        if m.track.paired() {
            self.to_audience(Audience::of(m.track.observers), || {
                super::wither::boss::bar_hidden(self, m); // F16: boss bar
                let _ = self.send(Event::Entity(EntityEvent::Remove(vec![m.id])));
            });
            m.track.forget_observers();
        }
    }

    pub(crate) fn entity_kind_id(&self, name: &str) -> i32 {
        self.entity_kind_index(name).map_or(0, |i| i as i32)
    }

    /// Network tracking of every mob of the list, in list order (end of the mob tick).
    pub(crate) fn track_mobs(&mut self) {
        let refreshed_ahead = self.refresh_synced_data_ahead();
        for slot in 0..self.mobs.list.len() {
            let Some(mut m) = self.mobs.list.take(slot) else { continue };
            self.send_changes_refreshing_unless(&mut m, refreshed_ahead);
            self.mobs.list.put(slot, m);
        }
    }

    /// Refreshes the synced data of every mob in a loop of its own, ahead of the tracking, which
    /// then sends in list order without refreshing again: two short loops run faster than the
    /// long one (tracking pass 1 to 14 % shorter up to 740 mobs), and a large crowd is cut into
    /// runs shared with the helper threads. False when the tracking is to refresh each mob (the
    /// refresh ahead switched off, or a large crowd with a single thread to walk it twice).
    ///
    /// Same packets: the refresh reads and writes its own mob only, and nothing the tracking of
    /// a mob does before its own refresh (range test, pairing, boss bar) changes what the
    /// refresh reads.
    fn refresh_synced_data_ahead(&mut self) -> bool {
        let Some(runs) = refresh_ahead_runs(self.mobs.list.len()) else { return false };
        if runs <= 1 {
            self.mobs.list.iter_mut().for_each(Mob::sync_data);
        } else {
            self.mobs.list.update_in_parallel(runs, Mob::sync_data);
        }
        true
    }

    /// End of tick (the chunk map tick → sending the changes): refreshes the synced data of the
    /// mob, then sends what changed.
    pub(crate) fn send_changes(&self, m: &mut Mob) {
        self.send_changes_refreshing_unless(m, false);
    }

    /// Sends the changes of a mob, refreshing its synced data on the way unless the loop ahead
    /// of the tracking already did this tick (`refreshed_ahead`).
    fn send_changes_refreshing_unless(&self, m: &mut Mob, refreshed_ahead: bool) {
        self.update_mob_observers(m);
        if !refreshed_ahead {
            m.sync_data();
        }
        #[cfg(test)]
        if refreshed_ahead {
            m.assert_synced_data_is_fresh();
        }
        if !m.track.paired() {
            m.discard_changes();
            m.track.look(m.pos());
            if m.needs_sync || m.track.tick % interval_of(m) == 0 {
                m.track.take_way(false);
            }
            m.track.tick += 1;
            return;
        }
        // One set of packets, to the players paired with the mob only (the game's tracked entity).
        self.to_audience(Audience::of(m.track.observers), || self.send_mob_changes(m));
    }

    /// What changed of a paired mob since the last send: passengers, then on its interval (or when
    /// forced) position or rotation, velocity, data, attributes, head; a velocity asked for.
    fn send_mob_changes(&self, m: &mut Mob) {
        self.track_passengers(m); // F04
        let id = m.id;
        let dirty_data = m.data.iter().any(|s| s.dirty);
        let t_tick = m.track.tick;
        let pass = m.needs_sync || t_tick % interval_of(m) == 0 || dirty_data;
        m.track.look(m.pos());
        if pass {
            let way = m.track.take_way(m.needs_sync);
            // A shulker, which only jumps from place to place, is the one living being without steps.
            let way = if m.kind == super::species::Kind::Shulker { Way::straight() } else { way };
            let yaw = pack_degrees(m.yaw);
            let pitch = pack_degrees(m.pitch);
            let rot = (i32::from(yaw) - i32::from(m.track.last_yaw)).abs() >= 1
                || (i32::from(pitch) - i32::from(m.track.last_pitch)).abs() >= 1;
            m.track.teleport_delay += 1;
            let pos = m.pos();
            let d = [pos[0] - m.track.base[0], pos[1] - m.track.base[1], pos[2] - m.track.base[2]];
            let changed = d[0] * d[0] + d[1] * d[1] + d[2] * d[2] >= f64::from(7.629_394_5e-6f32);
            // F04: a passenger sends only its rotation; on dismount, full sync.
            let riding = m.mount.vehicle.is_some();
            let was_riding = std::mem::replace(&mut m.track.was_riding, riding);
            let send_pos = !riding && (changed || t_tick % 60 == 0);
            // F14: precise position required (immobilised happy ghast): full sync.
            let precise = super::recent::requires_precise_position(m);
            let full = !riding
                && (precise || m.track.teleport_delay > 400 || m.track.was_on_ground != m.on_ground || was_riding);
            let mut sent_pos = false;
            let mut sent_rot = false;
            if full {
                m.track.was_on_ground = m.on_ground;
                m.track.teleport_delay = 0;
                self.sync_full(m, way);
                m.track.last_head = pack_degrees(m.head_yaw);
                sent_pos = true;
                sent_rot = true;
            } else if send_pos {
                if let Some(delta) = way.delta(m.track.base, pos) {
                    let mv = Move {
                        id,
                        on_ground: m.on_ground,
                        delta: Some(delta),
                        rot: rot.then(|| (unpack(yaw), unpack(pitch))),
                    };
                    let _ = self.send(Event::Entity(EntityEvent::Move(mv)));
                    sent_rot = rot;
                } else {
                    self.sync_full(m, way);
                    m.track.last_head = pack_degrees(m.head_yaw);
                    sent_rot = true;
                }
                sent_pos = true;
            } else if rot {
                let mv = Move { id, on_ground: m.on_ground, delta: None, rot: Some((unpack(yaw), unpack(pitch))) };
                let _ = self.send(Event::Entity(EntityEvent::Move(mv)));
                sent_rot = true;
            }
            // Velocity (mobs: tracked position difference).
            let v = m.vel;
            let dv = [v[0] - m.track.last_vel[0], v[1] - m.track.last_vel[1], v[2] - m.track.last_vel[2]];
            let diff = dv[0] * dv[0] + dv[1] * dv[1] + dv[2] * dv[2];
            // Bat: type without velocity tracking, except forced synchronisation.
            // F16: nor the wither.
            let deltas =
                (m.kind != super::species::Kind::Bat && !super::wither::no_track_deltas(m.kind)) || m.needs_sync;
            if deltas && (diff > 1.0e-7 || (diff > 0.0 && v == [0.0; 3])) {
                m.track.last_vel = v;
                let _ = self.send(Event::Entity(EntityEvent::Motion { id, velocity: lp_quantize(v) }));
            }
            let values = m.take_dirty();
            if !values.is_empty() {
                let _ = self.send(Event::Entity(EntityEvent::Data { id, values }));
            }
            // Then only the changed syncable attributes (base or modifiers).
            if super::mob::syncable_fingerprint(&m.attrs) != m.track.attr_hash {
                self.send_mob_attributes(m, true);
            }
            if sent_pos {
                m.track.base = pos;
            }
            if sent_rot {
                m.track.last_yaw = yaw;
                m.track.last_pitch = pitch;
            }
            let head = pack_degrees(m.head_yaw);
            if (i32::from(head) - i32::from(m.track.last_head)).abs() >= 1 {
                let _ = self.send(Event::Entity(EntityEvent::Head { id, yaw: unpack(head) }));
                m.track.last_head = head;
            }
            m.needs_sync = false;
        }
        m.track.tick += 1;
        if m.track.sync_velocity {
            m.track.sync_velocity = false;
            let _ = self.send(Event::Entity(EntityEvent::Motion { id, velocity: lp_quantize(m.vel) }));
        }
    }

    /// Tracking of an item without head or rotation (dropped item, orb): same rule as
    /// mobs, interval specific to the type (20 for items and orbs).
    pub(crate) fn track_object(
        &self,
        t: &mut Tracker,
        id: i32,
        pos: [f64; 3],
        vel: [f64; 3],
        on_ground: bool,
        interval: i32,
    ) {
        self.track_turned(t, id, pos, vel, on_ground, interval, [0.0; 2], false, Exact::Never);
    }

    /// Same tracking for an entity that has a rotation (`rot`: yaw, pitch). `living` (armour stand,
    /// mannequin): its moves carry the ticks they last. `exact`: how one stopped by blocks is told its
    /// full place.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn track_turned(
        &self,
        t: &mut Tracker,
        id: i32,
        pos: [f64; 3],
        vel: [f64; 3],
        on_ground: bool,
        interval: i32,
        rot: [f32; 2],
        living: bool,
        exact: Exact,
    ) {
        t.begin(pos, vel, on_ground);
        if self.rides.carried(id) {
            // Seated, its place is its vehicle's: only a turn is sent.
            let (yaw, pitch) = (pack_degrees(rot[0]), pack_degrees(rot[1]));
            if !std::mem::replace(&mut t.was_riding, true) {
                (t.last_yaw, t.last_pitch) = (yaw, pitch);
            } else if (t.tick % interval == 0 || t.needs_sync) && (yaw, pitch) != (t.last_yaw, t.last_pitch) {
                (t.last_yaw, t.last_pitch) = (yaw, pitch);
                let mv = Move { id, on_ground, delta: None, rot: Some((unpack(yaw), unpack(pitch))) };
                let _ = self.send(Event::Entity(EntityEvent::Move(mv)));
            }
            t.rides_at(pos, vel);
            t.tick += 1;
            return;
        }
        t.was_riding = false;
        let tick = t.tick;
        let (yaw, pitch) = (pack_degrees(rot[0]), pack_degrees(rot[1]));
        if tick == 0 {
            (t.last_yaw, t.last_pitch) = (yaw, pitch);
        }
        let pass = tick % interval == 0 || t.needs_sync;
        t.look(pos);
        if pass {
            let way = t.take_way(t.needs_sync);
            let way = if living { way } else { Way::straight() };
            t.needs_sync = false;
            t.teleport_delay += 1;
            let d = [pos[0] - t.base[0], pos[1] - t.base[1], pos[2] - t.base[2]];
            let changed = d[0] * d[0] + d[1] * d[1] + d[2] * d[2] >= f64::from(7.629_394_5e-6f32);
            let send_pos = changed || tick % 60 == 0;
            let full = t.teleport_delay > 400 || t.was_on_ground != on_ground || matches!(exact, Exact::Hit);
            if full {
                t.was_on_ground = on_ground;
                t.teleport_delay = 0;
            }
            let turned = (yaw, pitch) != (t.last_yaw, t.last_pitch);
            let turn = turned.then(|| (unpack(yaw), unpack(pitch)));
            (t.last_yaw, t.last_pitch) = (yaw, pitch);
            if full || send_pos {
                let delta = if full { None } else { way.delta(t.base, pos) };
                let delta = delta.filter(|d| !matches!(d, Delta::Linear(e) if exact.step_too_coarse(pos, *e)));
                let step = match delta {
                    Some(_) => EntityEvent::Move(Move { id, on_ground, delta, rot: turn }),
                    None => {
                        let (path, yaw, pitch) = (way.path(pos), rot[0], rot[1]);
                        // Only a living being has a head.
                        let head_yaw = if living { yaw } else { 0.0 };
                        EntityEvent::Sync(PositionSync { id, path, yaw, pitch, head_yaw, on_ground })
                    }
                };
                let _ = self.send(Event::Entity(step));
                t.base = pos;
            } else if turned {
                let _ = self.send(Event::Entity(EntityEvent::Move(Move { id, on_ground, delta: None, rot: turn })));
            }
            if velocity_changed(t.last_vel, vel) {
                t.last_vel = vel;
                let _ = self.send(Event::Entity(EntityEvent::Motion { id, velocity: lp_quantize(vel) }));
            }
        }
        t.tick += 1;
        // Hit received (velocity send requested): velocity sent back as is after the tracking.
        if t.sync_velocity {
            t.sync_velocity = false;
            let _ = self.send(Event::Entity(EntityEvent::Motion { id, velocity: lp_quantize(vel) }));
        }
    }

    /// F14: position sync sent right away, coding base re-aligned.
    pub(crate) fn sync_position_now(&self, m: &mut Mob) {
        if m.track.paired() {
            m.track.base = m.pos();
            self.to_audience(Audience::of(m.track.observers), || self.sync_full(m, Way::straight()));
        }
    }

    /// The whole place of a mob, and the way it came.
    fn sync_full(&self, m: &Mob, way: Way) {
        let s = PositionSync {
            id: m.id,
            path: way.path(m.pos()),
            yaw: m.yaw,
            pitch: m.pitch,
            head_yaw: m.head_yaw,
            on_ground: m.on_ground,
        };
        let _ = self.send(Event::Entity(EntityEvent::Sync(s)));
    }
}
