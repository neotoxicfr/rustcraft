//! Rustcraft's side of the comparison with the official game (`tools/compare/README.md`): plays the
//! scenes the reference server plays, in a copy of the same world, and writes the same record. The
//! words of a scene and the lines of a record are those of `tools/compare/reference.py`.
//!
//! ```text
//! COMPARE_WORLD=<world> COMPARE_SCRIPT=<scene> COMPARE_OUT=<folder> \
//!     cargo test --release -p rc-sim compare_scene -- --ignored --nocapture
//! ```
//!
//! `COMPARE_SCRIPT` takes several scenes, separated like the folders of `PATH`: each one is played in
//! its own copy of the world and its own server, and `NAME.txt` goes to `COMPARE_OUT`.
//! `COMPARE_BEFORE`: a script played first in each copy. Whole paths: the test runs in its crate.
//!
//! Randomness, as in the reference: a counter gives the seed of each entity (`seed N`), and one
//! generator per level gives everything its level draws. Here a level has several (blocks, mobs,
//! items), of two kinds: while a scene plays, all draw from the same one (`rng::level_draw`), so that
//! two sides which draw the same things in the same order get the same values. Where the order is not
//! the game's, `random min`, `mid` or `max` gives every draw the same value on both sides, and what
//! still differs is a rule.
//!
//! What the two sides do not share: the README, "Randomness on both sides".

use std::cell::{Cell, RefCell};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rc_proto::nbt::Nbt;

use crate::blocks::entities::EntKind;
use crate::blocks::level::Sim;
use crate::compare_guest::Guests;
use crate::mobs::Mobs;
use crate::mobs::jrand::{JRand, NO_SEED};
use crate::nbtio;
use crate::server::Server;
use crate::tickrate::Schedule;

// ---- randomness ----

/// What `random` imposes on the draws of the levels and of the player.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Imposed {
    Min,
    Mid,
    Max,
}

impl Imposed {
    fn pick<T>(self, min: T, mid: T, max: T) -> T {
        match self {
            Imposed::Min => min,
            Imposed::Mid => mid,
            Imposed::Max => max,
        }
    }
}

/// The generator shared by the draws of a level, by the rank of its name. The state is kept apart,
/// by thread: a copy of a generator put back later draws from it too.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LevelRandom(usize);

/// Draws of one tick after which a loop waiting for another value is taken to never end.
const TOO_MANY: u32 = 100_000_000;
/// Seed of the first generator of a server, before any `load` or `seed`.
const FIRST_SEED: i64 = 42;

thread_local! {
    /// Seed of the next generator created; `None` outside a scene.
    static SEED: Cell<Option<i64>> = const { Cell::new(None) };
    /// Name and generator of each level of the scene.
    static LEVELS: RefCell<Vec<(String, JRand)>> = const { RefCell::new(Vec::new()) };
    static IMPOSED: Cell<Option<Imposed>> = const { Cell::new(None) };
    static IMPOSED_DRAWS: Cell<u32> = const { Cell::new(0) };
    /// Seed of the entity being created, and its generator while it draws.
    static OWN_SEED: Cell<Option<i64>> = const { Cell::new(None) };
    static OWN: RefCell<Option<JRand>> = const { RefCell::new(None) };
    /// When the scene began, and the time it has lasted, which only goes by from tick to tick.
    static CLOCK: Cell<Option<(Instant, Duration)>> = const { Cell::new(None) };
}

/// Time of the scene; `None` outside one.
pub(crate) fn now() -> Option<Instant> {
    CLOCK.get().map(|(start, lasted)| start + lasted)
}

/// Date of the scene, in milliseconds: the reference's, 15 June 2026 at noon when it begins.
pub(crate) fn date() -> Option<i64> {
    CLOCK.get().map(|(_, lasted)| 1_781_524_800_000 + lasted.as_millis() as i64)
}

