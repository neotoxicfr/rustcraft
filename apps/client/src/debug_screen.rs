//! F3 debug screen (`docs/specs/debug-f3.md`): entries and statuses, profiles,
//! `debug-profile.json`, collection of the facts and lines; [`groups`]: columns and drawing.
//!
//! Cost: nothing is collected or drawn while no text entry is active (F3 closed,
//! default profile). Open: about thirty facts formatted per frame; the formatting
//! (styled characters, width) is redone only for the texts that changed.

use hashbrown::HashSet;
use std::path::PathBuf;
use std::time::Instant;

use crate::gui::Gui;
// The game's `%.Nf` (half up on the shortest digits), for every real of the lines.
use crate::tech_blocks::java_fixed as jfix;

pub(crate) mod groups;

use groups::{Collector, Drawing, Group, green, red, white};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Status {
    AlwaysOn,
    InOverlay,
    Never,
}

impl Status {
    pub fn name(self) -> &'static str {
        match self {
            Status::AlwaysOn => "alwaysOn",
            Status::InOverlay => "inOverlay",
            Status::Never => "never",
        }
    }

    pub fn parse(s: &str) -> Option<Status> {
        match s {
            "alwaysOn" => Some(Status::AlwaysOn),
            "inOverlay" => Some(Status::InOverlay),
            "never" => Some(Status::Never),
            _ => None,
        }
    }
}

/// Entry: id path, text (otherwise 3D rendering), allowed in reduced info, writes nothing
/// without a world.
pub struct EntryDef {
    pub id: &'static str,
    pub text: bool,
    pub reduced: bool,
    pub world: bool,
}

/// Text entry shown anywhere, title screen included.
const fn t(id: &'static str, reduced: bool) -> EntryDef {
    EntryDef { id, text: true, reduced, world: false }
}

/// Text entry read from the world or from the entity followed.
const fn w(id: &'static str, reduced: bool) -> EntryDef {
    EntryDef { id, text: true, reduced, world: true }
}

const fn r(id: &'static str) -> EntryDef {
    EntryDef { id, text: false, reduced: false, world: true }
}

/// The entry writes its lines: a text one, active, and with its world if it needs one.
pub(crate) fn writes_lines(e: &EntryDef, active: bool, in_world: bool) -> bool {
    e.text && active && (in_world || !e.world)
}

/// All entries, sorted by path (call order, § 1.3).
pub const ENTRIES: &[EntryDef] = &[
    r("3d_crosshair"),
    w("biome", false),
    r("chunk_borders"),
    w("chunk_generation_stats", false),
    w("chunk_load_status", false),
    w("chunk_render_stats", true),
    r("chunk_section_octree"),
    r("chunk_section_paths"),
    w("chunk_section_status", false),
    r("chunk_section_visibility"),
    w("chunk_source_stats", true),
    w("day_count", false),
    t("detailed_memory", true),
    r("entity_hitboxes"),
    w("entity_render_stats", true),
    w("entity_spawn_counts", false),
    t("fps", true),
    t("game_version", true),
    t("gpu_utilization", true),
    w("heightmap", false),
    w("light_levels", false),
    w("lightmap_texture", true),
    w("local_difficulty", false),
    w("looking_at_block_state", false),
    w("looking_at_block_tags", false),
    w("looking_at_entity", false),
    w("looking_at_entity_tags", false),
    w("looking_at_fluid_state", false),
    w("looking_at_fluid_tags", false),
    t("memory", true),
    t("particle_render_stats", false),
    w("player_position", false),
    w("player_section_position", true),
    w("player_speed", false),
    t("post_effects", false),
    t("simple_performance_impactors", true),
    t("sound_cache", true),
    w("sound_mood", false),
    t("system_specs", true),
    w("tps", true),
    r("visualize_block_light_levels"),
    r("visualize_chunks_on_server"),
    r("visualize_collision_boxes"),
    r("visualize_entity_supporting_blocks"),
    r("visualize_heightmap"),
    r("visualize_sky_light_levels"),
    r("visualize_sky_light_sections"),
    r("visualize_solid_faces"),
    r("visualize_water_levels"),
];

/// Index of an entry by its path (`fps`) or its id (`minecraft:fps`).
pub fn index(id: &str) -> Option<usize> {
    let path = id.strip_prefix("minecraft:").unwrap_or(id);
    ENTRIES.binary_search_by(|e| e.id.cmp(path)).ok()
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Profile {
    Default,
    Performance,
}

impl Profile {
    pub fn name(self) -> &'static str {
        match self {
            Profile::Default => "default",
            Profile::Performance => "performance",
        }
    }

    fn parse(name: &str) -> Option<Profile> {
        [Profile::Default, Profile::Performance].into_iter().find(|p| p.name() == name)
    }

    /// Profile statuses (§ 1.4); the rest `never`.
    fn statuses(self) -> &'static [(&'static str, Status)] {
        use Status::{AlwaysOn, InOverlay};
        match self {
            Profile::Default => &[
                ("3d_crosshair", InOverlay),
                ("game_version", InOverlay),
                ("fps", InOverlay),
                ("tps", InOverlay),
                ("memory", InOverlay),
                ("system_specs", InOverlay),
                ("player_position", InOverlay),
                ("player_section_position", InOverlay),
                ("simple_performance_impactors", InOverlay),
            ],
            Profile::Performance => &[
                ("fps", AlwaysOn),
                ("tps", InOverlay),
                ("memory", InOverlay),
                ("simple_performance_impactors", InOverlay),
                ("gpu_utilization", InOverlay),
            ],
        }
    }
}

/// Charts: pie chart (F3+1), frames (2), network (3).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Chart {
    Profiler = 0,
    Fps = 1,
    Network = 2,
}

/// Ring of chart samples (240 at most).
pub struct Ring<T: Copy + Default> {
    pub data: Vec<T>,
    start: usize,
}

pub const RING: usize = 240;

impl<T: Copy + Default> Default for Ring<T> {
    fn default() -> Self {
        Ring { data: Vec::new(), start: 0 }
    }
}

impl<T: Copy + Default> Ring<T> {
    pub fn push(&mut self, v: T) {
        if self.data.len() < RING {
            self.data.push(v);
        } else {
            self.data[self.start] = v;
            self.start = (self.start + 1) % RING;
        }
    }

    pub fn len(&self) -> usize {
        self.data.len()
    }

    /// Sample `i` counting from the oldest.
    pub fn get(&self, i: usize) -> T {
        self.data[(self.start + i) % self.data.len().max(1)]
    }
}

pub struct DebugScreen {
    /// Status per entry; `None`: absent from the saved map (shown as "never", but a quick
    /// toggle turns it always on, overlay or not).
    status: Vec<Option<Status>>,
    /// Unknown ids read from the file: kept as they are.
    unknown: Vec<(String, String)>,
    pub profile: Option<Profile>,
    overlay: bool,
    /// Background blur of the F3+F6 screen (option `menuBackgroundBlurriness`).
    pub menu_blur: i32,
    server_reduced: bool,
    local_reduced: bool,
    active: Vec<bool>,
    /// At least one active entry, text or not (the game then draws charts and footer).
    any_active: bool,
    /// Incremented on every rebuild of the active list.
    pub version: u64,
    path: Option<PathBuf>,
    pub charts: [bool; 3],
    /// Modifier (F3) held, and used by an action during the press.
    pub modifier_down: bool,
    pub modifier_used: bool,
    // Frames per second and frame times.
    frames: u32,
    pub fps: u32,
    fps_since: Instant,
    last_frame: Option<Instant>,
    pub frame_ns: Ring<u64>,
    /// GPU: GPU time / frame time (%), sampled every second.
    pub gpu_percent: f64,
    // Network: smoothed averages of packets per second.
    pub tx_avg: f32,
    pub rx_avg: f32,
    net_prev: Option<(u64, u64)>,
    // Memory: allocation rate.
    alloc_prev: Option<(u64, Instant)>,
    pub alloc_rate: u64,
    /// Slow sample (process memory, GPU memory), refreshed every second.
    pub slow: SlowStats,
    slow_at: Option<Instant>,
    cpu: Option<String>,
    pub collector: Collector,
    /// Side of each group on the last frame, and the active list ([`Self::version`]) it was for.
    columns: groups::Columns,
    columns_version: u64,
    texts: groups::Texts,
    /// Permission level received (entity events 24 to 28).
    pub op_level: i32,
    pub simulation_distance: i32,
    /// Tags received: (registry, [(tag, ids)]).
    pub tags: rc_packets::play::Tags,
    /// Keyboard-free driving: step, elapsed ticks.
    pub test: (usize, u32),
    /// F3+C held: start, last message, messages sent.
    pub crash: Option<(Instant, Instant, u32)>,
    pub profiling: Option<Profiling>,
    /// Current game mode seen at the last tick and previous mode (F3+N, F3+F4).
    pub current_mode: i32,
    pub previous_mode: Option<i32>,
    /// Game mode selector open (F3+F4).
    pub switcher: Option<crate::debug_switcher::Switcher>,
    /// Samples of the network and server charts.
    pub logs: crate::debug_charts::ChartLogs,
    /// Debug options screen open (F3+F6).
    pub options_screen: Option<crate::debug_options::OptionsScreen>,
}

