//! Network stacks (`item-components.md`): components of the disk form (save NBT)
//! translated into the network encoding that the client decodes, and back (stack placed in creative).
//! The values follow the one description of `rc_commands` (`component_net`); the server and the
//! client compute the same fingerprints, so menu synchronisation stays consistent.

use hashbrown::HashMap;

use rc_commands::component_net::{self, RegistryIds};
use rc_proto::nbt::Nbt;
use rc_proto_v777::container::{ComponentHasher, FingerprintedStack};
use rc_proto_v777::item::ItemStack;

use crate::items::Items;
use crate::player::Stack;

const COMPONENT: &str = "minecraft:data_component_type";

/// Registries useful for encoding components.
pub struct NetCodec {
    /// Synchronised registries, in the order they were sent; the version data numbers the others.
    synced: HashMap<String, Vec<String>>,
    pub hasher: ComponentHasher,
}

/// Numbers of the registry entries on this server's connections.
pub(crate) struct Numbers<'a> {
    codec: &'a NetCodec,
    items: &'a Items,
}

impl RegistryIds for Numbers<'_> {
    fn id(&self, registry: &str, name: &str) -> Option<i32> {
        match self.codec.synced.get(registry) {
            Some(entries) => entries.iter().position(|n| n == name).map(|i| i as i32),
            None => self.items.data.registry_id(registry, name).map(|i| i as i32),
        }
    }

    fn name(&self, registry: &str, id: i32) -> Option<&str> {
        let entries = match self.codec.synced.get(registry) {
            Some(entries) => entries,
            None => &self.items.data.registry(registry)?.entries,
        };
        entries.get(usize::try_from(id).ok()?).map(String::as_str)
    }
}

impl NetCodec {
    pub fn new(data: &rc_data::VersionData, regs: &crate::registries::Registries) -> NetCodec {
        let reg = |n: &str| data.registry(n).map(|r| r.entries.clone()).unwrap_or_default();
        let hasher = ComponentHasher {
            components: reg(COMPONENT),
            enchantments: regs.entries("minecraft:enchantment").to_vec(),
            potions: reg("minecraft:potion"),
        };
        NetCodec { synced: regs.synced.iter().cloned().collect(), hasher }
    }

    pub(crate) fn numbers<'a>(&'a self, items: &'a Items) -> Numbers<'a> {
        Numbers { codec: self, items }
    }

    /// Full network stack.
    pub fn to_net(&self, items: &Items, s: &Stack) -> Option<ItemStack> {
        if s.count <= 0 {
            return None;
        }
        let item = items.id(&s.id)?;
        let (added, removed) = component_net::encode_patch(s.components.as_ref(), &self.numbers(items));
        Some(ItemStack {
            item,
            count: s.count,
            added: added.into_iter().map(|(ty, b)| (ty as u16, b.into_boxed_slice())).collect(),
            removed: removed.into_iter().map(|ty| ty as u16).collect(),
        })
    }

    pub fn hashed(&self, items: &Items, s: Option<&Stack>) -> Option<FingerprintedStack> {
        s.and_then(|s| self.to_net(items, s)).map(|n| self.hasher.stack(&n))
    }