/// The world opens to guests. The two sides of a comparison do not take as many ticks to load their
/// chunks: the clock and the count of ticks go to the next minute, from which they agree. Gives when
/// the scene began.
pub(crate) fn publish(s: &mut Server) -> Instant {
    let ticks = (s.tick / 1200 + 1) * 1200;
    // A tick is counted when it begins in the game, when it ends here.
    s.tick = ticks + 1;
    let start = CLOCK.get().map_or_else(Instant::now, |(start, _)| start);
    CLOCK.set(Some((start, TICK * ticks as u32)));
    start
}

/// The seed of a generator created during a scene, `None` outside one.
pub(crate) fn next_seed() -> Option<i64> {
    let n = SEED.get()?;
    SEED.set(Some(n.wrapping_add(1)));
    Some(n)
}

/// The seed of a generator created with `salt`; marked [`NO_SEED`], it takes none of the counter and
/// comes from the salt alone.
pub(crate) fn seed_for(salt: i64) -> Option<i64> {
    if salt >> 48 == NO_SEED >> 48 { SEED.get().map(|_| salt.wrapping_mul(0x9E37_79B9)) } else { next_seed() }
}

/// The shared generator of the level `name`, `None` outside a scene.
pub(crate) fn level_of(name: &str) -> Option<LevelRandom> {
    LEVELS.with_borrow(|l| l.iter().position(|(n, _)| n == name).map(LevelRandom))
}

/// The next draws are those a new entity makes with its own generator in the game, after `skipped`
/// others. Items and orbs have none here and draw from their level's.
pub(crate) fn own_draws(skipped: usize) {
    let Some(seed) = OWN_SEED.get().or_else(next_seed) else { return };
    OWN_SEED.set(Some(seed));
    let mut own = JRand::new(seed);
    (0..skipped).for_each(|_| _ = own.next_int());
    OWN.set(Some(own));
}

/// Back to the draws of the level; `created`: the entity has made them all.
pub(crate) fn own_draws_end(created: bool) {
    OWN.set(None);
    if created {
        OWN_SEED.set(None);
    }
}

/// Cells listed in the order they were first met, put in the order in which the game reads its set of
/// them: that of a hash table which doubles once three quarters full. Shuffled next, they are in any
/// order on both sides; a scene follows the game's.
pub(crate) fn order_as_the_game(cells: &mut [[i32; 3]]) {
    if SEED.get().is_none() {
        return;
    }
    let mut table = 16;
    while cells.len() > table / 4 * 3 {
        table *= 2;
    }
    cells.sort_by_key(|&[x, y, z]| {
        let h = z.wrapping_mul(31).wrapping_add(y).wrapping_mul(31).wrapping_add(x) as u32;
        (h ^ h >> 16) as usize & (table - 1)
    });
}

impl LevelRandom {
    /// What a generator which draws from this one holds above the 48 bits of its own state.
    pub(crate) fn mark(self) -> i64 {
        (self.0 as i64) << 49 | 1 << 48
    }

    /// The generator a state marked so draws from; `None` for a state of 48 bits.
    pub(crate) fn marked(state: i64) -> Option<LevelRandom> {
        (state >> 48 != 0).then_some(LevelRandom((state >> 49) as usize))
    }

    fn draw<T>(self, imposed: [T; 3], drawn: impl FnOnce(&mut JRand) -> T) -> T {
        OWN.with_borrow_mut(|own| {
            if let Some(own) = own {
                return drawn(own);
            }
            let Some(which) = IMPOSED.get() else {
                return LEVELS
                    .with_borrow_mut(|l| drawn(&mut l.get_mut(self.0).expect("generator drawn on another thread").1));
            };
            IMPOSED_DRAWS.set(IMPOSED_DRAWS.get() + 1);
            assert!(IMPOSED_DRAWS.get() < TOO_MANY, "draws again until the value changes: scene without `random`");
            let [min, mid, max] = imposed;
            which.pick(min, mid, max)
        })
    }

