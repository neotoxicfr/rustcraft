//! Items held by others and shown on blocks: use of the other holders, needles of the local player
//! seen from outside, team of a holder, components kept on a shelf, special models on a shelf,
//! needles on blocks, flash over a carried chest, worn looks taken from the stack, component
//! conditions of a pack in the world. 26.3 data and game, windowless GPU; without them, tests
//! skipped (failure under `RUSTCRAFT_OPT_REQUIRE=1`).

use rc_assets::item::EvalEnv;
use rc_proto::nbt::Nbt;
use rc_packets::entity::Meta;
use rc_packets::item::ItemStack;

use super::tests_g2f03::Kit;
use super::*;
use crate::block_entities::{BlockEntities, Data};

/// The common test kit, with the special item models (shield, chest, head) the game loads.
fn kit() -> Option<Kit> {
    let mut k = super::tests_g2f03::kit()?;
    let install = rc_data::locate(rc_data::game::VERSION).expect("installed game");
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

/// A player met with its shield already raised holds it like any item, its use being unknown, until
/// its living flags come again; the pose ends with the ticks of the use (a horn blown to its end),
/// and with the item. The local player, whose use is not counted here, keeps the pose of its flags.
#[test]
fn arm_of_a_player_follows_the_known_use() {
    let Some(mut k) = kit() else { return };
    let [shield, horn] = ["minecraft:shield", "minecraft:goat_horn"].map(|n| Some(stack(&k, n)));
    k.r.objects.local = 1;
    let right_arm = |k: &Kit, e: &Entity| k.r.player_arm_poses(e, false).0[0];
    for kind in ["player", "mannequin"] {
        let mut e = Kit::entity(kind, 7, |_| {});
        // Its flags come before what it holds.
        use_flags(&mut e, 1, 0, 0);
        e.equipment[0] = shield.clone();
        assert_eq!(right_arm(&k, &e), arm::ITEM, "{kind} met on guard");
        use_flags(&mut e, 1, 72000, 3);
        assert_eq!(right_arm(&k, &e), arm::BLOCK, "{kind}: use known");
        // Another item in the hand: use lost.
        e.equipment[0] = horn.clone();
        use_flags(&mut e, 1, 140, 1);
        assert_eq!(right_arm(&k, &e), arm::ITEM, "{kind}: use lost");
        use_flags(&mut e, 0, 0, 0);
        use_flags(&mut e, 1, 140, 139);
        assert_eq!(right_arm(&k, &e), arm::HORN, "{kind}: last tick of the horn");
        use_flags(&mut e, 1, 140, 1);
        assert_eq!(right_arm(&k, &e), arm::ITEM, "{kind}: horn blown to its end");
    }
    let mut me = Kit::entity("player", 1, |e| e.equipment[0] = shield);
    me.meta.insert(8, Meta::Byte(1));
    assert_eq!(right_arm(&k, &me), arm::BLOCK, "local player");
}

/// The item of a pack that tests a component answers in the world as in the interface: in a hand, on
/// a head, on the ground and on a shelf, once the registries and the tags of the server have come,
/// after the renderer was made or before (reload).
#[test]
fn component_conditions_of_a_pack_answer_in_the_world() {
    let root = std::env::temp_dir().join(format!("rc-m33-world-{}", std::process::id()));
    let root = rc_testdata::scratch(root);
    let dir = root.join("assets/minecraft/items");
    std::fs::create_dir_all(&dir).expect("folder");
    let sharp = r#"{"model":{"type":"condition","property":"component","predicate":"enchantments",
        "value":[{"enchantments":"minecraft:sharpness"}],
        "on_true":{"type":"model","model":"minecraft:item/stick"},"on_false":{"type":"empty"}}}"#;
    std::fs::write(dir.join("stick.json"), sharp).expect("write");
    let app = crate::stack::ComponentIds::default();
    let made = |app: &crate::stack::ComponentIds| {
        super::tests_g2f03::kit_with(std::slice::from_ref(&root), app.received.clone())
    };
    let Some(mut k) = made(&app) else { return };
    let id = k.r.ids.of("minecraft:enchantments").expect("component");
    let sharp = ItemStack { added: vec![(id, [1, 0, 3].into())], ..stack(&k, "minecraft:stick") };
    // Pieces drawn in each place with the stack, beyond those drawn without it.
    let drawn = |k: &mut Kit| {
        let mut places = Vec::new();
        for slot in [0, 5] {
            let mut count = |held: Option<ItemStack>| {
                let e = Kit::entity("zombie", 7, |e| {
                    e.equipment = std::array::from_fn(|_| None);
                    e.equipment[slot] = held;
                });
                k.draw(&e).1
            };
            places.push(count(Some(sharp.clone())) - count(None));
        }
        let ground = Kit::entity("item", 7, |e| e.meta.insert(8, Meta::Item(Some(sharp.clone()))));
        places.push(k.draw(&ground).1);
        let levels = compound(vec![("minecraft:sharpness", Nbt::Int(3))]);
        let item = compound(vec![
            ("id", text("minecraft:stick")),
            ("components", compound(vec![("minecraft:enchantments", levels)])),
        ]);
        let shelf = placed(k, "oak_shelf", "north", &shelf_items(vec![(0, item)]));
        places.push(draw_blocks(k, &shelf).len());
        places
    };
    assert_eq!(drawn(&mut k), [0; 4], "before the server's registries");
    app.received.registry("minecraft:enchantment", &[("minecraft:sharpness".to_owned(), ())]);
    app.received.tags(&k.r.source, &vec![]);
    assert_eq!(drawn(&mut k), [1; 4], "after them");
    drop(k);
    let mut again = made(&app).expect("made once already");
    assert_eq!(drawn(&mut again), [1; 4], "renderer made again");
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
        viewer: [0.5, 64.0, 3.5],
        scoping: false,
        scoped_view: false,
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

