//! Miscellaneous game-side extras (`docs/specs/miscellaneous.md`): leashes, pickup,
//! screen effects (server and observed entity), projectile power, transient blocks,
//! experimental minecarts, disk alert, server data, subtitles.

use hashbrown::HashMap;
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use rc_client::misc::{Misc as Packet, MinecartStep};
use rc_mesh::wire::Sections;
use rc_proto_v777::entity::Meta;
use rc_text::StyledChar;

use crate::App;
use crate::entities::{Entities, Entity, Kind, rot_lerp};
use crate::kept_text::Kept;
use crate::post_fx::Effect;
use crate::servers::{IconUpdate, ServerList};

/// Flying copy of a picked-up entity (§ 2.3).
struct Pickup {
    /// Drawn like its entity; its position is the one of the last frame drawn.
    copy: Entity,
    from: [f64; 3],
    collector: i32,
    target: [f64; 3],
    target_o: [f64; 3],
    age: u32,
}

/// Transient block placed by a falling block (§ 5.5).
pub struct Transient {
    pub pos: [i32; 3],
    pub state: u32,
    born: Instant,
    /// Version of the block's column when the block landed, its own change included: a mesh started
    /// from this version or a later one holds the block.
    landed_at: u64,
}

/// Way of a minecart of a world with the improved minecarts experiment: queue of steps and batch in
/// progress (§ 5.6), kept in its entity.
#[derive(Clone, Default)]
pub(crate) struct Cart {
    queue: Vec<MinecartStep>,
    current: Vec<MinecartStep>,
    start: Option<MinecartStep>,
    remaining: i32,
    /// Sum of the batch's weights, in double precision like the game's.
    total: f64,
    /// Degrees it has turned while moving, and how many of them its rider's view has followed.
    turned: f32,
    followed: f32,
}

/// Starting point of a batch before the first one is set (the game's zero step).
const ZERO_STEP: MinecartStep = MinecartStep { pos: [0.0; 3], vel: [0.0; 3], yaw: 0.0, pitch: 0.0, weight: 0.0 };

#[derive(Default)]
pub struct Misc {
    /// Leashes: held entity → expected holder (resolved at draw time).
    pub leashes: HashMap<i32, i32>,
    pickups: Vec<Pickup>,
    pub transient: Vec<Transient>,
    /// Screen effects imposed by the server (order received).
    pub server_effects: Vec<String>,
    /// Effect of the observed entity, active (F4 toggles it), and camera state seen at the last frame.
    entity_effect: Option<Effect>,
    effect_on: bool,
    camera_seen: Option<(Option<i32>, bool)>,
    /// Received acceleration power of propelled projectiles.
    pub power: HashMap<i32, f64>,
    /// "Low disk space" notification: last (re)launch.
    disk_toast: Option<Instant>,
    disk_toast_text: Kept<ToastText>,
    pub subtitles: crate::subtitles::Subtitles,
    /// Server list entry of the current connection: (name, address).
    pub server: Option<(String, String)>,
    /// "Insecure server" notification already shown on this connection: kept across
    /// reconfiguration, reset to false on every new connection, transfer included (the game
    /// restarts from the connection cookie at false).
    pub unsecure_seen: bool,
}

/// Lines of the "low disk space" notification, wrapped at 200.
struct ToastText {
    titles: Vec<Vec<StyledChar>>,
    lines: Vec<Vec<StyledChar>>,
    widest: i32,
}

impl ToastText {
    fn new(gui: &crate::gui::Gui) -> ToastText {
        let wrapped = |key: &str| {
            let c = rc_text::Component::translate(key, vec![]);
            rc_text::wrap(gui, &rc_text::styled_chars(&rc_text::flatten(&c, &gui.lang)), 200.0)
        };
        let titles = wrapped("chunk.toast.lowDiskSpace");
        let lines = wrapped("chunk.toast.lowDiskSpace.description");
        let widest = titles.iter().chain(&lines).map(|l| rc_text::width(gui, l)).max().unwrap_or(0);
        ToastText { titles, lines, widest }
    }
}