    pub fn next_int(self) -> i32 {
        self.draw([0, i32::MIN, -1], JRand::next_int)
    }

    pub fn next_int_bound(self, bound: i32) -> i32 {
        if bound <= 0 {
            return 0;
        }
        self.draw([0, bound / 2, bound - 1], |r| r.next_int_bound(bound))
    }

    pub fn next_long(self) -> i64 {
        self.draw([0, i64::MIN, -1], JRand::next_long)
    }

    pub fn next_bool(self) -> bool {
        self.draw([false, true, true], JRand::next_bool)
    }

    pub fn next_float(self) -> f32 {
        self.draw([0.0, 0.5, 1.0 - f32::EPSILON / 2.0], JRand::next_float)
    }

    pub fn next_double(self) -> f64 {
        self.draw([0.0, 0.5, 1.0 - f64::EPSILON / 2.0], JRand::next_double)
    }

    pub fn next_gaussian(self) -> f64 {
        self.draw([-2.0, 0.0, 2.0], JRand::next_gaussian)
    }
}

// ---- scenes ----

/// Time a tick takes on the scene's clock.
const TICK: Duration = Duration::from_millis(50);

/// A script played by one player whose client only accepts the teleports, and by the guests it calls.
struct Scene {
    s: Server,
    session: rc_client::Session,
    clock: Schedule,
    last_turn: Instant,
    /// Every level, sorted by name: the order in which they take their seeds.
    levels: Vec<String>,
    region: Option<Region>,
    guests: Guests,
    tick: u32,
    out: String,
}

/// Level and box recorded, with the blocks last written.
struct Region {
    level: String,
    low: [i32; 3],
    high: [i32; 3],
    last: Vec<Option<u32>>,
}

/// The generators of every level opened: blocks, then mobs.
fn each_level(s: &mut Server, mut f: impl FnMut(&str, &mut Sim, &mut Mobs)) {
    f(&s.dim.name, &mut s.bs, &mut s.mobs);
    for w in &mut s.dims.parked {
        f(&w.dim.name, &mut w.bs, &mut w.mobs);
    }
}

fn numbers<const N: usize>(line: &str) -> Result<[i32; N], String> {
    let list: Option<Vec<i32>> = line.split_whitespace().skip(1).map(|w| w.parse().ok()).collect();
    list.and_then(|l| l.try_into().ok()).ok_or_else(|| format!("{N} numbers expected"))
}

fn count(line: &str) -> Result<i32, String> {
    numbers::<1>(line).map(|[n]| n)
}

impl Scene {
    /// Opens `world` itself: the caller gives a copy.
    fn open(world: &Path, data: Arc<rc_data::VersionData>) -> Scene {
        SEED.set(Some(FIRST_SEED));
        IMPOSED.set(None);
        own_draws_end(true);
        let (mut s, session) = crate::portal_tests::open_world_session(world, data);
        s.turn_without_sleep = true;
        s.autosave = u64::MAX;
        // The player takes the first number, the next entity the one after.
        s.next_entity = s.player_id;
        let mut levels = s.world_dimensions();
        levels.sort();
        // All of them tick from the start in the game; here one opens when first needed.
        for name in &levels {
            s.in_world(name, |_| ());
        }
        each_level(&mut s, |_, _, mobs| mobs.halloween = Some(false));
        LEVELS.set(levels.iter().map(|n| (n.clone(), JRand::new(next_seed().unwrap_or_default()))).collect());
        // The player of the reference has no client: no skin parts.
        s.model = (0, 1);
        s.join();
        s.on_view_request(12);
        let now = Instant::now();
        let mut scene = Scene {
            s,
            session,
            clock: Schedule::new(now),
            last_turn: now,
            levels,
            region: None,
            guests: Guests::default(),
            tick: 0,
            out: String::new(),
        };
        CLOCK.set(Some((now, Duration::ZERO)));
        scene.share_generators();
        scene
    }

