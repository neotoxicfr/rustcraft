//! Clicks of the crafter, the stonecutter and the beacon (`special-screens.md` § 3).

use super::*;
use crate::inventory::PlayerInventory;
use crate::menu::Kind;
use crate::screens::Click;

fn stack(item: i32, count: i32) -> ItemStack {
    ItemStack { item, count, added: Vec::new(), removed: Vec::new() }
}

/// Crafter open in window 1, with the packets that leave the client.
struct Crafter {
    data: std::sync::Arc<rc_data::VersionData>,
    session: rc_client::Session,
    peer: rc_client::memory::Peer,
    inv: PlayerInventory,
    spectator: bool,
}

impl Crafter {
    fn new() -> Crafter {
        let data = std::sync::Arc::new(rc_testdata::version_data().expect("version data missing (extraction)"));
        let (session, peer) = rc_client::memory::session(data.clone(), 1).expect("in-memory link");
        let mut inv = PlayerInventory::default();
        inv.open(1, Kind::Special(Sp::Crafter), None);
        Crafter { data, session, peer, inv, spectator: false }
    }

    /// Sends `click` as the screen does: sound pitch and packets.
    fn click(&mut self, slot: i16, button: i8, mode: i32) -> (Option<f32>, Vec<Vec<u8>>) {
        let click = Click { slot, button, mode };
        let link = &self.session.link;
        let pitch = crafter_switch_cell(&mut self.inv, click, self.spectator, link);
        let names = self.data.registry("minecraft:item").expect("item registry").entries.clone();
        let ids = crate::stack::ComponentIds::new(&self.data);
        let rules = crate::screens::ItemRules { infos: &self.data.items, names: &names, ids: &ids, data: &self.data };
        crate::screens::Screens::default().perform(&mut self.inv, &rules, false, link, click, &mut |_| ());
        (pitch, self.peer.packets.try_iter().collect())
    }

    /// The packet that switches `slot`, whose new state is `active`.
    fn switched(&self, slot: i32, active: bool) -> Vec<u8> {
        let mut w = Vec::new();
        rc_proto::varint::write_varint(&mut w, self.session.link.ids.container_slot_state_changed);
        rc_packets::special::write_slot_state(&mut w, slot, 1, active);
        w
    }

    fn off(&self, slot: usize) -> bool {
        self.inv.container.as_ref().expect("crafter").props[slot] == 1
    }
}

/// A right click on an empty cell switches it once, like a left one, before the click itself.
#[test]
fn either_button_switches_a_crafter_cell_before_the_click() {
    let mut c = Crafter::new();
    let (pitch, packets) = c.click(4, 1, 0);
    assert_eq!((pitch, c.off(4)), (Some(0.75), true));
    assert_eq!(packets.len(), 2, "the switch, then the click");
    assert_eq!(packets[0], c.switched(4, false));
    let (pitch, packets) = c.click(4, 0, 0);
    assert_eq!((pitch, c.off(4)), (Some(1.0), false));
    assert_eq!(packets[0], c.switched(4, true));
}

/// A spectator clicks on the cell without switching it.
#[test]
fn a_spectator_leaves_the_crafter_cell_alone() {
    let mut c = Crafter::new();
    c.spectator = true;
    let (pitch, packets) = c.click(4, 0, 0);
    assert_eq!((pitch, c.off(4), packets.len()), (None, false, 1));
}

/// A Shift-click never switches a cell, on or off.
#[test]
fn shift_click_leaves_the_crafter_cell_alone() {
    let mut c = Crafter::new();
    let (pitch, packets) = c.click(4, 0, 1);
    assert_eq!((pitch, c.off(4), packets.len()), (None, false, 1));
    c.click(4, 0, 0);
    let (pitch, packets) = c.click(4, 0, 1);
    assert_eq!((pitch, c.off(4), packets.len()), (None, true, 1));
}

/// An item on the cursor switches a disabled cell on and goes in with the same click; it leaves an
/// enabled one on.
#[test]
fn an_item_put_down_enables_the_crafter_cell() {
    let mut c = Crafter::new();
    c.click(2, 0, 0);
    c.inv.carried = Some(stack(1, 5));
    let (pitch, packets) = c.click(2, 0, 0);
    assert_eq!((pitch, c.off(2), packets.len()), (Some(1.0), false, 2));
    assert_eq!(c.inv.container.as_ref().expect("crafter").slots[2], Some(stack(1, 5)));
    c.inv.carried = Some(stack(1, 5));
    assert_eq!(c.click(3, 0, 0).0, None);
    assert!(!c.off(3));
}