/// Icons received in game, on their way to `servers.dat`: the last one of each server list entry
/// (name, address), and whether a thread is writing them. A server that sends its icon in a burst
/// costs one waiting icon and one thread, not a thread per packet.
#[derive(Default)]
struct WaitingIcons {
    icons: HashMap<(String, String), Vec<u8>>,
    writing: bool,
}

impl WaitingIcons {
    /// The icon replaces the one waiting for the same entry. True if a writer has to be started.
    fn put(&mut self, entry: (String, String), icon: Vec<u8>) -> bool {
        self.icons.insert(entry, icon);
        !std::mem::replace(&mut self.writing, true)
    }

    /// Icons for the writer to write now; none left: the writer stops, the next icon starts another.
    fn take(&mut self) -> HashMap<(String, String), Vec<u8>> {
        self.writing = !self.icons.is_empty();
        std::mem::take(&mut self.icons)
    }
}

/// The waiting icons, shared by the frame thread and the writer.
fn waiting_icons() -> MutexGuard<'static, WaitingIcons> {
    static WAITING: LazyLock<Mutex<WaitingIcons>> = LazyLock::new(Mutex::default);
    WAITING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Writes a received icon to `servers.dat` in a background task.
fn store_icon(entry: (String, String), icon: Vec<u8>) {
    let start_writer = waiting_icons().put(entry, icon);
    if start_writer && let Err(e) = std::thread::Builder::new().name("servers.dat".into()).spawn(write_waiting_icons) {
        eprintln!("servers.dat: {e}");
        waiting_icons().writing = false;
    }
}

fn write_waiting_icons() {
    let dir = crate::servers::game_dir();
    loop {
        let icons = waiting_icons().take();
        if icons.is_empty() {
            return;
        }
        let updates: Vec<IconUpdate<'_>> =
            icons.iter().map(|((name, ip), icon)| IconUpdate { name, ip, icon: Some(icon) }).collect();
        if let Err(e) = ServerList::update_icons(&dir, &updates) {
            eprintln!("servers.dat: {e}");
        }
    }
}

/// Entity by id, local player included.
pub fn entity(ents: &Entities, id: i32) -> Option<&Entity> {
    if id == ents.local && ents.me.is_some() { ents.me.as_ref() } else { ents.map.get(&id) }
}

fn attachable(e: &Entity) -> bool {
    e.class == Kind::Mob || e.kind.ends_with("_boat") || e.kind.ends_with("_raft")
}

/// Propelled projectiles (§ 5.4).
fn propelled(kind: &str) -> bool {
    matches!(
        kind,
        "fireball" | "small_fireball" | "dragon_fireball" | "wither_skull" | "wind_charge" | "breeze_wind_charge"
    )
}

/// Icon the game keeps: a PNG header (signature, `IHDR` of 13 bytes, known bit depth and colour
/// type) of at most 1024 × 1024. The picture is not decoded here, like the game: one that turns out
/// unreadable is dropped by the server list when it draws it. Sides are signed, only their upper
/// bound is checked; 16 bits per channel also asks for a size in bytes that fits an `int`.
pub fn valid_icon(png: &[u8]) -> bool {
    const START: [u8; 16] = *b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR";
    let Some(&[ref start @ .., w0, w1, w2, w3, h0, h1, h2, h3, depth, color]) = png.first_chunk::<26>() else {
        return false;
    };
    let (w, h) = (i32::from_be_bytes([w0, w1, w2, w3]), i32::from_be_bytes([h0, h1, h2, h3]));
    let fits = || i32::try_from((i64::from(w) * i64::from(h)).wrapping_mul(8)).is_ok();
    *start == START
        && matches!(depth, 1 | 2 | 4 | 8 | 16)
        && matches!(color, 0 | 2 | 3 | 4 | 6)
        && w <= 1024
        && h <= 1024
        && (depth != 16 || fits())
}

fn lerp3(t: f64, a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| a[i] + t * (b[i] - a[i]))
}