    /// Every generator of a level draws from the one its level shares.
    fn share_generators(&mut self) {
        self.s.life.rng.follow(level_of(&self.s.dim.name));
        each_level(&mut self.s, |name, bs, mobs| {
            bs.rng.follow(level_of(name));
            mobs.rng.follow(level_of(name));
        });
    }

    fn play(&mut self, name: &str, script: &str) -> Result<(), String> {
        for (i, line) in script.lines().enumerate() {
            let line = line.trim();
            if !line.is_empty() && !line.starts_with('#') {
                self.play_line(line).map_err(|e| format!("{name}, line {}, {line}: {e}", i + 1))?;
            }
        }
        Ok(())
    }

    fn play_line(&mut self, line: &str) -> Result<(), String> {
        match line.split_whitespace().next().unwrap_or_default() {
            "region" => {
                let n = numbers::<6>(line)?;
                let low = std::array::from_fn(|i| n[i].min(n[i + 3]));
                let high = std::array::from_fn(|i| n[i].max(n[i + 3]));
                let size: usize = (0..3).map(|i| (high[i] - low[i] + 1) as usize).product();
                self.region = Some(Region { level: self.s.dim.name.clone(), low, high, last: vec![None; size] });
                self.record();
            }
            "distance" => {
                let n = count(line)?;
                self.s.on_view_request(n);
                self.s.sim_req.store(n, std::sync::atomic::Ordering::Release);
            }
            "load" => self.load(numbers(line)?)?,
            "seed" => SEED.set(Some(count(line)?.into())),
            "nextid" => self.s.next_entity = count(line)? - 1,
            "random" => {
                IMPOSED.set(match line.split_whitespace().skip(1).collect::<Vec<_>>()[..] {
                    ["min"] => Some(Imposed::Min),
                    ["mid"] => Some(Imposed::Mid),
                    ["max"] => Some(Imposed::Max),
                    ["drawn"] => None,
                    _ => return Err("min, mid, max or drawn expected".into()),
                });
            }
            "guest" => self.guests.play(&mut self.s, line)?,
            "settle" => (0..count(line)?).try_for_each(|_| self.step())?,
            "tick" | "wait" => {
                for _ in 0..count(line)? {
                    self.tick += 1;
                    self.step()?;
                    self.record();
                }
            }
            _ => {
                // `/tick freeze` is the game's, `tick 5` ours. A command which fails is part of the
                // scene; one that cannot be read is a mistake.
                let text = line.strip_prefix('/').unwrap_or(line);
                let src = self.s.server_reply_source();
                if !matches!(self.s.parse_to_run(src.level, text), Some(Ok(_))) {
                    return Err("this command cannot be read".into());
                }
                if !self.s.perform(src, text).0 {
                    eprintln!("command without effect: {line}");
                }
            }
        }
        Ok(())
    }

    /// One tick, then the chunks it asked for, whatever the load of the machine.
    fn step(&mut self) -> Result<(), String> {
        IMPOSED_DRAWS.set(0);
        CLOCK.set(CLOCK.get().map(|(start, lasted)| (start, lasted + TICK)));
        self.answer_as_client();
        self.guests.act()?;
        self.share_generators();
        assert!(self.s.run_turn(&mut self.clock, &mut self.last_turn), "world closed");
        let started = Instant::now();
        loop {
            let before = self.s.chunks.len();
            self.s.poll_loader();
            self.s.poll_gen();
            self.s.send_chunks();
            self.s.load_zone();
            if self.s.generator.as_ref().is_some_and(|g| !g.pending.is_empty())
                || self.s.loader.as_ref().is_some_and(|l| !l.pending.is_empty())
            {
                std::thread::sleep(Duration::from_millis(1));
            } else if self.s.chunks.len() == before {
                break;
            }
            assert!(started.elapsed().as_secs() < 300, "anti-hang guard: {before} chunks after 300 s");
        }
        // The commands of the scene read and write the light like the packets do.
        self.s.join_light(crate::light_async::Site::Packets);
        self.session.events.try_iter().for_each(drop);
        self.guests.receive(self.tick, &mut self.out)
    }

