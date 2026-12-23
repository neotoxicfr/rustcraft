//! Items held by others and shown on blocks: use of the other holders, needles of the local player
//! seen from outside, team of a holder, components kept on a shelf, special models on a shelf,
//! needles on blocks, flash over a carried chest. 26.3 data and game, windowless GPU; without
//! them, tests skipped (failure under `RUSTCRAFT_OPT_REQUIRE=1`).

use rc_assets::item::EvalEnv;
use rc_proto::nbt::Nbt;
use rc_proto_v777::entity::Meta;
use rc_proto_v777::item::ItemStack;

use super::tests_g2f03::Kit;
use super::*;
use crate::block_entities::{BlockEntities, Data};

/// The common test kit, with the special item models (shield, chest, head) the game loads.
fn kit() -> Option<Kit> {
    let mut k = super::tests_g2f03::kit()?;
    let install = rc_data::locate("26.3").expect("installed game");
    let assets = rc_assets::source::Assets::for_install(&install.client_jar, &[], None).expect("resources");
    k.r.special = crate::item_special::SpecialAssets::load(&assets, &k.r.source).geometry_only();
    Some(k)
}

fn stack(k: &Kit, name: &str) -> ItemStack {
    ItemStack { item: k.item(name), count: 1, added: vec![], removed: vec![] }
}

/// The living flags of `e` come from the server, then `ticks` pass.
fn use_flags(e: &mut Entity, flags: i8, duration: i32, ticks: usize) {
    e.meta.insert(8, Meta::Byte(flags));
    crate::entity_fx::learn_use(e, duration);
    for _ in 0..ticks {
        crate::entity_fx::use_tick(e, |_| None);
    }
}

/// Model that `e` shows in hand `slot` (0 main, 1 off).
fn held_model(k: &Kit, e: &Entity, slot: usize, name: &str) -> u32 {
    let stack = e.equipment[slot].as_ref().expect("stack held");
    let hold = crate::stack::Hold::worn(slot, false, false, crate::entity_fx::use_of_hand(e, slot));
    let info = k.r.source.items.get(stack.item as usize);
    let view = crate::stack::StackRef { stack, info, ids: &k.r.ids, data: &k.r.source, hold };
    let env = k.r.owner_env(e, "thirdperson_righthand");
    let (mut layers, mut key) = (Vec::new(), Vec::new());
    k.items.layers(name, &view.model().expect("model"), &view, &env, env.seed(), &mut layers, &mut key);
    layers[0].model
}

/// Sprite of the model that `e` shows in its main hand.
fn held_sprite(k: &Kit, e: &Entity, name: &str) -> String {
    let sprite = k.items.baked(held_model(k, e, 0, name)).expect("baked").quads()[0].sprite;
    k.items.sprite_names[sprite as usize].clone()
}

/// A skeleton draws its bow in front of the player: string of the third stage after 20 ticks, at
/// rest once released, and at rest while it uses what the other hand holds. The use of the local
/// player, published for its own hands, does not show.
#[test]
fn bow_of_another_holder_is_drawn() {
    let Some(mut k) = kit() else { return };
    let bow = stack(&k, "minecraft:bow");
    let shield = stack(&k, "minecraft:shield");
    let skeleton = |ready: &dyn Fn(&mut Entity)| {
        Kit::entity("skeleton", 7, |e| {
            e.equipment = std::array::from_fn(|_| None);
            e.equipment[0] = Some(bow.clone());
            e.equipment[1] = Some(shield.clone());
            ready(e);
        })
    };
    let rest = skeleton(&|_| {});
    let drawn = skeleton(&|e| use_flags(e, 1, 72000, 20));
    assert_eq!(held_sprite(&k, &rest, "minecraft:bow"), "minecraft:item/bow");
    assert_eq!(held_sprite(&k, &drawn, "minecraft:bow"), "minecraft:item/bow_pulling_2");
    let released = skeleton(&|e| {
        use_flags(e, 1, 72000, 20);
        use_flags(e, 0, 72000, 1);
    });
    assert_eq!(held_sprite(&k, &released, "minecraft:bow"), "minecraft:item/bow");
    // The other hand raises its shield: the bow rests, the shield no longer does.
    let guarding = skeleton(&|e| use_flags(e, 3, 72000, 20));
    assert_eq!(held_sprite(&k, &guarding, "minecraft:bow"), "minecraft:item/bow");
    assert_eq!(crate::entity_fx::use_of_hand(&guarding, 1), Some((20, 71980)));
    let shields = [&rest, &guarding].map(|e| held_model(&k, e, 1, "minecraft:shield"));
    assert_ne!(shields[0], shields[1], "shield raised");
    // As the frame draws them.
    let [rest, drawn] = [&rest, &drawn].map(|e| k.draw(e).0);
    assert_ne!(rest, drawn, "bow drawn");
}