/// F3+L recording in progress (`profiling_zip.rs`): one row of samples per frame
/// (frame time in ns, loaded sections, drawn sections, view distance, GPU %).
pub struct Profiling {
    pub start: Instant,
    /// Stop requested (F3+L during the recording): effective at the end of the frame.
    pub stop: bool,
    pub frame_start: Option<Instant>,
    /// Per frame: duration (ns), sections, drawn sections, view distance, GPU %, heap MiB.
    pub rows: Vec<[f64; 6]>,
    /// Load of each logical processor (`None`: not known on this system), per frame; the frames
    /// between two readings share the same loads.
    pub cpu: Option<crate::profiling_zip::CpuStats>,
    pub cpu_rows: Vec<std::rc::Rc<[f64]>>,
    /// Duration of the previous frame (threshold of the slow frames).
    pub last_frame: Option<f64>,
    /// Frames at least three times slower than the previous one: (frame, date ms, its profile).
    pub deviations: Vec<(usize, i64, String)>,
    /// Integrated server: (duration ns, date ms) of each of its ticks during the recording.
    pub server_ticks: Vec<(i64, i64)>,
}

/// Data version of a `debug-profile.json` that names none: the last one written without it.
const UNVERSIONED: i64 = 4649;

/// `custom` map of a file written by data version `version`, brought to today's names: a status
/// renamed, then two entries (their new name, if it is there already, wins), then one more (its old
/// name wins).
fn upgrade_custom(custom: &mut serde_json::Map<String, serde_json::Value>, version: i64) {
    if version < 4650 {
        for status in custom.values_mut().filter(|s| *s == "inF3") {
            *status = Status::InOverlay.name().into();
        }
    }
    if version < 4763 {
        for name in ["minecraft:looking_at_block", "minecraft:looking_at_fluid"] {
            if let Some(status) = custom.remove(name) {
                custom.entry(format!("{name}_state")).or_insert(status);
            }
        }
    }
    if version < 5001
        && let Some(status) = custom.remove("minecraft:post_effect")
    {
        custom.insert("minecraft:post_effects".into(), status);
    }
}

/// `ns:path` id of a map key, `minecraft` by default; `None` for a key that is no id.
fn full_id(key: &str) -> Option<String> {
    let (ns, path) = match key.split_once(':') {
        Some(("", path)) => ("minecraft", path),
        Some(pair) => pair,
        None => ("minecraft", key),
    };
    let common = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '-' | '.');
    let valid = ns.chars().all(common) && path.chars().all(|c| common(c) || c == '/');
    valid.then(|| format!("{ns}:{path}"))
}

/// What a `debug-profile.json` holds.
struct ProfileFile {
    profile: Option<Profile>,
    status: Vec<Option<Status>>,
    unknown: Vec<(String, String)>,
}

/// Reading of the file; `None` as soon as one piece of it is wrong: a root that is no object, an
/// unknown profile, a status that is not one of the three or a key that is no id, even next to a
/// valid profile. Neither profile nor map: an empty map.
fn read_profile(text: &str) -> Option<ProfileFile> {
    use serde_json::Value;
    let Ok(Value::Object(mut root)) = serde_json::from_str::<Value>(text) else { return None };
    let version = root.get("DataVersion").and_then(Value::as_f64).map_or(UNVERSIONED, |v| v as i64);
    let mut read = ProfileFile { profile: None, status: vec![None; ENTRIES.len()], unknown: Vec::new() };
    match root.remove("custom") {
        None | Some(Value::Null) => {}
        Some(Value::Object(mut custom)) => {
            upgrade_custom(&mut custom, version);
            for (key, status) in &custom {
                let (id, status) = (full_id(key)?, Status::parse(status.as_str()?)?);
                match index(&id) {
                    // The same entry twice (`fps` and `minecraft:fps`).
                    Some(i) if read.status[i].is_some() => return None,
                    Some(i) => read.status[i] = Some(status),
                    None if read.unknown.iter().any(|(k, _)| *k == id) => return None,
                    None => read.unknown.push((id, status.name().to_owned())),
                }
            }
        }
        Some(_) => return None,
    }
    read.profile = match root.get("profile") {
        None | Some(Value::Null) => None,
        Some(name) => Some(Profile::parse(name.as_str()?)?),
    };
    Some(read)
}

#[derive(Default, Clone, Copy)]
pub struct SlowStats {
    pub total: u64,
    pub commit: u64,
    pub working_set: u64,
    pub gpu_allocated: u64,
    pub gpu_reserved: u64,
}

const MIB: u64 = 1024 * 1024;

impl DebugScreen {
    /// Escape pressed in the game: with the modifier held it is one of its combinations, so letting
    /// go of a key that is also the overlay's does not toggle the overlay.
    pub(crate) fn escape_in_game(&mut self, overlay_is_modifier: bool) {
        self.modifier_used |= self.modifier_down && overlay_is_modifier;
    }

    /// Startup state: `debug-profile.json` of the game folder (missing: default profile;
    /// unreadable: default profile and file rewritten).
    pub fn new(dir: Option<PathBuf>) -> DebugScreen {
        let mut d = DebugScreen {
            status: vec![None; ENTRIES.len()],
            unknown: Vec::new(),
            profile: None,
            overlay: false,
            server_reduced: false,
            local_reduced: false,
            active: vec![false; ENTRIES.len()],
            any_active: false,
            version: 0,
            path: dir.map(|d| d.join("debug-profile.json")),
            charts: [false; 3],
            modifier_down: false,
            modifier_used: false,
            frames: 0,
            fps: 0,
            fps_since: Instant::now(),
            last_frame: None,
            frame_ns: Ring::default(),
            gpu_percent: 0.0,
            tx_avg: 0.0,
            rx_avg: 0.0,
            net_prev: None,
            alloc_prev: None,
            alloc_rate: 0,
            slow: SlowStats::default(),
            slow_at: None,
            cpu: None,
            collector: Collector::default(),
            columns: Default::default(),
            columns_version: 0,
            texts: Default::default(),
            op_level: 0,
            simulation_distance: 0,
            tags: Vec::new(),
            test: (0, 0),
            crash: None,
            profiling: None,
            current_mode: -1,
            previous_mode: None,
            switcher: None,
            logs: Default::default(),
            options_screen: None,
            menu_blur: 5,
        };
        let text = d.path.as_ref().and_then(|p| std::fs::read_to_string(p).ok());
        match text {
            None => d.load_profile_quiet(Profile::Default),
            Some(t) => {
                if !d.parse(&t) {
                    d.load_profile_quiet(Profile::Default);
                    d.save();
                }
            }
        }
        d
    }

    /// Reading the file; false, nothing changed, if it is refused ([`read_profile`]).
    pub(crate) fn parse(&mut self, text: &str) -> bool {
        let Some(read) = read_profile(text) else { return false };
        match read.profile {
            Some(p) => self.load_profile_quiet(p),
            None => {
                (self.status, self.unknown, self.profile) = (read.status, read.unknown, None);
                self.rebuild();
            }
        }
        true
    }

    /// Compact JSON (§ 5.2) with the data version.
    pub fn to_json(&self) -> String {
        let mut m = serde_json::Map::new();
        match self.profile {
            Some(p) => {
                m.insert("profile".into(), p.name().into());
            }
            None => {
                // Every status of the map, explicit "never" included (an absent entry stays absent).
                let mut c = serde_json::Map::new();
                for (i, e) in ENTRIES.iter().enumerate() {
                    if let Some(s) = self.status[i] {
                        c.insert(format!("minecraft:{}", e.id), s.name().into());
                    }
                }
                for (k, v) in &self.unknown {
                    c.insert(k.clone(), v.clone().into());
                }
                m.insert("custom".into(), c.into());
            }
        }
        m.insert("DataVersion".into(), rc_data::game::DATA_VERSION.into());
        serde_json::Value::Object(m).to_string()
    }

    pub fn save(&self) {
        if let Some(p) = &self.path {
            if let Some(dir) = p.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            if let Err(e) = std::fs::write(p, self.to_json()) {
                eprintln!("debug-profile.json : {e}");
            }
        }
    }

    fn load_profile_quiet(&mut self, p: Profile) {
        self.status.fill(None);
        self.unknown.clear();
        for &(id, s) in p.statuses() {
            if let Some(i) = index(id) {
                self.status[i] = Some(s);
            }
        }
        self.profile = Some(p);
        self.rebuild();
    }

    /// Profile chosen (options screen): applied and saved.
    pub fn load_profile(&mut self, p: Profile) {
        self.load_profile_quiet(p);
        self.save();
    }

    /// Status shown (an entry absent from the map reads as "never").
    pub fn status_of(&self, i: usize) -> Status {
        self.status[i].unwrap_or(Status::Never)
    }

    /// Status set by hand: custom profile, save.
    pub fn set_status(&mut self, i: usize, s: Status) {
        self.status[i] = Some(s);
        self.profile = None;
        self.rebuild();
        self.save();
    }