    fn answer_as_client(&mut self) {
        let link = &self.session.link;
        if !self.s.loaded {
            link.expect_load();
            link.send_player_loaded().expect("client");
        }
        if let Some((id, pos, _)) = self.s.teleport {
            link.send_accept_teleport(id, pos, self.s.yaw, self.s.pitch).expect("client");
        }
    }

    /// Waits, the world standing still, until every chunk of the box ticks its entities; then puts the
    /// randomness back to its start.
    fn load(&mut self, [x0, z0, x1, z1]: [i32; 4]) -> Result<(), String> {
        let frozen = self.s.cmd.ticking.frozen();
        self.s.cmd.ticking.set_frozen(true);
        for turn in 0.. {
            self.step()?;
            let missing = (z0..=z1)
                .flat_map(|z| (x0..=x1).map(move |x| (x, z)))
                .find(|&c| !self.s.chunk_present(c) || !self.s.entities_tick_in(c));
            match missing {
                None => break,
                Some(c) if turn == 200 => return Err(format!("chunk {c:?} does not tick: is the player near it?")),
                Some(_) => {}
            }
        }
        self.s.cmd.ticking.set_frozen(frozen);
        SEED.set(Some(1));
        for (i, name) in self.levels.iter().enumerate() {
            let seed = next_seed().unwrap_or_default();
            LEVELS.with_borrow_mut(|l| l[i].1 = JRand::new(seed));
            // The positions of the random ticks have their own sequence.
            each_level(&mut self.s, |level, bs, _| {
                if level == name {
                    bs.lcg = seed as i32;
                }
            });
        }
        // The player's own generator in the game.
        next_seed();
        self.s.life.vit.age = 0;
        Ok(())
    }

    // ---- record ----

    fn record(&mut self) {
        let Some(mut region) = self.region.take() else { return };
        let (tick, out) = (self.tick, &mut self.out);
        // In the level of the box, wherever the player is now.
        let level = region.level.clone();
        self.s.in_world(&level, |s| {
            write_blocks(s, tick, &mut region, out);
            write_entities(s, tick, out);
        });
        self.region = Some(region);
    }

    fn close(mut self) {
        self.s.stop_gen();
        self.s.stop_parked();
    }
}

/// A line per block changed since the last record: x first, then y, then z.
fn write_blocks(s: &Server, tick: u32, region: &mut Region, out: &mut String) {
    let ([x0, y0, z0], [x1, y1, z1]) = (region.low, region.high);
    let cells = (z0..=z1).flat_map(|z| (y0..=y1).flat_map(move |y| (x0..=x1).map(move |x| [x, y, z])));
    for (p, last) in cells.zip(&mut region.last) {
        // A chunk gone keeps the blocks last seen, like the reference.
        if !s.chunk_present((p[0] >> 4, p[2] >> 4)) {
            continue;
        }
        let state = s.get(p);
        if last.replace(state) != Some(state) {
            let text = crate::blocks::probe::state_string(s, state);
            let _ = writeln!(out, "{tick} b {} {} {} {text}", p[0], p[1], p[2]);
        }
    }
}

/// What a record says of an entity; `None`, written `-`: this side does not hold it.
#[derive(Default)]
struct Row {
    pos: [f64; 3],
    vel: Option<[f64; 3]>,
    rot: Option<[f32; 2]>,
    ground: Option<bool>,
    health: Option<f32>,
    rng: Option<JRand>,
}

