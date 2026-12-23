//! What a block just placed shows of its item, before the server sends its data: patterns of a
//! banner, skin of a head, sherds of a pot, items of a shelf or a campfire, text of a sign.

use rc_proto::Reader;
use rc_proto::varint::read_varint;
use rc_proto_v777::item::ItemStack;

use super::click_blocks::HeldStack;
use crate::block_entities::{Data, Kind, Profile, SignFace, Stack};

impl crate::App {
    /// Gives the block entity placed at `pos` what `stack` carries for it.
    pub(super) fn fill_placed(&mut self, pos: [i32; 3], stack: &ItemStack) {
        let Some(kind) = self.block_entities.get(pos).map(|e| e.kind) else { return };
        if let Some(data) = contents_of(&self.held_facts(Some(stack)), kind) {
            self.block_entities.fill_placed(pos, data);
        }
    }
}

/// Data an entity of type `kind` takes from the components of its item, for the types that show it.
pub(super) fn contents_of(held: &HeldStack<'_>, kind: Kind) -> Option<Data> {
    let stack = held.stack?;
    let component = |name: &str| held.components.of(name).and_then(|id| stack.component(id));
    Some(match kind {
        Kind::Banner => {
            let layers = crate::item_special::data("minecraft:banner", "", component("banner_patterns"), None);
            let registry = crate::screens_work::PATTERNS.read().unwrap_or_else(|p| p.into_inner());
            let layers = crate::item_special::patterns(&layers[1..], &registry);
            Data::Banner(layers.map(|(asset, dye)| (format!("entity/banner/{asset}"), dye as u8)).collect())
        }
        Kind::Skull => {
            let (uuid, name, textures, _, _, patch) = crate::item_special::parse_profile(component("profile")?)?;
            let with_namespace = |id: String| if id.contains(':') { id } else { format!("minecraft:{id}") };
            Data::Skull(Some(Box::new(Profile { uuid, name, textures, patch_texture: patch.map(with_namespace) })))
        }
        Kind::DecoratedPot => {
            let mut bytes = Reader::new(component("pot_decorations")?);
            // Back, left, right, front, as the block entity keeps them.
            Data::Pot(std::array::from_fn(|_| optional_item(held, &mut bytes).map(|s| s.item)))
        }
        Kind::Shelf | Kind::Campfire => {
            let mut bytes = Reader::new(component("container")?);
            let filled = rc_proto::read_len(&mut bytes, 256).ok()?;
            let mut slots = vec![None; if kind == Kind::Campfire { 4 } else { 3 }];
            for slot in slots.iter_mut().take(filled) {
                *slot = optional_item(held, &mut bytes);
            }
            Data::Items(slots, false)
        }
        Kind::Sign | Kind::HangingSign => {
            let side = |name: &str| component(name).and_then(sign_side);
            let (front, back) = (side("sign_text_front"), side("sign_text_back"));
            if front.is_none() && back.is_none() {
                return None;
            }
            let blank = || SignFace { color: 15, ..SignFace::default() };
            Data::Sign(Box::new([front.unwrap_or_else(blank), back.unwrap_or_else(blank)]))
        }
        _ => return None,
    })
}

/// A stack that may be missing, by its item and count.
fn optional_item(held: &HeldStack<'_>, bytes: &mut Reader<'_>) -> Option<Stack> {
    if bytes.u8().ok()? != 1 {
        return None;
    }
    let s = held.components.codec.read_template(bytes).ok()?;
    Some(Stack { item: s.item, count: s.count })
}

/// One side of a sign: its lines, those shown to who filters the texts, dye, glow.
fn sign_side(bytes: &[u8]) -> Option<SignFace> {
    let r = &mut Reader::new(bytes);
    let lines = |r: &mut Reader<'_>| -> Option<[Option<rc_proto::nbt::Nbt>; 4]> {
        let mut lines = [None, None, None, None];
        for line in &mut lines {
            *line = rc_proto::nbt::read(r).ok()?;
        }
        Some(lines)
    };
    let messages = lines(r)?;
    let filtered = if r.u8().ok()? == 1 { lines(r)? } else { messages.clone() };
    let color = u8::try_from(read_varint(r).ok()?).ok()?;
    Some(SignFace { messages, filtered, color, glowing: r.u8().ok()? == 1 })
}

#[cfg(test)]
mod tests {
    use rc_proto::nbt::Nbt;
    use rc_proto::varint::write_varint;

    use super::*;
    use crate::item_use::UseIds;
    use crate::stack::ComponentIds;

    /// The sherds of a pot, the items of a shelf and the text of a sign show as soon as the block
    /// is placed. Before, the block was bare until the server had answered.
    #[test]
    fn a_placed_block_shows_what_its_item_carries() {
        let Some(d) = rc_testdata::version_data() else { return };
        let (ids, components) = (UseIds::new(&d), ComponentIds::new(&d));
        let shown = |component: &str, bytes: Vec<u8>, kind: Kind| {
            let id = components.of(component).expect("component");
            let stack = ItemStack { item: 1, count: 1, added: vec![(id, bytes.into())], removed: Vec::new() };
            contents_of(&HeldStack { stack: Some(&stack), data: &d, ids: &ids, components: &components }, kind)
        };
        // Present, item, count, no component changed.
        let one = |item: i32, count: i32| {
            let mut b = vec![1];
            write_varint(&mut b, item);
            write_varint(&mut b, count);
            b.extend([0, 0]);
            b
        };
        let pot = [vec![0], one(5, 1), vec![0], one(9, 1)].concat();
        assert_eq!(shown("pot_decorations", pot, Kind::DecoratedPot), Some(Data::Pot([None, Some(5), None, Some(9)])));
        let shelf = [vec![2], vec![0], one(7, 3)].concat();
        let kept = vec![None, Some(Stack { item: 7, count: 3 }), None];
        assert_eq!(shown("container", shelf, Kind::Shelf), Some(Data::Items(kept, false)));
        let mut sign = Vec::new();
        for line in ["a", "b", "", ""] {
            rc_proto::nbt::write(&mut sign, Some(&Nbt::String(line.into())));
        }
        sign.extend([0, 14, 1]);
        let Some(Data::Sign(sides)) = shown("sign_text_front", sign, Kind::Sign) else { panic!("sign text") };
        assert_eq!(sides[0].messages[1], Some(Nbt::String("b".into())));
        assert_eq!((sides[0].color, sides[0].glowing, sides[1].color), (14, true, 15));
        assert_eq!(shown("container", vec![0], Kind::Chest), None);
    }
}