    /// Quick toggle (§ 1.5): returns true if the entry is now shown. An entry absent from the
    /// map (never set since the profile) becomes always on, even with the overlay open.
    pub fn toggle(&mut self, id: &str) -> bool {
        let Some(i) = index(id) else { return false };
        let (s, shown) = match (self.status[i], self.overlay) {
            (Some(Status::AlwaysOn), _) | (Some(Status::InOverlay), true) => (Status::Never, false),
            (Some(Status::InOverlay | Status::Never), false) | (None, _) => (Status::AlwaysOn, true),
            (Some(Status::Never), true) => (Status::InOverlay, true),
        };
        self.set_status(i, s);
        shown
    }

    pub fn overlay(&self) -> bool {
        self.overlay
    }

    pub fn set_overlay(&mut self, on: bool) {
        if self.overlay != on {
            self.overlay = on;
            self.rebuild();
        }
    }

    /// Reduced info: server flag or local option.
    pub fn set_reduced(&mut self, server: Option<bool>, local: Option<bool>) {
        let before = self.reduced();
        if let Some(s) = server {
            self.server_reduced = s;
        }
        if let Some(l) = local {
            self.local_reduced = l;
        }
        if self.reduced() != before {
            self.rebuild();
        }
    }

    /// Entry into a game: simulation distance and reduced info announced by the server.
    pub fn joined(&mut self, simulation_distance: i32, reduced: bool) {
        self.simulation_distance = simulation_distance;
        self.set_reduced(Some(reduced), None);
    }

    /// World left: its server no longer reduces the info, and the screens opened over it are gone.
    pub fn left_world(&mut self) {
        self.set_reduced(Some(false), None);
        self.options_screen = None;
        self.switcher = None;
        self.collector.clear();
    }

    /// Entity event of the local player: reduced info (22 yes, 23 no), permission (24 to 28).
    pub fn player_event(&mut self, event: i32) {
        match event {
            22 => self.set_reduced(Some(true), None),
            23 => self.set_reduced(Some(false), None),
            24..=28 => self.op_level = event - 24,
            _ => {}
        }
    }

    /// Tags received: replace those of the same registries.
    pub fn set_tags(&mut self, tags: &rc_packets::play::Tags) {
        for (reg, list) in tags {
            match self.tags.iter_mut().find(|t| &t.0 == reg) {
                Some(t) => t.1.clone_from(list),
                None => self.tags.push((reg.clone(), list.clone())),
            }
        }
    }

    pub fn reduced(&self) -> bool {
        self.server_reduced || self.local_reduced
    }

    fn rebuild(&mut self) {
        let reduced = self.reduced();
        for (i, e) in ENTRIES.iter().enumerate() {
            let on = match self.status[i] {
                Some(Status::AlwaysOn) => true,
                Some(Status::InOverlay) => self.overlay,
                Some(Status::Never) | None => false,
            };
            self.active[i] = on && (!reduced || e.reduced);
        }
        self.any_active = self.active.iter().any(|&a| a);
        self.version += 1;
        crate::debug_sys::count_allocated_bytes(self.is_on("memory") || self.is_on("detailed_memory"));
    }

    /// Active entry (status, overlay, reduced info).
    pub fn is_on(&self, id: &str) -> bool {
        index(id).is_some_and(|i| self.active[i])
    }

    /// At least one active entry, whichever it is (rendering only included).
    pub fn any_active(&self) -> bool {
        self.any_active
    }

    /// Chart shown (overlay visible and chart chosen).
    pub fn chart(&self, c: Chart) -> bool {
        self.overlay && self.charts[c as usize]
    }

    /// Toggle of a chart (§ 6.3): overlay hidden → forces the display; frames and network are
    /// mutually exclusive.
    pub fn toggle_chart(&mut self, c: Chart) {
        let i = c as usize;
        self.charts[i] = !self.overlay || !self.charts[i];
        if self.charts[i] {
            self.set_overlay(true);
            match c {
                Chart::Fps => self.charts[Chart::Network as usize] = false,
                Chart::Network => self.charts[Chart::Fps as usize] = false,
                Chart::Profiler => {}
            }
        }
    }

    /// F3+4: the light map is an entry of the screen, set as in its options; shown, it opens the
    /// overlay.
    pub fn toggle_lightmap(&mut self) {
        let Some(i) = index("lightmap_texture") else { return };
        let show = !self.active[i];
        self.set_status(i, if show { Status::InOverlay } else { Status::Never });
        if show {
            self.set_overlay(true);
        }
    }

    /// Start of frame: frame counter (reset every second), previous frame
    /// time, network averages and slow samples.
    pub fn on_frame(&mut self, now: Instant, net: &rc_client::netstats::NetStats) {
        if let Some(last) = self.last_frame {
            let ns = now.duration_since(last).as_nanos() as u64;
            self.frame_ns.push(ns);
        }
        self.last_frame = Some(now);
        // Ping delays already measured when the replies arrive (like the game).
        for d in net.take_pongs() {
            self.logs.ping.push(d);
        }
        self.frames += 1;
        if now.duration_since(self.fps_since).as_millis() >= 1000 {
            self.fps = self.frames;
            self.frames = 0;
            self.fps_since = now;
            let o = std::sync::atomic::Ordering::Relaxed;
            let (s, r) = (net.sent.load(o), net.received.load(o));
            if let Some((ps, pr)) = self.net_prev {
                // The counters start again from zero with each connection.
                self.tx_avg = 0.25 * s.saturating_sub(ps) as f32 + 0.75 * self.tx_avg;
                self.rx_avg = 0.25 * r.saturating_sub(pr) as f32 + 0.75 * self.rx_avg;
            }
            self.net_prev = Some((s, r));
        }
    }

    /// GPU measurement of the elapsed second (ms per frame) relative to the average frame time.
    pub fn set_gpu(&mut self, gpu_ms: Option<f64>) {
        let frame_ms = if self.fps > 0 { 1000.0 / f64::from(self.fps) } else { 0.0 };
        self.gpu_percent = match gpu_ms {
            Some(g) if frame_ms > 0.0 => g / frame_ms * 100.0,
            _ => 0.0,
        };
    }

    pub(crate) fn cpu(&mut self) -> &str {
        self.cpu.get_or_insert_with(|| {
            let n = std::thread::available_parallelism().map_or(1, |n| n.get());
            format!("{n}x {}", crate::debug_sys::cpu_name())
        })
    }

    /// Slow sample: process and GPU memory, at most once per second.
    fn refresh_slow(&mut self, now: Instant, gpu: impl FnOnce() -> Option<(u64, u64)>) {
        if self.slow_at.is_some_and(|t| now.duration_since(t).as_millis() < 1000) {
            return;
        }
        self.slow_at = Some(now);
        if self.slow.total == 0 {
            self.slow.total = crate::debug_sys::total_memory();
        }
        (self.slow.commit, self.slow.working_set) = crate::debug_sys::process_memory();
        if let Some((a, r)) = gpu() {
            (self.slow.gpu_allocated, self.slow.gpu_reserved) = (a, r);
        }
    }

    /// Allocation rate, recomputed at most every 500 ms.
    fn refresh_alloc(&mut self, now: Instant) {
        let total = crate::debug_sys::ALLOCATED.load(std::sync::atomic::Ordering::Relaxed);
        match self.alloc_prev {
            Some((prev, at)) => {
                let dt = now.duration_since(at).as_secs_f64();
                if dt >= 0.5 {
                    self.alloc_rate = ((total.saturating_sub(prev)) as f64 / dt).round() as u64;
                    self.alloc_prev = Some((total, now));
                }
            }
            None => self.alloc_prev = Some((total, now)),
        }
    }

    /// `memory` or `detailed_memory` facts (§ 3.4, native sources § 9).
    fn memory_facts(
        &mut self,
        c: &mut Collector,
        detailed: bool,
        now: Instant,
        gpu: impl FnOnce() -> Option<(u64, u64)>,
    ) {
        self.refresh_slow(now, gpu);
        let s = self.slow;
        let max = s.total.max(1);
        let mib = |bytes: u64| white(format_args!("{:03}", bytes / MIB));
        let percent = |bytes: u64| white(format_args!("{:2}", bytes * 100 / max));
        if detailed {
            let usage = |used, committed, max| {
                format!("i={}MiB u={}MiB c={}MiB m={}MiB", mib(0), mib(used), mib(committed), mib(max))
            };
            c.fact(Group::Memory, "Heap", usage(s.working_set, s.commit, s.total));
            c.fact(Group::Memory, "Non-heap", usage(s.gpu_allocated, s.gpu_reserved, 0));
        } else {
            self.refresh_alloc(now);
            let used = format!("{}% {}/{}MiB", percent(s.working_set), mib(s.working_set), mib(s.total));
            c.fact(Group::Memory, "Used", used);
            c.fact(Group::Memory, "Alloc rate", format!("{}MiB/s", mib(self.alloc_rate)));
            c.fact(Group::Memory, "Allocated", format!("{}% {}MiB", percent(s.commit), mib(s.commit)));
        }
    }