/// A line per entity of the level, players aside, by number.
fn write_entities(s: &Server, tick: u32, out: &mut String) {
    let mut lines: Vec<(i32, String)> = Vec::new();
    let mut add = |id: i32, kind: &str, r: Row| {
        let d = |v: f64| format!("{:016x}", v.to_bits());
        let f = |v: f32| format!("{:08x}", v.to_bits());
        let known = |v: Option<String>| v.unwrap_or_else(|| "-".into());
        let [x, y, z] = r.pos.map(d);
        let [vx, vy, vz] = [0, 1, 2].map(|i| known(r.vel.map(|v| d(v[i]))));
        let [yaw, pitch] = [0, 1].map(|i| known(r.rot.map(|v| f(v[i]))));
        let (ground, health) = (known(r.ground.map(|g| g.to_string())), known(r.health.map(f)));
        let rng = known(r.rng.map(|g| format!("{:x}", g.state())));
        let name = kind.strip_prefix("minecraft:").unwrap_or(kind);
        let line = format!(
            "{tick} e minecraft:{name} id {id} pos {x} {y} {z} mot {vx} {vy} {vz} rot {yaw} {pitch} \
             ground {ground} hp {health} rng {rng}"
        );
        lines.push((id, line));
    };
    for e in s.bs.entities.list.iter().filter(|e| !e.removed) {
        let kind = if matches!(e.kind, EntKind::Falling(_)) { "falling_block" } else { "tnt" };
        // Always shown to the client at 0 0.
        let rot = Some([0.0; 2]);
        add(e.id, kind, Row { pos: e.pos, vel: Some(e.vel), rot, ground: Some(e.on_ground), ..Row::default() });
    }
    for e in &s.life.drops {
        let rot = Some([e.yaw, 0.0]);
        add(e.id, "item", Row { pos: e.pos, vel: Some(e.vel), rot, ground: Some(e.on_ground), ..Row::default() });
    }
    for e in &s.life.orbs {
        add(e.id, "experience_orb", Row { pos: e.pos, vel: Some(e.vel), ground: Some(e.on_ground), ..Row::default() });
    }
    for m in s.mobs.list.iter() {
        let row = Row {
            pos: m.pos(),
            vel: Some(m.vel),
            rot: Some([m.yaw, m.pitch]),
            ground: Some(m.on_ground),
            health: Some(m.health),
            rng: Some(m.rng),
        };
        add(m.id, m.kind.info().name, row);
    }
    for e in s.mobs.ill.fangs.iter().filter(|e| !e.removed) {
        add(e.id, "evoker_fangs", Row { pos: e.pos, rot: Some([e.yaw, 0.0]), ..Row::default() });
    }
    for e in &s.mobs.mounts.bolts {
        add(e.id, "lightning_bolt", Row { pos: e.pos, rot: Some(e.rot), rng: Some(e.rng), ..Row::default() });
    }
    for e in &s.mobs.end.crystals {
        let rot = Some([e.yaw, 0.0]);
        add(
            e.id,
            "end_crystal",
            Row { pos: e.pos, vel: Some(e.vel), rot, ground: Some(e.on_ground), ..Row::default() },
        );
    }
    for (id, pos) in s.mobs.spawners.blocks.ominous_items() {
        add(id, "ominous_item_spawner", Row { pos, ..Row::default() });
    }
    for (id, n) in s.entities.values().flatten() {
        let row = Row {
            pos: nbtio::f64s::<3>(n.get("Pos")).unwrap_or_default(),
            vel: nbtio::motion(n.get("Motion")),
            rot: nbtio::f32s::<2>(n.get("Rotation")),
            ground: nbtio::int(n, "OnGround").map(|g| g != 0),
            health: match n.get("Health") {
                Some(Nbt::Float(h)) => Some(*h),
                _ => None,
            },
            rng: None,
        };
        add(*id, n.get("id").and_then(Nbt::as_str).unwrap_or_default(), row);
    }
    for e in s.carts.list.iter().flatten() {
        let row = Row {
            pos: e.pos,
            vel: Some(e.vel),
            rot: Some([e.yaw, e.pitch]),
            ground: Some(e.on_ground),
            rng: Some(e.rng),
            ..Row::default()
        };
        add(e.id, e.kind.name(), row);
    }
    let thrown = s.proj.list.iter().map(|p| (p.kind.name(), p));
    let bobbers = s.proj.hooks.iter().flatten().map(|h| ("fishing_bobber", &h.p));
    for (name, e) in thrown.chain(bobbers).filter(|(_, e)| !e.removed) {
        let row = Row {
            pos: e.pos,
            vel: Some(e.vel),
            rot: Some([e.yaw, e.pitch]),
            ground: Some(e.on_ground),
            rng: Some(e.rng),
            ..Row::default()
        };
        add(e.id, name, row);
    }
    for e in s.proj.clouds.iter().filter(|e| !e.removed) {
        add(e.id, "area_effect_cloud", Row { pos: e.pos, ..Row::default() });
    }
    lines.sort();
    for (_, line) in lines {
        let _ = writeln!(out, "{line}");
    }
}

