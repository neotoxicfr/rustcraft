//! Special screens (`docs/specs/special-screens.md`): dispatch between the common container screen
//! (`screens.rs`) and the dedicated screens (trading, mounts, workstation blocks, books,
//! signs, operator screens), item drawing helpers and demo driver.

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::sync::{LazyLock, Mutex};

use rc_packets::item::ItemStack;
use rc_text::StyledChar;
use winit::event::{ElementState, WindowEvent};
use winit::keyboard::KeyCode;

use crate::entities::{Entities, Entity};
use crate::gui::{Blend, Gui};
use crate::hud::HotbarItems;
use crate::inventory::PlayerInventory;
use crate::kept_text::Kept;
use crate::menu::Kind;
use crate::menu_special::Sp;

/// State specific to an open special container.
#[derive(Default)]
pub struct Extra {
    pub trade: crate::screens_trade::Trade,
    pub work: crate::screens_work::Work,
}

/// Screen outside a container (or lectern) opened over the game.
pub enum Overlay {
    Book(Box<crate::book::Book>),
    Sign(Box<crate::sign_edit::SignEdit>),
    Op(Box<crate::op_screens::OpScreen>),
}

/// Request for a 3D model in the interface, collected at draw time, pushed to the entity renderer.
#[derive(Debug, Clone)]
pub enum ModelReq {
    /// Known entity: interface box, size, vertical offset, mouse.
    Entity { id: i32, rect: [f32; 4], size: f32, offset: f32, mouse: (f32, f32) },
    /// Enchanting table book: box, opening, pages (`special-screens.md` § 3.7).
    Book { rect: [f32; 4], open: f32, flip: [f32; 2] },
    /// Smithing mannequin (§ 3.6): equipment (entity indices: 1 left hand, 2 feet,
    /// 3 legs, 4 chest, 5 head).
    Stand { rect: [f32; 4], equipment: Vec<(usize, ItemStack)> },
    /// Player shown by the options of a player, whether or not it is in sight: only its skin is
    /// known. `ticks`: time of its idle motion.
    Portrait { uuid: u128, rect: [f32; 4], mouse: (f32, f32), ticks: u32 },
}

#[derive(Default)]
pub struct Special {
    pub overlay: Option<Overlay>,
    /// Known command blocks: command, output, always active, output tracking.
    pub op_known: hashbrown::HashMap<[i32; 3], (String, String, bool, bool)>,
    test: GuiTest,
}

/// Models requested by the drawing of the interface of the current frame.
static MODELS: Mutex<Vec<ModelReq>> = Mutex::new(Vec::new());

/// Takes the requests out of `queue`, `None` without any.
fn take_requests(queue: &Mutex<Vec<ModelReq>>) -> Option<Vec<ModelReq>> {
    let mut queue = queue.lock().unwrap_or_else(|p| p.into_inner());
    (!queue.is_empty()).then(|| std::mem::take(&mut *queue))
}

/// Gives the storage of the handled requests back to `queue`: a screen that shows a model asks for
/// it on every frame, and only the first request allocates.
fn give_storage_back(queue: &Mutex<Vec<ModelReq>>, mut handled: Vec<ModelReq>) {
    handled.clear();
    let mut queue = queue.lock().unwrap_or_else(|p| p.into_inner());
    if queue.is_empty() {
        *queue = handled;
    }
}

/// Request for a 3D model at this place of the interface (above what precedes).
pub fn request_model(gui: &mut Gui, req: ModelReq) {
    let (ModelReq::Entity { rect, .. }
    | ModelReq::Book { rect, .. }
    | ModelReq::Stand { rect, .. }
    | ModelReq::Portrait { rect, .. }) = &req;
    gui.models_in(*rect);
    let mut m = MODELS.lock().unwrap_or_else(|p| p.into_inner());
    // Without an entity renderer, the requests are never consumed: bound.
    if m.len() < 8 {
        m.push(req);
    }
}

/// Root matrix of an interface model (`inventories.md` § 5.1): interface frame
/// (x to the right, y upward = −row, z toward the screen) ← pose frame of the official screen.
fn gui_root(cx: f32, cy: f32, scale: f32, lift: f32, rotation: glam::Mat4) -> glam::Mat4 {
    use glam::{Mat4, Vec3};
    Mat4::from_scale(Vec3::new(1.0, -1.0, 1.0))
        * Mat4::from_translation(Vec3::new(cx, cy, 50.0))
        * Mat4::from_scale(Vec3::new(scale, scale, -scale))
        * Mat4::from_translation(Vec3::new(0.0, lift, 0.0))
        * rotation
}

/// Origin of the enchanting book in its frame: middle in x, 17 px below the top (not the
/// middle of the frame, as for entities).
fn book_origin(rect: [f32; 4]) -> (f32, f32) {
    ((rect[0] + rect[2]) / 2.0, rect[1] + 17.0)
}

#[cfg(test)]
#[test]
fn book_sits_17_below_the_frame_top() {
    // Enchanting screen frame: 38 × 31 at (x+14, y+14); old center y = 79.5.
    assert_eq!(book_origin([114.0, 64.0, 152.0, 95.0]), (133.0, 81.0));
}

/// Lights of the interface models (entities, enchanting book): the game's,
/// (0.2; −1; 1) and (−0.2; −1; 0) normalized, are given in its pose frame; our
/// root adds a mirror in y in front of this pose (see [`gui_root`]) and the normals follow
/// the inverse transpose, hence the same lights passed through this mirror.
pub(crate) fn entity_in_ui_lights() -> [[f32; 4]; 2] {
    let n = |x: f32, y: f32, z: f32| {
        let v = glam::Vec3::new(x, -y, z).normalize();
        [v.x, v.y, v.z, 0.0]
    };
    [n(0.2, -1.0, 1.0), n(-0.2, -1.0, 0.0)]
}

/// Id reserved for the smithing mannequin (never assigned by the server).
const STAND_ID: i32 = i32::MIN + 7;

thread_local! {
    /// Smithing mannequin, kept from one frame to the next like the game's screen keeps its own:
    /// nothing ticks it, only its equipment changes.
    static MANNEQUIN: RefCell<Option<Entity>> = const { RefCell::new(None) };
}

/// The smithing mannequin wearing `equipment` alone: an armor stand with arms and no base, turned
/// to 210°. Made by the first call, then again only if the entity types changed.
fn mannequin<'a>(
    kept: &'a mut Option<Entity>,
    all: &mut Entities,
    equipment: Vec<(usize, ItemStack)>,
) -> Option<&'a mut Entity> {
    let armor_stand = |name: &String| name.strip_prefix("minecraft:").unwrap_or(name) == "armor_stand";
    let kept_kind = kept.as_ref().and_then(|e| all.type_names.get(usize::try_from(e.kind_id).ok()?));
    if !kept_kind.is_some_and(armor_stand) {
        let add = rc_packets::entity::AddEntity {
            id: STAND_ID,
            uuid: 0,
            kind: all.type_names.iter().position(armor_stand).map_or(-1, |i| i as i32),
            pos: [0.0; 3],
            velocity: [0.0; 3],
            pitch: 0.0,
            yaw: 210.0,
            head_yaw: 210.0,
            data: 0,
        };
        all.apply(rc_client::EntityEvent::Add(Box::new(add)));
        *kept = all.map.remove(&STAND_ID);
        let e = kept.as_mut()?;
        // Stand flags (index 15): 4 arms, 8 no base.
        e.meta.insert(15, rc_packets::entity::Meta::Byte(4 | 8));
        (e.body, e.body_o, e.head, e.head_o, e.yaw, e.yaw_o) = (210.0, 210.0, 210.0, 210.0, 210.0, 210.0);
    }
    let e = kept.as_mut()?;
    e.equipment = Default::default();
    for (slot, st) in equipment {
        if let Some(s) = e.equipment.get_mut(slot) {
            *s = Some(st);
        }
    }
    Some(e)
}