    /// Own scale of the screen (§ 2.4): (placement factor, virtual width and height).
    pub fn scale(gui: &Gui, window: (u32, u32), option: i32) -> (f32, f32, f32) {
        let gs = gui.scale as i32;
        let max = crate::gui::auto_scale(window.0, window.1) as i32;
        let e = match option {
            -1 => gs,
            0 => max / 2,
            n => crate::gui::calculate_scale(n as u32, window.0, window.1) as i32,
        };
        if e > 0 && e < gs {
            (e as f32 / gs as f32, (window.0 as i32 / e) as f32, (window.1 as i32 / e) as f32)
        } else {
            (1.0, gui.width, gui.height)
        }
    }

    /// Drawing of the groups (§ 2.5), then of the charts, in layers above everything.
    pub fn draw(&mut self, gui: &mut Gui, q: &wgpu::Queue, window: (u32, u32), scale_option: i32, max_fps: i32) {
        let (pose, width, height) = Self::scale(gui, window, scale_option);
        gui.next_layer();
        let old_pose = gui.pose;
        gui.pose = pose;
        if self.columns_version != self.version {
            self.columns_version = self.version;
            self.columns.clear();
        }
        let kept = (&self.collector, &mut self.columns, &mut self.texts);
        groups::draw(kept, gui, q, (width, height), self.logs.lightmap.as_deref());
        gui.next_layer();
        self.draw_charts(gui, q, width, height, max_fps);
        gui.pose = old_pose;
    }
}

/// Label of an action's key: `[F3+2]` (modifier omitted if not assigned).
pub fn keybind(o: &crate::options::Options, lang: &rc_text::Lang, action: &str) -> String {
    let m = o.s("key_key.debug.modifier");
    let k = o.s(&format!("key_key.debug.{action}"));
    let label = |n: &str| crate::options::key_label(lang, n);
    if m.is_empty() || m == "key.keyboard.unknown" {
        format!("[{}]", label(k))
    } else {
        format!("[{}+{}]", label(m), label(k))
    }
}

fn present_mode(m: wgpu::PresentMode) -> &'static str {
    match m {
        wgpu::PresentMode::Immediate => " (immediate)",
        wgpu::PresentMode::Mailbox => " (mailbox)",
        wgpu::PresentMode::Fifo => " (fifo)",
        wgpu::PresentMode::FifoRelaxed => " (fifo relaxed)",
        _ => "",
    }
}

fn device_type(t: wgpu::DeviceType) -> &'static str {
    match t {
        wgpu::DeviceType::IntegratedGpu => " (iGPU)",
        wgpu::DeviceType::DiscreteGpu => " (dGPU)",
        wgpu::DeviceType::VirtualGpu => " (vGPU)",
        wgpu::DeviceType::Cpu => " (software)",
        wgpu::DeviceType::Other => "",
    }
}

/// Angle brought into [−180, 180).
pub(crate) fn wrap_degrees(a: f32) -> f32 {
    let mut v = a % 360.0;
    if v >= 180.0 {
        v -= 360.0;
    }
    if v < -180.0 {
        v += 360.0;
    }
    v
}

/// Height shown for a received heightmap (`heightmaps` of a column) at the local point (x, z): the
/// highest block taken, one below the first free height that the map stores (like the game's
/// per-chunk reading).
fn heightmap_at(maps: &[(i32, Box<[i64]>)], kind: i32, x: i32, z: i32, height: i32, min_y: i32) -> Option<i32> {
    let (_, longs) = maps.iter().find(|h| h.0 == kind)?;
    crate::debug_render::heightmap_at(longs, x, z, height, min_y).map(|v| v - 1)
}

/// "fps" line: frames of the last second, effective limit ("inf" without one), presentation, rate.
fn fps_line(fps: u32, limit: i32, present: &str, hz: &str) -> String {
    if limit == crate::video::UNLIMITED {
        format!("{fps} fps T: inf{present} @{hz}Hz")
    } else {
        format!("{fps} fps T: {limit}{present} @{hz}Hz")
    }
}

/// F3 entries fed by the integrated server (`rc_sim::debug_report`).
const SERVER_ENTRIES: [&str; 6] =
    ["chunk_source_stats", "entity_spawn_counts", "heightmap", "local_difficulty", "player_position", "tps"];