/// An entity met already using an item keeps the pose of the use, which does not advance until its
/// living flags come again with something in the hand.
#[test]
fn use_lost_keeps_the_pose_without_ticks() {
    let mut e = Kit::entity("skeleton", 7, |_| {});
    // Met already using an item: nothing known in its hand yet.
    use_flags(&mut e, 1, 72000, 0);
    for _ in 0..5 {
        tick_pose(&mut e);
    }
    assert!(e.pose_anim.using);
    assert_eq!(e.pose_anim.use_ticks, 0);
    // Known: its ticks count.
    e.counted_use = None;
    e.equipment[0] = Some(ItemStack { item: 3, count: 1, added: vec![], removed: vec![] });
    use_flags(&mut e, 1, 72000, 0);
    for _ in 0..5 {
        tick_pose(&mut e);
    }
    assert!(e.pose_anim.use_ticks > 0);
}

/// Seen from outside, the needles of the local player follow where it looks; those of any other
/// living entity follow its body. An entity of a red team gives its colour to the `team` tint.
#[test]
fn needles_and_team_of_the_holder() {
    let Some(mut k) = kit() else { return };
    k.r.world.body_yaw = 90.0;
    let e = Kit::entity("zombie", 7, |e| e.body = 10.0);
    k.r.objects.local = 8;
    assert_eq!(k.r.owner_env(&e, "head").body_yaw(), 10.0);
    k.r.objects.local = 7;
    assert_eq!(k.r.owner_env(&e, "head").body_yaw(), 90.0);
    k.r.objects.local = 8;
    assert_eq!(k.r.owner_env(&e, "head").team_color(), None);
    k.r.team_rgb.insert(e.uuid, 0xff_5555);
    assert_eq!(k.r.owner_env(&e, "head").team_color(), Some(0xff_5555));
}

