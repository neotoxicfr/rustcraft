//! Raids (`Raid`, `Raids`): Bad Omen → raid omen (600 ticks) at the village, raid
//! created at the center of occupied village POIs (64 blocks), waves by difficulty (3, 5, 7,
//! plus a bonus wave beyond omen level 1), boss bar (red, 10 notches),
//! recruiting nearby pillagers, banner leaders, hero of the village on victory,
//! pillager celebration on defeat. Recorded in `data/minecraft/raids.dat`.

use rc_client::Event;
use rc_data::PropKey;
use rc_proto::nbt::Nbt;
use rc_proto_v777::play::{BossOp, SoundPacket, SoundRef};

use super::super::bar_viewers::BarViewers;
use super::super::jrand::JRand;
use super::super::mob::{Ent, Mob};
use super::super::mth::block_of;
use super::super::spawn::{Group, Reason};
use super::super::species::Kind;
use crate::nbtio::{self, int};
use crate::player::Stack;
use crate::server::Server;

const STATUS: [&str; 4] = ["ongoing", "victory", "loss", "stopped"];
const ONGOING: u8 = 0;
const VICTORY: u8 = 1;
const LOSS: u8 = 2;
const STOPPED: u8 = 3;

/// Wave species, in the game's order, and base count per wave (index = wave).
const WAVES: [(Kind, [i32; 8]); 5] = [
    (Kind::Vindicator, [0, 0, 2, 0, 1, 4, 2, 5]),
    (Kind::Evoker, [0, 0, 0, 0, 0, 1, 1, 2]),
    (Kind::Pillager, [0, 4, 3, 3, 4, 4, 4, 2]),
    (Kind::Witch, [0, 0, 0, 0, 3, 0, 0, 1]),
    (Kind::Ravager, [0, 0, 0, 1, 0, 1, 0, 2]),
];

/// A raid.
#[derive(Debug, Clone)]
pub struct Raid {
    pub id: i32,
    pub started: bool,
    pub active: bool,
    pub ticks_active: i64,
    pub omen: i32,
    pub groups_spawned: i32,
    pub cooldown: i32,
    pub post_raid_ticks: i32,
    pub total_health: f32,
    pub num_groups: i32,
    pub status: u8,
    pub center: [i32; 3],
    pub heroes: Vec<u128>,
    /// Pillagers per wave (ids), leaders per wave.
    pub raiders: Vec<(i32, i32)>,
    pub leaders: Vec<(i32, i32)>,
    pub celebration_ticks: i32,
    pub wave_spawn_pos: Option<[i32; 3]>,
    /// Own random (seeded from the clock).
    pub rng: JRand,
    /// Boss bar: UUID, name, progress, visible, registered players (host and guests alike).
    pub bar: u128,
    pub bar_name: Nbt,
    pub bar_progress: f32,
    pub bar_visible: bool,
    pub viewers: BarViewers,
}

fn raid_name() -> Nbt {
    Nbt::Compound(vec![("translate".into(), Nbt::String("event.minecraft.raid".into()))])
}

/// The bar as a newcomer receives it (red, 10 notches).
fn raid_bar_add_op(r: &Raid) -> BossOp {
    BossOp::Add { name: Some(r.bar_name.clone()), progress: r.bar_progress, color: 2, style: 2, flags: 0 }
}

impl Raid {
    fn new(id: i32, center: [i32; 3], difficulty: i32) -> Raid {
        let mut rng = JRand::from_time(i64::from(id) ^ 0x5241_4944);
        // Two draws.
        let hi = rng.next_long() as u64 & !0xF000 | 0x4000;
        let lo = rng.next_long() as u64 & 0x3FFF_FFFF_FFFF_FFFF | 0x8000_0000_0000_0000;
        Raid {
            id,
            started: false,
            active: true,
            ticks_active: 0,
            omen: 0,
            groups_spawned: 0,
            cooldown: 300,
            post_raid_ticks: 0,
            total_health: 0.0,
            num_groups: num_groups(difficulty),
            status: ONGOING,
            center,
            heroes: Vec::new(),
            raiders: Vec::new(),
            leaders: Vec::new(),
            celebration_ticks: 0,
            wave_spawn_pos: None,
            rng,
            bar: u128::from(hi) << 64 | u128::from(lo),
            bar_name: raid_name(),
            bar_progress: 0.0,
            bar_visible: true,
            viewers: BarViewers::default(),
        }
    }

    pub fn is_over(&self) -> bool {
        self.status == VICTORY || self.status == LOSS
    }

    pub fn is_loss(&self) -> bool {
        self.status == LOSS
    }

    pub fn alive(&self) -> i32 {
        self.raiders.len() as i32
    }

    pub fn is_victory(&self) -> bool {
        self.status == VICTORY
    }

    pub fn is_stopped(&self) -> bool {
        self.status == STOPPED
    }

    pub fn first_wave_spawned(&self) -> bool {
        self.groups_spawned > 0
    }

    /// Between two waves: first wave launched, no living pillager, delay in progress.
    pub fn between_waves(&self) -> bool {
        self.first_wave_spawned() && self.alive() == 0 && self.cooldown > 0
    }

    fn has_bonus_wave(&self) -> bool {
        self.omen > 1
    }

    fn is_final_wave(&self) -> bool {
        self.groups_spawned == self.num_groups
    }

    fn has_more_waves(&self) -> bool {
        if self.has_bonus_wave() { self.groups_spawned <= self.num_groups } else { !self.is_final_wave() }
    }

    fn should_spawn_bonus_group(&self) -> bool {
        self.is_final_wave() && self.alive() == 0 && self.has_bonus_wave()
    }

    fn should_spawn_group(&self) -> bool {
        self.cooldown == 0
            && (self.groups_spawned < self.num_groups || self.should_spawn_bonus_group())
            && self.alive() == 0
    }

    pub fn leader(&self, wave: i32) -> Option<i32> {
        self.leaders.iter().find(|l| l.0 == wave).map(|l| l.1)
    }

    /// The enchantment chance by omen level.
    pub fn enchant_odds(&self) -> f32 {
        match self.omen {
            2 => 0.1,
            3 => 0.25,
            4 => 0.5,
            5 => 0.75,
            _ => 0.0,
        }
    }

    fn to_nbt(&self) -> Nbt {
        let heroes = Nbt::List(self.heroes.iter().map(|&u| nbtio::uuid_nbt(u)).collect());
        Nbt::Compound(vec![
            ("id".into(), Nbt::Int(self.id)),
            ("started".into(), Nbt::Byte(i8::from(self.started))),
            ("active".into(), Nbt::Byte(i8::from(self.active))),
            ("ticks_active".into(), Nbt::Long(self.ticks_active)),
            ("raid_omen_level".into(), Nbt::Int(self.omen)),
            ("groups_spawned".into(), Nbt::Int(self.groups_spawned)),
            ("cooldown_ticks".into(), Nbt::Int(self.cooldown)),
            ("post_raid_ticks".into(), Nbt::Int(self.post_raid_ticks)),
            ("total_health".into(), Nbt::Float(self.total_health)),
            ("group_count".into(), Nbt::Int(self.num_groups)),
            ("status".into(), Nbt::String(STATUS[self.status as usize].into())),
            ("center".into(), Nbt::IntArray(self.center.to_vec())),
            ("heroes_of_the_village".into(), heroes),
        ])
    }

    fn from_nbt(e: &Nbt) -> Option<Raid> {
        let id = int(e, "id")? as i32;
        let center = match e.get("center")? {
            Nbt::IntArray(a) if a.len() == 3 => [a[0], a[1], a[2]],
            _ => return None,
        };
        let mut r = Raid::new(id, center, 2);
        let flag = |k: &str| int(e, k).is_some_and(|v| v != 0);
        r.started = flag("started");
        r.active = flag("active");
        r.ticks_active = e.get("ticks_active").and_then(super::super::mob::f64_of).unwrap_or(0.0) as i64;
        r.omen = int(e, "raid_omen_level").unwrap_or(0) as i32;
        r.groups_spawned = int(e, "groups_spawned").unwrap_or(0) as i32;
        r.cooldown = int(e, "cooldown_ticks").unwrap_or(0) as i32;
        r.post_raid_ticks = int(e, "post_raid_ticks").unwrap_or(0) as i32;
        r.total_health = nbtio::float(e, "total_health").unwrap_or(0.0);
        r.num_groups = int(e, "group_count").unwrap_or(5) as i32;
        let st = e.get("status").and_then(Nbt::as_str).unwrap_or("ongoing");
        r.status = STATUS.iter().position(|s| *s == st).unwrap_or(0) as u8;
        r.heroes = nbtio::list(e.get("heroes_of_the_village")).iter().filter_map(|h| nbtio::uuid(Some(h))).collect();
        Some(r)
    }
}

