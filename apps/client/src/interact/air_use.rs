//! Items used in the air that are done at once: thrown, worn, opened. The game's client uses the
//! stack itself, without waiting for the server (which sends the thrown entity and its sound).

use rc_physics::ray::Fluids;
use rc_proto_v777::item::ItemStack;

use super::UseRes;
use crate::inventory::PlayerInventory;

/// Ticks a bundle empties itself for.
const BUNDLE_TICKS: i32 = 200;

/// What a click in the air makes of an item done at once.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum AtOnce {
    /// One is thrown or used up, and the arm swings.
    Thrown,
    /// The arm swings; the server does the rest.
    Swing,
    /// Used up without a swing (a knowledge book without recipes).
    Spent,
    /// Held until released, the arm swinging or not.
    Held { ticks: i32, swing: bool },
}

impl AtOnce {
    /// `gliding`: the player glides; `portal_frame`: it aims at an end portal frame; `recipes`: its
    /// stack teaches recipes.
    pub(super) fn of(item: &str, gliding: bool, portal_frame: bool, recipes: bool) -> Option<AtOnce> {
        Some(match item.strip_prefix("minecraft:").unwrap_or(item) {
            "snowball" | "egg" | "blue_egg" | "brown_egg" | "ender_pearl" | "splash_potion" | "lingering_potion"
            | "experience_bottle" | "wind_charge" => AtOnce::Thrown,
            "knowledge_book" if recipes => AtOnce::Thrown,
            "knowledge_book" => AtOnce::Spent,
            "fishing_rod" | "map" | "written_book" => AtOnce::Swing,
            "firework_rocket" if gliding => AtOnce::Swing,
            "ender_eye" if !portal_frame => AtOnce::Held { ticks: 0, swing: false },
            name if name.ends_with("bundle") => AtOnce::Held { ticks: BUNDLE_TICKS, swing: true },
            _ => return None,
        })
    }
}

impl crate::App {
    pub(super) fn use_at_once(&mut self, hand: usize, stack: &ItemStack, name: &str) -> UseRes {
        let portal_frame = name == "minecraft:ender_eye" && {
            let hit = self.item_ray(Fluids::None);
            let block = self.data.block_of(self.act_state(hit.pos));
            !hit.miss && block.is_some_and(|b| b.name == "minecraft:end_portal_frame")
        };
        let recipes = self.component_ids.of("recipes").and_then(|id| stack.component(id)).is_some_and(|b| b[0] > 0);
        match AtOnce::of(name, self.player.fall_flying, portal_frame, recipes) {
            Some(AtOnce::Thrown) => {
                self.use_one_held(hand);
                UseRes::Success { swing: true }
            }
            Some(AtOnce::Spent) => {
                self.use_one_held(hand);
                UseRes::Fail
            }
            Some(AtOnce::Swing) => UseRes::Success { swing: true },
            Some(AtOnce::Held { ticks, swing }) => {
                self.start_using(hand, stack.item, ticks);
                UseRes::Success { swing }
            }
            None => UseRes::Pass,
        }
    }

    /// Armor or elytra put on from the hand: exchanged at once with what the slot holds, unless
    /// it is the same or may not be taken off.
    pub(super) fn put_on(&mut self, hand: usize, stack: &ItemStack) -> UseRes {
        if !worn_by_a_click(self.item_name(stack.item)) {
            return UseRes::Pass;
        }
        let info = usize::try_from(stack.item).ok().and_then(|i| self.data.items.get(i));
        let Some(worn) = info.and_then(|i| 10usize.checked_sub(usize::from(i.equip_slot))) else { return UseRes::Pass };
        let bound = self.inventory.menu.get(worn).and_then(Option::as_ref).is_some_and(|stack| {
            let hold = crate::stack::Hold::NONE;
            let view = crate::stack::StackRef { stack, info: None, ids: &self.component_ids, data: &self.data, hold };
            crate::hand::enchantment_level(&view, &self.screens.hasher.enchantments, "minecraft:binding_curse") > 0
        });
        let creative = self.env.game_mode == 1;
        if bound && !creative {
            return UseRes::Fail;
        }
        let max = self.inventory.menu.get(worn).and_then(Option::as_ref).map_or(1, |s| self.max_stack(s));
        let (held, selected) = (self.held_menu_slot(hand), self.hud.selected);
        if self.inventory.put_on(held, worn, creative, selected, max) {
            UseRes::Success { swing: true }
        } else {
            UseRes::Fail
        }
    }

    /// Sound of a spear raised, that the server sends to the others only.
    pub(super) fn play_spear_raised(&mut self, item: &str) {
        if let Some(a) = self.audio.get() {
            a.play(spear_raised_sound(item), rc_audio::Category::Player, Some(self.player.pos), 1.0, 1.0, None);
        }
    }

    /// Fuel put in the furnace minecart `id`: one unit leaves the hand, as long as this client
    /// believes there is room (it counts only what it put in itself, as the game's does).
    pub(super) fn feed_furnace_minecart(&mut self, hand: usize, id: i32) {
        let item = self.hand_stack(hand).map(|s| s.item);
        let fuel =
            item.is_some_and(|i| crate::menu_special::in_tag("minecraft:furnace_minecart_fuel", i) == Some(true));
        let (slot, infinite) = (self.held_menu_slot(hand), self.world_sounds.instabuild);
        if fuel && let Some(e) = self.entities.map.get_mut(&id) {
            put_fuel(&mut e.furnace_fuel, &mut self.inventory, slot, infinite);
        }
    }
}