/// An `equippable` component as the network sends it: slot (network id), a sound, look, everyone allowed.
fn equippable(slot: u8, look: Option<&str>) -> Box<[u8]> {
    let mut b = vec![slot, 1, 1];
    match look {
        Some(look) => {
            b.extend([1, look.len() as u8]);
            b.extend(look.as_bytes());
        }
        None => b.push(0),
    }
    // Overlay, allowed entities, then dispensable, swappable, damaged on hurt, on interact, sheared.
    b.extend([0, 0, 1, 1, 1, 0, 0]);
    b.into()
}

/// Slot and look of a worn stack: its own component, nothing once removed, otherwise its item's.
#[test]
fn worn_look_comes_from_the_stack() {
    use crate::stack::{equip_code, worn_look};
    const ID: u16 = 30;
    let info = rc_data::ItemInfo { equip_slot: 5, equip_asset: "minecraft:leather".into(), ..Default::default() };
    let plain = ItemStack { item: 1, count: 1, added: vec![], removed: vec![] };
    let own = |b| ItemStack { added: vec![(ID, b)], ..plain.clone() };
    let look = |s: &ItemStack| worn_look(s, Some(&info), Some(ID)).map(|(slot, look)| (slot, look.into_owned()));
    let (crown, bare) = (own(equippable(4, Some("x:crown"))), own(equippable(3, None)));
    assert_eq!(look(&plain), Some((5, "minecraft:leather".to_owned())));
    assert_eq!(look(&crown), Some((5, "x:crown".to_owned())));
    assert_eq!(look(&own(equippable(3, Some("gold")))), Some((4, "minecraft:gold".to_owned())));
    assert_eq!((look(&bare), equip_code(&bare, Some(&info), Some(ID))), (None, 4));
    let removed = ItemStack { removed: vec![ID], ..plain.clone() };
    assert_eq!((look(&removed), equip_code(&removed, Some(&info), Some(ID))), (None, 0));
    assert_eq!(equip_code(&plain, Some(&info), Some(ID)), 5);
}