fn compound(fields: Vec<(&str, Nbt)>) -> Nbt {
    Nbt::Compound(fields.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
}

fn text(s: &str) -> Nbt {
    Nbt::String(s.to_owned())
}

/// `block` at (0, 64, 0) with the data `nbt`, sent by the server.
fn placed(k: &Kit, block: &str, facing: &str, nbt: &Nbt) -> BlockEntities {
    let name = format!("minecraft:{block}");
    let b = k.r.source.blocks.iter().find(|b| b.name == name).expect("block");
    let state = (b.first_state..b.first_state + b.state_count)
        .find(|&s| k.r.source.state_properties(s).any(|p| p == ("facing", facing)))
        .expect("state");
    let mut bes = BlockEntities::new(k.r.source.clone());
    bes.received.registry("minecraft:enchantment", &[("minecraft:sharpness".to_owned(), None)]);
    let mut kinds = k.r.source.registry("minecraft:block_entity_type").expect("types").entries.iter();
    let ty = if block.ends_with("shelf") { "minecraft:shelf" } else { &name };
    let kind = kinds.position(|n| n == ty).expect("type") as i32;
    bes.on_block_change([0, 64, 0], 0, state);
    bes.on_data([0, 64, 0], kind, Some(nbt));
    bes
}

fn shelf_items(items: Vec<(i8, Nbt)>) -> Nbt {
    let list = items
        .into_iter()
        .map(|(slot, item)| match item {
            Nbt::Compound(mut fields) => {
                fields.push(("Slot".to_owned(), Nbt::Byte(slot)));
                Nbt::Compound(fields)
            }
            other => other,
        })
        .collect();
    compound(vec![("Items", Nbt::List(list))])
}

/// Instances of the block entities `bes` alone.
fn draw_blocks(k: &mut Kit, bes: &BlockEntities) -> Vec<(u32, u32, u32, u32)> {
    let biome = |_, _, _| [0xff_ffff; 4];
    let visible = crate::render::FrameVisibility::everything();
    let items = std::mem::replace(&mut k.items, rc_assets::item::ItemModels::load(&rc_assets::Assets::new(vec![]), []));
    let frame = BlockFrame {
        pt: 0.0,
        origin: [0, 0],
        cam: [0.5, 65.0, 3.5],
        game_time: 0,
        min_y: -64,
        light: &|_, _, _| (15, 15),
        visible: &visible,
        items: Some(&items),
        render_distance: 12,
        top: 320,
        state: &|_, _, _| 0,
        scoping: false,
        biome_tints: &biome,
        cracked: &[],
    };
    k.r.instances.iter_mut().for_each(Vec::clear);
    k.r.mats.clear();
    k.r.push_block_entities(bes, &frame);
    let list = k.r.instances.iter().flatten().map(|(_, first, count, i)| (*first, *count, i.color, i.light)).collect();
    k.items = items;
    list
}

/// Enchanted sword and dyed chestplate on a shelf: the glint and the colour of the leather show;
/// a chest, a shield, a banner and a player head, whose models have no quads of their own, too.
#[test]
fn shelf_keeps_the_components_and_the_special_models() {
    let Some(mut k) = kit() else { return };
    let sword = |components: Vec<(&str, Nbt)>| {
        compound(vec![("id", text("minecraft:diamond_sword")), ("components", compound(components))])
    };
    let plain = placed(&k, "oak_shelf", "north", &shelf_items(vec![(0, sword(vec![]))]));
    let sharp = compound(vec![("minecraft:sharpness", Nbt::Int(5))]);
    let sharp = placed(&k, "oak_shelf", "north", &shelf_items(vec![(0, sword(vec![("minecraft:enchantments", sharp)]))]));
    let Data::Items(slots, _) = &sharp.get([0, 64, 0]).expect("shelf").data else { panic!("no items") };
    assert_eq!(slots[0].as_ref().map(|s| s.added.len()), Some(1), "enchantments kept");
    let (plain, sharp) = (draw_blocks(&mut k, &plain), draw_blocks(&mut k, &sharp));
    assert!(!plain.is_empty());
    assert_ne!(plain, sharp, "glint of the enchanted sword");
    let dyed = compound(vec![("minecraft:dyed_color", Nbt::Int(0x12_3456))]);
    let chestplate = compound(vec![("id", text("minecraft:leather_chestplate")), ("components", dyed)]);
    let dyed = placed(&k, "oak_shelf", "north", &shelf_items(vec![(1, chestplate)]));
    let colors: Vec<u32> = draw_blocks(&mut k, &dyed).iter().map(|i| i.2 & 0xff_ffff).collect();
    assert!(colors.contains(&0x56_3412), "leather dyed: {colors:x?}");
    for special in ["chest", "shield", "white_banner", "player_head"] {
        let one = compound(vec![("id", text(special))]);
        let shelf = placed(&k, "oak_shelf", "north", &shelf_items(vec![(1, one)]));
        assert!(!draw_blocks(&mut k, &shelf).is_empty(), "{special} drawn on a shelf");
    }
}

/// The compass of a shelf is read from the middle of the block and from what it leans on, that of
/// a campfire from nowhere: turning the player or the shelf's neighbour changes nothing.
#[test]
fn needles_of_a_shelf_and_of_a_campfire() {
    let Some(mut k) = kit() else { return };
    let world = |spawn: [i32; 3], tick: i64| crate::stack::HudEnv {
        dimension: "minecraft:overworld".into(),
        spawn: Some(("minecraft:overworld".into(), spawn)),
        game_time: tick,
        ..crate::stack::HudEnv::empty()
    };
    let compass = || shelf_items(vec![(0, compound(vec![("id", text("compass"))]))]);
    let shown = |k: &mut Kit, block: &str, facing: &str, spawn: [i32; 3], tick: i64| {
        k.r.world = world(spawn, tick);
        let bes = placed(k, block, facing, &compass());
        draw_blocks(k, &bes)
    };
    // Spawn point to the south, then to the north of the shelf.
    let south = shown(&mut k, "oak_shelf", "north", [0, 64, 1000], 1);
    let north = shown(&mut k, "oak_shelf", "north", [0, 64, -1000], 2);
    assert_ne!(south, north, "the needle finds the spawn point");
    let turned = shown(&mut k, "oak_shelf", "south", [0, 64, 1000], 3);
    assert_ne!(south, turned, "the needle turns with the shelf");
    // Nobody holds the food of a campfire: needle at zero.
    let one = shown(&mut k, "campfire", "north", [0, 64, 1000], 4);
    let two = shown(&mut k, "campfire", "north", [0, 64, -1000], 5);
    assert!(!one.is_empty());
    assert_eq!(one, two, "needle at rest over a campfire");
}

/// A chest carried by a TNT about to blow, or by a hurt carrier, takes the overlay of its carrier;
/// a head does not.
#[test]
fn overlay_covers_the_carried_chest() {
    let Some(mut k) = kit() else { return };
    let flash = 0x3_000f;
    for (block, covered) in [("chest", true), ("shulker_box", true), ("white_banner", true), ("creeper_head", false)] {
        let name = format!("minecraft:{block}");
        let state = k.r.source.blocks.iter().find(|b| b.name == name).expect("block").default_state;
        k.r.instances.iter_mut().for_each(Vec::clear);
        assert!(k.r.push_block(state, Mat4::IDENTITY, 0, flash), "{block} drawn");
        let special: Vec<u32> =
            k.r.instances.iter().flatten().filter(|i| i.0 == 0).map(|(.., instance)| instance.overlay).collect();
        assert!(!special.is_empty(), "{block}: special model");
        assert!(special.iter().all(|&o| (o == flash) == covered), "{block}: {special:x?}");
    }
}