/// Id reserved for the portrait of a player (never assigned by the server).
const PORTRAIT_ID: i32 = i32::MIN + 8;

thread_local! {
    /// Portrait of the last player asked for.
    static PORTRAIT: RefCell<Option<Entity>> = const { RefCell::new(None) };
}

/// The player `uuid` standing with nothing on, every part of its skin shown. Made by the first call,
/// then again for another player or if the entity types changed.
fn portrait<'a>(kept: &'a mut Option<Entity>, all: &mut Entities, uuid: u128) -> Option<&'a mut Entity> {
    let player = |name: &String| name.strip_prefix("minecraft:").unwrap_or(name) == "player";
    let kept_kind = kept.as_ref().and_then(|e| all.type_names.get(usize::try_from(e.kind_id).ok()?));
    if !kept_kind.is_some_and(player) || kept.as_ref().is_some_and(|e| e.uuid != uuid) {
        let add = rc_packets::entity::AddEntity {
            id: PORTRAIT_ID,
            uuid: 0,
            kind: all.type_names.iter().position(player).map_or(-1, |i| i as i32),
            pos: [0.0; 3],
            velocity: [0.0; 3],
            pitch: 0.0,
            yaw: 0.0,
            head_yaw: 0.0,
            data: 0,
        };
        all.apply(rc_client::EntityEvent::Add(Box::new(add)));
        *kept = all.map.remove(&PORTRAIT_ID);
        let e = kept.as_mut()?;
        e.uuid = uuid;
        e.meta.insert(16, rc_packets::entity::Meta::Byte(0x7f));
    }
    kept.as_mut()
}

/// Angles, in degrees, a model of `size` pixels a block turned to the mouse by, sideways and up: from the
/// middle of `rect` and the height of its eyes. `[h, eye]`: its box and its eyes; `offset`: how far its
/// middle is raised; `rate`: turn by pixel.
fn turned(rect: [f32; 4], (size, offset): (f32, f32), [h, eye]: [f32; 2], mouse: (f32, f32), rate: f32) -> [f32; 2] {
    let eyes = (rect[1] + rect[3]) / 2.0 + (h / 2.0 + offset - eye) * size;
    [(rect[0] + rect[2]) / 2.0 - mouse.0, eyes - mouse.1].map(|d| (d * rate).atan() * 20.0)
}

/// Where a portrait of 160 stands and looks: root of its model, then body, head and pitch angles.
fn portrait_pose(rect: [f32; 4], mouse: (f32, f32)) -> (glam::Mat4, [f32; 3]) {
    use glam::Mat4;
    // 45 % of the height for a block; the feet at the middle, moved by half the box of 1.8.
    let size = 0.45 * (rect[3] - rect[1]);
    let lift = 1.8 / 2.0 + 0.0625;
    let (cx, cy) = ((rect[0] + rect[2]) / 2.0, (rect[1] + rect[3]) / 2.0);
    let [xa, ya] = turned(rect, (size, 0.0625), [1.8, 1.62], mouse, 0.0025);
    let rot = Mat4::from_rotation_z(std::f32::consts::PI) * Mat4::from_rotation_x(ya.to_radians());
    (gui_root(cx, cy, size, lift, rot), [180.0 + xa, 180.0 + 2.0 * xa, -ya])
}

/// Pushes to the entity renderer the models requested by the frame (after the hand).
pub fn push_models(
    er: &mut crate::entity_render::EntityRenderer,
    all: &mut Entities,
    items: Option<&rc_assets::item::ItemModels>,
    pt: f32,
) {
    use glam::Mat4;
    let Some(mut reqs) = take_requests(&MODELS) else { return };
    er.begin_gui();
    for r in reqs.drain(..) {
        match r {
            ModelReq::Entity { id, rect, size, offset, mouse } => {
                // Local player: outside the table, in `me` (inventory screen).
                let e = if id == all.local { all.me.as_mut() } else { all.map.get_mut(&id) };
                let Some(e) = e else { continue };
                let (cx, cy) = ((rect[0] + rect[2]) / 2.0, (rect[1] + rect[3]) / 2.0);
                let [h, eye, _] = e.dims(&er.dims);
                let [xa, ya] = turned(rect, (size, offset), [h, eye], mouse, 0.025);
                let saved = (e.body, e.body_o, e.head, e.head_o, e.yaw, e.yaw_o, e.pitch, e.pitch_o);
                // The body faces the cursor, not the mount.
                let mount = e.mount.take();
                let body = 180.0 + xa;
                let head = 180.0 + 2.0 * xa;
                (e.body, e.body_o) = (body, body);
                (e.head, e.head_o, e.yaw, e.yaw_o) = (head, head, head, head);
                (e.pitch, e.pitch_o) = (-ya, -ya);
                let scale_e = if e.baby() { 0.5 } else { 1.0 };
                // Height of the box (not that of the eyes): center of the model in the frame.
                let rot = Mat4::from_rotation_z(std::f32::consts::PI) * Mat4::from_rotation_x(ya.to_radians());
                let root = gui_root(cx, cy, size / scale_e, h / 2.0 + offset * scale_e, rot);
                er.push_gui_entity(e, root, items);
                (e.body, e.body_o, e.head, e.head_o, e.yaw, e.yaw_o, e.pitch, e.pitch_o) = saved;
                e.mount = mount;
                let _ = pt;
            }
            ModelReq::Book { rect, open, flip } => {
                let (cx, cy) = book_origin(rect);
                let o = 1.0 - open;
                let rot = Mat4::from_rotation_y(std::f32::consts::PI)
                    * Mat4::from_rotation_x(25f32.to_radians())
                    * Mat4::from_translation(glam::Vec3::new(o * 0.2, o * 0.1, o * 0.25))
                    * Mat4::from_rotation_y((-o * 90.0 - 90.0).to_radians())
                    * Mat4::from_rotation_x(std::f32::consts::PI);
                let root = gui_root(cx, cy, 40.0, 0.0, rot);
                er.push_gui_book(root, open, flip[0], flip[1]);
            }
            ModelReq::Stand { rect, equipment } => {
                let (cx, cy) = ((rect[0] + rect[2]) / 2.0, (rect[1] + rect[3]) / 2.0);
                let rot = Mat4::from_rotation_x(0.436_332_3) * Mat4::from_rotation_z(std::f32::consts::PI);
                let root = gui_root(cx, cy, 25.0, 1.0, rot);
                MANNEQUIN.with_borrow_mut(|kept| {
                    if let Some(e) = mannequin(kept, all, equipment) {
                        er.push_gui_entity(e, root, items);
                    }
                });
            }
            ModelReq::Portrait { uuid, rect, mouse, ticks } => {
                let (root, [body, head, pitch]) = portrait_pose(rect, mouse);
                PORTRAIT.with_borrow_mut(|kept| {
                    let Some(e) = portrait(kept, all, uuid) else { return };
                    (e.body, e.body_o, e.pitch, e.pitch_o) = (body, body, pitch, pitch);
                    (e.head, e.head_o, e.yaw, e.yaw_o) = (head, head, head, head);
                    e.age = ticks as _;
                    er.push_gui_entity(e, root, items);
                });
            }
        }
    }
    give_storage_back(&MODELS, reqs);
}