/// Plays scripts (name, text) one after another in a copy of `world`; the record and its number of
/// ticks, or the first mistake. On its own thread: nothing passes from one scene to the next.
pub(crate) fn play(
    world: &Path,
    data: &Arc<rc_data::VersionData>,
    scripts: &[(String, String)],
) -> Result<(String, u32), String> {
    let run = || {
        let copy = crate::tests::plain_copy(world, &format!("compare-{:?}", std::thread::current().id()));
        let mut scene = Scene::open(&copy, data.clone());
        let played = scripts.iter().try_for_each(|(name, text)| scene.play(name, text));
        // An empty record would pass for a scene in which nothing changes.
        let played =
            played.and_then(|()| scene.region.as_ref().map(drop).ok_or_else(|| "records nothing: no `region`".into()));
        let record = (std::mem::take(&mut scene.out), scene.tick);
        scene.close();
        played.map(|()| record)
    };
    std::thread::scope(|t| t.spawn(run).join()).unwrap_or_else(|_| Err("stopped by a panic".into()))
}

#[test]
#[ignore = "plays the scenes given by COMPARE_SCRIPT"]
fn compare_scene() {
    // A scene shows what the delivered game does, faults its own proofs would stop at included.
    crate::mobs::mob::cross_checks::turn_off_for_a_bench();
    let var = |k: &str| std::env::var_os(k).unwrap_or_else(|| panic!("{k} not set"));
    let (world, out) = (PathBuf::from(var("COMPARE_WORLD")), PathBuf::from(var("COMPARE_OUT")));
    let read = |p: &Path| {
        let text = std::fs::read_to_string(p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
        (p.file_name().unwrap_or_default().to_string_lossy().into_owned(), text)
    };
    let before = std::env::var_os("COMPARE_BEFORE").map(|p| read(Path::new(&p)));
    let data = Arc::new(rc_testdata::version_data().expect("version data"));
    std::fs::create_dir_all(&out).expect("folder of the records");
    let mut failed = 0;
    for scene in std::env::split_paths(&var("COMPARE_SCRIPT")) {
        let started = Instant::now();
        let record = out.join(scene.with_extension("txt").file_name().expect("name of the scene"));
        // A scene which fails leaves no record, not even an older one.
        let _ = std::fs::remove_file(&record);
        let scripts: Vec<_> = before.iter().cloned().chain([read(&scene)]).collect();
        match play(&world, &data, &scripts) {
            Ok((text, ticks)) => {
                std::fs::write(&record, text).expect("record");
                eprintln!("[ours] {}: {ticks} ticks, {:.2} s", record.display(), started.elapsed().as_secs_f64());
            }
            Err(e) => {
                failed += 1;
                eprintln!("[ours] {}: failed: {e}", scene.display());
            }
        }
    }
    assert_eq!(failed, 0, "scenes failed");
}