/// Flight duration of a pickup: 3 ticks; `RUSTCRAFT_PICKUPTICKS=<n>` lengthens it (check
/// on screen of the path, too brief for a capture).
fn pickup_life() -> u32 {
    static LIFE: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *LIFE.get_or_init(|| {
        rc_data::env_str!("RUSTCRAFT_PICKUPTICKS").and_then(|v| v.parse().ok()).filter(|&n| n > 0).unwrap_or(3)
    })
}

/// Middle of the body: (x, (y + eye y) / 2, z).
fn mid_body(e: &Entity, table: &[[f32; 4]]) -> [f64; 3] {
    let eye = f64::from(e.size(table).eye);
    [e.pos[0], e.pos[1] + eye / 2.0, e.pos[2]]
}

impl Misc {
    /// New world: everything that depends on entities is forgotten.
    pub fn reset_world(&mut self) {
        self.leashes.clear();
        self.pickups.clear();
        self.transient.clear();
        self.power.clear();
        self.camera_seen = None;
        self.entity_effect = None;
    }

    /// "Spectator shader effects" key (F4): toggles the active state without forgetting the effect.
    pub fn toggle_effect(&mut self) {
        if self.entity_effect.is_some() {
            self.effect_on = !self.effect_on;
        }
    }

    /// Screen effects (§ 6.2) written over `out`: server list, then active entity effect. `camera`:
    /// observed entity (other than the player), `kind`: its kind, `detached`: 3rd-person view.
    pub fn effects(&mut self, camera: Option<i32>, kind: Option<&str>, detached: bool, out: &mut Vec<Effect>) {
        if self.camera_seen != Some((camera, detached)) {
            self.camera_seen = Some((camera, detached));
            self.entity_effect = if detached { None } else { kind.and_then(Effect::for_camera) };
            self.effect_on = true;
        }
        out.clear();
        out.extend(self.server_effects.iter().filter_map(|id| Effect::from_id(id)));
        out.extend(self.entity_effect.filter(|_| self.effect_on));
    }

    /// Flying copies of the frame, moved to their interpolated position.
    pub fn pickup_copies(&mut self, pt: f32) -> impl Iterator<Item = &Entity> {
        for p in &mut self.pickups {
            let t = ((f64::from(p.age) + f64::from(pt)) / f64::from(pickup_life())).powi(2);
            let target = lerp3(f64::from(pt), p.target_o, p.target);
            let pos = lerp3(t, p.from, target);
            (p.copy.pos, p.copy.pos_o) = (pos, pos);
        }
        self.pickups.iter().map(|p| &p.copy)
    }

    /// Mesh accepted for `column`, launched at `version` of the column with the sections `remeshed`
    /// (from the bottom of the world, `min_y`): the transient blocks it holds are no longer drawn
    /// apart. A mesh launched before the block landed, or that took the block's section from the
    /// previous mesh, does not hold it: the block would vanish until the next one.
    pub fn column_meshed(&mut self, column: (i32, i32), version: u64, remeshed: Sections, min_y: i32) {
        self.transient.retain(|t| {
            let section = usize::try_from((t.pos[1] - min_y) >> 4);
            (t.pos[0] >> 4, t.pos[2] >> 4) != column
                || version < t.landed_at
                || !section.is_ok_and(|s| remeshed.contains(s))
        });
    }

    /// "Low disk space" notification (§ 5.7), without a notification manager: top
    /// right, no sliding.
    pub fn draw_toast(&mut self, gui: &mut crate::gui::Gui, queue: &wgpu::Queue, duration: f64) {
        let Some(at) = self.disk_toast else { return };
        if at.elapsed() > Duration::from_secs_f64(10.0 * duration) {
            self.disk_toast = None;
            return;
        }
        gui.next_layer();
        let ToastText { titles, lines, widest } = self.disk_toast_text.get(gui, true, ToastText::new);
        let w = ((*widest).max(160) + 30) as f32;
        let h = (20 + 12 * (titles.len().max(1) as i32 - 1) + 12 * lines.len().max(1) as i32) as f32;
        let x = gui.width.floor() - w;
        gui.sprite("toast/system", x, 0.0, w, h, 0xffff_ffff);
        let mut y = if lines.is_empty() { 12.0 } else { 7.0 };
        for t in titles {
            gui.text(queue, t, x + 18.0, y, 0xffff_ff00, false, 0);
            y += 12.0;
        }
        for l in lines {
            gui.text(queue, l, x + 18.0, y, 0xffff_ffff, false, 0);
            y += 12.0;
        }
    }
}