/// Easy 3, normal 5, hard 7.
pub fn num_groups(difficulty: i32) -> i32 {
    match difficulty {
        0 => 0,
        1 => 3,
        2 => 5,
        _ => 7,
    }
}

/// Raids of one dimension (each world keeps its own list, counter and file, parked with it).
#[derive(Debug, Clone, Default)]
pub struct Raids {
    pub list: Vec<Raid>,
    pub next_id: i32,
    pub tick: i32,
    pub loaded: bool,
    pub dirty: bool,
}

/// File of the raids of a dimension (in the dimension's own `data` folder, like the game).
fn raids_path(dim_dir: &std::path::Path) -> std::path::PathBuf {
    dim_dir.join("data").join("minecraft").join("raids.dat")
}

impl Server {
    // ---------- Access ----------

    fn raids_load(&mut self) {
        if self.mobs.ill.raids.loaded {
            return;
        }
        let r = &mut self.mobs.ill.raids;
        r.loaded = true;
        r.next_id = 1;
        // Overworld without its own file: the world-level file our earlier versions wrote.
        let mut path = raids_path(&self.dim.dir);
        if self.dim.name == crate::dims::OVERWORLD && !path.exists() {
            path = raids_path(&self.world);
        }
        if let Some(root) = crate::saved_data::read(&path, rc_datafix::SavedData::Raids)
            && let Some(d) = root.get("data")
        {
            let r = &mut self.mobs.ill.raids;
            r.list = nbtio::list(d.get("raids")).iter().filter_map(Raid::from_nbt).collect();
            r.next_id = int(d, "next_id").unwrap_or(1) as i32;
            r.tick = int(d, "tick").unwrap_or(0) as i32;
        }
    }

    /// The player is in the world being ticked (not a parked dimension visited for its tick).
    fn player_here(&self) -> bool {
        self.dims.home.is_none()
    }

    pub(crate) fn raid_ref(&self, id: i32) -> Option<&Raid> {
        self.mobs.ill.raids.list.iter().find(|r| r.id == id)
    }

    fn raid_mut(&mut self, id: i32) -> Option<&mut Raid> {
        self.mobs.ill.raids.list.iter_mut().find(|r| r.id == id)
    }

    pub(crate) fn raid_is_active(&self, id: i32) -> bool {
        self.raid_ref(id).is_some_and(|r| r.active)
    }

    pub(crate) fn raid_is_loss(&self, id: i32) -> bool {
        self.raid_ref(id).is_some_and(Raid::is_loss)
    }

    /// The pillager's "active raid" test.
    pub(crate) fn raider_active_raid(&self, m: &Mob) -> bool {
        m.ill.raid.is_some_and(|id| self.raid_is_active(id))
    }

    pub(crate) fn raider_raid_over(&self, m: &Mob) -> bool {
        m.ill.raid.and_then(|id| self.raid_ref(id)).is_some_and(Raid::is_over)
    }

    /// Closest active raid whose center is within 96 blocks.
    pub(crate) fn raid_at(&self, p: [i32; 3]) -> Option<i32> {
        let mut best: Option<(i64, i32)> = None;
        for r in &self.mobs.ill.raids.list {
            let d: i64 = (0..3).map(|k| i64::from(r.center[k] - p[k]).pow(2)).sum();
            if r.active && d < best.map_or(9216, |b| b.0) {
                best = Some((d, r.id));
            }
        }
        best.map(|b| b.1)
    }

    /// Pillager "in a raid": current raid, or active raid at its position (predicate
    /// `type_specific/raider` of advancements and loot tables).
    pub(crate) fn raider_has_raid(&self, m: &Mob) -> bool {
        m.ill.raid.is_some() || self.is_raided(m.block_pos())
    }

    pub(crate) fn is_raided(&self, p: [i32; 3]) -> bool {
        self.raid_at(p).is_some()
    }

    /// The village proximity test.
    pub(crate) fn close_to_village(&mut self, p: [i32; 3], d: i32) -> bool {
        d <= 6 && self.within_sections_of_village(p, d)
    }

    // ---------- Omens ----------

    /// Bad Omen tick; false: the effect is removed.
    pub(crate) fn bad_omen_tick(&mut self, amp: i32) -> bool {
        self.raids_load();
        if self.game_mode == 3 || self.level.difficulty_id() == 0 {
            return true;
        }
        let p = block_of(self.pos);
        if !self.is_village(p) {
            return true;
        }
        let raid = self.raid_at(p);
        if raid.is_none_or(|id| self.raid_ref(id).is_some_and(|r| r.omen < 5)) {
            self.give_player_effect("minecraft:raid_omen", 600, amp);
            self.set_raid_omen_pos(Some(p));
            return false;
        }
        true
    }

    /// Raid omen tick (1 tick from the end): the raid starts in the player's current world, at
    /// the position kept by the player (`raid_omen_position` of its file).
    pub(crate) fn raid_omen_tick(&mut self) -> bool {
        self.raids_load();
        if self.game_mode == 3 {
            return true;
        }
        if let Some(Nbt::IntArray(a)) = self.pdata.root.get("raid_omen_position")
            && let [x, y, z] = a[..]
        {
            self.create_or_extend_raid([x, y, z]);
            self.set_raid_omen_pos(None);
            return false;
        }
        true
    }

    fn set_raid_omen_pos(&mut self, p: Option<[i32; 3]>) {
        match p {
            Some(p) => nbtio::set(&mut self.pdata.root, "raid_omen_position", Nbt::IntArray(p.to_vec())),
            None => nbtio::remove(&mut self.pdata.root, "raid_omen_position"),
        }
    }

    /// Center = average of the occupied village POIs within 64 blocks. Allowed where the
    /// `can_start_raid` environment attribute is true (biome, then dimension type; only the
    /// Nether turns it off in the game's data, the End keeps the default).
    fn create_or_extend_raid(&mut self, at: [i32; 3]) {
        if !self.rule("minecraft:raids", true)
            || !crate::mobs::piglins::env_bool(self, at, "minecraft:gameplay/can_start_raid", true)
        {
            return;
        }
        let recs = self.poi_in_range(|t| t.is_village(), at, 64, crate::poi::Occupancy::IsOccupied);
        let center = if recs.is_empty() {
            at
        } else {
            let n = recs.len() as f64;
            let s = recs.iter().fold([0.0f64; 3], |a, r| {
                [a[0] + f64::from(r.pos[0]), a[1] + f64::from(r.pos[1]), a[2] + f64::from(r.pos[2])]
            });
            block_of([s[0] * (1.0 / n), s[1] * (1.0 / n), s[2] * (1.0 / n)])
        };
        let id = match self.raid_at(center) {
            Some(id) => id,
            None => {
                let r = &mut self.mobs.ill.raids;
                r.next_id += 1;
                let id = r.next_id;
                let diff = self.level.difficulty_id();
                self.mobs.ill.raids.list.push(Raid::new(id, center, diff));
                id
            }
        };
        let amp = self.fx().amp("minecraft:raid_omen");
        let mut first = false;
        if let Some(r) = self.raid_mut(id)
            && (!r.started || r.omen < 5)
            && let Some(a) = amp
        {
            r.omen = (r.omen + a + 1).clamp(0, 5);
            first = r.groups_spawned == 0;
        }
        // W8c: omen absorbed before the first wave: statistic, `voluntary_exile` trigger.
        if first {
            self.award_custom("raid_trigger", 1);
            self.trig_simple("minecraft:voluntary_exile");
        }
        self.mobs.ill.raids.dirty = true;
    }

    // ---------- Tick ----------

    /// The raids tick (before the mobs).
    pub(crate) fn raids_tick(&mut self) {
        #[cfg(test)]
        crate::server::phase("raids");
        self.raids_tick_world();
    }