/// A leather helmet given the diamond look shows it; a stick made a chestplate or wings shows them;
/// a piece worn in another slot than its own, or whose component was removed, shows nothing; a
/// saddle, a horse armor, a carpet and a wolf armor follow their look too.
#[test]
fn worn_layers_follow_the_look_of_the_stack() {
    let Some(mut k) = kit() else { return };
    let id = k.r.ids.equippable.expect("component");
    let given = |k: &Kit, item: &str, slot: u8, look: &str| {
        let mut s = stack(k, item);
        s.added.push((id, equippable(slot, Some(look))));
        Some(s)
    };
    let bits = |r: [f32; 4]| r.map(f32::to_bits);
    let drawn = |k: &mut Kit, kind: &str, slot: usize, worn: Option<ItemStack>, texture: &str| {
        let e = Kit::entity(kind, 7, |e| {
            e.equipment = std::array::from_fn(|_| None);
            e.equipment[slot] = worn;
        });
        let list = k.draw(&e).0;
        let rect = bits(k.r.atlas.rect(texture).unwrap_or_else(|| panic!("{texture}")));
        list.iter().any(|d| d.2 == rect)
    };
    let (diamond, leather) = ("entity/equipment/humanoid/diamond", "entity/equipment/humanoid/leather");
    let helmet = given(&k, "minecraft:leather_helmet", 4, "minecraft:diamond");
    assert!(drawn(&mut k, "zombie", 5, helmet.clone(), diamond), "diamond look");
    assert!(!drawn(&mut k, "zombie", 5, helmet, leather), "no longer leather");
    let plain = Some(stack(&k, "minecraft:diamond_chestplate"));
    assert!(drawn(&mut k, "zombie", 4, plain.clone(), diamond));
    assert!(!drawn(&mut k, "zombie", 5, plain.clone(), diamond), "worn on the head");
    let bare = plain.map(|s| ItemStack { removed: vec![id], ..s });
    assert!(!drawn(&mut k, "zombie", 4, bare, diamond), "component removed");
    let stick = given(&k, "minecraft:stick", 3, "minecraft:diamond");
    assert!(drawn(&mut k, "zombie", 4, stick, diamond), "a stick worn on the chest");
    let wings = given(&k, "minecraft:stick", 3, "minecraft:elytra");
    assert!(drawn(&mut k, "zombie", 4, wings, "entity/equipment/wings/elytra"), "a stick with wings");
    let hat = given(&k, "minecraft:elytra", 4, "minecraft:elytra");
    assert!(!drawn(&mut k, "zombie", 4, hat, "entity/equipment/wings/elytra"), "wings meant for the head");
    let armor = given(&k, "minecraft:stick", 0, "minecraft:gold");
    assert!(drawn(&mut k, "horse", 6, armor, "entity/equipment/horse_body/gold"), "horse armor");
    let carpet = given(&k, "minecraft:stick", 0, "minecraft:red_carpet");
    assert!(drawn(&mut k, "llama", 6, carpet, "entity/equipment/llama_body/red"), "llama carpet");
    let saddle = given(&k, "minecraft:stick", 0, "minecraft:saddle");
    for (kind, ty) in [("horse", "horse"), ("pig", "pig"), ("nautilus", "nautilus")] {
        let texture = format!("entity/equipment/{ty}_saddle/saddle");
        assert!(drawn(&mut k, kind, 7, saddle.clone(), &texture), "{kind} saddle");
        let bare = Some(ItemStack { removed: vec![id], ..stack(&k, "minecraft:saddle") });
        assert!(!drawn(&mut k, kind, 7, bare, &texture), "{kind}: saddle without a look");
    }
    let wolf = given(&k, "minecraft:stick", 6, "minecraft:armadillo_scute");
    assert!(drawn(&mut k, "wolf", 6, wolf, "entity/equipment/wolf_body/armadillo_scute"), "wolf armor");
}