impl App {
    /// Packets of `rc_client::misc`.
    pub(crate) fn apply_misc(&mut self, d: Packet) {
        match d {
            Packet::Link { held, holder } => {
                // Only mobs, boats and rafts attach; detaching stays local.
                if self.entities.map.get(&held).is_some_and(attachable) {
                    if holder == 0 {
                        self.misc.leashes.remove(&held);
                    } else {
                        self.misc.leashes.insert(held, holder);
                    }
                }
            }
            Packet::Take { item, collector, amount } => self.on_take(item, collector, amount),
            Packet::PostEffects(list) => self.misc.server_effects = list,
            Packet::ProjectilePower { id, power } => {
                if self.entities.map.get(&id).is_some_and(|e| propelled(&e.kind)) {
                    self.misc.power.insert(id, power);
                }
            }
            Packet::TransientBlock { pos, state } => {
                let p = [pos.x, pos.y, pos.z];
                self.misc.transient.retain(|t| t.pos != p);
                let state = u32::try_from(state).unwrap_or(0);
                // The block's own change came just before and moved the version of its column.
                let landed_at = self.world.versions.get(&(p[0] >> 4, p[2] >> 4)).copied().unwrap_or(0);
                self.misc.transient.push(Transient { pos: p, state, born: Instant::now(), landed_at });
            }
            Packet::MinecartSteps { id, steps } => {
                if let Some(way) = self.entities.map.get_mut(&id).and_then(|e| e.way.as_mut()) {
                    way.receive(steps);
                }
            }
            Packet::LowDiskSpace => self.misc.disk_toast = Some(Instant::now()),
            Packet::ServerData { motd: _, icon } => {
                // MOTD kept by the in-memory entry only (nothing in game); valid icon written
                // to `servers.dat` in a background task.
                if let (Some(entry), Some(icon)) = (&self.misc.server, icon.filter(|i| valid_icon(i))) {
                    store_icon(entry.clone(), icon);
                }
            }
        }
    }

    /// `take_item_entity` (§ 2).
    fn on_take(&mut self, item: i32, collector: i32, amount: i32) {
        let Some(e) = self.entities.map.get(&item) else { return };
        if !e.meta_bool(4)
            && let Some(a) = self.audio.get()
        {
            let (r1, r2) = (self.world_random.f(), self.world_random.f());
            let (name, volume, pitch) = if e.kind == "experience_orb" {
                ("minecraft:entity.experience_orb.pickup", 0.1, (r1 - r2) * 0.35 + 0.9)
            } else {
                ("minecraft:entity.item.pickup", 0.2, (r1 - r2) * 1.4 + 2.0)
            };
            a.play(name, rc_audio::Category::Player, Some(e.pos), volume, pitch, None);
        }
        let table = self.renderer.as_ref().and_then(|r| r.entities.as_ref()).map_or(&[][..], |r| r.dims.as_slice());
        if let Some(c) = entity(&self.entities, collector) {
            // Frozen copy before the stack is reduced, no highlight outline.
            let mut copy = e.clone();
            if let Some(Meta::Byte(f)) = copy.meta.get(&0).cloned() {
                copy.meta.insert(0, Meta::Byte(f & !0x40));
            }
            let target = mid_body(c, table);
            self.misc.pickups.push(Pickup { copy, from: e.pos, collector, target, target_o: target, age: 0 });
        }
        let kind = e.kind.clone();
        match kind.as_str() {
            "item" => {
                let Some(e) = self.entities.map.get_mut(&item) else { return };
                let empty = match e.meta.get(&8).cloned() {
                    Some(Meta::Item(Some(mut stack))) => {
                        stack.count -= amount;
                        let empty = stack.count <= 0;
                        e.meta.insert(8, Meta::Item(Some(stack)));
                        empty
                    }
                    _ => true,
                };
                if empty {
                    self.entities.map.remove(&item);
                }
            }
            "experience_orb" => {}
            _ => {
                self.entities.map.remove(&item);
            }
        }
    }