impl Special {
    /// Drawing of the screens outside a container (after the container screen).
    pub fn draw(
        &mut self,
        gui: &mut Gui,
        queue: &wgpu::Queue,
        it: &HotbarItems<'_>,
        mouse: Option<(f32, f32)>,
        time: f64,
    ) {
        match &mut self.overlay {
            Some(Overlay::Book(b)) => b.draw(gui, queue, it, mouse, time),
            Some(Overlay::Sign(s)) => s.draw(gui, queue, mouse),
            Some(Overlay::Op(o)) => o.draw(gui, queue, mouse, time),
            None => {}
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Drawing helpers.

/// Color of the screen titles (no shadow).
pub const TITLE_COLOR: u32 = 0xff40_4040;

pub fn chars(gui: &Gui, c: &rc_text::Component) -> Vec<StyledChar> {
    rc_text::styled_chars(&rc_text::flatten(c, &gui.lang))
}

pub fn tr(gui: &Gui, key: &str) -> Vec<StyledChar> {
    chars(gui, &rc_text::Component::translate(key, vec![]))
}

thread_local! {
    /// Layers and render identity of the item being drawn: storage kept between draws.
    static ITEM_BUFFERS: Cell<(Vec<rc_assets::item::Layer>, Vec<u64>)> =
        const { Cell::new((Vec::new(), Vec::new())) };
}

/// Item of a stack of the local player at `(x, y)` (item atlas render).
pub fn item(gui: &mut Gui, it: &HotbarItems<'_>, st: &ItemStack, x: f32, y: f32) {
    item_of(gui, it, st, x, y, it.env);
}

/// [`item`] shown without belonging to anyone (offer, list of a flat world).
pub fn fake_item(gui: &mut Gui, it: &HotbarItems<'_>, st: &ItemStack, x: f32, y: f32) {
    item_of(gui, it, st, x, y, &crate::stack::NoHolder(it.env, "gui"));
}

fn item_of(
    gui: &mut Gui,
    it: &HotbarItems<'_>,
    st: &ItemStack,
    x: f32,
    y: f32,
    env: &dyn rc_assets::item::EvalEnv,
) {
    let Some(models) = gui.items.as_ref().map(|a| &a.models) else { return };
    let info = usize::try_from(st.item).ok().and_then(|i| it.infos.get(i));
    let name = usize::try_from(st.item).ok().and_then(|i| it.names.get(i)).map_or("", String::as_str);
    let view = crate::stack::StackRef { stack: st, info, ids: it.ids, data: it.data, hold: crate::stack::Hold::NONE };
    let (mut layers, mut key) = ITEM_BUFFERS.take();
    layers.clear();
    key.clear();
    if let Some(model) = view.model() {
        models.layers(name, &model, &view, env, (x as i32) ^ ((y as i32) << 10), &mut layers, &mut key);
    }
    if !layers.is_empty() {
        gui.stratum(Blend::Premultiplied);
        gui.item(crate::cache_key::item_layers_key(&key), &layers, x, y, 0.0);
        gui.stratum(Blend::Normal);
    }
    ITEM_BUFFERS.set((layers, key));
}

/// Characters of a quantity. Those a stack can hold (0 to 99) are written once for the whole run:
/// digits depend on neither the language nor the fonts.
fn quantity_chars(count: i32) -> Cow<'static, [StyledChar]> {
    static WRITTEN: LazyLock<Vec<Vec<StyledChar>>> =
        LazyLock::new(|| (0..100).map(|n: i32| crate::gui::plain(&n.to_string())).collect());
    match usize::try_from(count).ok().and_then(|n| WRITTEN.get(n)) {
        Some(chars) => Cow::Borrowed(chars),
        None => Cow::Owned(crate::gui::plain(&count.to_string())),
    }
}

/// Decorations of a stack: wear bar and quantity (`force`: quantity even if 1).
pub fn decorations(
    gui: &mut Gui,
    queue: &wgpu::Queue,
    it: &HotbarItems<'_>,
    st: &ItemStack,
    x: f32,
    y: f32,
    force: bool,
) {
    let info = usize::try_from(st.item).ok().and_then(|i| it.infos.get(i));
    let view = crate::stack::StackRef { stack: st, info, ids: it.ids, data: it.data, hold: crate::stack::Hold::NONE };
    if let Some((w, color)) = view.durability_bar() {
        gui.fill(x + 2.0, y + 13.0, x + 15.0, y + 15.0, 0xff00_0000);
        gui.fill(x + 2.0, y + 13.0, x + 2.0 + w as f32, y + 14.0, 0xff00_0000 | color);
    }
    crate::hud::cooldown_veil(gui, st, x, y);
    if st.count != 1 || force {
        let chars = quantity_chars(st.count);
        let tw = rc_text::width(gui, &chars);
        gui.text(queue, &chars, x + 17.0 - tw as f32, y + 9.0, 0xffff_ffff, true, 0);
    }
}

/// [`fake_item`] and decorations.
pub fn fake_stack(gui: &mut Gui, queue: &wgpu::Queue, it: &HotbarItems<'_>, st: &ItemStack, x: i32, y: i32) {
    fake_item(gui, it, st, x as f32, y as f32);
    decorations(gui, queue, it, st, x as f32, y as f32, false);
}

/// Tooltip of a stack near the mouse; `fold`: that of an item button, whose long lines are folded.
pub fn item_tooltip(
    gui: &mut Gui,
    queue: &wgpu::Queue,
    it: &HotbarItems<'_>,
    enchantments: &[String],
    st: &ItemStack,
    m: (f32, f32),
    fold: bool,
) {
    let advanced = crate::screens::advanced();
    let tooltip = crate::tooltips::shared_cache::item_tooltip(st, it, enchantments, gui, advanced, false, fold);
    let m = (m.0.floor() as i32, m.1.floor() as i32);
    crate::screens::draw_item_tooltip(gui, queue, &tooltip, m);
}

/// Plain-text tooltip near the mouse (lines at a step of 10, no gap under the 1st).
pub fn text_tooltip(gui: &mut Gui, queue: &wgpu::Queue, lines: &[Vec<StyledChar>], m: (f32, f32)) {
    let w = lines.iter().map(|l| rc_text::width(gui, l)).max().unwrap_or(0);
    crate::screens::draw_text_tooltip(gui, queue, lines, w, m.0.floor() as i32, m.1.floor() as i32);
}

pub fn inside(m: Option<(f32, f32)>, x: i32, y: i32, w: i32, h: i32) -> bool {
    m.is_some_and(|(mx, my)| mx >= x as f32 && mx < (x + w) as f32 && my >= y as f32 && my < (y + h) as f32)
}

// ---------------------------------------------------------------------------------------------
// Hooks of `screens.rs`.

/// Drawing context of a special container.
pub struct Ctx<'a, 'b> {
    pub gui: &'a mut Gui,
    pub queue: &'a wgpu::Queue,
    pub inv: &'a PlayerInventory,
    pub it: &'a HotbarItems<'b>,
    pub gx: i32,
    pub gy: i32,
    pub mouse: Option<(f32, f32)>,
    pub enchantments: &'a [String],
}

/// The lectern has no container screen: the reading screen replaces it.
pub fn hides_container(kind: Kind) -> bool {
    matches!(kind, Kind::Special(Sp::Lectern))
}

/// Background and elements under the slots (titles included) of a special container.
#[allow(clippy::too_many_arguments)]
pub fn draw_back(
    gui: &mut Gui,
    queue: &wgpu::Queue,
    inv: &PlayerInventory,
    it: &HotbarItems<'_>,
    (gx, gy): (i32, i32),
    mouse: Option<(f32, f32)>,
    enchantments: &[String],
) {
    let Some(c) = &inv.container else { return };
    let Kind::Special(s) = c.kind else { return };
    let mut cx = Ctx { gui, queue, inv, it, gx, gy, mouse, enchantments };
    match s {
        Sp::Merchant => crate::screens_trade::draw_back(&mut cx, c),
        Sp::Mount(m) => crate::screens_mount::draw_back(&mut cx, c, m),
        _ => crate::screens_work::draw_back(&mut cx, c, s),
    }
}

/// Tooltips and elements above the slots.
#[allow(clippy::too_many_arguments)]
pub fn draw_front(
    gui: &mut Gui,
    queue: &wgpu::Queue,
    inv: &PlayerInventory,
    it: &HotbarItems<'_>,
    (gx, gy): (i32, i32),
    mouse: Option<(f32, f32)>,
    enchantments: &[String],
) {
    let Some(c) = &inv.container else { return };
    let Kind::Special(s) = c.kind else { return };
    // Item tooltip already displayed (non-empty hovered slot): nothing more.
    let mut cx = Ctx { gui, queue, inv, it, gx, gy, mouse, enchantments };
    match s {
        Sp::Merchant => crate::screens_trade::draw_front(&mut cx, c),
        Sp::Mount(_) => {}
        _ => crate::screens_work::draw_front(&mut cx, c, s),
    }
}

/// Title and "Inventory" of the special container on screen, styled once.
#[derive(Default)]
struct KeptTitles {
    /// Title the kept characters were styled from.
    source: Option<rc_text::Component>,
    title: Kept<Vec<StyledChar>>,
    inventory: Kept<Vec<StyledChar>>,
}

thread_local! {
    static TITLES: RefCell<KeptTitles> = RefCell::default();
}

/// Title and "Inventory" of a special container (common color, no shadow).
pub fn titles(
    cx: &mut Ctx<'_, '_>,
    c: &crate::inventory::Container,
    title_at: Option<(i32, i32)>,
    label_at: Option<(i32, i32)>,
) {
    let (gx, gy) = (cx.gx, cx.gy);
    TITLES.with_borrow_mut(|kept| {
        if let Some((x, y)) = title_at {
            if kept.source != c.title {
                kept.source.clone_from(&c.title);
                kept.title.forget();
            }
            let source = kept.source.as_ref();
            let t = kept.title.get(cx.gui, true, |gui| source.map_or_else(Vec::new, |t| chars(gui, t)));
            // x < 0: centered on −x.
            let x = if x < 0 { -x - rc_text::width(cx.gui, t) / 2 } else { x };
            cx.gui.text(cx.queue, t, (gx + x) as f32, (gy + y) as f32, TITLE_COLOR, false, 0);
        }
        if let Some((x, y)) = label_at {
            let l = kept.inventory.get(cx.gui, true, |gui| tr(gui, "container.inventory"));
            cx.gui.text(cx.queue, l, (gx + x) as f32, (gy + y) as f32, TITLE_COLOR, false, 0);
        }
    });
}

// ---------------------------------------------------------------------------------------------
// Demo driver (`RUSTCRAFT_GUITEST`).

#[derive(Default)]
struct GuiTest {
    step: usize,
    ticks: u32,
    release_use: u32,
}

fn key_code(name: &str) -> Option<KeyCode> {
    Some(match name {
        "Escape" => KeyCode::Escape,
        "Enter" => KeyCode::Enter,
        "Backspace" => KeyCode::Backspace,
        "Up" => KeyCode::ArrowUp,
        "Down" => KeyCode::ArrowDown,
        "Left" => KeyCode::ArrowLeft,
        "Right" => KeyCode::ArrowRight,
        "PageUp" => KeyCode::PageUp,
        "PageDown" => KeyCode::PageDown,
        "Tab" => KeyCode::Tab,
        "E" => KeyCode::KeyE,
        "Home" => KeyCode::Home,
        "End" => KeyCode::End,
        _ => return None,
    })
}

// ---------------------------------------------------------------------------------------------
// Application side.

impl crate::App {
    pub(crate) fn play_ui(&mut self, sound: &str, pitch: f32) {
        if let Some(a) = self.audio.get() {
            a.play(sound, rc_audio::Category::Ui, None, 0.25, pitch, None);
        }
    }

    /// Packets received specific to the special screens.
    pub(crate) fn special_apply(&mut self, ev: rc_client::Event) {
        use rc_client::Event;
        match ev {
            Event::MerchantOffers(o) => {
                if let Some(c) = &mut self.inventory.container
                    && c.window == o.window
                    && c.kind == Kind::Special(Sp::Merchant)
                {
                    c.extra.trade.set_offers(*o);
                    self.trade_predict();
                }
            }
            Event::UpdateRecipes(r) => crate::menu_special::set_recipes(*r),
            Event::MountScreen { window, columns, entity } => self.open_mount(window, columns, entity),
            Event::OpenBook(hand) => self.open_book_read(hand),
            Event::OpenSignEditor { pos, front } => self.open_sign_editor(pos, front),
            _ => {}
        }
    }

    /// Closing a screen outside a container (Esc, Done, forced closing).
    pub(crate) fn close_overlay(&mut self) {
        match self.special.overlay.take() {
            Some(Overlay::Sign(s)) => self.sign_close(&s),
            Some(Overlay::Book(b)) if b.is_lectern() => {
                self.special.overlay = Some(Overlay::Book(b));
                self.close_screen();
                self.special.overlay = None;
            }
            Some(_) => {}
            None => return,
        }
        self.mouse_to_game();
    }

    /// Opens a screen outside a container.
    pub(crate) fn open_overlay(&mut self, o: Overlay) {
        self.leave_screen();
        self.special.overlay = Some(o);
        self.keys.clear();
        self.grab(false);
    }

    /// Window input: true if a special screen consumed it.
    pub(crate) fn special_window_event(&mut self, event: &WindowEvent) -> bool {
        if self.special.overlay.is_some() {
            return self.overlay_event(event);
        }
        let Some(Kind::Special(s)) = self.inventory.container.as_ref().map(|c| c.kind) else { return false };
        if !self.screens.open {
            return false;
        }
        let Some(m) = self.gui_mouse() else { return false };
        match event {
            WindowEvent::MouseInput { state, button, .. } => {
                if *state == ElementState::Pressed {
                    crate::keys::mouse_index(*button).is_some_and(|b| self.special_press(s, m, b))
                } else {
                    self.special_release(s)
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor = Some((position.x, position.y));
                if let Some(m) = self.gui_mouse() {
                    self.special_motion(s, m);
                }
                false
            }
            WindowEvent::MouseWheel { delta, .. } => {
                if self.bundle_takes_wheel() {
                    return false;
                }
                self.special_wheel(s, m, crate::keys::wheel_offsets(delta).1)
            }
            WindowEvent::KeyboardInput { event, .. } if self.chat.input.is_none() => {
                if event.state != ElementState::Pressed {
                    return false;
                }
                let Some(k) = crate::widgets::edit_key(event, self.mods) else { return false };
                let text = crate::widgets::typed_text(event, self.mods).map(str::to_owned);
                self.special_key(s, k, text.as_deref())
            }
            // Text committed by the IME: like a keystroke (anvil name field).
            e @ WindowEvent::Ime(_) if self.chat.input.is_none() => {
                crate::ime::commit(e).is_some_and(|t| self.special_key(s, crate::ime::TEXT_ONLY, Some(t)))
            }
            _ => false,
        }
    }

    fn special_press(&mut self, s: Sp, m: (f32, f32), b: u8) -> bool {
        match s {
            Sp::Merchant => {
                let repeats = self.binds.is(crate::keys::REPEAT_RECIPE, crate::keys::Input::Mouse(b));
                repeats && self.trade_repeat() || self.trade_press(m, b)
            }
            Sp::Mount(_) => false,
            _ => self.work_press(s, m, b),
        }
    }

    fn special_release(&mut self, s: Sp) -> bool {
        match s {
            Sp::Merchant => self.trade_release(),
            Sp::Mount(_) => false,
            _ => self.work_release(),
        }
    }

    fn special_motion(&mut self, s: Sp, m: (f32, f32)) {
        match s {
            Sp::Merchant => self.trade_motion(m),
            Sp::Mount(_) => {}
            _ => self.work_motion(s, m),
        }
    }

    fn special_wheel(&mut self, s: Sp, m: (f32, f32), dy: f64) -> bool {
        match s {
            Sp::Merchant => self.trade_wheel(m, dy),
            Sp::Mount(_) => false,
            _ => self.work_wheel(s, m, dy),
        }
    }

    fn special_key(&mut self, s: Sp, k: KeyCode, text: Option<&str>) -> bool {
        match s {
            Sp::Anvil => self.anvil_key(k, text),
            _ => false,
        }
    }

    /// Input of a screen outside a container: all the input goes to it.
    fn overlay_event(&mut self, event: &WindowEvent) -> bool {
        match event {
            WindowEvent::CloseRequested | WindowEvent::Resized(_) | WindowEvent::ModifiersChanged(_) => false,
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor = Some((position.x, position.y));
                if let Some(m) = self.gui_mouse() {
                    self.overlay_drag(Some(m));
                }
                true
            }
            // The rest of the application sees the release too.
            WindowEvent::MouseInput { state: ElementState::Released, .. } => {
                self.overlay_drag(None);
                false
            }
            WindowEvent::MouseInput { state: ElementState::Pressed, button, .. } => {
                let Some(b) = crate::keys::mouse_index(*button) else { return true };
                if let Some(m) = self.gui_mouse() {
                    self.overlay_press(m, b);
                }
                true
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let y = crate::keys::wheel_offsets(delta).1;
                if let Some(m) = self.gui_mouse()
                    && matches!(self.special.overlay, Some(Overlay::Op(_)))
                    && let Some(Overlay::Op(mut op)) = self.special.overlay.take()
                {
                    let a = self.op_wheel(&mut op, m, y);
                    self.special.overlay = Some(Overlay::Op(op));
                    self.op_action(a);
                }
                true
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if event.state != ElementState::Pressed {
                    return true;
                }
                let Some(k) = crate::widgets::edit_key(event, self.mods) else { return true };
                let text = crate::widgets::typed_text(event, self.mods).map(str::to_owned);
                self.overlay_key(k, text.as_deref());
                true
            }
            // Text committed by the IME: like a keystroke (book, sign, command blocks…).
            e @ WindowEvent::Ime(_) => {
                if let Some(t) = crate::ime::commit(e) {
                    self.overlay_key(crate::ime::TEXT_ONLY, Some(t));
                }
                true
            }
            _ => false,
        }
    }

    /// Mouse moved to `m` or button let go (`None`): selections that follow the mouse.
    fn overlay_drag(&mut self, m: Option<(f32, f32)>) {
        let mods = self.mods;
        let actions = match (&mut self.special.overlay, &self.renderer, m) {
            (Some(Overlay::Book(b)), Some(r), Some(m)) => return b.motion(&r.gui, m, mods.shift_key()),
            (Some(Overlay::Book(b)), _, None) => return b.release(),
            (Some(Overlay::Sign(s)), _, m) => return s.drag(m),
            (Some(Overlay::Op(op)), Some(r), Some(m)) => {
                op.drag_info(&r.gui, m);
                op.motion(m, mods)
            }
            (Some(Overlay::Op(op)), _, None) => op.release(mods),
            _ => return,
        };
        self.op_action(actions);
    }

    fn overlay_press(&mut self, m: (f32, f32), b: u8) {
        let Some(o) = self.special.overlay.take() else { return };
        let Some(gui) = self.renderer.as_ref().map(|r| &r.gui) else {
            self.special.overlay = Some(o);
            return;
        };
        match o {
            Overlay::Book(mut bk) => {
                let a = bk.press(gui, m, b, self.mods.shift_key());
                self.special.overlay = Some(Overlay::Book(bk));
                self.book_action(a);
            }
            Overlay::Sign(mut sg) => {
                let done = sg.press(gui, m, b, self.mods.shift_key());
                self.special.overlay = Some(Overlay::Sign(sg));
                if done {
                    self.play_ui(crate::widgets::CLICK_SOUND, 1.0);
                    self.close_overlay();
                }
            }
            Overlay::Op(mut op) => {
                let a = self.op_press(&mut op, m, b);
                self.special.overlay = Some(Overlay::Op(op));
                self.op_action(a);
            }
        }
    }

    fn overlay_key(&mut self, k: KeyCode, text: Option<&str>) {
        let mods = self.mods;
        let Some(o) = self.special.overlay.take() else { return };
        match o {
            Overlay::Book(mut bk) => {
                let act = bk.key(self.renderer.as_ref().map(|r| &r.gui), k, mods, text);
                self.special.overlay = Some(Overlay::Book(bk));
                self.book_action(act);
            }
            Overlay::Sign(mut sg) => {
                let gui = self.renderer.as_ref().map(|r| &r.gui);
                let (done, pressed) = sg.key(gui, k, mods, text);
                let edited = sg.take_edit();
                let (pos, front, lines) = (sg.pos, sg.front, sg.lines());
                self.special.overlay = Some(Overlay::Sign(sg));
                if edited {
                    self.sign_live(pos, front, &lines);
                }
                if pressed {
                    self.play_ui(crate::widgets::CLICK_SOUND, 1.0);
                }
                if done {
                    self.close_overlay();
                }
            }
            Overlay::Op(mut op) => {
                let act = self.op_key(&mut op, k, text);
                self.special.overlay = Some(Overlay::Op(op));
                self.op_action(act);
            }
        }
    }

    /// Special screens tick (animations, predictions, distances, demo).
    pub(crate) fn special_tick(&mut self) {
        self.special_test_tick();
        // Lectern closed by the server: its reading screen too.
        let lectern = self.screens.open
            && matches!(self.inventory.container.as_ref().map(|c| c.kind), Some(Kind::Special(Sp::Lectern)));
        if !lectern && matches!(&self.special.overlay, Some(Overlay::Book(b)) if b.is_lectern()) {
            self.special.overlay = None;
            self.mouse_to_game();
        }
        if let Some(c) = &self.inventory.container
            && let Kind::Special(s) = c.kind
        {
            match s {
                Sp::Merchant => self.trade_tick(),
                Sp::Lectern => self.lectern_tick(),
                _ => self.work_tick(s),
            }
        }
        // Under a dialog the editor is not the screen shown: checked again when it is back.
        if let Some(Overlay::Sign(_)) = &self.special.overlay
            && self.exact.dialog.is_none()
        {
            self.sign_tick();
        }
        if let Some(Overlay::Op(_)) = &self.special.overlay {
            self.op_tick();
        }
    }

    /// Keyboard-less demo: `RUSTCRAFT_GUITEST` = steps separated by `;`, one every
    /// `RUSTCRAFT_GUITEST_EVERY` ticks (10) after tick 200. Steps: `use` (right click
    /// on the target), `useitem`, `mouse:x,y`, `click:x,y[,button]`, `sclick:x,y` (shift),
    /// `wheel:x,y,d`, `key:Name`, `type:text`, `wait`.
    fn special_test_tick(&mut self) {
        let Some(test) = rc_data::env_str!("RUSTCRAFT_GUITEST") else { return };
        if !self.positioned {
            return;
        }
        if self.special.test.release_use > 0 {
            self.special.test.release_use -= 1;
            if self.special.test.release_use == 0 {
                self.act.release(1);
                // S8: end of the held use (`hold`) sent to the server.
                let _ = self.session.link.send_player_action(6, [0; 3], 0, 0);
            }
        }
        let every: u32 = rc_data::env_str!("RUSTCRAFT_GUITEST_EVERY").and_then(|v| v.parse().ok()).unwrap_or(10);
        self.special.test.ticks += 1;
        let t = self.special.test.ticks;
        if t < 200 || !(t - 200).is_multiple_of(every.max(1)) {
            return;
        }
        let Some(step) = test.split(';').map(str::trim).nth(self.special.test.step) else { return };
        self.special.test.step += 1;
        eprintln!("screen demo: {step}");
        let (verb, arg) = step.split_once(':').unwrap_or((step, ""));
        let nums: Vec<f32> = arg.split(',').filter_map(|v| v.trim().parse().ok()).collect();
        match verb {
            "use" => match self.pick() {
                crate::pick::Hit::Entity { id, at } => {
                    let Some((e, feet)) = self.entities.aimed(id) else { return };
                    let rel = [at[0] - feet[0], at[1] - feet[1], at[2] - feet[2]];
                    let kind = e.kind.clone();
                    let _ = self.session.link.send_interact(id, 0, rel, false);
                    if kind == "command_block_minecart" {
                        self.op_use_minecart(id);
                    }
                    eprintln!("demo: entity {id} ({kind})");
                }
                crate::pick::Hit::Block { pos, face, at, inside } => {
                    let view = crate::environ::WorldView {
                        grid: &self.world.grid,
                        min_y: self.world.min_y,
                        height: self.world.height,
                    };
                    let state = view.state(pos[0], pos[1], pos[2]);
                    self.op_use_block(pos, state);
                    let seq = self.act.next_seq();
                    let rel = [0, 1, 2].map(|a| (at[a] - f64::from(pos[a])) as f32);
                    let _ = self.session.link.send_use_item_on(pos, i32::from(face), rel, inside, seq);
                    eprintln!("demo: block {pos:?}");
                }
                crate::pick::Hit::Miss => eprintln!("demo: nothing targeted"),
            },
            // Capture now (instead of the `RUSTCRAFT_CAPTURE` delay).
            "shot" => {
                let now = self.started.elapsed().as_secs_f64();
                if let Some((_, t)) = &mut self.capture {
                    *t = now;
                }
            }
            // F3+I (Shift: client data).
            "f3i" => self.debug_copy_recreate(arg == "shift"),
            "invkey" => {
                if !self.ride_inventory() {
                    let v = self.player_vehicle().and_then(|v| self.entities.map.get(&v)).map(|e| e.kind.clone());
                    eprintln!("demo: no mount with an inventory ({v:?})");
                }
            }
            "useitem"
                if self.inventory.hotbar(self.hud.selected).is_some_and(|s| {
                    self.item_names.get(s.item as usize).is_some_and(|n| n.ends_with("writable_book"))
                }) =>
            {
                self.open_book_edit(0);
            }
            "useitem" => {
                let _ = self.session.link.send_use_item(0, 0, self.yaw, self.pitch);
            }
            // S8: use held `N` ticks then released (bow, crossbow, trident).
            "hold" => {
                let _ = self.session.link.send_use_item(0, 0, self.yaw, self.pitch);
                self.special.test.release_use = nums.first().map_or(20, |&n| n.max(1.0) as u32);
            }
            "mouse" if nums.len() >= 2 => self.menutest.2 = Some((nums[0], nums[1])),
            "click" | "sclick" if nums.len() >= 2 => {
                let m = (nums[0], nums[1]);
                self.menutest.2 = Some(m);
                let b = nums.get(2).map_or(0, |&b| b as u8);
                let shift = verb == "sclick";
                self.test_click(m, b, shift);
            }
            "wheel" if nums.len() >= 3 => {
                let m = (nums[0], nums[1]);
                self.menutest.2 = Some(m);
                if self.special.overlay.is_none()
                    && let Some(Kind::Special(s)) = self.inventory.container.as_ref().map(|c| c.kind)
                {
                    self.special_wheel(s, m, f64::from(nums[2]));
                }
            }
            "key" => {
                if let Some(k) = key_code(arg) {
                    self.test_key(k, None);
                }
            }
            "type" => {
                for ch in arg.chars() {
                    let s = ch.to_string();
                    self.test_key(KeyCode::KeyZ, Some(&s));
                }
            }
            _ => {}
        }
    }

    fn test_click(&mut self, m: (f32, f32), b: u8, shift: bool) {
        if self.special.overlay.is_some() {
            self.overlay_press(m, b);
            return;
        }
        if !self.screens.open {
            return;
        }
        if let Some(Kind::Special(s)) = self.inventory.container.as_ref().map(|c| c.kind)
            && self.special_press(s, m, b)
        {
            self.special_release(s);
            return;
        }
        let Some(r) = &self.renderer else { return };
        let creative = self.env.game_mode == 1;
        let b = crate::screens::ScreenButton { index: b, picks: b == 2, swaps: &[] };
        let mut clicks = self.screens.press(&r.gui, &self.inventory, b, m, shift, creative);
        clicks.extend(self.screens.release(&r.gui, &self.inventory, b, m, shift));
        self.screen_clicks(clicks);
    }

    fn test_key(&mut self, k: KeyCode, text: Option<&str>) {
        if self.special.overlay.is_some() {
            self.overlay_key(k, text);
            return;
        }
        if let Some(Kind::Special(s)) = self.inventory.container.as_ref().map(|c| c.kind)
            && self.screens.open
            && self.special_key(s, k, text)
        {
            return;
        }
        if k == KeyCode::Escape {
            self.close_screen();
        }
    }
}

#[cfg(test)]
mod ui_light_tests {
    use glam::{Mat3, Mat4, Vec3};

    /// Entity shader diffuse: two lights, ambient 0.4.
    fn diffuse(l: [[f32; 4]; 2], n: Vec3) -> f32 {
        let d = |v: [f32; 4]| Vec3::new(v[0], v[1], v[2]).dot(n).max(0.0);
        (0.6 * (d(l[0]) + d(l[1])) + 0.4).min(1.0)
    }

    /// Transformed normal (inverse transpose), normalized.
    fn normal(m: Mat4, n: Vec3) -> Vec3 {
        (Mat3::from_mat4(m).inverse().transpose() * n).normalize()
    }

    /// The game's lights in its pose frame.
    fn game_lights() -> [[f32; 4]; 2] {
        let n = |v: Vec3| {
            let v = v.normalize();
            [v.x, v.y, v.z, 0.0]
        };
        [n(Vec3::new(0.2, -1.0, 1.0)), n(Vec3::new(-0.2, -1.0, 0.0))]
    }

    /// Same lighting as the game for any face of an inventory model: the game's pose
    /// (translation, scale (s, s, −s), rotation) with its lights, against our root with
    /// ours.
    #[test]
    fn ui_models_lit_like_the_game() {
        let rot = Mat4::from_rotation_z(std::f32::consts::PI) * Mat4::from_rotation_x(0.3);
        let ours = super::gui_root(120.0, 80.0, 30.0, 0.9, rot);
        let game = Mat4::from_translation(Vec3::new(120.0, 80.0, 50.0))
            * Mat4::from_scale(Vec3::new(30.0, 30.0, -30.0))
            * Mat4::from_translation(Vec3::new(0.0, 0.9, 0.0))
            * rot;
        let faces =
            [Vec3::X, Vec3::NEG_X, Vec3::Y, Vec3::NEG_Y, Vec3::Z, Vec3::NEG_Z, Vec3::new(0.3, -0.5, 0.8).normalize()];
        for n in faces {
            let want = diffuse(game_lights(), normal(game, n));
            let got = diffuse(super::entity_in_ui_lights(), normal(ours, n));
            assert!((want - got).abs() < 1e-5, "face {n}: game {want}, ours {got}");
        }
    }

    /// Front face of an inventory player (toward the screen): 0.82 like the game (0.74 with the
    /// world lights).
    #[test]
    fn inventory_player_front_face() {
        let front = Vec3::Z;
        assert!((diffuse(super::entity_in_ui_lights(), front) - 0.82).abs() < 1e-3);
        let world = |v: Vec3| {
            let v = v.normalize();
            [v.x, v.y, v.z, 0.0]
        };
        let lw = [world(Vec3::new(0.2, 1.0, -0.7)), world(Vec3::new(-0.2, 1.0, 0.7))];
        assert!((diffuse(lw, front) - 0.739).abs() < 1e-3);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gui::tests_opt;
    use crate::tooltips::test_fixture::TooltipWorld;

    fn stand_request() -> ModelReq {
        ModelReq::Stand { rect: [0.0; 4], equipment: Vec::new() }
    }

    /// The queue gets its storage back once the requests are handled: the frames that follow push
    /// into the same memory. A request made meanwhile is not lost.
    #[test]
    fn handled_requests_give_their_storage_back() {
        let queue = Mutex::new(Vec::new());
        assert!(take_requests(&queue).is_none());
        let mut storage = None;
        for frame in 0..5 {
            for _ in 0..3 {
                queue.lock().unwrap().push(stand_request());
            }
            let mut taken = take_requests(&queue).expect("requests of the frame");
            assert_eq!(taken.drain(..).count(), 3, "frame {frame}");
            assert_eq!(*storage.get_or_insert(taken.as_ptr()), taken.as_ptr(), "storage redone at frame {frame}");
            give_storage_back(&queue, taken);
            assert!(take_requests(&queue).is_none(), "frame {frame}: a request handled twice");
        }
        queue.lock().unwrap().push(stand_request());
        let handled = take_requests(&queue).expect("one request");
        queue.lock().unwrap().push(stand_request());
        give_storage_back(&queue, handled);
        assert_eq!(take_requests(&queue).map(|r| r.len()), Some(1), "request made while the others were handled");
    }

    /// The mannequin stays the same entity from one frame to the next, wears what is asked and
    /// nothing else, never enters the entity table, and is made again when the types change.
    #[test]
    fn mannequin_is_kept_and_only_changes_clothes() {
        let names = |n: &[&str]| n.iter().map(|n| format!("minecraft:{n}")).collect::<Vec<_>>();
        let mut all = Entities { type_names: names(&["pig", "armor_stand"]), ..Default::default() };
        let stack = |item| ItemStack { item, count: 1, added: Vec::new(), removed: Vec::new() };
        let worn = |e: &Entity| e.equipment.each_ref().map(|s| s.as_ref().map_or(-1, |s| s.item));
        let mut kept = None;
        let first = mannequin(&mut kept, &mut all, vec![(5, stack(40))]).expect("mannequin");
        assert_eq!((first.kind.as_str(), first.kind_id, first.id), ("armor_stand", 1, STAND_ID));
        assert_eq!(first.meta_byte(15), 12, "arms, no base");
        assert_eq!([first.body, first.body_o, first.head, first.head_o, first.yaw, first.yaw_o], [210.0; 6]);
        assert_eq!(worn(first), [-1, -1, -1, -1, -1, 40, -1, -1]);
        // The stamp moves on every write of the data, even of the same value.
        let stamp = first.meta.stamp();
        let second = mannequin(&mut kept, &mut all, vec![(1, stack(41)), (99, stack(42))]).expect("mannequin");
        assert_eq!(second.meta.stamp(), stamp, "mannequin made again");
        assert_eq!(worn(second), [-1, 41, -1, -1, -1, -1, -1, -1], "the previous clothes are gone");
        assert_eq!(worn(mannequin(&mut kept, &mut all, Vec::new()).expect("mannequin")), [-1; 8]);
        all.type_names = names(&["armor_stand", "pig"]);
        let other = mannequin(&mut kept, &mut all, Vec::new()).expect("mannequin");
        assert_eq!((other.kind.as_str(), other.kind_id), ("armor_stand", 0), "types changed");
        assert_ne!(other.meta.stamp(), stamp);
        assert!(all.map.is_empty(), "the mannequin is not an entity of the world");
    }

    /// The portrait is one player with every part of its skin, made again for another player only, and
    /// never in the table of the world; it follows the mouse by a fraction of a degree a pixel.
    #[test]
    fn portrait_is_a_player_of_its_own() {
        let mut all = Entities { type_names: vec!["minecraft:pig".into(), "minecraft:player".into()], ..Default::default() };
        let mut kept = None;
        let first = portrait(&mut kept, &mut all, 7).expect("portrait");
        assert_eq!((first.kind.as_str(), first.uuid, first.meta_byte(16)), ("player", 7, 0x7f));
        let stamp = first.meta.stamp();
        assert_eq!(portrait(&mut kept, &mut all, 7).expect("portrait").meta.stamp(), stamp);
        assert_eq!(portrait(&mut kept, &mut all, 8).expect("portrait").uuid, 8);
        assert!(all.map.is_empty());
        let rect = [100.0, 20.0, 210.0, 180.0];
        // Eyes 47.34 above the middle: (0.9625 − 1.62) × 72.
        let (_, straight) = portrait_pose(rect, (155.0, 100.0 - 47.34));
        assert!(straight.iter().zip([180.0, 180.0, 0.0]).all(|(a, b)| (a - b).abs() < 1e-3), "{straight:?}");
        // 40 pixels to the left: atan(0.1) × 20 degrees for the body, twice for the head.
        let (_, [body, head, _]) = portrait_pose(rect, (115.0, 100.0));
        assert!((body - 181.993_37).abs() < 1e-3 && (head - 183.986_74).abs() < 1e-3, "{body} {head}");
    }

    /// The player of the inventory looks straight ahead with the mouse at the height of its eyes (19.725
    /// above the middle of its frame, 23.275 from the top of the screen), lower when it is below.
    #[test]
    fn the_player_of_the_inventory_follows_the_mouse_from_its_eyes() {
        let rect = [26.0, 8.0, 75.0, 78.0];
        let turn = |mouse| turned(rect, (30.0, 0.0625), [1.8, 1.62], mouse, 0.025);
        let straight = turn((50.5, 23.275));
        assert!(straight.iter().all(|a| a.abs() < 1e-3), "{straight:?}");
        // Middle of the frame: atan(-19.725 / 40) x 20 degrees.
        let [side, up] = turn((50.5, 43.0));
        assert!(side == 0.0 && (up + 9.163).abs() < 1e-2, "{side} {up}");
        // Sneaking: a box of 1.5, eyes at 1.27.
        let [_, up] = turned(rect, (30.0, 0.0625), [1.5, 1.27], (50.5, 43.0 - 13.725), 0.025);
        assert!(up.abs() < 1e-3, "{up}");
    }

    /// Every quantity reads as before; those a stack can hold are not written again.
    #[test]
    fn quantities_a_stack_can_hold_are_written_once() {
        for count in (-3..200).chain([i32::MIN, i32::MAX]) {
            let chars = quantity_chars(count);
            assert_eq!(*chars, *crate::gui::plain(&count.to_string()), "quantity {count}");
            assert_eq!(matches!(chars, Cow::Borrowed(_)), (0..100).contains(&count), "quantity {count}");
        }
    }

    /// Titles and stacks of a special container drawn from what the previous frames kept, against
    /// the same frames drawn with nothing kept: layers equal to the byte, over title, item, count
    /// and language changes. Each frame is drawn twice: the second one styles no title again and
    /// evaluates the items in the same storage. Without an installed game or a GPU: skipped
    /// (`RUSTCRAFT_OPT_REQUIRE=1`: failure).
    #[test]
    fn kept_titles_and_item_buffers_draw_like_fresh_ones() {
        use rc_text::Component;
        let Some(e) = tests_opt::env() else { return };
        let world = TooltipWorld::new();
        let mut inventory = PlayerInventory::default();
        inventory.open(1, Kind::Special(Sp::Anvil), None);
        let mut guis = [false, true].map(|_| {
            let ids = world.data.items.iter().map(|i| i.model.as_str());
            let models = rc_assets::item::ItemModels::load(&e.assets, ids);
            tests_opt::gui_with_item_models(&e, tests_opt::ALL, Some(models))
        });
        let base = e.assets.read("assets/minecraft/lang/en_us.json").unwrap_or_default();
        let french = r#"{"container.inventory": "Inventaire", "container.repair": "Réparer et nommer"}"#;
        let repair = || Some(Component::translate("container.repair", vec![]));
        // Title, title place (below zero: centred), item, count, French.
        let frames: [(Option<Component>, i32, &str, i32, bool); 7] = [
            (repair(), 60, "stone", 64, false),
            (repair(), 60, "diamond_sword", 1, false),
            (repair(), -88, "diamond_sword", 1, false),
            (Some(Component::text("Forge")), -88, "leather_chestplate", 2, false),
            (None, 60, "air", 1, false),
            (repair(), 60, "stone", 120, false),
            (repair(), 60, "stone", 7, true),
        ];
        let mut seen = hashbrown::HashSet::new();
        for (n, (title, title_x, item_name, count, in_french)) in frames.into_iter().enumerate() {
            inventory.container.as_mut().expect("anvil open").title = title;
            let mut st = world.stack(&format!("minecraft:{item_name}"), vec![]);
            st.count = count;
            if in_french {
                for gui in &mut guis {
                    gui.lang = std::sync::Arc::new(rc_text::Lang::load(&base, Some(french.as_bytes()), None));
                }
            }
            let it = HotbarItems { inv: &inventory, ..world.items() };
            let draw = |gui: &mut Gui| {
                gui.begin(1600, 900);
                let c = inventory.container.as_ref().expect("anvil open");
                let mut cx = Ctx {
                    gui,
                    queue: &e.queue,
                    inv: &inventory,
                    it: &it,
                    gx: 100,
                    gy: 50,
                    mouse: None,
                    enchantments: &[],
                };
                titles(&mut cx, c, Some((title_x, 6)), Some((8, 72)));
                fake_stack(cx.gui, &e.queue, &it, &st, 120, 80);
            };
            for repeat in 0..2 {
                draw(&mut guis[1]);
                let from_kept = tests_opt::layer_bytes(&guis[1]);
                // The reference starts with nothing kept, then what was kept is put back.
                let kept = (TITLES.take(), ITEM_BUFFERS.take());
                draw(&mut guis[0]);
                TITLES.set(kept.0);
                ITEM_BUFFERS.set(kept.1);
                assert!(tests_opt::layer_bytes(&guis[0]) == from_kept, "frame {n}.{repeat}: layers differ");
                seen.insert(from_kept);
            }
            let storage = || {
                let (layers, key) = ITEM_BUFFERS.take();
                let at = (layers.as_ptr(), key.as_ptr());
                ITEM_BUFFERS.set((layers, key));
                at
            };
            let before = storage();
            draw(&mut guis[1]);
            assert_eq!(storage(), before, "frame {n}: item evaluated in new storage");
            TITLES.with_borrow_mut(|kept| {
                kept.title.get(&guis[1], true, |_| panic!("frame {n}: title styled again"));
                kept.inventory.get(&guis[1], true, |_| panic!("frame {n}: label styled again"));
            });
        }
        assert_eq!(seen.len(), 7, "every frame shows something else");
    }
}