/// The cape goes away under wings and back over a chestplate, whose component says chest; those meant
/// for another slot leave it as without them.
#[test]
fn cape_sees_only_what_is_meant_for_the_chest() {
    let Some(mut k) = kit() else { return };
    let id = k.r.ids.equippable.expect("component");
    let uuid = Kit::entity("player", 7, |_| {}).uuid;
    k.r.set_skin(uuid, None, Some((rc_assets::texture::Image::missing(64), "test/cape".into())), None);
    let gl = &k.r.layers[k.r.layer_index["minecraft:player#cape"]];
    let layer = (gl.first, gl.count);
    let stick = stack(&k, "minecraft:stick");
    // Matrices of the cape, if it is drawn.
    let mut cape = |worn: Option<(u8, &str)>| {
        let e = Kit::entity("player", 7, |e| {
            e.equipment[4] =
                worn.map(|(slot, look)| ItemStack { added: vec![(id, equippable(slot, Some(look)))], ..stick.clone() });
            e.meta.insert(16, Meta::Byte(0x7f));
        });
        k.draw(&e);
        let base = k.r.instances.iter().flatten().find(|i| (i.1, i.2) == layer)?.3.base as usize;
        let parts = k.r.layers[k.r.layer_index["minecraft:player#cape"]].baked.names.len();
        Some(k.r.mats[base..base + parts].iter().map(|m| m.m.map(|c| c.map(f32::to_bits))).collect::<Vec<_>>())
    };
    let alone = cape(None);
    assert!(alone.is_some(), "cape drawn");
    assert_eq!(cape(Some((3, "minecraft:elytra"))), None, "hidden by wings");
    assert_ne!(cape(Some((3, "minecraft:diamond"))), alone, "moved by a chestplate");
    for look in ["minecraft:elytra", "minecraft:diamond"] {
        assert_eq!(cape(Some((4, look))), alone, "{look} meant for the head");
    }
}

/// An item on the head with a head look is not drawn as an item, even if the look has no helmet.
#[test]
fn head_look_replaces_the_item_model() {
    let Some(mut k) = kit() else { return };
    let id = k.r.ids.equippable.expect("component");
    let count = |k: &mut Kit, look: Option<&str>| {
        let mut s = stack(k, "minecraft:stick");
        s.added.extend(look.map(|look| (id, equippable(4, Some(look)))));
        let e = Kit::entity("zombie", 7, |e| {
            e.equipment = std::array::from_fn(|_| None);
            e.equipment[5] = Some(s);
        });
        k.draw(&e).1
    };
    let with_item = count(&mut k, None);
    assert_eq!(count(&mut k, Some("x:unknown")), with_item - 1);
    assert_eq!(count(&mut k, Some("minecraft:elytra")), with_item - 1);
}

/// `SHELF_BOUNDS_KEPT`: items on shelves stand at the same place whether their box is measured or
/// kept; a compass, which reads its surroundings, is never kept.
#[test]
fn kept_shelf_boxes_place_the_items_the_same() {
    let Some(mut k) = kit() else { return };
    let frame = |k: &mut Kit, item: &str, kept: bool| {
        k.r.opt.shelf_bounds_kept = kept;
        let one = compound(vec![("id", text(item))]);
        let shelf = placed(k, "oak_shelf", "north", &shelf_items(vec![(0, one.clone()), (2, one)]));
        k.r.mats.clear();
        let drawn = draw_blocks(k, &shelf).len();
        (drawn, k.r.mats.iter().flat_map(|m| bytemuck::bytes_of(m).to_vec()).collect::<Vec<u8>>())
    };
    for (n, item) in ["diamond", "stone", "player_head", "oak_stairs"].into_iter().enumerate() {
        let measured = frame(&mut k, item, false);
        assert!(measured.0 > 0 && !measured.1.is_empty(), "{item} drawn");
        assert_eq!(frame(&mut k, item, true), measured, "{item}: first frame");
        assert_eq!(frame(&mut k, item, true), measured, "{item}: next frame");
        assert_eq!(k.r.ground_layouts.on_shelf_count(), n + 1, "{item} kept");
    }
    let measured = frame(&mut k, "compass", false);
    assert_eq!(frame(&mut k, "compass", true), measured);
    assert_eq!(k.r.ground_layouts.on_shelf_count(), 4, "a compass must not be kept");
}