    /// Raids of the world being ticked: the active one, or a parked one (`parked_raids_tick`).
    fn raids_tick_world(&mut self) {
        self.raids_load();
        self.mobs.ill.raids.tick += 1;
        let ids: Vec<i32> = self.mobs.ill.raids.list.iter().map(|r| r.id).collect();
        let rule = self.rule("minecraft:raids", true);
        for id in ids {
            if !rule {
                self.raid_stop(id);
            }
            if self.raid_ref(id).is_some_and(|r| r.status == STOPPED) {
                self.mobs.ill.raids.list.retain(|r| r.id != id);
                self.mobs.ill.raids.dirty = true;
            } else {
                self.raid_tick(id);
            }
        }
        if self.mobs.ill.raids.tick % 200 == 0 {
            self.mobs.ill.raids.dirty = true;
        }
    }

    fn raid_stop(&mut self, id: i32) {
        if let Some(r) = self.raid_mut(id) {
            r.active = false;
            r.status = STOPPED;
        }
        self.bar_remove_all_players(id);
    }

    fn raid_tick(&mut self, id: i32) {
        let Some(r) = self.raid_ref(id) else { return };
        if r.status == STOPPED {
            return;
        }
        if r.status != ONGOING {
            if r.is_over() {
                let victory = r.status == VICTORY;
                let r = self.raid_mut(id).expect("raid");
                r.celebration_ticks += 1;
                if r.celebration_ticks >= 600 {
                    self.raid_stop(id);
                    return;
                }
                if r.celebration_ticks % 20 == 0 {
                    self.raid_update_players(id);
                    self.bar_set_visible(id, true);
                    if victory {
                        self.bar_set_progress(id, 0.0);
                        self.bar_set_name(id, translate("event.minecraft.raid.victory.full"));
                    } else {
                        self.bar_set_name(id, translate("event.minecraft.raid.defeat.full"));
                    }
                }
            }
            return;
        }
        let center = r.center;
        let old_active = r.active;
        // Center chunk loaded. In a parked world nobody holds the chunks: the game has unloaded
        // them unless a ticket (pearl, dragon fight) keeps them at the full level.
        let c = (center[0] >> 4, center[2] >> 4);
        let active = self.chunks.get(&c).is_some_and(Option::is_some)
            && (self.player_here() || self.ticket_level(c) <= crate::mobs::spawn::FULL);
        self.raid_mut(id).expect("raid").active = active;
        if self.level.difficulty_id() == 0 {
            self.raid_stop(id);
            return;
        }
        if old_active != active {
            self.bar_set_visible(id, active);
        }
        if !active {
            return;
        }
        let was_village = self.is_village(center);
        if !was_village {
            self.move_raid_center(id);
        }
        let moved_to = self.raid_ref(id).map_or(center, |r| r.center);
        // A centre left in place gives the same answer: nothing it reads changed in between
        // (`RUSTCRAFT_OPT_VILLAGEBATCH`).
        let still_village = if self.mobs.poi.paths.village_batch && moved_to == center {
            crate::poi::note_search_path("raid centre test reused");
            was_village
        } else {
            self.is_village(moved_to)
        };
        if !still_village {
            if self.raid_ref(id).is_some_and(|r| r.groups_spawned > 0) {
                self.raid_mut(id).expect("raid").status = LOSS;
            } else {
                self.raid_stop(id);
            }
        }
        let r = self.raid_mut(id).expect("raid");
        r.ticks_active += 1;
        if r.ticks_active >= 48000 {
            self.raid_stop(id);
            return;
        }
        // Read once, like the game: the bar's name and the victory test below use this count, not
        // the raiders dropped or spawned later in the tick.
        let alive = r.alive();
        if alive == 0 && r.has_more_waves() {
            if r.cooldown <= 0 {
                if r.cooldown == 0 && r.groups_spawned > 0 {
                    r.cooldown = 300;
                    self.bar_set_name(id, raid_name());
                    return;
                }
            } else {
                let cached = r.wave_spawn_pos.is_some();
                let mut find = !cached && r.cooldown % 5 == 0;
                if let Some(p) = r.wave_spawn_pos
                    && !self.entity_ticking(p)
                {
                    find = true;
                }
                if find {
                    let p = self.raid_find_spawn_pos(id, 8);
                    self.raid_mut(id).expect("raid").wave_spawn_pos = p;
                }
                let cd = self.raid_ref(id).map_or(0, |r| r.cooldown);
                if cd == 300 || cd % 20 == 0 {
                    self.raid_update_players(id);
                }
                let r = self.raid_mut(id).expect("raid");
                r.cooldown -= 1;
                let p = ((300 - r.cooldown) as f32 / 300.0).clamp(0.0, 1.0);
                self.bar_set_progress(id, p);
            }
        }
        let ticks = self.raid_ref(id).map_or(0, |r| r.ticks_active);
        if ticks % 20 == 0 {
            self.raid_update_players(id);
            self.raid_update_raiders(id);
            let name = if alive > 0 && alive <= 2 {
                Nbt::Compound(vec![
                    ("translate".into(), Nbt::String("event.minecraft.raid".into())),
                    (
                        "extra".into(),
                        Nbt::List(vec![
                            Nbt::String(" - ".into()),
                            Nbt::Compound(vec![
                                ("translate".into(), Nbt::String("event.minecraft.raid.raiders_remaining".into())),
                                ("with".into(), Nbt::List(vec![Nbt::Int(alive)])),
                            ]),
                        ]),
                    ),
                ])
            } else {
                raid_name()
            };
            self.bar_set_name(id, name);
        }
        let mut sound_played = false;
        let mut attempt = 0;
        while self.raid_ref(id).is_some_and(Raid::should_spawn_group) {
            let pos = match self.raid_ref(id).and_then(|r| r.wave_spawn_pos) {
                Some(p) => Some(p),
                None => self.raid_find_spawn_pos(id, 20),
            };
            match pos {
                Some(p) => {
                    self.raid_mut(id).expect("raid").started = true;
                    self.raid_spawn_group(id, p);
                    if !sound_played {
                        self.raid_horn(id, p);
                        sound_played = true;
                    }
                }
                None => attempt += 1,
            }
            if attempt > 5 {
                self.raid_stop(id);
                break;
            }
        }
        let Some(r) = self.raid_ref(id) else { return };
        if r.started && !r.has_more_waves() && alive == 0 {
            let r = self.raid_mut(id).expect("raid");
            if r.post_raid_ticks < 40 {
                r.post_raid_ticks += 1;
            } else {
                r.status = VICTORY;
                let (heroes, omen) = (r.heroes.clone(), r.omen);
                self.reward_raid_heroes(&heroes, omen);
            }
        }
        self.mobs.ill.raids.dirty = true;
    }

    /// Victory: each hero found in the raid's own world (host or guest), alive and not a
    /// spectator, gets the hero of the village effect, the `raid_win` statistic and its trigger,
    /// on its own side.
    pub(crate) fn reward_raid_heroes(&mut self, heroes: &[u128], omen: i32) {
        for seat in self.seats_here_of(heroes) {
            self.as_player(seat, |sv| {
                if sv.game_mode == 3 {
                    return;
                }
                sv.give_player_effect("minecraft:hero_of_the_village", 48000, omen - 1);
                // W8c: `raid_win` statistic and `hero_of_the_village` trigger.
                sv.award_custom("raid_win", 1);
                sv.trig_simple("minecraft:hero_of_the_village");
            });
        }
    }

    /// Center moved to the closest village section (cube of ±2 sections).
    fn move_raid_center(&mut self, id: i32) {
        let Some(c) = self.raid_ref(id).map(|r| r.center) else { return };
        let s = [c[0] >> 4, c[1] >> 4, c[2] >> 4];
        // `RUSTCRAFT_OPT_VILLAGEBATCH`: the squares the 125 tests index, in their order (x
        // slowest, z fastest, each column once), then one collection of the village sections
        // within ±3 serves every "within one section" test.
        let villages = self.mobs.poi.paths.village_batch.then(|| {
            crate::poi::note_search_path("raid centre move batch");
            self.poi_prepare_village_batch((-2..=2).flat_map(|dx| (-2..=2).map(move |dz| (s[0] + dx, s[2] + dz))));
            self.mobs.poi.village_sections_in_cube((s[0], s[1], s[2]), 3)
        });
        let mut best: Option<(i64, [i32; 3])> = None;
        for dx in -2..=2 {
            for dy in -2..=2 {
                for dz in -2..=2 {
                    let p = [((s[0] + dx) << 4) + 7, ((s[1] + dy) << 4) + 7, ((s[2] + dz) << 4) + 7];
                    let in_village = match &villages {
                        Some(v) => crate::poi::village_distance_among(v, (s[0] + dx, s[1] + dy, s[2] + dz)) <= 1,
                        None => self.is_village(p),
                    };
                    if !in_village {
                        continue;
                    }
                    let d: i64 = (0..3).map(|k| i64::from(p[k] - c[k]).pow(2)).sum();
                    if best.is_none_or(|b| d < b.0) {
                        best = Some((d, p));
                    }
                }
            }
        }
        if let Some((_, p)) = best {
            self.raid_mut(id).expect("raid").center = p;
        }
    }