    /// Network stack → disk form (a component that does not read is left out).
    pub fn from_net(&self, items: &Items, s: &ItemStack) -> Option<Stack> {
        let id = items.name(s.item)?.to_owned();
        if s.count <= 0 || id == "minecraft:air" {
            return None;
        }
        let ids = self.numbers(items);
        let mut fields = Vec::new();
        for (ty, bytes) in &s.added {
            let Some(name) = ids.name(COMPONENT, i32::from(*ty)) else { continue };
            if let Some(v) = component_net::decode(name, bytes, &ids) {
                fields.push((name.to_owned(), v));
            }
        }
        for ty in &s.removed {
            if let Some(name) = ids.name(COMPONENT, i32::from(*ty)) {
                fields.push((format!("!{name}"), Nbt::Compound(Vec::new())));
            }
        }
        let mut st = Stack { id, count: s.count, components: (!fields.is_empty()).then_some(Nbt::Compound(fields)) };
        crate::items::normalize_patch(&mut st);
        Some(st)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use rc_proto::Reader;
    use rc_proto::varint::write_varint as vi;
    use rc_proto_v777::item::ItemCodec;

    use super::*;

    /// Codec and items of the version data and the player's jar (absent: test skipped).
    fn setup() -> Option<(NetCodec, Items)> {
        let data = Arc::new(rc_testdata::version_data()?);
        let jar = rc_testdata::need(crate::registries::client_jar(&data), "player's jar")?;
        let jar = crate::registries::Jar::read(&jar).expect("jar");
        let regs = crate::registries::load_jar(&jar, &data);
        let items = Items::new(data.clone(), &regs.tags);
        Some((NetCodec::new(&data, &regs), items))
    }

    fn c(v: Vec<(&str, Nbt)>) -> Nbt {
        Nbt::Compound(v.into_iter().map(|(k, x)| (k.to_owned(), x)).collect())
    }

    fn stack(id: &str, count: i32, components: Vec<(&str, Nbt)>) -> Stack {
        Stack { id: id.into(), count, components: Some(c(components)) }
    }

    /// The stack goes out as the game frames it (the protocol reader, which splits the
    /// components by their kind, finds the same stack and nothing after it) and comes back from
    /// the creative packet with the same components.
    fn round_trip(codec: &NetCodec, items: &Items, s: &Stack) -> Stack {
        let net = codec.to_net(items, s).expect("network stack");
        let mut w = Vec::new();
        vi(&mut w, net.count);
        vi(&mut w, net.item);
        vi(&mut w, net.added.len() as i32);
        vi(&mut w, net.removed.len() as i32);
        for (ty, b) in &net.added {
            vi(&mut w, i32::from(*ty));
            w.extend_from_slice(b);
        }
        for ty in &net.removed {
            vi(&mut w, i32::from(*ty));
        }
        let mut r = Reader::new(&w);
        let reg = |n: &str| items.data.registry(n).map(|r| r.entries.clone()).unwrap_or_default();
        let splitter = ItemCodec::new(&codec.hasher.components, &reg("minecraft:consume_effect_type"));
        let split = splitter.read_stack(&mut r).expect("stack framed like the game").expect("stack");
        assert!(r.is_empty(), "{}: bytes left after the stack", s.id);
        assert_eq!(split, net, "{}: components split like the game", s.id);
        codec.from_net(items, &net).expect("stack received")
    }

    /// The component without a network form of its own goes out as NBT and comes back.
    #[test]
    fn intangible_projectile_is_sent_as_nbt() {
        let Some((codec, items)) = setup() else { return };
        // A crossbow loaded in creative: its arrow cannot be picked up again.
        let arrow = stack("minecraft:arrow", 1, vec![("minecraft:intangible_projectile", c(vec![]))]);
        let crossbow = stack(
            "minecraft:crossbow",
            1,
            vec![("minecraft:charged_projectiles", Nbt::List(vec![arrow.to_nbt(None)]))],
        );
        let back = round_trip(&codec, &items, &arrow);
        assert!(crate::items::same(&back, &arrow), "{back:?}");
        let ty = items.data.registry_id(COMPONENT, "minecraft:intangible_projectile").unwrap() as u16;
        let net = codec.to_net(&items, &arrow).expect("network stack");
        let bytes = net.component(ty).expect("component sent");
        assert!(codec.hasher.hash(ty, bytes).is_some(), "fingerprint of the received bytes");
        let _ = round_trip(&codec, &items, &crossbow);
    }

    /// Potion with its own effects, one without a duration and with an amplifier past 127, which
    /// its saved byte writes as a negative number.
    fn brew() -> Stack {
        let effects = Nbt::List(vec![
            c(vec![
                ("id", Nbt::String("minecraft:speed".into())),
                ("amplifier", Nbt::Byte(1)),
                ("duration", Nbt::Int(200)),
                ("show_icon", Nbt::Byte(1)),
            ]),
            c(vec![
                ("id", Nbt::String("minecraft:luck".into())),
                ("amplifier", Nbt::Byte(255u8 as i8)),
                ("show_icon", Nbt::Byte(1)),
            ]),
        ]);
        stack(
            "minecraft:potion",
            1,
            vec![(
                "minecraft:potion_contents",
                c(vec![
                    ("potion", Nbt::String("minecraft:swiftness".into())),
                    ("custom_color", Nbt::Int(0x12_3456)),
                    ("custom_effects", effects),
                    ("custom_name", Nbt::String("brew".into())),
                ]),
            )],
        )
    }

    #[test]
    fn received_potion_keeps_its_own_effects() {
        let Some((codec, items)) = setup() else { return };
        let potion = brew();
        let back = round_trip(&codec, &items, &potion);
        assert!(crate::items::same(&back, &potion), "{back:?}");
    }

    /// Shulker box holding a stack, a gap, then a potion.
    #[test]
    fn received_shulker_box_keeps_its_contents() {
        let Some((codec, items)) = setup() else { return };
        let potion = brew();
        let diamonds = Stack { id: "minecraft:diamond".into(), count: 3, components: None };
        let slot = |k: i32, s: &Stack| c(vec![("slot", Nbt::Int(k)), ("item", s.to_nbt(None))]);
        let shulker = stack(
            "minecraft:shulker_box",
            1,
            vec![("minecraft:container", Nbt::List(vec![slot(0, &diamonds), slot(2, &potion)]))],
        );
        // Read as from the disk: a single item says nothing of its quantity.
        let shulker = Stack::from_nbt(&shulker.to_nbt(None)).expect("shulker box");
        let back = round_trip(&codec, &items, &shulker);
        assert!(crate::items::same(&back, &shulker), "{back:?}");
    }
}
