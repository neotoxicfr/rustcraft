//! Looks of worn equipment: the equipment definition named by the `equippable` component of the
//! stack itself, otherwise by its item. A look is a number on 12 bits, small enough for the keys the
//! layers of the entities are kept under.

use super::*;

/// Look that no equipment definition describes: worn, but nothing drawn.
const UNKNOWN: u32 = 0xfff;

pub(super) struct Looks {
    /// Equipment definitions in alphabetical order: look number − 1.
    names: Vec<String>,
    numbers: HashMap<String, u32>,
    /// Slot and look of each item of the registry, for the stacks without a component of their own.
    items: Vec<Option<(u8, u32)>>,
}

impl Looks {
    pub(super) fn new(equipment: &Equipment, items: &[rc_data::ItemInfo]) -> Self {
        let mut names: Vec<String> = equipment.keys().cloned().collect();
        names.sort_unstable();
        names.truncate(UNKNOWN as usize - 1);
        let numbers = names.iter().zip(1..).map(|(name, number)| (name.clone(), number)).collect();
        let mut looks = Looks { names, numbers, items: Vec::new() };
        let item = |i: &rc_data::ItemInfo| {
            (!i.equip_asset.is_empty()).then(|| (i.equip_slot, looks.number(&i.equip_asset)))
        };
        looks.items = items.iter().map(item).collect();
        looks
    }

    fn number(&self, name: &str) -> u32 {
        self.numbers.get(name).copied().unwrap_or(UNKNOWN)
    }

    /// Slot (code of `ItemInfo::equip_slot`) and look of a stack; `equippable`: id of the component.
    pub(super) fn of(&self, stack: &rc_proto_v777::item::ItemStack, equippable: Option<u16>) -> Option<(u8, u32)> {
        if equippable.is_some_and(|id| stack.removed.contains(&id) || stack.component(id).is_some()) {
            let (slot, look) = crate::stack::worn_look(stack, None, equippable)?;
            return Some((slot, self.number(&look)));
        }
        usize::try_from(stack.item).ok().and_then(|i| *self.items.get(i)?)
    }

    /// Equipment definition of a look: `None` for 0 (no look), an empty name for an unknown one.
    pub(super) fn name(&self, look: u32) -> Option<&str> {
        let index = look.checked_sub(1)?;
        Some(self.names.get(index as usize).map_or("", String::as_str))
    }
}