    /// Position in a simulated chunk.
    fn entity_ticking(&self, p: [i32; 3]) -> bool {
        let c = (p[0] >> 4, p[2] >> 4);
        self.entities_tick_in(c) && self.chunks.get(&c).is_some_and(Option::is_some)
    }

    /// On a circle around the center, closer when approaching the
    /// departure; outside the village as long as more than 7 s remain; place of a ground ravager.
    fn raid_find_spawn_pos(&mut self, id: i32, tries: i32) -> Option<[i32; 3]> {
        let (center, cooldown) = self.raid_ref(id).map(|r| (r.center, r.cooldown))?;
        let secs = cooldown / 20;
        let how_far = 0.22f32 * secs as f32 - 0.24;
        let start = self.raid_mut(id)?.rng.next_float() * (std::f32::consts::PI * 2.0);
        for i in 0..tries {
            let angle = start + std::f32::consts::PI * i as f32 / 8.0;
            let r = self.raid_mut(id)?;
            let ox = (super::super::mth::cos(angle) * 32.0 * how_far).floor() as i32
                + r.rng.next_int_bound(3) * how_far.floor() as i32;
            let oz = (super::super::mth::sin(angle) * 32.0 * how_far).floor() as i32
                + r.rng.next_int_bound(3) * how_far.floor() as i32;
            let x = center[0] + ox;
            let z = center[2] + oz;
            let y = self.surface_y(x, z, 1);
            if (y - center[1]).abs() > 96 {
                continue;
            }
            let p = [x, y, z];
            if self.is_village(p) && secs > 7 {
                continue;
            }
            if self.chunks_loaded_box(x - 10, z - 10, x + 10, z + 10)
                && self.entity_ticking(p)
                && (self.ravager_spawn_ok(p) || (self.bname([x, y - 1, z]) == "minecraft:snow" && self.is_air(p)))
            {
                return Some(p);
            }
        }
        None
    }

    /// "Ground" placement of the ravager.
    fn ravager_spawn_ok(&self, p: [i32; 3]) -> bool {
        self.valid_spawn_on([p[0], p[1] - 1, p[2]], Kind::Ravager)
            && self.valid_empty_spawn(p, Kind::Ravager)
            && self.valid_empty_spawn([p[0], p[1] + 1, p[2]], Kind::Ravager)
    }

    /// Raid horn, for each player of the raid's world within 64 blocks (horizontally) or
    /// registered in the raid, to that player alone: 13 blocks from them toward the origin,
    /// volume 64, one seed for all.
    pub(crate) fn raid_horn(&mut self, id: i32, origin: [i32; 3]) {
        let Some(r) = self.raid_mut(id) else { return };
        let seed = r.rng.next_long();
        let Some(sid) = self
            .data
            .registry("minecraft:sound_event")
            .and_then(|r| r.entries.iter().position(|e| e == "minecraft:event.raid.horn"))
            .map(|i| i as i32)
        else {
            return;
        };
        let o = [f64::from(origin[0]) + 0.5, f64::from(origin[1]) + 0.5, f64::from(origin[2]) + 0.5];
        let Some(r) = self.raid_ref(id) else { return };
        for player in self.players_standing_here() {
            let p = player.pos;
            let d = ((o[0] - p[0]).powi(2) + (o[2] - p[2]).powi(2)).sqrt();
            if d > 64.0 && !r.viewers.contains(player.uuid) {
                continue;
            }
            let x = p[0] + 13.0 / d * (o[0] - p[0]);
            let z = p[2] + 13.0 / d * (o[2] - p[2]);
            let sound = SoundPacket {
                sound: SoundRef::Id(sid),
                category: 6,
                pos: Some([x, p[1], z]),
                entity: None,
                volume: 64.0,
                pitch: 1.0,
                seed,
            };
            self.send_to(player.seat, Event::Sound(sound));
        }
    }

    /// Each wave species, base count plus bonus, leader designated,
    /// ravager riders at advanced waves.
    fn raid_spawn_group(&mut self, id: i32, pos: [i32; 3]) {
        let Some(r) = self.raid_ref(id) else { return };
        let wave = r.groups_spawned + 1;
        let bonus_group = r.should_spawn_bonus_group();
        let num = r.num_groups;
        self.raid_mut(id).expect("raid").total_health = 0.0;
        let diff = self.level.difficulty_id();
        let mut leader_set = false;
        for (kind, counts) in WAVES {
            let base = if bonus_group { counts[num as usize] } else { counts[wave.min(7) as usize] };
            let extra = self.raid_bonus_spawns(id, kind, wave, diff, bonus_group);
            let mut ravagers = 0;
            for _ in 0..base + extra {
                let mut m = self.new_mob(kind, [0.0; 3], 0.0);
                // Placed without a yaw: it keeps the small one it was built with.
                m.yaw = m.head_yaw;
                if !leader_set && super::can_be_leader(kind) {
                    m.ill.patrol_leader = true;
                    m.ill.patrolling = true;
                    self.raid_set_leader(id, wave, &mut m);
                    leader_set = true;
                }
                self.raid_join(id, wave, &mut m, Some(pos), false);
                if kind == Kind::Ravager {
                    let rider = if wave == num_groups(2) {
                        Some(Kind::Pillager)
                    } else if wave >= num_groups(3) {
                        Some(if ravagers == 0 { Kind::Evoker } else { Kind::Vindicator })
                    } else {
                        None
                    };
                    ravagers += 1;
                    if let Some(rk) = rider {
                        let mut rm = self.new_mob(rk, [0.0; 3], 0.0);
                        self.raid_join_beside(id, wave, &mut rm, Some(pos), false, Some(&m));
                        rm.set_pos([f64::from(pos[0]) + 0.5, f64::from(pos[1]), f64::from(pos[2]) + 0.5]);
                        rm.old = rm.pos();
                        rm.yaw = 0.0;
                        self.mob_start_riding(&mut rm, &mut m, false);
                        self.add_mob(m);
                        self.add_mob(rm);
                        continue;
                    }
                }
                self.add_mob(m);
            }
        }
        let r = self.raid_mut(id).expect("raid");
        r.wave_spawn_pos = None;
        r.groups_spawned += 1;
        self.raid_update_bossbar(id);
        self.mobs.ill.raids.dirty = true;
    }

    /// The possible bonus spawns (raid random).
    fn raid_bonus_spawns(&mut self, id: i32, kind: Kind, wave: i32, diff: i32, bonus: bool) -> i32 {
        let easy = diff == 1;
        let normal = diff == 2;
        let r = self.raid_mut(id).expect("raid");
        let b = match kind {
            Kind::Vindicator | Kind::Pillager => {
                if easy {
                    r.rng.next_int_bound(2)
                } else if normal {
                    1
                } else {
                    2
                }
            }
            Kind::Witch => {
                if easy || wave <= 2 || wave == 4 {
                    return 0;
                }
                1
            }
            Kind::Ravager => i32::from(!easy && bonus),
            _ => return 0,
        };
        if b > 0 { r.rng.next_int_bound(b + 1) } else { 0 }
    }

    /// Registers the pillager; newcomer placed at the spawn point (+0.5, +1,
    /// +0.5), finalized (reason "event"), reinforced, set on the ground. A raider of another
    /// (inactive) raid stays registered there too, like the game's.
    fn raid_join(&mut self, id: i32, wave: i32, m: &mut Mob, pos: Option<[i32; 3]>, exists: bool) {
        self.raid_join_beside(id, wave, m, pos, exists, None);
    }