fn spear_raised_sound(item: &str) -> &'static str {
    if item == "minecraft:wooden_spear" { "minecraft:item.spear_wood.use" } else { "minecraft:item.spear.use" }
}

/// The use of `item` that just succeeded is over: nothing is held on (`held_on`), unless the item
/// is one held for long whose click ends no use, a loaded crossbow. No cooldown then: the game
/// starts it only for items used at once.
pub(super) fn over_at_once(item: &str, held_on: bool) -> bool {
    !held_on && item != "minecraft:crossbow"
}

/// A click puts wearable `item` on; carved pumpkins and heads go on the head from the inventory only.
fn worn_by_a_click(item: &str) -> bool {
    !(item.ends_with("carved_pumpkin") || item.ends_with("_head") || item.ends_with("_skull"))
}

/// One fuel burns 3600 ticks, 32000 at most in the minecart.
fn add_fuel(fuel: &mut i32) -> bool {
    let room = *fuel + 3600 <= 32000;
    if room {
        *fuel += 3600;
    }
    room
}

/// The fuel of `slot` put in a minecart that has room for it: one unit goes, unless `infinite`.
fn put_fuel(fuel: &mut i32, inventory: &mut PlayerInventory, slot: usize, infinite: bool) {
    if add_fuel(fuel) && !infinite {
        inventory.take_one(slot);
    }
}

#[cfg(test)]
mod tests {
    use super::{AtOnce, over_at_once, put_fuel, spear_raised_sound, worn_by_a_click};
    use crate::inventory::PlayerInventory;

    #[test]
    fn a_click_does_not_put_a_head_on() {
        let worn = |item: &str| worn_by_a_click(&format!("minecraft:{item}"));
        assert!(["iron_helmet", "turtle_helmet", "elytra", "golden_boots"].into_iter().all(worn));
        assert!(!["carved_pumpkin", "player_head", "wither_skeleton_skull"].into_iter().any(worn));
    }

    /// A pearl leaves its cooldown at the click; a bow being drawn and a crossbow, loaded or being
    /// loaded, do not, even when the stack carries a cooldown of its own.
    #[test]
    fn a_shot_crossbow_leaves_no_cooldown() {
        assert!(over_at_once("minecraft:ender_pearl", false));
        assert!(!over_at_once("minecraft:bow", true));
        assert!(!over_at_once("minecraft:crossbow", true));
        assert!(!over_at_once("minecraft:crossbow", false));
    }

    /// A furnace minecart takes eight fuels from the hand, which keeps the ninth, and all of them
    /// with infinite materials.
    #[test]
    fn a_furnace_minecart_fills_up_from_the_hand() {
        const HELD: usize = 36;
        let left_of_ten = |infinite: bool| {
            let mut inv = PlayerInventory::default();
            let coal = rc_proto_v777::item::ItemStack { item: 1, count: 10, added: Vec::new(), removed: Vec::new() };
            inv.menu[HELD] = Some(coal);
            let mut fuel = 0;
            for _ in 0..10 {
                put_fuel(&mut fuel, &mut inv, HELD, infinite);
            }
            assert_eq!(fuel, 8 * 3600);
            inv.menu[HELD].as_ref().map_or(0, |s| s.count)
        };
        assert_eq!([left_of_ten(false), left_of_ten(true)], [2, 10]);
    }

    /// A wooden spear is raised with a sound of its own.
    #[test]
    fn a_raised_spear_is_heard() {
        let sound = |spear: &str| spear_raised_sound(&format!("minecraft:{spear}_spear"));
        assert_eq!(sound("wooden"), "minecraft:item.spear_wood.use");
        for spear in ["stone", "copper", "iron", "golden", "diamond", "netherite"] {
            assert_eq!(sound(spear), "minecraft:item.spear.use", "{spear}");
        }
    }

    /// What is thrown leaves the hand at once; the rest only swings, holds or passes the hand on.
    #[test]
    fn a_thrown_item_leaves_the_hand_at_once() {
        let of = |item: &str| AtOnce::of(item, false, false, false);
        for item in ["snowball", "brown_egg", "ender_pearl", "splash_potion", "experience_bottle", "wind_charge"] {
            assert_eq!(of(&format!("minecraft:{item}")), Some(AtOnce::Thrown), "{item}");
        }
        assert_eq!(of("minecraft:map"), Some(AtOnce::Swing));
        assert_eq!(of("minecraft:fishing_rod"), Some(AtOnce::Swing));
        assert_eq!(of("minecraft:knowledge_book"), Some(AtOnce::Spent));
        assert_eq!(AtOnce::of("minecraft:knowledge_book", false, false, true), Some(AtOnce::Thrown));
        assert_eq!(of("minecraft:red_bundle"), Some(AtOnce::Held { ticks: 200, swing: true }));
        assert_eq!(of("minecraft:ender_eye"), Some(AtOnce::Held { ticks: 0, swing: false }));
        assert_eq!(AtOnce::of("minecraft:ender_eye", false, true, false), None, "on an end portal frame");
        assert_eq!(of("minecraft:firework_rocket"), None, "on foot");
        assert_eq!(AtOnce::of("minecraft:firework_rocket", true, false, false), Some(AtOnce::Swing));
        assert_eq!(of("minecraft:carrot_on_a_stick"), None);
    }
}