    /// Client tick, after that of the entities.
    pub(crate) fn misc_tick(&mut self, runs: bool) {
        let table = self.renderer.as_ref().and_then(|r| r.entities.as_ref()).map_or(&[][..], |r| r.dims.as_slice());
        let ents = &mut self.entities;
        let d = &mut self.misc;
        // Leashes: held entities that have disappeared are forgotten.
        d.leashes.retain(|held, _| ents.map.contains_key(held));
        d.transient.retain(|t| t.born.elapsed() < Duration::from_secs(1));
        // Pickups: target re-read (memory of the previous tick), removed at age 3.
        for p in &mut d.pickups {
            p.age += 1;
            p.target_o = p.target;
            if let Some(c) = entity(ents, p.collector) {
                p.target = mid_body(c, table);
            }
        }
        d.pickups.retain(|p| p.age < pickup_life());
        if !runs {
            return;
        }
        // Propelled projectiles: received power kept for their tick (`projectile_sim.rs`).
        d.power.retain(|id, _| ents.map.contains_key(id));
    }
}

impl Cart {
    /// Steps received: they wait for the batch in progress to end.
    pub(crate) fn receive(&mut self, steps: Vec<MinecartStep>) {
        self.queue.extend(steps);
    }

    /// One tick of the cart, which stands as `here`: a batch of steps lasts 3 ticks, shared according
    /// to their weights. Where it goes, if it follows one.
    pub(crate) fn tick(&mut self, here: MinecartStep) -> Option<MinecartStep> {
        self.remaining -= 1;
        if self.remaining <= 0 {
            self.start = Some(here);
            self.current.clear();
            if !self.queue.is_empty() {
                std::mem::swap(&mut self.current, &mut self.queue);
                self.total = self.current.iter().map(|s| f64::from(s.weight)).sum();
                self.remaining = if self.total == 0.0 { 0 } else { 3 };
            }
        }
        self.at(1.0)
    }

    /// It turned by `degrees` during a tick in which it moved.
    pub(crate) fn turns(&mut self, degrees: f32) {
        self.turned = (self.turned + degrees) % 360.0;
    }

    /// The local player clicks to board it: the turns made so far are not its own.
    pub(crate) fn boarded(&mut self) {
        self.followed = self.turned;
    }

    /// Degrees the view of its rider turns by in a tick to follow it: half of what is left.
    pub(crate) fn turn_rider(&mut self) -> f32 {
        let followed = rot_lerp(0.5, self.followed, self.turned);
        followed - std::mem::replace(&mut self.followed, followed)
    }

    /// State interpolated by steps at fraction `pt`, like the game: the step where the weights
    /// reach the share of the batch due (the last one if none does), interpolated from the step
    /// just before it in the list, whatever its weight (the batch's start for the first one).
    pub(crate) fn at(&self, pt: f32) -> Option<MinecartStep> {
        let last = self.current.len().checked_sub(1)?;
        let alpha = (3.0 - self.remaining as f32 + pt) / 3.0;
        let goal = f64::from(alpha) * self.total;
        let (mut index, mut partial) = (last, 1.0f32);
        let mut count_up = 0.0f32;
        for (i, s) in self.current.iter().enumerate() {
            if s.weight <= 0.0 {
                continue;
            }
            count_up += s.weight;
            if f64::from(count_up) >= goal {
                let before = count_up - s.weight;
                (index, partial) = (i, ((goal - f64::from(before)) / f64::from(s.weight)) as f32);
                break;
            }
        }
        let previous = if index > 0 { self.current[index - 1] } else { self.start.unwrap_or(ZERO_STEP) };
        Some(lerp_step(partial, &previous, &self.current[index]))
    }
}

fn lerp_step(f: f32, a: &MinecartStep, b: &MinecartStep) -> MinecartStep {
    let t = f64::from(f);
    MinecartStep {
        pos: lerp3(t, a.pos, b.pos),
        vel: lerp3(t, a.vel, b.vel),
        yaw: rot_lerp(f, a.yaw, b.yaw),
        pitch: rot_lerp(f, a.pitch, b.pitch),
        weight: 0.0,
    }
}