    /// [`Self::raid_join`], with `beside` (raider already registered and out of the mob list: the
    /// mount not yet added, the recruiter during its own tick) counted in the bar like the game's,
    /// whose raiders count from their registration.
    fn raid_join_beside(
        &mut self,
        id: i32,
        wave: i32,
        m: &mut Mob,
        pos: Option<[i32; 3]>,
        exists: bool,
        beside: Option<&Mob>,
    ) {
        self.raid_add_wave_mob_beside(id, wave, m, true, beside);
        m.ill.raid = Some(id);
        m.ill.wave = wave;
        m.ill.can_join_raid = true;
        m.ill.ticks_outside_raid = 0;
        if !exists && let Some(p) = pos {
            m.set_pos([f64::from(p[0]) + 0.5, f64::from(p[1]) + 1.0, f64::from(p[2]) + 0.5]);
            m.old = m.pos();
            let mut g = Group::default();
            self.finalize_spawn(m, Reason::Event, &mut g);
            self.raid_buffs(id, wave, m);
            m.on_ground = true;
        }
    }

    /// Replaces a copy with the same UUID in that wave, counts its HP. Like the game's waves, kept
    /// apart: a raider joining again under another wave is registered in both.
    pub(crate) fn raid_add_wave_mob(&mut self, id: i32, wave: i32, m: &Mob, update_health: bool) {
        self.raid_add_wave_mob_beside(id, wave, m, update_health, None);
    }

    fn raid_add_wave_mob_beside(&mut self, id: i32, wave: i32, m: &Mob, update_health: bool, beside: Option<&Mob>) {
        let Some(r) = self.raid_mut(id) else { return };
        if !r.raiders.contains(&(wave, m.id)) {
            r.raiders.push((wave, m.id));
        }
        if update_health {
            r.total_health += m.health;
        }
        // The raider joining is out of the mob list (being created, or ticking): counted as is.
        let out_of_list: &[&Mob] = match beside {
            Some(o) => &[m, o],
            None => &[m],
        };
        self.raid_update_bossbar_counting(id, out_of_list);
        self.mobs.ill.raids.dirty = true;
    }

    /// Ominous banner on the head, certain to drop.
    pub(crate) fn raid_set_leader(&mut self, id: i32, wave: i32, m: &mut Mob) {
        if let Some(r) = self.raid_mut(id) {
            r.leaders.retain(|l| l.0 != wave);
            r.leaders.push((wave, m.id));
        }
        m.equipment[5] = Some(super::ominous_banner());
        m.drop_chance[5] = 2.0;
        self.send_mob_equipment(m, &[5]);
    }

    /// The application of raid bonuses (pillager, vindicator; entity random).
    fn raid_buffs(&mut self, id: i32, wave: i32, m: &mut Mob) {
        let Some(odds) = self.raid_ref(id).map(Raid::enchant_odds) else { return };
        match m.kind {
            Kind::Pillager => {
                if m.rng.next_float() <= odds {
                    let lvl = if wave > num_groups(2) {
                        2
                    } else if wave > num_groups(1) {
                        1
                    } else {
                        0
                    };
                    if lvl > 0 {
                        let mut s = Stack { id: "minecraft:crossbow".into(), count: 1, components: None };
                        crate::enchanting::set_enchants(
                            &self.life.items,
                            &mut s,
                            &[("minecraft:quick_charge".into(), lvl)],
                        );
                        m.equipment[0] = Some(s);
                    }
                }
            }
            Kind::Vindicator => {
                let mut s = Stack { id: "minecraft:iron_axe".into(), count: 1, components: None };
                if m.rng.next_float() <= odds {
                    let lvl = if wave > num_groups(2) { 2 } else { 1 };
                    crate::enchanting::set_enchants(&self.life.items, &mut s, &[("minecraft:sharpness".into(), lvl)]);
                }
                m.equipment[0] = Some(s);
            }
            _ => {}
        }
    }

    /// The removal from the raid, from the raider's CURRENT wave, like the game's: a raider that
    /// joined another raid since is found only when its wave there is the same one (then its
    /// link to the other raid goes, as in the game).
    pub(crate) fn raid_remove(&mut self, id: i32, m: &mut Mob, from_total: bool) {
        let Some(r) = self.raid_mut(id) else { return };
        let before = r.raiders.len();
        let wave = m.ill.wave;
        r.raiders.retain(|x| *x != (wave, m.id));
        if r.raiders.len() != before {
            if from_total {
                r.total_health -= m.health;
            }
            m.ill.raid = None;
            // Still counted if it is also registered under another wave, like the game's.
            self.raid_update_bossbar_counting(id, &[&*m]);
            self.mobs.ill.raids.dirty = true;
        }
    }

    /// Pillagers removed, too far (112 blocks), or absent from the village and
    /// inactive more than 30 times.
    fn raid_update_raiders(&mut self, id: i32) {
        let Some(r) = self.raid_ref(id) else { return };
        let center = r.center;
        let members: Vec<i32> = r.raiders.iter().map(|x| x.1).collect();
        let mut out: Vec<i32> = Vec::new();
        for mid in members {
            let Some(i) = self.mob_index(mid) else {
                out.push(mid);
                continue;
            };
            let Some(o) = self.mobs.list.get(i) else { continue };
            let p = o.block_pos();
            let d: i64 = (0..3).map(|k| i64::from(center[k] - p[k]).pow(2)).sum();
            if o.removed || d >= 12544 {
                out.push(mid);
            } else if o.tick_count > 600 {
                let (idle, tc) = (o.no_action_time, o.ill.ticks_outside_raid);
                let village = self.is_village(p);
                let o = self.mobs.list.get_mut(i).expect("mob");
                if !village && idle > 2400 {
                    o.ill.ticks_outside_raid = tc + 1;
                }
                if o.ill.ticks_outside_raid >= 30 {
                    out.push(mid);
                }
            }
        }
        for mid in out {
            match self.mob_index(mid) {
                Some(i) => {
                    let mut o = self.mobs.list.take(i).expect("mob");
                    self.raid_remove(id, &mut o, true);
                    if o.ill.patrol_leader
                        && let Some(r) = self.raid_mut(id)
                    {
                        r.leaders.retain(|l| l.0 != o.ill.wave);
                    }
                    self.mobs.list.put(i, o);
                }
                None => {
                    if let Some(r) = self.raid_mut(id) {
                        r.raiders.retain(|x| x.1 != mid);
                        r.leaders.retain(|l| l.1 != mid);
                    }
                }
            }
        }
    }

    /// Living HP / total on the bar.
    pub(crate) fn raid_update_bossbar(&mut self, id: i32) {
        self.raid_update_bossbar_counting(id, &[]);
    }

    /// [`Self::raid_update_bossbar`] with raiders taken out of the mob list (`out_of_list`: the one
    /// being hit, joining or recruiting) counted at their health, like the game's, which sums every
    /// registered raider. An attacker or a swept hit's main victim is found by its frozen copy
    /// (`ghost_push`).
    pub(crate) fn raid_update_bossbar_counting(&mut self, id: i32, out_of_list: &[&Mob]) {
        let Some(r) = self.raid_ref(id) else { return };
        let total = r.total_health;
        let mob = |mid: i32| out_of_list.iter().copied().find(|o| o.id == mid).or_else(|| self.mob_ref(mid));
        // Same order of addition as before (the raid's list): the same f32 sum.
        let health: f32 = r.raiders.iter().filter_map(|x| mob(x.1)).map(|o| o.health).sum();
        self.bar_set_progress(id, (health / total).clamp(0.0, 1.0));
    }

    // ---------- Pillagers ----------

    /// The AI step of pillagers outside a raid: join the raid of the place (every 20 ticks).
    pub(crate) fn raider_try_join(&mut self, m: &mut Mob) {
        self.raids_load();
        let Some(id) = self.raid_at(m.block_pos()) else { return };
        if m.alive() && m.ill.can_join_raid && m.no_action_time <= 2400 {
            let wave = self.raid_ref(id).map_or(0, |r| r.groups_spawned);
            self.raid_join(id, wave, m, None, true);
        }
    }

    /// Pillager read back with a raid: registered again (without HP) and leader restored; raid gone: forgotten.
    pub(crate) fn raider_relink(&mut self, m: &mut Mob) {
        let Some(id) = m.ill.raid else { return };
        self.raids_load();
        if self.raid_ref(id).is_none() {
            m.ill.raid = None;
            return;
        }
        if self.raid_ref(id).is_some_and(|r| r.raiders.contains(&(m.ill.wave, m.id))) {
            return;
        }
        self.raid_add_wave_mob(id, m.ill.wave, m, false);
        if m.ill.patrol_leader
            && let Some(r) = self.raid_mut(id)
        {
            r.leaders.retain(|l| l.0 != m.ill.wave);
            r.leaders.push((m.ill.wave, m.id));
        }
    }

