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
}

impl Crafter {
    fn new() -> Crafter {
        let data = std::sync::Arc::new(rc_testdata::version_data().expect("version data missing (extraction)"));
        let (session, peer) = rc_client::memory::session(data.clone(), 1).expect("in-memory link");
        let mut inv = PlayerInventory::default();
        inv.open(1, Kind::Special(Sp::Crafter), None);
        Crafter { data, session, peer, inv }
    }

    /// Sends `click` as the screen does, spectators aside: sound pitch and packets.
    fn click(&mut self, slot: i16, button: i8, mode: i32) -> (Option<f32>, Vec<Vec<u8>>) {
        let click = Click { slot, button, mode };
        let link = &self.session.link;
        let pitch = crafter_switch_cell(&mut self.inv, click, link);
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
        rc_proto_v777::special::write_slot_state(&mut w, slot, 1, active);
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

/// Stonecutter: nothing without a recipe, the cell under the mouse otherwise, nothing on the one
/// already chosen (the press then goes on to the slots); a cell past the end still answers.
#[test]
fn stonecutter_cells_answer_once() {
    let mut w = Work::default();
    // Cell 7: second row, last column.
    let at = (100.0 + 52.0 + 16.0 * 3.0 + 1.0, 50.0 + 14.0 + 18.0 + 1.0);
    assert_eq!(stonecutter_cell(&w, -1, 100, 50, at), None, "no recipe");
    w.recipes = vec![None; 9];
    assert_eq!(stonecutter_cell(&w, -1, 100, 50, at), Some(7));
    assert_eq!(stonecutter_cell(&w, 7, 100, 50, at), None, "already chosen");
    w.recipes.truncate(3);
    assert_eq!(stonecutter_cell(&w, 0, 100, 50, at), Some(7), "past the end of the list");
    assert_eq!(stonecutter_cell(&w, 0, 100, 50, (0.0, 0.0)), None);
}

/// Beacon: only the active buttons take the click; confirm needs a payment and an effect.
#[test]
fn beacon_buttons_take_the_click_when_active() {
    let mut inv = PlayerInventory::default();
    inv.open(1, Kind::Special(Sp::Beacon), None);
    let c = inv.container.as_mut().expect("beacon");
    let centre = |x: i32, y: i32| (x as f32 + 11.0, y as f32 + 11.0);
    let speed = beacon_buttons(&c.extra.work, 0, 0).next().map(|b| centre(b.x, b.y)).expect("speed");
    assert_eq!(beacon_button_at(c, 0, 0, speed), None, "no level");
    c.props[0] = 1;
    assert_eq!(beacon_button_at(c, 0, 0, speed), Some(0));
    assert_eq!(beacon_button_at(c, 0, 0, centre(190, 107)), Some(BEACON_CANCEL));
    assert_eq!(beacon_button_at(c, 0, 0, centre(164, 107)), None, "nothing to confirm");
    c.extra.work.primary = Some(3);
    c.slots[0] = Some(stack(1, 1));
    assert_eq!(beacon_button_at(c, 0, 0, centre(164, 107)), Some(BEACON_CONFIRM));
}
