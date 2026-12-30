//! F3 debug screen (`docs/specs/debug-f3.md`): entries and statuses, profiles,
//! `debug-profile.json`, line collection, two-column layout, drawing.
//!
//! Cost: nothing is collected or drawn while no text entry is active (F3 closed,
//! default profile). Open: about thirty lines formatted per frame; the formatting
//! (styled characters, width) is redone only for the lines that changed.

use hashbrown::HashSet;
use std::path::PathBuf;
use std::time::Instant;

use rc_text::StyledChar;

use crate::gui::Gui;
// The game's `%.Nf` (half up on the shortest digits), for every real of the lines.
use crate::tech_blocks::java_fixed as jfix;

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
    w("chunk_render_stats", true),
    r("chunk_section_octree"),
    r("chunk_section_paths"),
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
    w("local_difficulty", false),
    w("looking_at_block_state", false),
    w("looking_at_block_tags", false),
    // Without a world, these two still make their group, empty: it counts in the columns.
    t("looking_at_entity", false),
    t("looking_at_entity_tags", false),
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

/// Charts: pie chart (F3+1), frames (2), network (3), light map (4).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Chart {
    Profiler = 0,
    Fps = 1,
    Network = 2,
    Lightmap = 3,
}

/// Lines collected for a frame (empty string: empty row).
#[derive(Default)]
pub struct Collector {
    left: Vec<String>,
    right: Vec<String>,
    normal: Vec<String>,
    groups: Vec<(&'static str, Vec<String>)>,
}

impl Collector {
    fn clear(&mut self) {
        self.left.clear();
        self.right.clear();
        self.normal.clear();
        self.groups.clear();
    }

    /// Priority line: on the left as long as the left is not longer.
    pub fn priority(&mut self, s: String) {
        if self.left.len() > self.right.len() {
            self.right.push(s);
        } else {
            self.left.push(s);
        }
    }

    pub fn line(&mut self, s: String) {
        self.normal.push(s);
    }

    /// Named group (created empty if needed, order of first appearance).
    pub fn group(&mut self, name: &'static str) -> &mut Vec<String> {
        let i = match self.groups.iter().position(|g| g.0 == name) {
            Some(i) => i,
            None => {
                self.groups.push((name, Vec::new()));
                self.groups.len() - 1
            }
        };
        &mut self.groups[i].1
    }

    /// Assembly of the columns (§ 2.3), footer not included.
    fn assemble(&mut self) {
        if !self.left.is_empty() {
            self.left.push(String::new());
        }
        if !self.right.is_empty() {
            self.right.push(String::new());
        }
        if !self.normal.is_empty() {
            let n = self.normal.len();
            let mid = n.div_ceil(2);
            let rest = self.normal.split_off(mid);
            self.left.append(&mut self.normal);
            self.left.push(String::new());
            let any = !rest.is_empty();
            self.right.extend(rest);
            if any {
                self.right.push(String::new());
            }
        }
        let g = self.groups.len();
        let mid = g.div_ceil(2);
        for (i, (_, lines)) in self.groups.drain(..).enumerate() {
            if lines.is_empty() {
                continue;
            }
            let col = if i < mid { &mut self.left } else { &mut self.right };
            col.extend(lines);
            col.push(String::new());
        }
    }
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

/// Formatted line kept from one frame to the next.
struct CachedLine {
    text: String,
    chars: Vec<StyledChar>,
    width: f32,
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
    pub charts: [bool; 4],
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
    cache: [Vec<CachedLine>; 2],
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
    /// Chunks of the integrated server around the player, for the frame's map
    /// (`visualize_chunks_on_server`).
    pub chunk_map: Option<std::sync::Arc<rc_sim::debug_chunks::ChunkView>>,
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
            charts: [false; 4],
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
            cache: [Vec::new(), Vec::new()],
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
            chunk_map: None,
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
        self.chunk_map = None;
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