    /// Leader removed, hero noted, pillager removed (without touching the total).
    pub(crate) fn raider_died(&mut self, m: &mut Mob, by: Option<Ent>) {
        let Some(id) = m.ill.raid else { return };
        if m.ill.patrol_leader
            && let Some(r) = self.raid_mut(id)
        {
            r.leaders.retain(|l| l.0 != m.ill.wave);
        }
        if by == Some(Ent::Player) {
            let u = self.uuid;
            if let Some(r) = self.raid_mut(id)
                && !r.heroes.contains(&u)
            {
                r.heroes.push(u);
            }
        }
        self.raid_remove(id, m, false);
    }

    /// The tick of the walk-to-raid objective.
    pub(crate) fn pathfind_to_raid_tick(&mut self, m: &mut Mob, recruit: &mut i32) {
        let Some(id) = m.ill.raid.filter(|&id| self.raid_is_active(id)) else { return };
        if m.tick_count > *recruit {
            *recruit = m.tick_count + 20;
            self.raid_recruit(id, m);
        }
        if m.nav.is_done() {
            let Some(c) = self.raid_ref(id).map(|r| r.center) else { return };
            let to = [f64::from(c[0]) + 0.5, f64::from(c[1]), f64::from(c[2]) + 0.5];
            if let Some(p) = self.pos_towards(m, 15, 4, to, std::f32::consts::PI / 2.0) {
                self.move_to_pos(m, p, 1.0);
            }
        }
    }

    /// Recruiting pillagers within 16 blocks without an active raid and fit.
    fn raid_recruit(&mut self, id: i32, m: &Mob) {
        if !self.raid_is_active(id) {
            return;
        }
        let b = m.bbox();
        let area = rc_physics::Aabb { min: b.min.map(|v| v - 16.0), max: b.max.map(|v| v + 16.0) };
        let ids: Vec<i32> = self
            .mobs
            .of_kinds(super::RAIDER_KINDS)
            .filter(|o| {
                o.touches(&area)
                    && !o.ill.raid.is_some_and(|r| self.raid_is_active(r))
                    && o.alive()
                    && o.ill.can_join_raid
                    && o.no_action_time <= 2400
            })
            .map(|o| o.id)
            .collect();
        let wave = self.raid_ref(id).map_or(0, |r| r.groups_spawned);
        for oid in ids {
            if let Some(i) = self.mob_index(oid) {
                let mut o = self.mobs.list.take(i).expect("mob");
                self.raid_join_beside(id, wave, &mut o, None, true, Some(m));
                self.mobs.list.put(i, o);
            }
        }
    }

    /// Random unvisited house within 48 blocks (list shuffled by the
    /// pillager's random).
    pub(crate) fn random_home_poi(&mut self, m: &mut Mob, visited: &[[i32; 3]]) -> Option<[i32; 3]> {
        let p = m.block_pos();
        let mut list: Vec<[i32; 3]> = self
            .poi_in_range(|t| t == crate::poi::PoiType::Home, p, 48, crate::poi::Occupancy::Any)
            .into_iter()
            .map(|r| r.pos)
            .collect();
        m.rng.shuffle(&mut list);
        list.into_iter().find(|h| !visited.contains(h))
    }

    // ---------- Banner ----------

    /// The refusal to pick up the banner.
    pub(crate) fn cannot_pick_up_banner(&self, m: &Mob) -> bool {
        let Some(id) = m.ill.raid.filter(|&id| self.raid_is_active(id)) else { return true };
        let Some(r) = self.raid_ref(id) else { return true };
        if r.is_over() || !super::can_be_leader(m.kind) {
            return true;
        }
        if m.equipment[5].as_ref().is_some_and(super::is_ominous_banner) {
            return true;
        }
        r.leader(m.ill.wave).is_some_and(|l| self.mob_ref(l).is_some_and(Mob::alive))
    }

    /// Start condition of the "retrieve the raid leader's banner" goal: ominous banner on the ground, reachable.
    pub(crate) fn banner_can_use(
        &mut self,
        m: &mut Mob,
        item: &mut Option<i32>,
        retry_until: &mut Vec<(i32, i64)>,
    ) -> bool {
        if self.cannot_pick_up_banner(m) {
            return false;
        }
        let range = m.follow_range();
        let bbox = m.bbox();
        let area = rc_physics::Aabb {
            min: [bbox.min[0] - range, bbox.min[1] - 8.0, bbox.min[2] - range],
            max: [bbox.max[0] + range, bbox.max[1] + 8.0, bbox.max[2] + range],
        };
        // The box first: the banner test compares components, the box only six numbers.
        let banners: Vec<(i32, [f64; 3])> = self
            .life
            .drops
            .iter()
            .filter(|d| {
                !d.is_removed()
                    && d.pickup_delay <= 0
                    && d.pos[0] >= area.min[0]
                    && d.pos[0] <= area.max[0]
                    && d.pos[1] >= area.min[1]
                    && d.pos[1] <= area.max[1]
                    && d.pos[2] >= area.min[2]
                    && d.pos[2] <= area.max[2]
                    && super::is_ominous_banner(&d.stack)
            })
            .map(|d| (d.id, d.pos))
            .collect();
        let now = self.time;
        let mut kept: Vec<(i32, i64)> = Vec::new();
        for (banner_id, banner_pos) in banners {
            let until = retry_until.iter().find(|c| c.0 == banner_id).map_or(i64::MIN, |c| c.1);
            if now < until {
                kept.push((banner_id, until));
                continue;
            }
            let path = self.create_path(m, block_of(banner_pos), 1);
            if path.as_ref().is_some_and(|p| p.reached) {
                *item = Some(banner_id);
                return true;
            }
            kept.push((banner_id, now + 600));
        }
        *retry_until = kept;
        false
    }

    /// A raider's pickup of an ominous banner in an active raid whose wave has no leader yet:
    /// it wears the banner and becomes the leader. False (nothing done) in every other case, where
    /// the game falls back on the common pickup. `index`: the item's place among the ground items.
    pub(crate) fn raider_pick_up_banner(&mut self, m: &mut Mob, index: usize) -> bool {
        let Some(id) = m.ill.raid.filter(|&id| self.raid_is_active(id)) else { return false };
        if self.raid_ref(id).and_then(|r| r.leader(m.ill.wave)).is_some() {
            return false;
        }
        let Some(d) = self.life.drops.get(index).filter(|d| !d.is_removed() && super::is_ominous_banner(&d.stack)) else {
            return false;
        };
        let (item, stack) = (d.id, d.stack.clone());
        if let Some(cur) = m.equipment[5].clone()
            && (m.rng.next_float() - 0.1).max(0.0) < m.drop_chance[5]
        {
            self.drop_at_height(m, cur, 0.0);
        }
        self.thrown_pickup_by_mob(item, m);
        self.mob_set_item_slot(m, 5, Some(stack.clone()));
        self.mob_take(item, m.id, stack.count);
        self.raid_set_leader(id, m.ill.wave, m);
        m.ill.patrol_leader = true;
        m.ill.patrolling = true;
        true
    }

    // ---------- Doors ----------

    pub(crate) fn door_is_open(&self, p: [i32; 3]) -> bool {
        self.wooden_door(p) && self.view().get_bool(self.st(p), PropKey::Open)
    }

    pub(crate) fn wooden_door(&self, p: [i32; 3]) -> bool {
        let n = self.bname(p);
        n.ends_with("_door") && n != "minecraft:iron_door"
    }

    /// Horizontal collision, wooden door on the next 2
    /// nodes (at 1.5 blocks) or just above the mob; breaking: rule, minimum
    /// difficulty (`breaking`), closed door.
    pub(crate) fn door_goal_can_use(&self, m: &Mob, door: &mut Option<[i32; 3]>, breaking: Option<i32>) -> bool {
        if !m.horizontal_collision {
            return false;
        }
        let Some(path) = m.nav.path.as_ref().filter(|p| !p.is_done()) else { return false };
        let mut found = None;
        for i in 0..(path.next + 2).min(path.nodes.len()) {
            let n = path.nodes[i].0;
            let p = [n[0], n[1] + 1, n[2]];
            let d = (f64::from(p[0]) - m.pos()[0]).powi(2) + (f64::from(p[2]) - m.pos()[2]).powi(2);
            if d <= 2.25 && self.wooden_door(p) {
                found = Some(p);
                break;
            }
        }
        let p = match found {
            Some(p) => p,
            None => {
                let b = m.block_pos();
                let above = [b[0], b[1] + 1, b[2]];
                if !self.wooden_door(above) {
                    return false;
                }
                above
            }
        };
        *door = Some(p);
        if let Some(min_diff) = breaking {
            return self.rule("minecraft:mob_griefing", true)
                && self.level.difficulty_id() >= min_diff
                && !self.door_is_open(p);
        }
        true
    }