/// Facts of the client's chunks: chunks `loaded` out of the square of a server seeing `view` chunks,
/// then the entities at `positions`, the local player among them: how many, sections holding some,
/// chunks where they are active, that is every chunk loaded.
pub(crate) fn client_chunk_facts(
    view: i32,
    loaded: usize,
    positions: impl Iterator<Item = [f64; 3]>,
) -> [(&'static str, String); 2] {
    let side = 2 * (view.max(2) + 3) + 1;
    let (mut entities, mut sections) = (0, HashSet::new());
    for p in positions {
        entities += 1;
        sections.insert(p.map(|v| (v.floor() as i32) >> 4));
    }
    let (inside, ticking) = (white(sections.len()), white(loaded));
    [
        ("Client Chunks", format!("{} loaded ({} max)", white(loaded), white(side * side))),
        ("Client Entities", format!("{} in {inside} sections ({ticking} ticking chunks)", white(entities))),
    ]
}

/// Facts of the integrated server's chunks: how many it holds, then its entities: known ids,
/// visible ones, sections holding some, chunks whose entities are loaded, chunks with a visibility,
/// loads received, chunks to unload.
pub(crate) fn server_chunk_facts([chunks, entities @ ..]: [usize; 8]) -> [(&'static str, String); 2] {
    [
        ("Server Chunks", white(format_args!("{chunks} loaded"))),
        ("Server Entities", white(entities.map(|n| n.to_string()).join(","))),
    ]
}

/// Ids of the screen effects of the last frame drawn, in their order; none without an effect.
pub(crate) fn effect_ids(
    effects: &[crate::post_fx::Effect],
    packs: Option<&crate::pack_shaders::post_chain::PackEffects>,
) -> Option<String> {
    let ids: Vec<&str> = effects.iter().map(|e| e.id(packs)).collect();
    (!ids.is_empty()).then(|| ids.join(", "))
}

/// Heights at the feet: surface, motion and motion without leaves from the `client`, `server` maps S,
/// O, M, ML while its chunk is loaded (multiplayer: never). The two differ: both are shown. What only
/// the server knows stays empty without it. Its generation maps, dropped once the chunk is made, are
/// worked out anew from the blocks: those of today.
fn heightmap_facts(client: [Option<i32>; 3], server: Option<[i32; 4]>) -> [(&'static str, String); 6] {
    let both = |i: usize, at: usize| {
        let mine = client[i].map_or_else(|| "?".to_owned(), |v| v.to_string());
        match server.map(|s| s[at]).filter(|&v| client[i] != Some(v)) {
            Some(theirs) => format!("{} (client), {} (server)", white(mine), white(theirs)),
            None => white(mine),
        }
    };
    let theirs = |at: usize| server.map_or_else(String::new, |s| white(s[at]));
    [
        ("(WG) Surface", theirs(0)),
        ("Surface", both(0, 0)),
        ("(WG) Ocean Floor", theirs(1)),
        ("Ocean Floor", theirs(1)),
        ("Motion", both(1, 2)),
        ("Motion (w/o Leaves)", both(2, 3)),
    ]
}

/// Spawn chunks, then mobs per category (the last one never counted).
fn spawn_count_facts((chunks, counts): (i32, [i32; 7])) -> [(&'static str, String); 9] {
    let [monsters, creatures, ambients, axolotls, underground, water, water_ambients] = counts;
    [
        ("Chunks", chunks),
        ("Monsters", monsters),
        ("Creatures", creatures),
        ("Ambients", ambients),
        ("Axolotls", axolotls),
        ("UG Water Creatures", underground),
        ("Water Creatures", water),
        ("Water Ambients", water_ambients),
        ("Misc", 0),
    ]
    .map(|(name, n)| (name, white(n)))
}

/// "Server" fact: tick of the integrated one (duration and aim), otherwise the brand; then what its
/// ticks do, if not simply running.
fn server_fact(tick: Option<(String, String)>, brand: &str, state: &str) -> String {
    let mut fact = match tick {
        Some((took, aim)) => format!("{} @ {}/{} ms", white("Integrated"), white(took), white(aim)),
        None => format!("\"{}\"", white(brand)),
    };
    if !state.is_empty() {
        fact += &format!(" ({})", white(state));
    }
    fact
}

/// Facts of a targeted block or fluid: where, its id, its properties.
fn target_facts<'a>(
    pos: [i32; 3],
    name: &str,
    properties: impl Iterator<Item = (&'a str, &'a str)>,
) -> Vec<(String, String)> {
    let [x, y, z] = pos.map(white);
    let mut facts = vec![("Coordinates".to_owned(), format!("{x}, {y}, {z}")), ("Type".to_owned(), white(name))];
    facts.extend(properties.map(|(property, value)| {
        let value = match value {
            "true" => green(value),
            "false" => red(value),
            _ => white(value),
        };
        (property.to_owned(), value)
    }));
    facts
}

/// Colour of a column on the map of the sections: something drawn, a mesh to come, not received,
/// nothing to draw.
fn section_color(drawn: bool, to_mesh: bool, loaded: bool) -> u32 {
    match (drawn, to_mesh, loaded) {
        (true, ..) => 0xFF00_FF00,
        (_, true, _) => 0xFFFF_FF00,
        (.., false) => 0xFFFF_0000,
        _ => 0xFF00_0000,
    }
}

/// Entity the F3 entries are measured on (position, block, chunk, facing, speed, biome, light,
/// heightmaps, local difficulty, generation, 20-block targeting), like the game's camera entity.
#[derive(Clone, Copy, Debug, PartialEq)]
struct DebugViewpoint {
    feet: [f64; 3],
    /// Movement over the last tick.
    speed: [f64; 3],
    yaw: f32,
    pitch: f32,
    /// Eyes and view (yaw, pitch) at the start of the tick: the targeted block and fluid are read
    /// from there, one tick behind the crosshair.
    eye: [f64; 3],
    look: (f32, f32),
}

impl DebugViewpoint {
    /// Feet now and at the previous tick, rotation, view at the previous tick, eye height.
    fn new(
        feet: [f64; 3],
        prev_feet: [f64; 3],
        (yaw, pitch): (f32, f32),
        look: (f32, f32),
        eye_height: f64,
    ) -> DebugViewpoint {
        DebugViewpoint {
            feet,
            speed: std::array::from_fn(|a| feet[a] - prev_feet[a]),
            yaw,
            pitch,
            eye: [prev_feet[0], prev_feet[1] + eye_height, prev_feet[2]],
            look,
        }
    }

    fn block(&self) -> [i32; 3] {
        self.feet.map(|v| v.floor() as i32)
    }
}

/// Facts of the "position" group: coordinates, block, chunk and region file, facing, dimension and
/// its force-loaded chunks, if any.
fn position_facts(viewpoint: &DebugViewpoint, dimension: &str, forced: usize) -> Vec<(&'static str, String)> {
    let (feet, block) = (viewpoint.feet, viewpoint.block());
    let (cx, cz) = (block[0] >> 4, block[2] >> 4);
    // Quarter turn computed in double, like the game.
    let dir = ((f64::from(viewpoint.yaw) / 90.0 + 0.5).floor() as i32) & 3;
    let (name, text) = match dir {
        0 => ("south", "Towards positive Z"),
        1 => ("west", "Towards negative X"),
        2 => ("north", "Towards negative Z"),
        _ => ("east", "Towards positive X"),
    };
    let real = |v: f64, places| white(jfix(v, places));
    let angle = |a: f32| real(f64::from(wrap_degrees(a)), 1);
    let [x, y, z] = block.map(white);
    let [sx, sy, sz] = [cx, block[1] >> 4, cz].map(white);
    let (rx, rz, region) = (white(cx & 31), white(cz & 31), white(format_args!("r.{}.{}.mca", cx >> 5, cz >> 5)));
    let mut facts = vec![
        ("XYZ", format!("{} / {} / {}", real(feet[0], 3), real(feet[1], 5), real(feet[2], 3))),
        ("Block", format!("{x} {y} {z}")),
        ("Chunk", format!("{sx} {sy} {sz} [{rx} {rz} in {region}]")),
        (
            "Facing",
            format!("{} ({}) ({} / {})", white(name), white(text), angle(viewpoint.yaw), angle(viewpoint.pitch)),
        ),
        ("Dimension", white(dimension)),
    ];
    if forced > 0 {
        facts.push(("Forced Chunks", white(forced)));
    }
    facts
}

fn speed_fact(d: [f64; 3]) -> String {
    let s = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    format!("{} blocks/tick", white(jfix(s, 3)))
}

impl crate::App {
    /// A world is there for the F3 screen: neither the screens outside a world nor a
    /// reconfiguration asked by the server, which has already let go of it.
    pub(crate) fn debug_in_world(&self) -> bool {
        self.front.in_world && !self.front.is_reconfiguring()
    }

    /// Collection of the frame's facts and lines (§ 2.2, § 3) in `self.debug.collector`; returns true
    /// if drawing is needed. Nothing is done without an active entry (text or not).
    pub(crate) fn debug_collect(&mut self, hit: crate::pick::Hit) -> bool {
        let now = Instant::now();
        if !self.debug.any_active() || !self.f3_drawn() {
            self.debug.columns.clear();
            return false;
        }
        let in_world = self.debug_in_world();
        // Integrated server: help and bandwidth chart (§ 7).
        self.debug.logs.local = self.solo.is_some();
        self.debug.logs.connected = in_world;
        self.debug.collector.clear();
        let Some(r) = self.renderer.as_ref() else { return false };
        let o = &self.options;
        let mut c = std::mem::take(&mut self.debug.collector);
        let report = || r.allocator_report().map(|a| (a.total_allocated_bytes, a.total_reserved_bytes));
        let viewpoint = self.debug_viewpoint();
        let (feet, block) = (viewpoint.feet, viewpoint.block());
        let view =
            crate::environ::WorldView { grid: &self.world.grid, min_y: self.world.min_y, height: self.world.height };
        // Values of the integrated server, asked only while one of their entries is shown.
        let server = match &self.solo {
            Some(solo) if in_world && SERVER_ENTRIES.iter().any(|id| self.debug.is_on(id)) => {
                solo.debug_report(&self.dimension, block, self.debug.is_on("chunk_source_stats"))
            }
            _ => None,
        };
        for (i, e) in ENTRIES.iter().enumerate() {
            if !writes_lines(e, self.debug.active[i], in_world) {
                continue;
            }
            match e.id {
                "game_version" => {
                    let v = &self.data.version;
                    c.priority(format!("Minecraft {v} ({v}/vanilla)"));
                }
                "fps" => {
                    let mhz = self.video.pacing.screen_refresh.millihertz(&r.window).unwrap_or(0);
                    let hz = crate::video::rate_label(crate::video::screen_rate(mhz));
                    // Limit of the frame limiter (inactivity, menus outside a world), not the setting.
                    c.priority(fps_line(self.debug.fps, self.frame_limit(), present_mode(r.present_mode), &hz));
                }
                "tps" => {
                    // Cadence of the client's world (singleplayer included: `ticking_state` goes through the
                    // events, not through the network samples).
                    let t = &self.exact.rate;
                    let state = if t.steps > 0 {
                        "frozen - stepping"
                    } else if t.frozen {
                        "frozen"
                    } else {
                        ""
                    };
                    c.fact(
                        Group::Misc,
                        "Server",
                        if self.solo.is_some() {
                            // Integrated server: smoothed tick duration (method) and target ("-" in sprint).
                            let smooth = jfix(f64::from(self.debug.logs.smoothed_tick_ms), 1);
                            let (state, target) = if server.is_some_and(|r| r.sprinting) {
                                ("sprinting", "-".to_owned())
                            } else {
                                (state, jfix(f64::from(1000.0 / t.rate.max(1.0)), 1))
                            };
                            server_fact(Some((smooth, target)), "", state)
                        } else {
                            let brand = self.session.link.stats.brand().unwrap_or_else(|| "null".into());
                            server_fact(None, &brand, state)
                        },
                    );
                    let [tx, rx] = [self.debug.tx_avg, self.debug.rx_avg].map(|n| white(jfix(f64::from(n), 0)));
                    c.fact(Group::Misc, "Packets", format!("{tx} tx, {rx} rx"));
                }
                "detailed_memory" | "memory" => {
                    self.debug.memory_facts(&mut c, e.id == "detailed_memory", now, report);
                }
                "system_specs" => {
                    let (info, gt) = (&r.adapter_info, &r.gpu_text);
                    let (pw, ph) = r.size();
                    let sf = r.window.scale_factor();
                    let (lw, lh) = ((f64::from(pw) / sf).round(), (f64::from(ph) / sf).round());
                    let mut fact = |name: &'static str, value: String| c.fact(Group::System, name, value);
                    fact("Rust", white(env!("RC_RUSTC_VERSION")));
                    fact("CPU", white(self.debug.cpu()));
                    fact("Display", format!("{}x{} ({})", white(pw), white(ph), white(&gt.vendor)));
                    // The game's density is single precision.
                    let density = white(jfix(f64::from(sf as f32), 2));
                    fact("Window", format!("{}x{} ({density}x pixel density)", white(lw), white(lh)));
                    if cfg!(windows) {
                        // Frames always go through DXGI with DX12, never with Vulkan.
                        fact("DXGI", white(if info.backend == wgpu::Backend::Dx12 { "On" } else { "Off" }));
                    }
                    c.group(Group::System).lines.extend([
                        format!("{}{}", info.name, device_type(info.device_type)),
                        format!("{} {}", gt.backend, gt.driver.lines().next().unwrap_or("")),
                    ]);
                }
                "gpu_utilization" => {
                    let p = self.debug.gpu_percent;
                    let busy = if p > 100.0 { red("100%") } else { format!("{}%", white(p.round() as i64)) };
                    c.fact(Group::Misc, "GPU Utilization", busy);
                }
                "simple_performance_impactors" => {
                    let on = |on: bool| white(if on { "On" } else { "Off" });
                    let mut fact = |name: &'static str, value: String| c.fact(Group::Impactors, name, value);
                    fact("OIT", on(o.b("improvedTransparency")));
                    fact(
                        "Clouds",
                        white(match o.s("renderClouds") {
                            "false" => "Off",
                            "fast" => "Fast",
                            _ => "Fancy",
                        }),
                    );
                    fact("Biome Blend", white(o.i("biomeBlendRadius")));
                    let lang = &r.gui.lang;
                    let name =
                        |k: &str| white(crate::widgets::tr(lang, &format!("options.textureFiltering.{k}"), &[]));
                    fact(
                        "Filtering",
                        match o.i("textureFiltering") {
                            1 => name("rgss"),
                            2 => {
                                let samples = 1 << o.i("maxAnisotropyBit").clamp(0, 4);
                                format!("{} {}x", name("anisotropic"), white(samples))
                            }
                            _ => name("none"),
                        },
                    );
                    fact("Multi-draw", on(r.uses_indirect()));
                }
                "chunk_render_stats" => {
                    let sections = (self.world.height / 16).max(1) as usize;
                    let dist = o.i("renderDistance").min(self.env.server_view.max(2));
                    let free = rayon::current_num_threads().saturating_sub(self.in_flight);
                    // Every section of the square seen, received or not.
                    let columns = (2 * dist.max(0) as usize + 1).pow(2);
                    let mut fact = |name: &'static str, value: String| c.fact(Group::ChunkRendering, name, value);
                    fact("Chunk Sections", format!("{} / {}", white(r.drawn.0), white(columns * sections)));
                    if !r.occlusion {
                        fact("Culling", white("off"));
                    }
                    fact("View Distance", white(dist));
                    fact("Queued", white(self.in_flight));
                    fact("Avail Buffers", white(free));
                }
                "chunk_section_status" => {
                    let radius = o.i("renderDistance").min(self.env.server_view.max(2)).max(0);
                    c.group(Group::ChunkRendering).drawings.push(Drawing::Sections(self.section_map(r, radius)));
                }
                "chunk_load_status" => {
                    if let Some(map) = self.debug_chunk_map() {
                        c.group(Group::ChunkGeneration).drawings.push(Drawing::LoadedChunks(map));
                    }
                }
                "lightmap_texture" => c.group(Group::Light).drawings.push(Drawing::Lightmap),
                "entity_render_stats" => {
                    let drawn = r.entities.as_ref().map_or(0, |e| e.drawn);
                    let entities = format!("{} / {}", white(drawn), white(self.entities.map.len() + 1));
                    c.fact(Group::Misc, "Entities", entities);
                    c.fact(Group::Misc, "Simulation Distance", white(self.debug.simulation_distance));
                }
                "chunk_source_stats" => {
                    let all = self.entities.map.values().map(|e| e.pos).chain([self.player.pos]);
                    let client = client_chunk_facts(self.env.server_view, self.world.grid.len(), all);
                    let server = server.and_then(|r| r.sources).map(server_chunk_facts);
                    for (name, value) in client.into_iter().chain(server.into_iter().flatten()) {
                        c.fact(Group::Impactors, name, value);
                    }
                }
                "particle_render_stats" => c.fact(Group::Impactors, "Particles", white(self.particles.len())),
                "player_position" => {
                    // Force-loaded chunks of the server's level (singleplayer), none otherwise.
                    let forced = server.map_or(0, |r| r.forced);
                    for (name, value) in position_facts(&viewpoint, &self.dimension, forced) {
                        c.fact(Group::Position, name, value);
                    }
                }
                "player_section_position" => {
                    let [x, y, z] = block.map(|v| v & 15);
                    c.fact(Group::Position, "Section-Relative", white(format_args!("{x:02} {y:02} {z:02}")));
                }
                "player_speed" => c.fact(Group::Position, "Speed", speed_fact(viewpoint.speed)),
                "looking_at_block_state" | "looking_at_fluid_state" => {
                    let fluid = e.id == "looking_at_fluid_state";
                    let Some(pos) = self.debug_target(&viewpoint, fluid) else { continue };
                    let state = view.state(pos[0], pos[1], pos[2]);
                    let (group, facts) = if fluid {
                        let (name, properties) = fluid_state(&self.data, state);
                        let properties = properties.iter().map(|(k, v)| (*k, v.as_str()));
                        (Group::TargetedFluid, target_facts(pos, &name, properties))
                    } else {
                        let name = self.data.block_of(state).map_or("?", |b| b.name.as_str());
                        (Group::TargetedBlock, target_facts(pos, name, self.data.state_properties(state)))
                    };
                    for (name, value) in facts {
                        c.fact(group, name, value);
                    }
                }
                "looking_at_block_tags" | "looking_at_fluid_tags" => {
                    let fluid = e.id == "looking_at_fluid_tags";
                    let Some(pos) = self.debug_target(&viewpoint, fluid) else { continue };
                    let state = view.state(pos[0], pos[1], pos[2]);
                    let (group, reg, id) = if fluid {
                        let fluid = self.data.state(state).map_or(0, |s| i32::from(s.fluid));
                        (Group::TargetedFluid, "minecraft:fluid", fluid)
                    } else {
                        let block = self.data.state(state).map_or(-1, |s| i32::from(s.block));
                        (Group::TargetedBlock, "minecraft:block", block)
                    };
                    c.group(group).lines.extend(tag_lines(&self.debug.tags, reg, id));
                }
                "looking_at_entity" | "looking_at_entity_tags" => {
                    let crate::pick::Hit::Entity { id, .. } = hit else { continue };
                    let Some((ent, _)) = self.entities.aimed(id) else { continue };
                    if e.id == "looking_at_entity" {
                        let [x, y, z] = ent.pos.map(|v| white(jfix(v, 2)));
                        c.fact(Group::TargetedEntity, "Coordinates", format!("{x}, {y}, {z}"));
                        c.fact(Group::TargetedEntity, "Type", white(format_args!("minecraft:{}", ent.kind)));
                    } else {
                        let tags = tag_lines(&self.debug.tags, "minecraft:entity_type", ent.kind_id);
                        c.group(Group::TargetedEntity).lines.extend(tags);
                    }
                }
                "light_levels" => {
                    let (b, s) = view.light_pair(block[0], block[1], block[2]);
                    let light = format!("{} ({} sky, {} block)", white(b.max(s)), white(s), white(b));
                    c.fact(Group::Misc, "Light", light);
                }
                "heightmap" => {
                    let Some(col) = self.world.grid.get(block[0] >> 4, block[2] >> 4) else { continue };
                    let (h, my) = (self.world.height, self.world.min_y);
                    let client = [1, 4, 5].map(|k| heightmap_at(&col.heightmaps, k, block[0], block[2], h, my));
                    for (name, value) in heightmap_facts(client, server.and_then(|r| r.heightmaps)) {
                        c.fact(Group::Heightmap, name, value);
                    }
                }
                "local_difficulty" => {
                    if let Some(both) = server.and_then(|r| r.local_difficulty) {
                        let [effective, special] = [both.0, both.1].map(|v| white(jfix(f64::from(v), 2)));
                        c.fact(Group::Misc, "Local Difficulty", format!("{effective} // {special}"));
                    }
                }
                "entity_spawn_counts" => {
                    for (name, value) in server.and_then(|r| r.spawn).map(spawn_count_facts).into_iter().flatten() {
                        c.fact(Group::SpawnCounts, name, value);
                    }
                }
                "biome" => {
                    if block[1] >= self.world.min_y && block[1] < self.world.min_y + self.world.height {
                        let b = self.env.biome_at(&view, feet) as usize;
                        let name =
                            self.biome_names.get(b).map_or_else(|| format!("[unregistered {b}]"), Clone::clone);
                        c.fact(Group::Position, "Biome", white(name));
                    }
                }
                "day_count" => {
                    if let Some(tl) = self.world_types.timelines.iter().find(|t| t.name == "minecraft:day")
                        && tl.period > 0
                    {
                        let ticks = self.env.env.clocks.total_of(&tl.clock);
                        c.fact(Group::Misc, "Day", white(ticks.div_euclid(i64::from(tl.period))));
                    }
                }
                "sound_mood" => {
                    let (used, max) = self.audio.peek().map_or(([0; 2], [0; 2]), |a| a.channel_counts());
                    let [fixed, streamed] = [0, 1].map(|i| format!("{}/{}", white(used[i]), white(max[i])));
                    c.fact(Group::Misc, "Sounds", format!("{fixed} static + {streamed} streaming"));
                    let mood = jfix(f64::from(self.world_sounds.mood() * 100.0), 2);
                    c.fact(Group::Misc, "Mood", format!("{}%", white(mood)));
                }
                "sound_cache" => {
                    let (n, b) = self.audio.peek().map_or((0, 0), |a| (a.cache_len(), a.cache_bytes()));
                    let size = white((b as u64).div_ceil(MIB));
                    c.fact(Group::Misc, "Sound Cache", format!("{} buffers, {size} MiB", white(n)));
                }
                // Singleplayer only: values of the generator at the feet block, computed by the
                // integrated server when that block changes.
                "chunk_generation_stats" => {
                    for (name, value) in self.solo.iter().flat_map(|solo| solo.gen_debug(block)) {
                        c.fact(Group::ChunkGeneration, name, white(value));
                    }
                }
                "post_effects" => {
                    if let Some(ids) = effect_ids(&r.applied_effects, r.pack_effects.as_ref()) {
                        c.fact(Group::Misc, "Post Effects", white(ids));
                    }
                }
                _ => {}
            }
        }
        c.misc_last();
        if self.debug.overlay() {
            let lang = &r.gui.lang;
            let st = |b: bool| if b { "visible" } else { "hidden" };
            let k = |a: &str| keybind(o, lang, a);
            let solo = self.solo.is_some();
            let [pie, frames, network] = self.debug.charts.map(st);
            c.group(Group::Help).lines.extend([
                format!(
                    "Debug charts: {} Profiler {pie}; {} {} {frames};",
                    k("profilingChart"),
                    k("fpsCharts"),
                    if solo { "fps + tps" } else { "fps" },
                ),
                format!(
                    "{} {} {network}; {} Lightmap {}",
                    k("networkCharts"),
                    if solo { "Ping" } else { "Bandwidth + Ping" },
                    k("lightmapTexture"),
                    st(self.debug.is_on("lightmap_texture"))
                ),
                format!("To edit: press {}", k("debugOptions")),
            ]);
        }
        self.debug.collector = c;
        true
    }

    /// Columns within `radius` chunks of the eyes, for the map of the sections.
    fn section_map(&self, r: &crate::render::Renderer, radius: i32) -> groups::SectionMap {
        let eye = self.debug_viewpoint().eye.map(|v| (v.floor() as i32) >> 4);
        let around = |c: i32| c - radius..=c + radius;
        let columns = around(eye[0]).flat_map(|x| around(eye[2]).map(move |z| (x, z)));
        let cell = |(x, z): (i32, i32)| {
            let to_mesh = self.world.dirty.contains_key(&(x, z)) || self.world.meshes.in_progress((x, z));
            let color = section_color(r.draws_column((x, z)), to_mesh, self.world.grid.get(x, z).is_some());
            (color, r.sections_in_view(x, z).is_some_and(|sections| !sections.is_empty()))
        };
        groups::SectionMap { radius, cells: columns.map(cell).collect() }
    }

    /// What the F3 entries are measured on: the entity the camera follows (`set_camera`), taken
    /// as the camera rendering takes it, otherwise the player.
    fn debug_viewpoint(&self) -> DebugViewpoint {
        match self.camera_entity().zip(self.camera_eye_height()) {
            Some((e, eye_height)) => {
                let (feet, prev_feet) = (self.followed_feet(e, 1.0), self.followed_feet(e, 0.0));
                DebugViewpoint::new(feet, prev_feet, (e.yaw, e.pitch), e.view_rotation(0.0), eye_height)
            }
            None => {
                let rotation = (self.yaw, self.pitch);
                // The mouse turns the view at once; only a boat turns it over the tick.
                let look = (self.yaw - self.riding.turn, self.pitch);
                DebugViewpoint::new(self.player.pos, self.prev_pos, rotation, look, self.player.eye_height())
            }
        }
    }

    /// Block (or fluid) targeted at 20 blocks from the viewpoint's eyes (§ 3.10).
    fn debug_target(&self, viewpoint: &DebugViewpoint, fluid: bool) -> Option<[i32; 3]> {
        let view =
            crate::environ::WorldView { grid: &self.world.grid, min_y: self.world.min_y, height: self.world.height };
        let eye = viewpoint.eye;
        let dir = rc_physics::view_vector(viewpoint.look.1, viewpoint.look.0);
        let to = [eye[0] + dir[0] * 20.0, eye[1] + dir[1] * 20.0, eye[2] + dir[2] * 20.0];
        let data = &self.data;
        // Outline shape seen by the camera entity (held item, block offset), like the aiming.
        let (full, held) = (self.act.full_shape, self.aiming_item());
        let lids = self.block_entities.raised_lids();
        let shape = |x: i32, y: i32, z: i32| -> crate::pick::Shape<'_> {
            crate::grid_world::aimed_boxes(data, lids, full, held, view.state(x, y, z), [x, y, z])
        };
        let hit = if fluid {
            // Fluid entries: also the fluid's own shape, as high as the fluid (full under the
            // same fluid), the nearer of the two counting in each block.
            let fluids = &self.phys.fluids;
            let height = |x: i32, y: i32, z: i32| {
                let s = view.state(x, y, z);
                (fluids.fluid(s) != rc_physics::Fluid::None)
                    .then(|| f64::from(fluids.height_at(s, view.state(x, y + 1, z))))
            };
            crate::pick::clip_blocks_fluid(eye, to, &shape, &height)
        } else {
            crate::pick::clip_blocks(eye, to, &shape)
        };
        match hit {
            Some(crate::pick::Hit::Block { pos, .. }) => Some(pos),
            _ => None,
        }
    }
}

/// Fluid state of a block state: id and properties (`source`, `level`).
fn fluid_state(data: &rc_data::VersionData, state: u32) -> (String, Vec<(&'static str, String)>) {
    let Some(s) = data.state(state).filter(|s| s.fluid != 0) else { return ("minecraft:empty".into(), Vec::new()) };
    let name = data.fluids.get(usize::from(s.fluid)).cloned().unwrap_or_else(|| "?".into());
    // A block that holds water (or grows in it) holds a source, whatever its own `level` is.
    let property = |name| data.state_properties(state).find(|p| p.0 == name).map(|p| p.1);
    let source = property("waterlogged").is_some() || property("level").is_none_or(|level| level == "0");
    (name, vec![("source", source.to_string()), ("level", s.fluid_amount.to_string())])
}

/// `#tag` lines of an id in a received tag registry.
fn tag_lines(tags: &rc_packets::play::Tags, registry: &str, id: i32) -> Vec<String> {
    let mut out = Vec::new();
    if let Some((_, list)) = tags.iter().find(|t| t.0 == registry) {
        for (name, ids) in list {
            if ids.contains(&id) {
                out.push(format!("#{name}"));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Facts without the marks of their colours.
    fn shown<K: Into<String>>(facts: impl IntoIterator<Item = (K, String)>) -> Vec<(String, String)> {
        facts.into_iter().map(|(name, value)| (name.into(), groups::unmarked(&value))).collect()
    }

    /// F3 measured on a followed entity: its coordinates, block, chunk and region, facing (yaw 90 is
    /// west), speed over the tick and eyes for the targeting.
    #[test]
    fn viewpoint_lines_describe_the_given_entity() {
        let vp = DebugViewpoint::new([-20.25, 70.5, 33.75], [-20.25, 70.0, 33.75], (90.0, -12.5), (80.0, -10.0), 1.5);
        assert_eq!(vp.block(), [-21, 70, 33]);
        // Targeting: from the previous tick, eyes and view alike.
        assert_eq!((vp.eye, vp.look), ([-20.25, 71.5, 33.75], (80.0, -10.0)));
        let facts = position_facts(&vp, "minecraft:overworld", 2);
        let expected = [
            ("XYZ", "-20.250 / 70.50000 / 33.750"),
            ("Block", "-21 70 33"),
            ("Chunk", "-2 4 2 [30 2 in r.-1.0.mca]"),
            ("Facing", "west (Towards negative X) (90.0 / -12.5)"),
            ("Dimension", "minecraft:overworld"),
            ("Forced Chunks", "2"),
        ];
        assert_eq!(shown(facts), expected.map(|(name, value)| (name.to_owned(), value.to_owned())));
        assert_eq!(position_facts(&vp, "minecraft:overworld", 0).len(), 5, "no chunk forced: no fact");
        assert_eq!(groups::unmarked(&speed_fact(vp.speed)), "0.500 blocks/tick");
    }

    #[test]
    fn entries_sorted() {
        assert!(ENTRIES.windows(2).all(|w| w[0].id < w[1].id));
        assert_eq!(index("minecraft:fps"), Some(ENTRIES.iter().position(|e| e.id == "fps").unwrap()));
    }

    #[test]
    fn toggle_table() {
        let mut d = DebugScreen::new(None);
        let i = index("entity_hitboxes").unwrap();
        assert_eq!(d.status_of(i), Status::Never);
        assert!(d.toggle("entity_hitboxes"));
        assert_eq!(d.status_of(i), Status::AlwaysOn);
        assert!(!d.toggle("entity_hitboxes"));
        d.set_overlay(true);
        assert!(d.toggle("entity_hitboxes"));
        assert_eq!(d.status_of(i), Status::InOverlay);
        assert!(d.profile.is_none());
    }

    #[test]
    fn profile_json_round_trip() {
        let mut d = DebugScreen::new(None);
        assert_eq!(d.to_json(), format!(r#"{{"DataVersion":{},"profile":"default"}}"#, rc_data::game::DATA_VERSION));
        d.set_status(index("fps").unwrap(), Status::AlwaysOn);
        let j = d.to_json();
        let mut e = DebugScreen::new(None);
        assert!(e.parse(&j));
        assert_eq!(e.status_of(index("fps").unwrap()), Status::AlwaysOn);
        assert!(e.is_on("fps"));
        assert!(!e.parse("{"));
    }

    /// F3+4 sets the entry of the light map: in the overlay, which opens, or never. The two bottom
    /// charts exclude each other and leave it alone.
    #[test]
    fn the_light_map_is_an_entry() {
        let mut d = DebugScreen::new(None);
        let i = index("lightmap_texture").unwrap();
        d.toggle_lightmap();
        assert!(d.overlay() && d.is_on("lightmap_texture"));
        assert_eq!((d.status_of(i), d.profile), (Status::InOverlay, None));
        d.toggle_chart(Chart::Fps);
        d.toggle_chart(Chart::Network);
        assert_eq!((d.charts, d.is_on("lightmap_texture")), ([false, false, true], true));
        d.toggle_lightmap();
        assert_eq!((d.status_of(i), d.overlay()), (Status::Never, true));
        // Overlay closed: the entry is not on, so the key shows it again.
        d.toggle_lightmap();
        d.set_overlay(false);
        d.toggle_lightmap();
        assert!(d.overlay() && d.is_on("lightmap_texture"));
    }

    /// Colour of the columns on the map of the sections: what is drawn wins over the mesh to come,
    /// which wins over a chunk not received.
    #[test]
    fn section_map_colours() {
        assert_eq!(section_color(true, true, true), 0xFF00_FF00);
        assert_eq!(section_color(false, true, false), 0xFFFF_FF00);
        assert_eq!(section_color(false, false, false), 0xFFFF_0000);
        assert_eq!(section_color(false, false, true), 0xFF00_0000);
    }

    /// Targeted block: place, id, then its properties, the true ones green and the false ones red.
    #[test]
    fn targeted_block_facts() {
        let properties = [("facing", "north"), ("lit", "true"), ("open", "false")];
        let facts = target_facts([1, -2, 3], "minecraft:furnace", properties.into_iter());
        let expected = [
            ("Coordinates", format!("{}, {}, {}", white(1), white(-2), white(3))),
            ("Type", white("minecraft:furnace")),
            ("facing", white("north")),
            ("lit", green("true")),
            ("open", red("false")),
        ];
        assert_eq!(facts, expected.map(|(name, value)| (name.to_owned(), value)));
    }

    /// Targeted fluid: a source, a thinner one, a falling one (as thick as a source, but no source),
    /// the water held by a block that has a `level` of its own, no fluid.
    #[test]
    fn targeted_fluid_properties() {
        let d = rc_testdata::version_data().expect("version data missing (extraction)");
        let fluid = |block: &str, properties: &[(&str, &str)]| {
            let state = crate::block_anim::tests::state_of(&d, block, properties);
            let (name, values) = fluid_state(&d, state);
            values.into_iter().fold(name, |all, (property, value)| format!("{all} {property}={value}"))
        };
        assert_eq!(fluid("minecraft:water", &[("level", "0")]), "minecraft:water source=true level=8");
        assert_eq!(fluid("minecraft:lava", &[("level", "2")]), "minecraft:lava source=false level=6");
        assert_eq!(fluid("minecraft:water", &[("level", "8")]), "minecraft:water source=false level=8");
        let light = [("level", "7"), ("waterlogged", "true")];
        assert_eq!(fluid("minecraft:light", &light), "minecraft:water source=true level=8");
        assert_eq!(fluid("minecraft:stone", &[]), "minecraft:empty");
    }

    /// "Server" fact: tick time and aim of the integrated one, brand of another, and what the ticks
    /// do when they do not simply run.
    #[test]
    fn server_facts() {
        let tick = |took: &str, aim: &str| Some((took.to_owned(), aim.to_owned()));
        let shown = |fact: String| groups::unmarked(&fact);
        assert_eq!(shown(server_fact(tick("3.4", "50.0"), "", "")), "Integrated @ 3.4/50.0 ms");
        assert_eq!(shown(server_fact(tick("3.4", "-"), "", "sprinting")), "Integrated @ 3.4/- ms (sprinting)");
        assert_eq!(shown(server_fact(None, "vanilla", "frozen")), "\"vanilla\" (frozen)");
    }

    #[test]
    fn heightmap_decode() {
        // Height 384: 9 bits, 7 values per long; cell (1, 0) = 70 → first free y = 70 − 64 = 6,
        // shown as the highest block taken: 5.
        let maps = vec![(1, vec![70i64 << 9].into_boxed_slice())];
        assert_eq!(heightmap_at(&maps, 1, 1, 0, 384, -64), Some(5));
    }

    /// Entry absent from the map (default profile, never toggled): the quick toggle shows it
    /// always, overlay open or not; once turned off, "never" is written and the next toggle
    /// with the overlay open gives "in overlay".
    #[test]
    fn toggle_of_an_entry_without_status() {
        let mut d = DebugScreen::new(None);
        d.set_overlay(true);
        let i = index("chunk_borders").unwrap();
        assert!(d.toggle("chunk_borders"));
        assert_eq!(d.status_of(i), Status::AlwaysOn, "absent: always on even with the overlay");
        assert!(!d.toggle("chunk_borders"));
        assert!(d.to_json().contains(r#""minecraft:chunk_borders":"never""#), "{}", d.to_json());
        let mut e = DebugScreen::new(None);
        assert!(e.parse(&d.to_json()));
        e.set_overlay(true);
        assert!(e.toggle("chunk_borders"));
        assert_eq!(e.status_of(i), Status::InOverlay, "explicit never kept by the file");
    }

    /// Facts fed by the integrated server, and the effective frame limit after "T:".
    #[test]
    fn server_and_fps_lines() {
        let names =
            ["(WG) Surface", "Surface", "(WG) Ocean Floor", "Ocean Floor", "Motion", "Motion (w/o Leaves)"];
        let heights = |server, expected: [&str; 6]| {
            let facts = heightmap_facts([Some(63), Some(63), None], server);
            assert_eq!(shown(facts), std::array::from_fn::<_, 6, _>(|i| (names[i].to_owned(), expected[i].to_owned())));
        };
        heights(None, ["", "63", "", "", "63", "?"]);
        heights(Some([63, 60, 64, 62]), ["63", "63", "60", "60", "63 (client), 64 (server)", "? (client), 62 (server)"]);
        let counts = shown(spawn_count_facts((289, [3, 1, 2, 0, 0, 4, 5])));
        let expected = [
            ("Chunks", 289),
            ("Monsters", 3),
            ("Creatures", 1),
            ("Ambients", 2),
            ("Axolotls", 0),
            ("UG Water Creatures", 0),
            ("Water Creatures", 4),
            ("Water Ambients", 5),
            ("Misc", 0),
        ];
        assert_eq!(counts, expected.map(|(name, n)| (name.to_owned(), n.to_string())));
        // Menus outside a world: 60 whatever the setting.
        let limiter = crate::video::FrameLimiter::default();
        let input = crate::video::LimitIn {
            max_fps: 120,
            afk_limit: true,
            minimized: false,
            in_world: false,
        };
        assert_eq!(fps_line(59, limiter.limit(&input), " (fifo)", "60"), "59 fps T: 60 (fifo) @60Hz");
        assert_eq!(fps_line(400, crate::video::UNLIMITED, "", "144"), "400 fps T: inf @144Hz");
    }

    /// Micro-bench: the game's rounding for the ten reals of an open F3 screen (XYZ, facing,
    /// speed, tick times, packets, pixel density), against Rust's own `{:.N}`.
    #[test]
    #[ignore = "micro-bench"]
    fn bench_java_rounding() {
        let vals = [123.456_789, 64.0, -987.654_321, 22.25, -45.5, 0.125, 50.0, 2.5, 0.75, 1.25];
        let places = [3, 5, 3, 1, 1, 3, 1, 0, 0, 2];
        let n = 200_000u32;
        let mut len = 0;
        for pass in 0..2 {
            let t = Instant::now();
            for _ in 0..n {
                for (v, p) in vals.iter().zip(places) {
                    len += jfix(std::hint::black_box(*v), p).len();
                }
            }
            let java = t.elapsed().as_nanos() as f64 / f64::from(n);
            let t = Instant::now();
            for _ in 0..n {
                for (v, p) in vals.iter().zip(places) {
                    len += format!("{:.*}", p, std::hint::black_box(*v)).len();
                }
            }
            let rust = t.elapsed().as_nanos() as f64 / f64::from(n);
            eprintln!("pass {pass}: 10 reals per frame: game rounding {java:.0} ns, Rust {{:.N}} {rust:.0} ns ({len})");
        }
    }
}