    /// Toggle of a chart (§ 6.3): overlay hidden → forces the display; frames, network and
    /// light map are mutually exclusive.
    pub fn toggle_chart(&mut self, c: Chart) {
        let i = c as usize;
        self.charts[i] = !self.overlay || !self.charts[i];
        if self.charts[i] {
            self.set_overlay(true);
            if c != Chart::Profiler {
                for o in [Chart::Fps, Chart::Network, Chart::Lightmap] {
                    if o != c {
                        self.charts[o as usize] = false;
                    }
                }
            }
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

    /// `memory` or `detailed_memory` lines (§ 3.4, native sources § 9).
    fn memory_lines(
        &mut self,
        c: &mut Collector,
        detailed: bool,
        now: Instant,
        gpu: impl FnOnce() -> Option<(u64, u64)>,
    ) {
        self.refresh_slow(now, gpu);
        let s = self.slow;
        let max = s.total.max(1);
        if detailed {
            let g = c.group("memory");
            g.push(format!(
                "Memory (heap): i={:03}MiB u={:03}MiB c={:03}MiB m={:03}MiB",
                0,
                s.working_set / MIB,
                s.commit / MIB,
                s.total / MIB
            ));
            g.push(format!(
                "Memory (non-heap): i={:03}MiB u={:03}MiB c={:03}MiB m={:03}MiB",
                0,
                s.gpu_allocated / MIB,
                s.gpu_reserved / MIB,
                0
            ));
        } else {
            self.refresh_alloc(now);
            let rate = self.alloc_rate / MIB;
            let g = c.group("memory");
            g.push(format!("Mem: {:2}% {:03}/{:03}MiB", s.working_set * 100 / max, s.working_set / MIB, s.total / MIB));
            g.push(format!("Allocation rate: {rate:03}MiB/s"));
            g.push(format!("Allocated: {:2}% {:03}MiB", s.commit * 100 / max, s.commit / MIB));
        }
    }

    /// Formatting of a line, taken from the previous frame if the text has not changed.
    fn styled<'a>(cache: &'a mut Vec<CachedLine>, i: usize, text: &str, gui: &Gui) -> &'a CachedLine {
        if cache.len() <= i {
            cache.resize_with(i + 1, || CachedLine { text: String::new(), chars: Vec::new(), width: 0.0 });
        }
        let c = &mut cache[i];
        if c.text != text || (c.chars.is_empty() && !text.is_empty()) {
            c.text.clear();
            c.text.push_str(text);
            c.chars = crate::gui::plain(text);
            c.width = rc_text::width(gui, &c.chars) as f32;
        }
        &cache[i]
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

    /// Drawing of the two columns (§ 2.5) in a layer above everything.
    pub fn draw(&mut self, gui: &mut Gui, q: &wgpu::Queue, window: (u32, u32), scale_option: i32, max_fps: i32) {
        let (pose, width, height) = Self::scale(gui, window, scale_option);
        gui.next_layer();
        let old_pose = gui.pose;
        gui.pose = pose;
        let cols = [std::mem::take(&mut self.collector.left), std::mem::take(&mut self.collector.right)];
        for (side, lines) in cols.iter().enumerate() {
            let cache = &mut self.cache[side];
            for (i, line) in lines.iter().enumerate() {
                if line.is_empty() {
                    continue;
                }
                let c = Self::styled(cache, i, line, gui);
                let x = if side == 0 { 2.0 } else { width - 2.0 - c.width };
                let y = 2.0 + 9.0 * i as f32;
                gui.fill(x - 1.0, y - 1.0, x + c.width + 1.0, y + 8.0, 0x9050_5050);
            }
            for (i, line) in lines.iter().enumerate() {
                if line.is_empty() {
                    continue;
                }
                let c = &cache[i];
                let x = if side == 0 { 2.0 } else { width - 2.0 - c.width };
                let y = 2.0 + 9.0 * i as f32;
                gui.text(q, &c.chars, x, y, 0xFFE0_E0E0, false, 0);
            }
        }
        let [left, right] = cols;
        self.collector.left = left;
        self.collector.right = right;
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

/// "Chunks[C]" line: cells of the chunk square of a server seeing `view` chunks, chunks `loaded`,
/// then the entities at `positions`, the local player among them ("E:"): how many, sections holding
/// some, chunks where they are active, that is every chunk loaded.
pub(crate) fn client_chunks_line(view: i32, loaded: usize, positions: impl Iterator<Item = [f64; 3]>) -> String {
    let side = 2 * (view.max(2) + 3) + 1;
    let (mut entities, mut sections) = (0, HashSet::new());
    for p in positions {
        entities += 1;
        sections.insert(p.map(|v| (v.floor() as i32) >> 4));
    }
    format!("Chunks[C] W: {}, {loaded} E: {entities},{},{loaded}", side * side, sections.len())
}

/// "Chunks[S]" line: chunks held by the integrated server, then its entities ("E:"): known ids,
/// visible ones, sections holding some, chunks whose entities are loaded, chunks with a visibility,
/// loads received, chunks to unload.
pub(crate) fn server_chunks_line([chunks, entities @ ..]: [usize; 8]) -> String {
    format!("Chunks[S] W: {chunks} E: {}", entities.map(|n| n.to_string()).join(","))
}

/// "Post" line: screen effects of the last frame drawn, in their order; none without an effect.
pub(crate) fn post_line(
    effects: &[crate::post_fx::Effect],
    packs: Option<&crate::pack_shaders::post_chain::PackEffects>,
) -> Option<String> {
    let ids: Vec<&str> = effects.iter().map(|e| e.id(packs)).collect();
    (!ids.is_empty()).then(|| format!("Post: {}", ids.join(", ")))
}

/// "SH" line: server maps S, O, M, ML; "??" while the server chunk is not loaded (multiplayer:
/// always).
fn server_heightmaps_line(maps: Option<[i32; 4]>) -> String {
    match maps {
        Some([s, o, m, ml]) => format!("SH S: {s} O: {o} M: {m} ML: {ml}"),
        None => "SH S: ?? O: ?? M: ?? ML: ??".into(),
    }
}

/// "SC" line: spawn chunks, then mobs per category with the game's abbreviations ("misc" last,
/// never counted).
fn spawn_counts_line((chunks, counts): (i32, [i32; 7])) -> String {
    let mut s = format!("SC: {chunks}");
    for (abbr, n) in ["MO", "C", "AM", "AX", "UWC", "WC", "WA"].iter().zip(counts) {
        s += &format!(", {abbr}: {n}");
    }
    s + ", MI: 0"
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

/// "position" group: coordinates, block, chunk and region file, facing, dimension and its
/// force-loaded chunks.
fn position_lines(viewpoint: &DebugViewpoint, dimension: &str, forced: usize) -> Vec<String> {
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
    vec![
        format!("XYZ: {} / {} / {}", jfix(feet[0], 3), jfix(feet[1], 5), jfix(feet[2], 3)),
        format!("Block: {} {} {}", block[0], block[1], block[2]),
        format!("Chunk: {cx} {} {cz} [{} {} in r.{}.{}.mca]", block[1] >> 4, cx & 31, cz & 31, cx >> 5, cz >> 5),
        format!(
            "Facing: {name} ({text}) ({} / {})",
            jfix(f64::from(wrap_degrees(viewpoint.yaw)), 1),
            jfix(f64::from(wrap_degrees(viewpoint.pitch)), 1)
        ),
        format!("{dimension} FC: {forced}"),
    ]
}

fn speed_line(d: [f64; 3]) -> String {
    let s = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    format!("Speed: {} blocks/tick", jfix(s, 3))
}

impl crate::App {
    /// A world is there for the F3 screen: neither the screens outside a world nor a
    /// reconfiguration asked by the server, which has already let go of it.
    pub(crate) fn debug_in_world(&self) -> bool {
        self.front.in_world && !self.front.is_reconfiguring()
    }

    /// Collection of the frame's lines (§ 2.2, § 3) in `self.debug.collector`; returns true if
    /// drawing is needed. Nothing is done without an active entry (text or not).
    pub(crate) fn debug_collect(&mut self, hit: crate::pick::Hit) -> bool {
        let now = Instant::now();
        if !self.debug.any_active() || !self.f3_drawn() {
            return false;
        }
        let in_world = self.debug_in_world();
        // Integrated server: footer labels and bandwidth chart (§ 7).
        self.debug.logs.local = self.solo.is_some();
        self.debug.logs.connected = in_world;
        self.debug.chunk_map = self.debug_chunk_map(in_world);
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
                    let run = if t.steps > 0 {
                        " (frozen - stepping)"
                    } else if t.frozen {
                        " (frozen)"
                    } else {
                        ""
                    };
                    let (tx, rx) = (jfix(f64::from(self.debug.tx_avg), 0), jfix(f64::from(self.debug.rx_avg), 0));
                    if self.solo.is_some() {
                        // Integrated server: smoothed tick duration (method) and target ("-" in sprint).
                        let mspt = 1000.0 / t.rate.max(1.0);
                        let smooth = jfix(f64::from(self.debug.logs.smoothed_tick_ms), 1);
                        let sprint = server.is_some_and(|r| r.sprinting);
                        let (run, target) =
                            if sprint { (" (sprinting)", "-".to_owned()) } else { (run, jfix(f64::from(mspt), 1)) };
                        c.line(format!("Integrated server @ {smooth}/{target} ms{run}, {tx} tx, {rx} rx"));
                    } else {
                        let brand = self.session.link.stats.brand().unwrap_or_else(|| "null".into());
                        c.line(format!("\"{brand}\" server{run}, {tx} tx, {rx} rx"));
                    }
                }
                "detailed_memory" | "memory" => {
                    self.debug.memory_lines(&mut c, e.id == "detailed_memory", now, report);
                }
                "system_specs" => {
                    let (info, gt) = (&r.adapter_info, &r.gpu_text);
                    let (pw, ph) = r.size();
                    let sf = r.window.scale_factor();
                    let (lw, lh) = ((f64::from(pw) / sf).round(), (f64::from(ph) / sf).round());
                    let cpu = self.debug.cpu().to_owned();
                    let g = c.group("system");
                    g.push(format!("Rust: {}", env!("RC_RUSTC_VERSION")));
                    g.push(format!("CPU: {cpu}"));
                    g.push(format!("Display: {pw}x{ph} ({})", gt.vendor));
                    // The game's density is single precision.
                    g.push(format!("Window: {lw}x{lh} ({}x pixel density)", jfix(f64::from(sf as f32), 2)));
                    g.push(format!("{}{}", info.name, device_type(info.device_type)));
                    g.push(format!("{} {}", gt.backend, gt.driver.lines().next().unwrap_or("")));
                }
                "gpu_utilization" => {
                    let p = self.debug.gpu_percent;
                    c.line(if p > 100.0 { "GPU: §c100%".into() } else { format!("GPU: {}%", p.round() as i64) });
                }
                "simple_performance_impactors" => {
                    let clouds = match o.s("renderClouds") {
                        "false" => "",
                        "fast" => "fast-clouds ",
                        _ => "fancy-clouds ",
                    };
                    let tr = if o.b("improvedTransparency") { "improved-transparency " } else { "" };
                    c.line(format!("{tr}{clouds}B: {}", o.i("biomeBlendRadius")));
                    let lang = &r.gui.lang;
                    let name = |k: &str| crate::widgets::tr(lang, &format!("options.textureFiltering.{k}"), &[]);
                    c.line(match o.i("textureFiltering") {
                        1 => format!("Filtering: {}", name("rgss")),
                        2 => {
                            format!("Filtering: {} {}x", name("anisotropic"), 1 << o.i("maxAnisotropyBit").clamp(0, 4))
                        }
                        _ => format!("Filtering: {}", name("none")),
                    });
                    c.line(format!(
                        "Terrain Rendering: {}",
                        if r.uses_indirect() { "multidrawindirect" } else { "naive" }
                    ));
                }
                "chunk_render_stats" => {
                    let sections = (self.world.height / 16).max(1) as usize;
                    let dist = o.i("renderDistance").min(self.env.server_view.max(2));
                    let free = rayon::current_num_threads().saturating_sub(self.in_flight);
                    c.line(format!(
                        "C: {}/{} {}D: {dist}, pC: {:03}, aB: {:02}",
                        r.drawn.0,
                        self.world.grid.len() * sections,
                        if r.occlusion { "(s) " } else { "" },
                        self.in_flight,
                        free
                    ));
                }
                "entity_render_stats" => {
                    let drawn = r.entities.as_ref().map_or(0, |e| e.drawn);
                    c.line(format!(
                        "E: {drawn}/{}, SD: {}",
                        self.entities.map.len() + 1,
                        self.debug.simulation_distance
                    ));
                }
                "chunk_source_stats" => {
                    let all = self.entities.map.values().map(|e| e.pos).chain([self.player.pos]);
                    c.line(client_chunks_line(self.env.server_view, self.world.grid.len(), all));
                    if let Some(counts) = server.and_then(|r| r.sources) {
                        c.line(server_chunks_line(counts));
                    }
                }
                "particle_render_stats" => c.line(format!("P: {}", self.particles.len())),
                "player_position" => {
                    // Force-loaded chunks of the server's level (singleplayer), none otherwise.
                    let forced = server.map_or(0, |r| r.forced);
                    c.group("position").extend(position_lines(&viewpoint, &self.dimension, forced));
                }
                "player_section_position" => {
                    let [x, y, z] = block.map(|v| v & 15);
                    c.group("position").push(format!("Section-relative: {x:02} {y:02} {z:02}"));
                }
                "player_speed" => c.group("position").push(speed_line(viewpoint.speed)),
                "looking_at_block_state" | "looking_at_fluid_state" => {
                    let fluid = e.id == "looking_at_fluid_state";
                    let group = if fluid { "looking_at_fluid" } else { "looking_at_block" };
                    let target = self.debug_target(&viewpoint, fluid);
                    let g = c.group(group);
                    let Some(pos) = target else { continue };
                    let state = view.state(pos[0], pos[1], pos[2]);
                    let what = if fluid { "Fluid" } else { "Block" };
                    g.push(format!("§nTargeted {what}: {}, {}, {}", pos[0], pos[1], pos[2]));
                    if fluid {
                        let (name, props) = fluid_state(&self.data, state);
                        g.push(name);
                        g.extend(props);
                    } else {
                        g.push(self.data.block_of(state).map_or_else(|| "?".into(), |b| b.name.clone()));
                        for (k, v) in self.data.state_properties(state) {
                            let color = match v {
                                "true" => "§a",
                                "false" => "§c",
                                _ => "",
                            };
                            g.push(format!("{k}: {color}{v}"));
                        }
                    }
                }
                "looking_at_block_tags" | "looking_at_fluid_tags" => {
                    let fluid = e.id == "looking_at_fluid_tags";
                    let group = if fluid { "looking_at_fluid" } else { "looking_at_block" };
                    let target = self.debug_target(&viewpoint, fluid);
                    let g = c.group(group);
                    let Some(pos) = target else { continue };
                    let state = view.state(pos[0], pos[1], pos[2]);
                    let (reg, id) = if fluid {
                        ("minecraft:fluid", self.data.state(state).map_or(0, |s| i32::from(s.fluid)))
                    } else {
                        ("minecraft:block", self.data.state(state).map_or(-1, |s| i32::from(s.block)))
                    };
                    g.extend(tag_lines(&self.debug.tags, reg, id));
                }
                "looking_at_entity" | "looking_at_entity_tags" => {
                    let g = c.group("looking_at_entity");
                    let crate::pick::Hit::Entity { id, .. } = hit else { continue };
                    let Some((ent, _)) = self.entities.aimed(id) else { continue };
                    if e.id == "looking_at_entity" {
                        g.push("§nTargeted Entity".into());
                        g.push(format!("minecraft:{}", ent.kind));
                    } else {
                        g.extend(tag_lines(&self.debug.tags, "minecraft:entity_type", ent.kind_id));
                    }
                }
                "light_levels" => {
                    let (b, s) = view.light_pair(block[0], block[1], block[2]);
                    c.group("light").push(format!("Client Light: {} ({s} sky, {b} block)", b.max(s)));
                }
                "heightmap" => {
                    let Some(col) = self.world.grid.get(block[0] >> 4, block[2] >> 4) else { continue };
                    let (h, my) = (self.world.height, self.world.min_y);
                    let v = |k: i32| {
                        heightmap_at(&col.heightmaps, k, block[0], block[2], h, my)
                            .map_or_else(|| "?".into(), |v| v.to_string())
                    };
                    let g = c.group("heightmaps");
                    g.push(format!("CH S: {} M: {} ML: {}", v(1), v(4), v(5)));
                    g.push(server_heightmaps_line(server.and_then(|r| r.heightmaps)));
                }
                "local_difficulty" => {
                    if let Some((eff, special)) = server.and_then(|r| r.local_difficulty) {
                        c.line(format!(
                            "Local Difficulty: {} // {}",
                            jfix(f64::from(eff), 2),
                            jfix(f64::from(special), 2)
                        ));
                    }
                }
                "entity_spawn_counts" => {
                    if let Some(census) = server.and_then(|r| r.spawn) {
                        c.line(spawn_counts_line(census));
                    }
                }
                "biome" => {
                    if block[1] >= self.world.min_y && block[1] < self.world.min_y + self.world.height {
                        let b = self.env.biome_full_at(&view, feet) as usize;
                        c.line(format!(
                            "Biome: {}",
                            self.biome_names.get(b).map_or_else(|| format!("[unregistered {b}]"), Clone::clone)
                        ));
                    }
                }
                "day_count" => {
                    if let Some(tl) = self.world_types.timelines.iter().find(|t| t.name == "minecraft:day")
                        && tl.period > 0
                    {
                        let ticks = self.env.env.clocks.total_of(&tl.clock);
                        c.line(format!("Day #{}", ticks.div_euclid(i64::from(tl.period))));
                    }
                }
                "sound_mood" => {
                    let ([n, s], [nmax, smax]) = self.audio.peek().map_or(([0; 2], [0; 2]), |a| a.channel_counts());
                    let mood = (self.world_sounds.mood() * 100.0).round() as i32;
                    c.line(format!("Sounds: {n}/{nmax} + {s}/{smax} (Mood {mood}%)"));
                }
                "sound_cache" => {
                    let (n, b) = self.audio.peek().map_or((0, 0), |a| (a.cache_len(), a.cache_bytes()));
                    c.line(format!("Sound cache: {n} buffers, {} MiB", (b as u64).div_ceil(MIB)));
                }
                // Singleplayer only: generator lines at the feet block, computed by the integrated
                // server when that block changes.
                "chunk_generation_stats" => {
                    if let Some(solo) = &self.solo {
                        c.group("chunk_generation").extend(solo.gen_debug(block));
                    }
                }
                "post_effects" => {
                    if let Some(line) = post_line(&r.applied_effects, r.pack_effects.as_ref()) {
                        c.line(line);
                    }
                }
                _ => {}
            }
        }
        c.assemble();
        if self.debug.overlay() {
            let lang = &r.gui.lang;
            let st = |b: bool| if b { "visible" } else { "hidden" };
            let k = |a: &str| keybind(o, lang, a);
            c.left.push(String::new());
            let solo = self.solo.is_some();
            c.left.push(format!(
                "Debug charts: {} Profiler {}; {} {} {};",
                k("profilingChart"),
                st(self.debug.charts[0]),
                k("fpsCharts"),
                if solo { "fps + tps" } else { "fps" },
                st(self.debug.charts[1])
            ));
            c.left.push(format!(
                "{} {} {}; {} Lightmap {}",
                k("networkCharts"),
                if solo { "Ping" } else { "Bandwidth + Ping" },
                st(self.debug.charts[2]),
                k("lightmapTexture"),
                st(self.debug.charts[3])
            ));
            c.left.push(format!("To edit: press {}", k("debugOptions")));
        }
        self.debug.collector = c;
        true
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

/// Fluid state of a block state: id and properties (`falling`, `level`).
fn fluid_state(data: &rc_data::VersionData, state: u32) -> (String, Vec<String>) {
    let Some(s) = data.state(state).filter(|s| s.fluid != 0) else { return ("minecraft:empty".into(), Vec::new()) };
    let name = data.fluids.get(usize::from(s.fluid)).cloned().unwrap_or_else(|| "?".into());
    let level = data.state_properties(state).find(|p| p.0 == "level").and_then(|p| p.1.parse::<i32>().ok());
    let falling = level.is_some_and(|l| l >= 8);
    let b = |v: bool| if v { "§atrue" } else { "§cfalse" };
    let mut props = vec![format!("falling: {}", b(falling))];
    if name.contains("flowing") {
        props.push(format!("level: {}", s.fluid_amount));
    }
    (name, props)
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

    /// F3 measured on a followed entity: its coordinates, block, chunk and region, facing (yaw 90 is
    /// west), speed over the tick and eyes for the targeting.
    #[test]
    fn viewpoint_lines_describe_the_given_entity() {
        let vp = DebugViewpoint::new([-20.25, 70.5, 33.75], [-20.25, 70.0, 33.75], (90.0, -12.5), (80.0, -10.0), 1.5);
        assert_eq!(vp.block(), [-21, 70, 33]);
        // Targeting: from the previous tick, eyes and view alike.
        assert_eq!((vp.eye, vp.look), ([-20.25, 71.5, 33.75], (80.0, -10.0)));
        let lines = position_lines(&vp, "minecraft:overworld", 2);
        assert_eq!(lines[0], "XYZ: -20.250 / 70.50000 / 33.750");
        assert_eq!(lines[1], "Block: -21 70 33");
        assert_eq!(lines[2], "Chunk: -2 4 2 [30 2 in r.-1.0.mca]");
        assert_eq!(lines[3], "Facing: west (Towards negative X) (90.0 / -12.5)");
        assert_eq!(lines[4], "minecraft:overworld FC: 2");
        assert_eq!(speed_line(vp.speed), "Speed: 0.500 blocks/tick");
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

    #[test]
    fn columns_example() {
        // § 2.6: priority ones alternated, normal ones cut in two, groups spread.
        let mut c = Collector::default();
        c.priority("fps".into());
        c.priority("version".into());
        c.group("memory").extend(["m1".to_string(), "m2".into(), "m3".into()]);
        c.group("position").push("p".into());
        c.line("a".into());
        c.line("b".into());
        c.line("c".into());
        c.group("system").push("s".into());
        c.line("tps".into());
        c.assemble();
        assert_eq!(c.left, ["fps", "", "a", "b", "", "m1", "m2", "m3", "", "p", ""]);
        assert_eq!(c.right, ["version", "", "c", "tps", "", "s", ""]);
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

    /// Lines fed by the integrated server, and the effective frame limit after "T:".
    #[test]
    fn server_and_fps_lines() {
        assert_eq!(server_heightmaps_line(None), "SH S: ?? O: ?? M: ?? ML: ??");
        assert_eq!(server_heightmaps_line(Some([63, 60, 63, 62])), "SH S: 63 O: 60 M: 63 ML: 62");
        assert_eq!(
            spawn_counts_line((289, [3, 1, 2, 0, 0, 4, 5])),
            "SC: 289, MO: 3, C: 1, AM: 2, AX: 0, UWC: 0, WC: 4, WA: 5, MI: 0"
        );
        // Menus outside a world: 60 whatever the setting.
        let limiter = crate::video::FrameLimiter::default();
        let input = crate::video::LimitIn {
            max_fps: 120,
            afk_limit: true,
            minimized: false,
            focused: true,
            exclusive_fullscreen: false,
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