/// Light (block, sky) at the block of an entity's eyes, the block light being the one its own drawing
/// uses (15 if it is burning, and the kinds that light themselves).
fn eye_light(e: &Entity, pt: f32, table: &[[f32; 4]], light: &dyn Fn(i32, i32, i32) -> (u8, u8)) -> (u8, u8) {
    let p = e.render_pos(pt);
    let y = p[1] + f64::from(e.size(table).eye);
    let (b, s) = light(p[0].floor() as i32, y.floor() as i32, p[2].floor() as i32);
    (crate::entity_render::block_light(e, b), s)
}

/// Vertices of the leash ropes of the frame, added to `out` (visible held entities: their box, that of
/// the holder or their union in the field of view — the union contains both).
#[allow(clippy::too_many_arguments)]
pub fn leash_vertices(
    d: &Misc,
    ents: &Entities,
    ctx: &crate::leash::Ctx<'_>,
    origin: [i32; 2],
    cam: [f64; 3],
    light: &dyn Fn(i32, i32, i32) -> (u8, u8),
    visible: &crate::render::FrameVisibility,
    out: &mut Vec<crate::leash::Vertex>,
) {
    for (&held, &holder) in &d.leashes {
        let (Some(e), Some(h)) = (ents.map.get(&held), entity(ents, holder)) else { continue };
        let (p, q) = (e.render_pos(ctx.pt), h.render_pos(ctx.pt));
        if (0..3).map(|i| (p[i] - cam[i]).powi(2)).sum::<f64>() > 128.0 * 128.0 {
            continue;
        }
        let (ew, eh, _) = crate::leash::size(e, ctx.table);
        let (hw, hh, _) = crate::leash::size(h, ctx.table);
        let rel = |v: f64, i: usize| match i {
            0 => (v - f64::from(origin[0])) as f32,
            2 => (v - f64::from(origin[1])) as f32,
            _ => v as f32,
        };
        let lo: [f32; 3] = std::array::from_fn(|i| {
            let (a, b) = if i == 1 { (p[1], q[1]) } else { (p[i] - ew / 2.0, q[i] - hw / 2.0) };
            rel(a.min(b), i)
        });
        let hi: [f32; 3] = std::array::from_fn(|i| {
            let (a, b) = if i == 1 { (p[1] + eh, q[1] + hh) } else { (p[i] + ew / 2.0, q[i] + hw / 2.0) };
            rel(a.max(b), i)
        });
        // Drawn with the leashed entity: the game's entity test, with the box of the rope.
        if !visible.entity_shown(false, lo, hi, e.pos.map(|v| v.floor() as i32)) {
            continue;
        }
        let lights = [eye_light(e, ctx.pt, ctx.table, light), eye_light(h, ctx.pt, ctx.table, light)];
        // Drawn with the leashed entity, along the way of the improved minecart it rides.
        let [x, y, z] = ents.way_offset(e, ctx.pt).unwrap_or_default();
        for mut rope in crate::leash::ropes(e, h, holder, ctx) {
            for end in [&mut rope.start, &mut rope.end] {
                *end = [end[0] + x, end[1] + y, end[2] + z];
            }
            crate::leash::geometry(&rope, lights, origin, out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Header rule of the game: a file cut before its bit depth and colour type, a depth or a colour
    /// type that does not exist, an `IHDR` of another length and a picture over 1024 are refused.
    #[test]
    fn icon_check() {
        let header = |w: i32, h: i32, depth: u8, color: u8| {
            let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
            png.extend_from_slice(&w.to_be_bytes());
            png.extend_from_slice(&h.to_be_bytes());
            png.extend_from_slice(&[depth, color, 0, 0, 0]);
            png
        };
        assert!(valid_icon(&header(64, 64, 8, 6)));
        assert!(valid_icon(&header(1024, 1024, 16, 2)));
        assert!(!valid_icon(&header(64, 64, 8, 6)[..24]), "cut after the sides");
        assert!(!valid_icon(&header(64, 64, 8, 6)[..25]), "cut before the colour type");
        assert!(!valid_icon(&header(1025, 64, 8, 6)));
        assert!(!valid_icon(&header(64, 1025, 8, 6)));
        assert!(!valid_icon(&header(64, 64, 3, 6)), "bit depth");
        assert!(!valid_icon(&header(64, 64, 8, 5)), "colour type");
        let mut long = header(64, 64, 8, 6);
        long[11] = 14;
        assert!(!valid_icon(&long), "header length");
        assert!(!valid_icon(b"GIF89a"));
        // Only the upper bound of the signed sides is checked, and the 16-bit size must fit an int.
        assert!(valid_icon(&header(-1, 64, 8, 6)));
        assert!(valid_icon(&header(-1, 64, 16, 6)));
        assert!(!valid_icon(&header(-1_000_000, 1000, 16, 6)));
    }

    /// A server that sends its icon again and again: one writer thread, and only the last icon of
    /// each entry waits. Once everything is written the next icon starts a writer again.
    #[test]
    fn a_burst_of_icons_waits_as_one_and_starts_one_writer() {
        let entry = |name: &str| (name.to_owned(), "icons.example".to_owned());
        let mut waiting = WaitingIcons::default();
        assert!(waiting.put(entry("a"), vec![0]));
        assert_eq!((1..200u8).filter(|&k| waiting.put(entry("a"), vec![k])).count(), 0, "threads started");
        assert!(!waiting.put(entry("b"), vec![7]));
        let mut icons: Vec<_> = waiting.take().into_iter().collect();
        icons.sort();
        assert_eq!(icons, [(entry("a"), vec![199]), (entry("b"), vec![7])]);
        // Still writing those two: the writer comes back for this one.
        assert!(!waiting.put(entry("a"), vec![200]));
        assert_eq!(waiting.take().len(), 1);
        assert!(waiting.take().is_empty());
        assert!(waiting.put(entry("a"), vec![201]), "the writer stopped");
    }

    /// A block that landed leaves the transient list only with a mesh that holds it: launched since
    /// its column took the block, and that meshed its section again.
    #[test]
    fn transient_block_stays_until_a_mesh_holds_it() {
        let landed = |pos: [i32; 3]| Transient { pos, state: 1, born: Instant::now(), landed_at: 10 };
        let only = |section: i32| {
            let mut s = Sections::default();
            s.insert(section);
            s
        };
        // y = 5 of a world whose bottom is -64: section 4.
        let mut d = Misc { transient: vec![landed([-3, 5, 40])], ..Misc::default() };
        let column = (-1, 2);
        d.column_meshed(column, 9, Sections::ALL, -64);
        d.column_meshed(column, 9, only(4), -64);
        assert_eq!(d.transient.len(), 1, "mesh launched before the block landed");
        d.column_meshed(column, 10, only(5), -64);
        assert_eq!(d.transient.len(), 1, "section taken from the previous mesh");
        d.column_meshed((0, 2), 11, Sections::ALL, -64);
        assert_eq!(d.transient.len(), 1, "another column");
        d.column_meshed(column, 10, only(4), -64);
        assert!(d.transient.is_empty(), "the mesh holds the block");
    }

    /// Flying copies: the position of the frame without copying the entity again (the same `Entity`
    /// is handed out on every frame).
    #[test]
    fn pickup_copies_move_without_being_cloned() {
        let copy = crate::debug_render::tests::test_entity("item");
        let (from, target_o, target) = ([1.0, 2.0, 3.0], [4.0, 5.0, 6.0], [4.5, 5.5, 6.5]);
        let pickup = Pickup { copy, from, collector: 7, target, target_o, age: 1 };
        let mut d = Misc { pickups: vec![pickup], ..Misc::default() };
        let mut places = Vec::new();
        for pt in [0.25f32, 0.75] {
            let t = ((1.0 + f64::from(pt)) / f64::from(pickup_life())).powi(2);
            let want = lerp3(t, from, lerp3(f64::from(pt), target_o, target));
            for e in d.pickup_copies(pt) {
                assert_eq!((e.pos, e.render_pos(pt)), (want, want));
                places.push((std::ptr::from_ref(e), e.kind.as_ptr()));
            }
        }
        assert_eq!(places.len(), 2);
        assert_eq!(places[0], places[1]);
    }

    /// Screen effects: server list in its order then the observed entity's, in the list handed in,
    /// whose storage is kept from one frame to the next.
    #[test]
    fn effects_fill_the_same_list_every_frame() {
        let server = ["minecraft:spider", "unknown:effect", "invert"].map(str::to_owned).to_vec();
        let mut d = Misc { server_effects: server, ..Misc::default() };
        let mut out = Vec::new();
        d.effects(Some(3), Some("creeper"), false, &mut out);
        let want = [Effect::Spider, Effect::Invert, Effect::Creeper];
        assert_eq!(out, want);
        let storage = out.as_ptr();
        d.effects(Some(3), Some("creeper"), false, &mut out);
        assert_eq!((out.as_slice(), out.as_ptr()), (&want[..], storage));
        d.toggle_effect();
        d.effects(Some(3), Some("creeper"), false, &mut out);
        assert_eq!(out, want[..2]);
    }

    /// Each end of a rope takes the block light its entity is drawn with: the kinds that light
    /// themselves, a burning entity, a glow squid getting its glow back, otherwise the world's.
    #[test]
    fn leash_ends_take_the_light_of_their_entity() {
        let light = |_: i32, _: i32, _: i32| (3u8, 9u8);
        let at = |e: &Entity| eye_light(e, 1.0, &[], &light);
        let spawn = crate::debug_render::tests::test_entity;
        assert_eq!(at(&spawn("cow")), (3, 9));
        for kind in ["allay", "vex", "magma_cube", "wither", "blaze", "glow_squid"] {
            assert_eq!(at(&spawn(kind)), (15, 9), "{kind}");
        }
        let mut burning = spawn("cow");
        burning.meta.insert(0, Meta::Byte(1));
        assert_eq!(at(&burning), (15, 9));
        let mut squid = spawn("glow_squid");
        squid.meta.insert(17, Meta::Int(5));
        assert_eq!(at(&squid), (7, 9), "half dark");
        squid.meta.insert(17, Meta::Int(100));
        assert_eq!(at(&squid), (3, 9), "dark: the world's");
    }

    #[test]
    fn cart_steps_share_three_ticks_by_weight() {
        let s = |x: f64, w: f32| MinecartStep { pos: [x, 0.0, 0.0], vel: [0.0; 3], yaw: 0.0, pitch: 0.0, weight: w };
        let cart = Cart {
            queue: vec![],
            current: vec![s(1.0, 1.0), s(3.0, 2.0)],
            start: Some(s(0.0, 0.0)),
            remaining: 3,
            total: 3.0,
            ..Cart::default()
        };
        // α = 1/3: end of the first step; α = 2/3: middle of the second.
        assert!((cart.at(1.0).unwrap().pos[0] - 1.0).abs() < 1e-6);
        assert!((cart.at(2.0).unwrap().pos[0] - 2.0).abs() < 1e-6);
    }

    /// A step of weight 0 is skipped when counting the weights, but the next step still starts
    /// from it (the step just before it in the list), like the game.
    #[test]
    fn cart_step_starts_from_the_previous_step_of_the_list() {
        let s = |x: f64, w: f32| MinecartStep { pos: [x, 0.0, 0.0], vel: [0.0; 3], yaw: 0.0, pitch: 0.0, weight: w };
        let cart = Cart {
            queue: vec![],
            current: vec![s(1.0, 1.0), s(5.0, 0.0), s(3.0, 2.0)],
            start: Some(s(0.0, 0.0)),
            remaining: 3,
            total: 3.0,
            ..Cart::default()
        };
        // α = 2/3: halfway through the third step, from the second (x = 5) to x = 3.
        assert_eq!(cart.at(2.0).unwrap().pos[0], 4.0);
        // Past the end (no step reaches the share): the last step, from the one before it.
        let past = Cart { remaining: 0, ..cart };
        assert_eq!(past.at(3.0).unwrap().pos[0], 3.0);
    }
}