    /// Door crack.
    pub(crate) fn door_break_progress(&self, breaker: i32, p: [i32; 3], progress: i32) {
        // Like the game: to the players only whose feet are within 32 blocks of the door.
        let e = || Event::BlockDestruction { id: breaker, pos: p, stage: progress as u8 };
        let at = p.map(f64::from);
        let d = [at[0] - self.pos[0], at[1] - self.pos[1], at[2] - self.pos[2]];
        // A player of another world never gets it (the current player stands in the players'
        // world, not in a parked one the server works in).
        if self.player_stands_here() && d[0] * d[0] + d[1] * d[1] + d[2] * d[2] < 1024.0 {
            self.send_personal(e());
        }
        self.send_others_near(at, 32.0, e());
    }

    /// Hits (event 1019), crack, door destroyed at 240 ticks.
    pub(crate) fn break_door_tick(&mut self, m: &mut Mob, d: [i32; 3], time: &mut i32, last: &mut i32, min_diff: i32) {
        if m.rng.next_int_bound(20) == 0 {
            let _ = self.send(Event::LevelEvent { kind: 1019, pos: d, data: 0, global: false });
            if m.arm.is_none() {
                self.mob_swing(m);
            }
        }
        *time += 1;
        let progress = (*time as f32 / 240.0 * 10.0) as i32;
        if progress != *last {
            self.door_break_progress(m.id, d, progress);
            *last = progress;
        }
        if *time == 240 && self.level.difficulty_id() >= min_diff {
            self.remove_block(d, false);
            let _ = self.send(Event::LevelEvent { kind: 1021, pos: d, data: 0, global: false });
            // Like the game, the state is read AFTER the removal (of air): no door shards.
            let state = self.st(d) as i32;
            let _ = self.send(Event::LevelEvent { kind: 2001, pos: d, data: state, global: false });
        }
    }

    // ---------- Boss bar ----------

    /// The living players of the raid's world whose block lies in this raid are registered, the
    /// others removed (each told alone while the bar is visible).
    pub(crate) fn raid_update_players(&mut self, id: i32) {
        let in_raid = |p: &super::super::bound_player::PlayerHere| self.raid_at(block_of(p.pos)) == Some(id);
        let wanted: super::super::bar_viewers::Profiles =
            self.players_standing_here().iter().filter(|p| in_raid(p)).map(|p| p.uuid).collect();
        let Some(r) = self.raid_mut(id) else { return };
        let (added, removed) = r.viewers.replace_with(&wanted);
        if !r.bar_visible {
            return;
        }
        let (bar, add) = (r.bar, raid_bar_add_op(r));
        self.send_bar_to(&added, bar, &add);
        self.send_bar_to(&removed, bar, &BossOp::Remove);
    }

    /// Change `op` of raid `id`'s bar sent to every registered player, if the bar is visible.
    fn bar_send_to_viewers(&self, id: i32, op: &BossOp) {
        let Some(r) = self.raid_ref(id).filter(|r| r.bar_visible) else { return };
        self.send_bar_to(r.viewers.profiles(), r.bar, op);
    }

    /// Every player leaves raid `id`'s bar.
    fn bar_remove_all_players(&mut self, id: i32) {
        let Some(r) = self.raid_mut(id) else { return };
        let gone = r.viewers.take_all();
        let (visible, bar) = (r.bar_visible, r.bar);
        if visible {
            self.send_bar_to(&gone, bar, &BossOp::Remove);
        }
    }

    fn bar_set_visible(&mut self, id: i32, v: bool) {
        let Some(r) = self.raid_mut(id) else { return };
        if r.bar_visible == v {
            return;
        }
        r.bar_visible = v;
        let op = if v { raid_bar_add_op(r) } else { BossOp::Remove };
        let (bar, viewers) = (r.bar, r.viewers.clone());
        self.send_bar_to(viewers.profiles(), bar, &op);
    }

    fn bar_set_progress(&mut self, id: i32, p: f32) {
        let Some(r) = self.raid_mut(id) else { return };
        if r.bar_progress == p {
            return;
        }
        r.bar_progress = p;
        self.bar_send_to_viewers(id, &BossOp::Progress(p));
    }

    fn bar_set_name(&mut self, id: i32, n: Nbt) {
        let Some(r) = self.raid_mut(id) else { return };
        if r.bar_name == n {
            return;
        }
        r.bar_name = n.clone();
        self.bar_send_to_viewers(id, &BossOp::Name(Some(n)));
    }

    /// The current player leaves this world while others stay: it alone leaves the raid bars.
    pub(crate) fn raid_bars_removed_for_current_player(&mut self) {
        let uuid = self.uuid;
        let mut left = Vec::new();
        for r in &mut self.mobs.ill.raids.list {
            if r.viewers.remove(uuid) && r.bar_visible {
                left.push(r.bar);
            }
        }
        for bar in left {
            self.send_bar_to(&[uuid], bar, &BossOp::Remove);
        }
    }

    // ---------- Saving ----------

    /// The last player leaves this world for another dimension: it leaves the raid bars (the
    /// game drops it at the next player update, or hides the bar when the unloaded center turns
    /// the raid inactive); a temporary visit of a parked world changes nothing.
    pub(crate) fn raids_on_park(&mut self) {
        if self.muted {
            return;
        }
        for i in 0..self.mobs.ill.raids.list.len() {
            let id = self.mobs.ill.raids.list[i].id;
            self.bar_remove_all_players(id);
        }
    }

    /// Raids of the parked worlds, every tick like the game's (each world ticks its own): the
    /// counter of an empty list moves without visiting its world; a world with raids is visited.
    /// A world where a guest stands ticked its own with its blocks (`away`).
    pub(crate) fn parked_raids_tick(&mut self, away: &[crate::dims::WorldAway]) {
        let mut visit = Vec::new();
        for w in &mut self.dims.parked {
            // The world the host left during this tick ticked its raids in `game_tick`.
            let ticked = self.dims.world_ticked_by_game_tick == w.dim.name;
            if ticked || away.iter().any(|a| a.ticks_raids_itself(&w.dim.name)) {
                continue;
            }
            let r = &mut w.mobs.ill.raids;
            if !r.loaded {
                continue;
            }
            if r.list.is_empty() {
                r.tick += 1;
                r.dirty |= r.tick % 200 == 0;
            } else {
                visit.push(w.dim.name.clone());
            }
        }
        // The world the host reached during this tick has not ticked its raids yet this tick; with
        // the host absent from that tick, like the game which moves the players after the worlds.
        let here = self.dim.name.as_str();
        if self.host_reached_its_world_this_tick()
            && self.mobs.ill.raids.loaded
            && !away.iter().any(|a| a.ticks_raids_itself(here))
        {
            visit.push(here.to_owned());
        }
        for name in visit {
            let home = self.dim.name.clone();
            self.dims.home = Some(home);
            self.dims.home_pos = self.pos;
            self.in_world(&name, Server::raids_tick_world);
            self.dims.home = None;
        }
    }

    /// `data/minecraft/raids.dat` of the dimension (if modified).
    pub(crate) fn raids_save_jobs(&mut self, jobs: &mut Vec<crate::save::Job>) {
        if !self.mobs.ill.raids.dirty || !self.mobs.ill.raids.loaded {
            return;
        }
        self.mobs.ill.raids.dirty = false;
        let r = &self.mobs.ill.raids;
        let data = Nbt::Compound(vec![
            ("raids".into(), Nbt::List(r.list.iter().map(Raid::to_nbt).collect())),
            ("next_id".into(), Nbt::Int(r.next_id)),
            ("tick".into(), Nbt::Int(r.tick)),
        ]);
        let root =
            Nbt::Compound(vec![("data".into(), data), ("DataVersion".into(), Nbt::Int(crate::chunk::DATA_VERSION))]);
        jobs.push(crate::save::Job::Dat { path: raids_path(&self.dim.dir), nbt: nbtio::encode_root(&root), backup: false });
    }
}

fn translate(key: &str) -> Nbt {
    Nbt::Compound(vec![("translate".into(), Nbt::String(key.into()))])
}