/// Hotbar and off hand keys: a disabled cell comes back on only if the slot of the key holds
/// something; an enabled one never goes off that way.
#[test]
fn a_swap_key_enables_the_crafter_cell_only_with_an_item() {
    let mut c = Crafter::new();
    c.click(0, 0, 0);
    assert_eq!(c.click(0, 3, 2).0, None, "empty hotbar slot");
    assert_eq!(c.click(0, 40, 2).0, None, "empty off hand");
    c.inv.menu[39] = Some(stack(1, 5));
    assert_eq!(c.click(0, 3, 2).0, Some(1.0));
    assert!(!c.off(0));
    assert_eq!(c.click(1, 4, 2).0, None, "enabled cell");
    // The inventory slots and the result are not cells.
    assert_eq!((c.click(9, 0, 0).0, c.click(45, 0, 0).0, c.click(-999, 0, 0).0), (None, None, None));
}

/// Screen `s` open in an inventory, its corner at (100, 50).
fn open(s: Sp) -> PlayerInventory {
    let mut inv = PlayerInventory::default();
    inv.open(1, Kind::Special(s), None);
    inv
}

const CORNER: (i32, i32) = (100, 50);

fn at(x: i32, y: i32) -> (f32, f32) {
    ((CORNER.0 + x) as f32, (CORNER.1 + y) as f32)
}

/// Stonecutter: the left button alone chooses the recipe, at once, and empties the result; the second
/// click on it goes no further. Nothing past the list, nor above its area.
#[test]
fn stonecutter_chooses_once_with_the_left_button() {
    let mut inv = open(Sp::Stonecutter);
    let c = inv.container.as_mut().expect("stonecutter");
    c.props[0] = -1;
    (c.slots[0], c.slots[1]) = (Some(stack(2, 1)), Some(stack(1, 1)));
    c.extra.work.recipes = vec![None; 3];
    let second = at(52 + 16 + 1, 15);
    for b in [1, 2] {
        assert_eq!(press_at(c, Sp::Stonecutter, CORNER, second, b), Pressed::Nothing, "button {b}");
    }
    assert_eq!(press_at(c, Sp::Stonecutter, CORNER, at(52 + 16 + 1, 14), 0), Pressed::Nothing, "above the area");
    let sent = Pressed::Button(1, Some("minecraft:ui.stonecutter.select_recipe"));
    assert_eq!(press_at(c, Sp::Stonecutter, CORNER, second, 0), sent);
    assert_eq!((c.props[0], c.slots[1].clone()), (1, None), "chosen without waiting for the server");
    c.slots[1] = Some(stack(1, 1));
    assert_eq!(press_at(c, Sp::Stonecutter, CORNER, second, 0), Pressed::Done, "sent once");
    assert_eq!(press_at(c, Sp::Stonecutter, CORNER, at(52 + 1, 15 + 18), 0), Pressed::Nothing, "past the list");
    assert_eq!((c.props[0], c.slots[1].clone()), (1, Some(stack(1, 1))));
}

/// Loom: the left button chooses the pattern at once; a second click is sent too, without a sound;
/// nothing while no pattern is offered.
#[test]
fn loom_sends_every_click_and_sounds_once() {
    let mut inv = open(Sp::Loom);
    let c = inv.container.as_mut().expect("loom");
    c.props[0] = -1;
    c.extra.work.patterns = vec![0, 1, 2];
    let third = at(60 + 14 * 2 + 1, 13 + 1);
    assert_eq!(press_at(c, Sp::Loom, CORNER, third, 0), Pressed::Nothing, "no pattern shown");
    c.extra.work.show_patterns = true;
    assert_eq!(press_at(c, Sp::Loom, CORNER, third, 1), Pressed::Nothing, "right button");
    let sound = Some("minecraft:ui.loom.select_pattern");
    assert_eq!(press_at(c, Sp::Loom, CORNER, third, 0), Pressed::Button(2, sound));
    assert_eq!(c.props[0], 2, "chosen without waiting for the server");
    assert_eq!(press_at(c, Sp::Loom, CORNER, third, 0), Pressed::Button(2, None));
}