#[cfg(test)]
pub(crate) fn test_raid(center: [i32; 3], diff: i32) -> Raid {
    Raid::new(2, center, diff)
}

#[cfg(test)]
pub(crate) fn test_dist(a: [f64; 3], b: [f64; 3]) -> f64 {
    use super::super::mth::dist2;
    dist2(a, b)
}

#[cfg(test)]
mod tests {
    use super::super::super::mob::Mob;
    use super::super::super::species::Kind;
    use super::Raid;
    use crate::server::Server;

    /// A fresh world with raid 1 (inactive) and raid 2 (active) at the player, nobody in them.
    fn two_raids(tag: &str) -> Option<Server> {
        let (mut s, _dir) = crate::portal_tests::open_new_world(tag, 7)?;
        s.loaded = true;
        s.teleport = None;
        s.load_now(&[s.chunk_pos()]);
        let at = super::block_of(s.pos);
        let mut inactive = Raid::new(1, at, 2);
        inactive.active = false;
        s.level.difficulty = "normal".into();
        let raids = &mut s.mobs.ill.raids;
        raids.loaded = true;
        raids.list = vec![inactive, Raid::new(2, at, 2)];
        raids.next_id = 3;
        Some(s)
    }

    fn pillager(s: &mut Server) -> Mob {
        let pos = s.pos;
        s.new_mob(Kind::Pillager, [pos[0] + 2.0, pos[1], pos[2]], 0.0)
    }

    /// A raider of inactive raid 1 recruited by raid 2 under another wave: raid 1 dropping it
    /// finds nothing in that wave and leaves its link to raid 2, like the game, whose removal looks
    /// in the raider's current wave only; under the same wave the link goes, as in the game. Fails
    /// on the code before (the removal took the raider out by identifier, whatever its wave,
    /// and cut the link to raid 2).
    #[test]
    fn a_raider_recruited_by_another_raid_keeps_its_link_unless_the_waves_match() {
        let Some(mut s) = two_raids("raid-transfer") else { return };
        let mut m = pillager(&mut s);
        s.raid_join(1, 1, &mut m, None, true);
        s.raid_join(2, 2, &mut m, None, true);
        s.raid_remove(1, &mut m, true);
        assert_eq!(m.ill.raid, Some(2), "the link to the raid that recruited it stays");
        assert!(s.raid_ref(1).unwrap().raiders.contains(&(1, m.id)), "still listed under its old wave");
        assert!(s.raid_ref(2).unwrap().raiders.contains(&(2, m.id)));
        // Joining raid 2 again under a third wave: registered in both waves (counted twice).
        s.raid_join(2, 3, &mut m, None, true);
        assert_eq!(s.raid_ref(2).unwrap().alive(), 2, "one entry per wave");
        // Same wave in both raids: the removal from raid 1 cuts the link.
        let mut o = pillager(&mut s);
        s.raid_join(1, 1, &mut o, None, true);
        s.raid_join(2, 1, &mut o, None, true);
        s.raid_remove(1, &mut o, true);
        assert_eq!(o.ill.raid, None, "the game's removal clears the current raid");
    }

    /// The bar counts the raider joining (out of the mob list) and the raider being hit (taken out
    /// for its hit), at its health before the damage. Fails on the code before (both left out:
    /// the bar fell to 0 with the raid's only raider at full health).
    #[test]
    fn the_raid_bar_counts_the_raider_out_of_the_mob_list() {
        let Some(mut s) = two_raids("raid-bar-out-of-list") else { return };
        let mut m = pillager(&mut s);
        s.raid_join(2, 1, &mut m, None, true);
        assert_eq!(s.raid_ref(2).unwrap().bar_progress, 1.0, "joining raider counted");
        let id = m.id;
        s.add_mob(m);
        s.raid_mut(2).unwrap().bar_progress = 0.5;
        let i = s.mob_index(id).expect("pillager");
        let mut m = s.mobs.list.take(i).expect("pillager");
        let health = m.health;
        assert!(s.mob_hurt(&mut m, "minecraft:generic", 2.0, None, None), "hit taken");
        assert!(m.health < health && m.alive());
        assert_eq!(s.raid_ref(2).unwrap().bar_progress, 1.0, "the bar read before the damage, the raider counted");
        s.mobs.list.put(i, m);
    }

    /// A sword sweep on two raiders of one raid: the bar read by the swept one's hit counts the main
    /// victim too (out of the mob list, at its health after its own hit). Fails on the code before
    /// (only the swept raider was counted: 0.5).
    #[test]
    fn the_raid_bar_counts_the_main_victim_during_a_sweep() {
        let Some(mut s) = two_raids("raid-bar-sweep") else { return };
        let ids: Vec<i32> = (0..2)
            .map(|_| {
                let mut m = pillager(&mut s);
                s.raid_join(2, 1, &mut m, None, true);
                let id = m.id;
                s.add_mob(m);
                id
            })
            .collect();
        let slot = 36 + s.held as usize;
        s.slots[slot] = Some(crate::player::Stack { id: "minecraft:diamond_sword".into(), count: 1, components: None });
        s.equipment_tick();
        s.on_ground = true;
        s.mobs.attack_ticker = 100;
        s.life.vit.sprinting = false;
        s.life.vit.fall = 0.0;
        s.proj_player.known_move = [0.0; 3];
        let full = s.mob_ref(ids[0]).expect("main victim").health;
        s.player_attack(ids[0]);
        let (main, swept) = (s.mob_ref(ids[0]).unwrap().health, s.mob_ref(ids[1]).unwrap().health);
        assert!(0.0 < main && main < full, "main victim hurt, alive: {main}");
        assert!(0.0 < swept && swept < full, "neighbor swept, alive: {swept}");
        assert_eq!(s.raid_ref(2).unwrap().bar_progress, (main + full) / (full + full));
        assert!(s.mobs.ghosts.is_empty(), "frozen copy dropped after the sweep");
    }

    /// A raider recruiting a neighbor during its own tick (out of the mob list) stays counted in the
    /// bar: both at full health, full bar. Fails on the code before (only the recruit was
    /// counted: 0.5).
    #[test]
    fn the_raid_bar_counts_the_recruiter() {
        let Some(mut s) = two_raids("raid-bar-recruiter") else { return };
        let mut m = pillager(&mut s);
        s.raid_join(2, 1, &mut m, None, true);
        let mut o = pillager(&mut s);
        o.ill.can_join_raid = true;
        let recruit = o.id;
        s.add_mob(o);
        s.raid_recruit(2, &m);
        assert_eq!(s.mob_ref(recruit).unwrap().ill.raid, Some(2), "neighbor recruited");
        assert_eq!(s.raid_ref(2).unwrap().bar_progress, 1.0, "recruiter and recruit counted");
    }

    /// A raider registered under two waves and dropped from its current one is still counted for the
    /// other, like the game's, though out of the mob list while it is removed. Fails on the code
    /// before (nobody counted: 0).
    #[test]
    fn the_raid_bar_counts_a_removed_raider_still_in_another_wave() {
        let Some(mut s) = two_raids("raid-bar-two-waves") else { return };
        let mut m = pillager(&mut s);
        s.raid_join(2, 1, &mut m, None, true);
        s.raid_join(2, 2, &mut m, None, true);
        s.raid_remove(2, &mut m, true);
        let r = s.raid_ref(2).unwrap();
        assert_eq!(r.raiders, vec![(1, m.id)]);
        assert_eq!(r.bar_progress, 1.0);
    }

    /// Last wave out, one raider still listed but gone from the world: the tick that drops it
    /// (every 20 ticks) names the bar and tests the victory with the count read at its start, like
    /// the game: "1 raider remaining", no step toward the victory yet. Fails on the code before
    /// (counted again after the drop: plain name, and the victory one tick early).
    #[test]
    fn the_raid_tick_uses_the_raider_count_read_at_its_start() {
        let Some(mut s) = two_raids("raid-count-once") else { return };
        let r = s.raid_mut(2).unwrap();
        (r.started, r.groups_spawned, r.ticks_active) = (true, r.num_groups, 19);
        r.raiders = vec![(r.num_groups, i32::MAX)];
        s.raid_tick(2);
        let r = s.raid_ref(2).unwrap();
        assert!(r.raiders.is_empty(), "the raider gone from the world was dropped");
        assert!(format!("{:?}", r.bar_name).contains("raiders_remaining"), "name {:?}", r.bar_name);
        assert_eq!(r.post_raid_ticks, 0, "no victory step on the tick it was still counted");
    }
}