/// A list scrolled by a few pixels: the click goes to the button that shows there; the bar takes the
/// press and moves the list with the mouse.
#[test]
fn a_scrolled_list_answers_by_the_pixel() {
    let mut inv = open(Sp::Loom);
    let c = inv.container.as_mut().expect("loom");
    loom_list_changed(c, (0..43).collect(), true);
    let top = at(60 + 1, 13 + 1);
    assert_eq!(press_at(c, Sp::Loom, CORNER, at(119, 13 + 20), 0), Pressed::Nothing, "the bar");
    // 98 pixels hidden, 41 for the bar.
    list_of(c, Sp::Loom, CORNER).drag(&mut c.extra.work.scroll, at(119, 13 + 29));
    assert_eq!(c.extra.work.scroll.amount(), 9.0 * (98.0 / 41.0));
    c.extra.work.scroll.release();
    assert!(matches!(press_at(c, Sp::Loom, CORNER, top, 0), Pressed::Button(4, _)), "21 pixels: second row");
}

/// Enchanting table: the left button on an available line enchants, over its 19 pixels, without a
/// sound of the client.
#[test]
fn enchanting_lines_answer_to_the_left_button() {
    let mut inv = open(Sp::Enchant);
    let c = inv.container.as_mut().expect("table");
    c.props[..3].copy_from_slice(&[1, 5, 30]);
    (c.slots[0], c.slots[1]) = (Some(stack(1, 1)), Some(stack(2, 3)));
    c.extra.work.level = 10;
    let line = |i: i32| at(61, 14 + 19 * i + 18);
    assert_eq!(press_at(c, Sp::Enchant, CORNER, line(1), 1), Pressed::Nothing, "right button");
    assert_eq!(press_at(c, Sp::Enchant, CORNER, line(1), 0), Pressed::Button(1, None));
    assert_eq!(press_at(c, Sp::Enchant, CORNER, line(2), 0), Pressed::Nothing, "not enough levels");
}

/// Beacon: only the active buttons take the click, the left one; confirm needs a payment and an
/// effect. The keyboard reaches the same buttons: the effects before the payment slot, confirm and
/// cancel after it.
#[test]
fn beacon_buttons_answer_when_active() {
    use crate::slot_focus::tab;
    let mut inv = open(Sp::Beacon);
    let c = inv.container.as_mut().expect("beacon");
    c.extra.work.effects = ["speed", "haste"].map(|e| format!("minecraft:{e}")).to_vec();
    let haste = beacon_buttons(&c.extra.work, 0, 0).nth(1).map(|b| at(b.x + 11, b.y + 11)).expect("haste");
    let confirm = at(164 + 11, 107 + 11);
    assert_eq!(press_at(c, Sp::Beacon, CORNER, haste, 0), Pressed::Nothing, "no level");
    assert_eq!(press_at(c, Sp::Beacon, CORNER, confirm, 0), Pressed::Nothing, "nothing to confirm");
    c.props[0] = 1;
    for b in [1, 2] {
        assert_eq!(press_at(c, Sp::Beacon, CORNER, haste, b), Pressed::Nothing, "button {b}");
    }
    assert_eq!(press_at(c, Sp::Beacon, CORNER, haste, 0), Pressed::Beacon(1));
    assert_eq!(c.extra.work.primary, Some(1));
    assert_eq!(activate(c, Sp::Beacon, 0), Pressed::Beacon(0), "by the keyboard");
    assert_eq!(c.extra.work.primary, Some(0));
    c.slots[0] = Some(stack(1, 1));
    assert_eq!(press_at(c, Sp::Beacon, CORNER, confirm, 0), Pressed::Beacon(BEACON_CONFIRM));
    let mut all = nodes(c, Sp::Beacon, CORNER);
    all.extend(crate::slot_focus::slot_nodes(Kind::Special(Sp::Beacon), c.slots.len(), CORNER));
    let mut focus = None;
    let mut reached = Vec::new();
    for _ in 0..7 {
        focus = tab(&all, focus, false);
        reached.push(focus.expect("target"));
    }
    let b = |i: usize| Target::Button(i as u32);
    assert_eq!(reached[..5], [b(0), b(1), Target::Slot(0), b(BEACON_CONFIRM), b(BEACON_CANCEL)]);
    assert_eq!(reached[5..], [Target::Slot(1), Target::Slot(28)]);
}
