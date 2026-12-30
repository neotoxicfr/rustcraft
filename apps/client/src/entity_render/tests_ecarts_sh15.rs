//! Entities drawn by the shaders of the packs: the faces they get, written by hand, and their images next to ours, the
//! pack holding the shaders of the game. 26.3 data and game, windowless GPU; without them, test skipped (failure under
//! `RUSTCRAFT_OPT_REQUIRE=1`).

use std::collections::BTreeSet;

use super::tests_frame_rules::pass_drawn_by;
use super::tests_g2f03::{Kit, kit};
use super::tests_g2f05::spawn;
use super::*;
use crate::pack_shaders::draws::Layer;
use crate::pack_shaders::entities::{LIKE_OURS, Material, View};
use crate::pack_shaders::pipelines::{Family, PackShaders};
use crate::pack_shaders::tests::{installed, over, witness_pack, write};
use crate::pack_shaders::uniforms::FrameValues;
use crate::pack_shaders::vertices::Vertex;
use crate::pack_shaders::{PackShaderSources, atlas, judged_beside, verdict_of_the_game};
use rc_packets::entity::Meta;
use rc_packets::item::ItemStack;

/// The one that the kit makes our pipelines for.
pub(super) const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8UnormSrgb;

/// Overlay of what is neither hurt nor about to blow.
const UNHURT: u32 = 10 << 16;

/// Shaders of `pack`, that the game accepts, and the resources of the game with it.
pub(super) fn accepted(pack: &std::path::Path) -> Option<(Arc<PackShaderSources>, rc_assets::Assets)> {
    let install = installed()?;
    let assets = over(&install, pack);
    let judge = |replaced: &_| verdict_of_the_game(&install, replaced, crate::pack_shaders::USUAL);
    let (shaders, ()) = judged_beside(&assets, judge, || Some(())).expect("accepted");
    Some((shaders.expect("shaders of the pack"), assets))
}

/// These shaders on the card of `k`, for images of this format.
fn on_card(k: &Kit, loaded: &(Arc<PackShaderSources>, rc_assets::Assets), format: wgpu::TextureFormat) -> PackShaders {
    families_on_card(k, loaded, format, &[Family::Entities])
}

/// The same for other families than the entities.
pub(super) fn families_on_card(
    k: &Kit,
    (shaders, assets): &(Arc<PackShaderSources>, rc_assets::Assets),
    format: wgpu::TextureFormat,
    drawn: &[Family],
) -> PackShaders {
    let (device, queue) = &k.gpu;
    let (packs, left_out) = PackShaders::new(device, shaders, format, drawn);
    let mut packs = packs.expect("families");
    let settings = atlas::settings(&crate::options::Options::default(), 8192);
    let names: BTreeSet<_> = drawn.iter().flat_map(|family| atlas::read_by(*family)).copied().collect();
    let names: Vec<_> = names.into_iter().collect();
    let read = atlas::read(assets, &names, settings).expect("atlases");
    let without_atlas = packs.load_atlases((device, queue), &shaders.replaced, read, settings);
    assert_eq!((left_out, without_atlas), (BTreeSet::new(), BTreeSet::new()));
    packs
}

/// What the kit sees the world through: its eye turned towards its entity.
pub(super) fn view() -> View<'static> {
    let projection = Mat4::from_cols_array_2d(&[
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 0.0, -1.0],
        [0.0, 0.0, 0.05, 0.0],
    ]);
    let lights = world_lights(false).map(|[x, y, z, _]| [x, y, z]);
    View {
        projection,
        rotation: Mat4::IDENTITY,
        eye: Vec3::new(0.5, 65.0, 5.5),
        fog: None,
        lights,
        flat: false,
        target: None,
        scissor: None,
    }
}

/// What is drawn of a frame.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Part {
    World,
    /// Its two halves the wrong way round: what hides the water hides the inside of the boat.
    Backwards,
    Hand,
    Screen,
    Silhouettes,
}

/// Image (four bytes a pixel) of the last prepared frame, by the shaders of the packs around ours. Gives what was drawn
/// by the packs too.
pub(super) fn by_the_packs(
    k: &mut Kit,
    packs: &mut PackShaders,
    format: wgpu::TextureFormat,
    part: Part,
) -> (Vec<u8>, BTreeSet<Material>) {
    let [entities, items] = [Family::Entities, Family::Items].map(|family| packs.families.contains_key(&family));
    k.r.hand_over(entities, items);
    let (device, queue) = k.gpu.clone();
    let mut materials = BTreeSet::new();
    let image = pass_drawn_by(k, &[255; 64 * 64 * 4], format, |k, lightmap| {
        materials = k.r.for_packs.as_ref().expect("handed over").materials();
        packs.begin(&FrameValues { size: (64, 64), glint_strength: k.r.glint.1, ..Default::default() }, None);
        let lights = crate::special::entity_in_ui_lights().map(|[x, y, z, _]| [x, y, z]);
        let screen = (part == Part::Screen).then_some(View { lights, flat: true, ..view() });
        let hand = (part == Part::Hand).then(view);
        let views = [Some(view()), hand, None, screen];
        k.r.record_for_packs((&device, &queue), packs, lightmap, views, |_, _, _| {});
        packs.draws.upload(&queue, &mut crate::render::upload::Uploader::new(&device, false));
        let mut before = device.create_command_encoder(&Default::default());
        packs.encode_apart(&mut before);
        queue.submit([before.finish()]);
        let (r, packs) = (&k.r, &*packs);
        move |camera: &wgpu::BindGroup, pass: &mut wgpu::RenderPass<'_>| match part {
            // Like the frame, which draws the cracks of the models between the two.
            Part::World => {
                r.draw_with_packs(packs, (0, Half::Solid), camera, pass);
                r.draw_with_packs(packs, (0, Half::Blended), camera, pass);
            }
            Part::Backwards => {
                r.draw_with_packs(packs, (0, Half::Blended), camera, pass);
                r.draw_with_packs(packs, (0, Half::Solid), camera, pass);
            }
            Part::Hand => r.draw_with_packs(packs, (1, Half::Both), camera, pass),
            Part::Screen => r.draw_with_packs(packs, (3, Half::Both), camera, pass),
            Part::Silhouettes => {
                assert!(r.has_glow() && r.glow_batches.is_empty(), "nothing is left to ours");
                packs.draws.replay(Family::Entities, Layer::Silhouettes, pass);
            }
        }
    });
    (image, materials)
}

pub(super) fn by_us(k: &mut Kit, format: wgpu::TextureFormat, part: Part) -> Vec<u8> {
    k.r.hand_over(false, false);
    pass_drawn_by(k, &[255; 64 * 64 * 4], format, |k, _| {
        let r = &k.r;
        move |_: &wgpu::BindGroup, pass: &mut wgpu::RenderPass<'_>| match part {
            Part::World => r.draw(pass, Half::Both),
            Part::Backwards => [Half::Blended, Half::Solid].iter().for_each(|half| r.draw(pass, *half)),
            Part::Hand => r.draw_hand(pass),
            Part::Screen => r.draw_gui(pass),
            Part::Silhouettes => r.draw_glow(pass),
        }
    })
}

/// Pixels that are not of the background, those that differ by more than two levels between the images.
pub(super) fn compared(a: &[u8], b: &[u8]) -> (usize, usize) {
    let (a, b) = (a.as_chunks::<4>().0, b.as_chunks::<4>().0);
    let drawn = a.iter().filter(|p| p[..3] != [255; 3]).count();
    let far = |(a, b): &(&[u8; 4], &[u8; 4])| (0..3).any(|i| a[i].abs_diff(b[i]) > 2);
    (drawn, a.iter().zip(b).filter(far).count())
}

fn text(out: &mut Vec<u8>, text: &str) {
    out.push(text.len() as u8);
    out.extend_from_slice(text.as_bytes());
}

/// `count` of an item with these components.
pub(super) fn stack(k: &Kit, item: &str, added: &[(&str, &[u8])]) -> Option<ItemStack> {
    let added = added.iter().map(|(name, bytes)| (k.r.ids.of(name).expect("component"), Box::from(*bytes))).collect();
    Some(ItemStack { item: k.item(item), count: 1, added, removed: vec![] })
}

/// A trim given whole, without the registries of a server: gold, pattern `sentry`.
fn trim(decal: bool) -> Vec<u8> {
    let mut bytes = vec![0];
    text(&mut bytes, "minecraft:trim/gold");
    bytes.extend([8, 0, 1, b'g', 0]);
    text(&mut bytes, "minecraft:sentry");
    bytes.extend([8, 0, 1, b's', decal.into()]);
    bytes
}

/// A block display that shows `state`, after its first tick.
pub(super) fn display(k: &Kit, id: i32, state: u32) -> Entity {
    let mut all = crate::entities::Entities::default();
    all.map.insert(id, spawn(k, "block_display", id, |_| {}));
    let values = vec![(23, Meta::BlockState(Some(state as i32)))];
    all.apply(rc_client::EntityEvent::Data { id, values });
    all.tick();
    all.map.remove(&id).expect("display")
}

/// The kit with the models of the shields and the like. The glint stays where it is from one image to the next.
pub(super) fn ready(k: &mut Kit, assets: &rc_assets::Assets) {
    k.r.special = crate::item_special::SpecialAssets::load(assets, &k.r.source);
    k.r.glint.0 = 0.0;
}

/// Entities that are drawn with every material of the world pass between them, but for those of what is not in a model.
fn scenes(k: &mut Kit) -> Vec<(&'static str, Entity)> {
    let gold = [("minecraft:enchantment_glint_override", &[1u8][..])];
    k.r.set_variants("minecraft:painting_variant", &[("minecraft:kebab".into(), None)]);
    // In the team of the player: seen through when it is invisible.
    k.r.ghosts.insert(1000);
    // With a downloaded skin.
    let skin = rc_assets::texture::Image::missing(64);
    k.r.set_skin(1001, Some((skin, false, "test/skin".into())), None, None);
    // Each has an owner, or nothing would be drawn.
    k.r.objects.bobber_owners.extend(0..100);
    let mut all = Vec::new();
    let mut add = |what, kind: &str, edit: &mut dyn FnMut(&mut Entity)| {
        let mut entity = spawn(k, kind, 7 + all.len() as i32, |e| edit(e));
        // Near enough to show details.
        let near = if matches!(kind, "ender_dragon" | "ghast") { 0.5 } else { 3.0 };
        (entity.pos[2], entity.pos_o[2]) = (near, near);
        if matches!(kind, "arrow" | "trident") {
            // Seen from the side.
            (entity.yaw, entity.yaw_o) = (90.0, 90.0);
        }
        all.push((what, entity));
    };
    for plain in [
        "zombie",
        "cow",
        "enderman",
        "bat",
        "villager",
        "iron_golem",
        "warden",
        "breeze",
        "shulker",
        "ghast",
        "allay",
        "arrow",
        "trident",
        "oak_boat",
        "minecart",
        "shulker_bullet",
        "leash_knot",
    ] {
        add(plain, plain, &mut |_| {});
    }
    add("wind charge", "wind_charge", &mut |e| e.age = 20);
    add("slime", "slime", &mut |e| e.meta.insert(18, Meta::Int(3)));
    add("charged creeper", "creeper", &mut |e| e.meta.insert(17, Meta::Bool(true)));
    add("hurt creeper", "creeper", &mut |e| e.hurt_time = 5);
    add("dying dragon", "ender_dragon", &mut |e| e.death_time = 100);
    add("crystal", "end_crystal", &mut |e| e.meta.insert(8, Meta::BlockPos(Some([2, 66, 0]))));
    add("painting", "painting", &mut |e| {
        e.meta.insert(8, Meta::Direction(3));
        e.meta.insert(9, Meta::Int(0));
    });
    add("frame", "item_frame", &mut |e| e.meta.insert(8, Meta::Direction(3)));
    add("orb", "experience_orb", &mut |e| e.meta.insert(8, Meta::Int(40)));
    add("armour", "zombie", &mut |e| {
        e.equipment[2] = stack(k, "minecraft:golden_boots", &gold);
        e.equipment[3] = stack(k, "minecraft:diamond_leggings", &[]);
        e.equipment[4] = stack(k, "minecraft:leather_chestplate", &gold);
        e.equipment[5] = stack(k, "minecraft:iron_helmet", &[]);
    });
    add("trims", "zombie", &mut |e| {
        let (cloth, decal) = (trim(false), trim(true));
        e.equipment[4] = stack(k, "minecraft:iron_chestplate", &[("minecraft:trim", &cloth), gold[0]]);
        e.equipment[3] = stack(k, "minecraft:iron_leggings", &[("minecraft:trim", &decal)]);
    });
    add("shield", "zombie", &mut |e| {
        let drawn = [("minecraft:base_color", &[11u8][..]), gold[0]];
        e.equipment[1] = stack(k, "minecraft:shield", &drawn);
        e.equipment[0] = stack(k, "minecraft:trident", &gold);
        e.equipment[5] = stack(k, "minecraft:creeper_head", &[]);
    });
    add("ghost", "cow", &mut |e| {
        e.meta.insert(0, Meta::Byte(0x20));
        e.uuid = 1000;
    });
    add("burning zombie", "zombie", &mut |e| e.meta.insert(0, Meta::Byte(1)));
    add("fireball", "dragon_fireball", &mut |_| {});
    add("bobber", "fishing_bobber", &mut |_| {});
    add("player", "player", &mut |e| {
        e.meta.insert(16, Meta::Byte(0x7f));
        e.uuid = 1001;
    });
    // Not with the programs of the entities: these stay ours here.
    add("apple", "item", &mut |e| e.meta.insert(8, Meta::Item(stack(k, "minecraft:apple", &[]))));
    add("glass", "zombie", &mut |e| e.equipment[0] = stack(k, "minecraft:red_stained_glass", &[]));
    add("wolf", "wolf", &mut |e| {
        // Tamed, of a red collar.
        e.meta.insert(18, Meta::Byte(4));
        e.equipment[6] = stack(k, "minecraft:wolf_armor", &[("minecraft:damage", &[60])]);
    });
    all
}

/// The pack holds the shaders of the game: the same image as ours, whatever the material. Two things that the game does
/// and ours does not are left out: the faces that blend come from the farthest to the nearest, and the glint of a trim
/// or of a shield follows its place in the atlas.
#[test]
fn the_shaders_of_the_game_draw_the_same_entities_as_ours() {
    let Some(install) = installed() else { return };
    let Some(loaded) = accepted(&witness_pack(&install, "entities")) else { return };
    let Some(mut k) = kit() else { return };
    ready(&mut k, &loaded.1);
    let strength = k.r.glint.1;
    let mut packs = on_card(&k, &loaded, FORMAT);
    let mut seen = BTreeSet::new();
    let mut wrong = Vec::new();
    for (what, entity) in scenes(&mut k) {
        k.r.glint.1 = if matches!(what, "trims" | "shield") { 0.0 } else { strength };
        k.draw(&entity);
        let ours = by_us(&mut k, FORMAT, Part::World);
        let (sorted, materials) = by_the_packs(&mut k, &mut packs, FORMAT, Part::World);
        LIKE_OURS.set(true);
        let (theirs, _) = by_the_packs(&mut k, &mut packs, FORMAT, Part::World);
        LIKE_OURS.set(false);
        let ((drawn, far), (covered, _)) = (compared(&ours, &theirs), compared(&sorted, &ours));
        eprintln!("{what}: {drawn} pixels, {far} differ, {materials:?}");
        // What adds its light to white may whiten a pixel.
        if drawn == 0 || covered.abs_diff(drawn) > 1 || far > 0 {
            wrong.push((what, drawn, covered, far));
        }
        seen.extend(materials);
    }
    assert!(wrong.is_empty(), "{wrong:?}");
    use Material::*;
    let all = [
        Solid,
        SolidGlint,
        SolidBehind,
        Cutout,
        CutoutCulled,
        CutoutNearer,
        Dissolving,
        Worn,
        WornGlint,
        WornDecal,
        Cracks,
        Pattern,
        ShieldGlint,
        TrimGlint,
        Translucent,
        TranslucentCulled,
        Emissive,
        Eyes,
        Wind,
        Swirl,
        WaterMask,
    ];
    let missing: Vec<_> = all.iter().filter(|m| !seen.contains(m)).collect();
    assert!(missing.is_empty(), "never drawn: {missing:?}");
}

/// The same for what no entity of the kit has: shadows on the ground, silhouettes of those that glow, an entity shown in
/// a screen.
#[test]
fn shadows_silhouettes_and_screens_are_the_same_too() {
    let Some(install) = installed() else { return };
    let Some(loaded) = accepted(&witness_pack(&install, "entities-parts")) else { return };
    let Some(mut k) = kit() else { return };
    ready(&mut k, &loaded.1);
    let mut packs = on_card(&k, &loaded, FORMAT);
    let mut same = |k: &mut Kit, what: &str, format, part, expected: &[Material]| {
        let ours = by_us(k, format, part);
        let (theirs, materials) = by_the_packs(k, &mut packs, format, part);
        let (drawn, far) = compared(&ours, &theirs);
        // On the ground, a pixel goes over several texels of the shadow: a hair decides which one is read.
        let few = if what == "shadow" { drawn / 10 } else { 0 };
        assert!(drawn > 40 && far <= few, "{what}: {drawn} pixels, {far} differ");
        assert_eq!(materials, expected.iter().copied().collect(), "{what}");
    };

    let nothing = spawn(&k, "marker", 1, |_| {});
    k.draw(&nothing);
    for x in [-1.0, 0.0, 1.0] {
        let alpha = 0.5 + x / 4.0;
        k.r.shadow_verts.push(ShadowTile { pos: [x, 64.0, 2.0], center: [0.5, 2.6], inv: 0.5, alpha });
    }
    same(&mut k, "shadow", FORMAT, Part::World, &[]);

    // Longer than its image, which goes on along it.
    k.draw(&nothing);
    let image = k.r.atlas.rect("entity/guardian/guardian_beam").expect("image of the beam");
    let (from, along) = (Mat4::from_translation(Vec3::new(-1.0, 65.5, 2.5)), Vec3::new(3.0, 0.3, 0.2));
    objects::guardian_beam_quads(from, along, 7.0, 0.4, image, &mut k.r.free_verts[FREE_GBEAM]);
    same(&mut k, "beam of a guardian", FORMAT, Part::World, &[]);

    let sword = stack(&k, "minecraft:iron_sword", &[]);
    let zombie = spawn(&k, "zombie", 2, |e| {
        (e.pos[2], e.pos_o[2]) = (3.0, 3.0);
        e.equipment[0] = sword.clone();
    });
    k.r.glow.insert(zombie.uuid, 0xff_8020);
    k.draw(&zombie);
    let expected = [Material::Cutout, Material::Shape, Material::ShapeCulled];
    same(&mut k, "silhouettes", crate::entity_outline::TARGET_FORMAT, Part::Silhouettes, &expected);

    // The faces of a falling block carry the light of their corners where the others have the place of their image: in
    // the sun, by a torch, in the dark.
    for block in ["sand", "grass_block", "cobweb", "red_stained_glass"] {
        let state = k.r.source.default_state_of(&format!("minecraft:{block}")).expect(block);
        let falling = spawn(&k, "falling_block", 4, |e| {
            (e.pos[2], e.pos_o[2]) = (3.0, 3.0);
            e.data = state as i32;
        });
        k.r.glow.insert(falling.uuid, 0xff_8020);
        for light in [(0, 15), (14, 0), (0, 0)] {
            k.draw_lit(&falling, light);
            let what = format!("{block} under {light:?}");
            let shape = [Material::ShapeCulled];
            same(&mut k, &what, crate::entity_outline::TARGET_FORMAT, Part::Silhouettes, &shape);
        }
    }
    k.r.glow.clear();

    let armor = stack(&k, "minecraft:iron_chestplate", &[]);
    let dressed = spawn(&k, "zombie", 3, |e| e.equipment[4] = armor.clone());
    k.draw(&nothing);
    k.r.begin_gui();
    let root = Mat4::from_translation(Vec3::new(0.5, 64.0, 3.0)) * Mat4::from_rotation_y(0.4);
    k.r.push_gui_entity(&dressed, root, Some(&k.items));
    same(&mut k, "screen", FORMAT, Part::Screen, &[Material::Cutout, Material::Worn]);
}

/// The silhouette of a block or of an item with moving holes follows them, whatever was copied for the pack before.
#[test]
fn silhouettes_follow_the_animated_images() {
    let Some(install) = installed() else { return };
    let Some(loaded) = accepted(&witness_pack(&install, "entities-animated")) else { return };
    let Some(mut k) = kit() else { return };
    ready(&mut k, &loaded.1);
    let format = crate::entity_outline::TARGET_FORMAT;
    let mut packs = on_card(&k, &loaded, FORMAT);
    let mut glowing: Vec<_> = ["campfire", "fire", "seagrass"]
        .map(|block| {
            let state = k.r.source.default_state_of(&format!("minecraft:{block}")).expect(block);
            (block, display(&k, 7, state))
        })
        .into();
    // A pack animates the apple: whole, then half of it.
    let apple = stack(&k, "minecraft:apple", &[]);
    let apple = spawn(&k, "item", 8, |e| e.meta.insert(8, Meta::Item(apple.clone())));
    k.draw(&apple);
    let sprite = (0..k.items.sprites.len()).map(|i| format!("#item/{i}")).find(|name| k.r.atlas.placed(name).is_some());
    let frame = |rows: usize| {
        let rgba = (0..16 * 16).flat_map(|i| [if i / 16 < rows { 255 } else { 0 }; 4]).collect();
        vec![rc_assets::texture::Image { width: 16, height: 16, rgba }]
    };
    let animation = rc_assets::texture::Animation { frames: vec![(0, 3), (1, 3)], interpolate: false };
    let playback = crate::sprite_anim::SpriteAnim::new(vec![frame(16), frame(8)], &animation).expect("two steps");
    k.r.anims.push((sprite.expect("image of the apple"), playback, false));
    // Not in the atlas of the items, where the game would play it: copied from our sheet.
    k.r.item_sprites.clear();
    glowing.push(("apple", apple));

    for (what, mut entity) in glowing {
        (entity.pos[2], entity.pos_o[2]) = (3.0, 3.0);
        k.r.glow.insert(entity.uuid, 0xff_8020);
        k.draw(&entity);
        // Drawn by the packs alone from one image to the next: ours in between would make them forget their copies.
        let mut shapes = vec![by_the_packs(&mut k, &mut packs, format, Part::Silhouettes).0];
        for _ in 0..3 {
            for _ in 0..3 {
                k.r.tick_textures();
                packs.tick(&k.gpu.0, &k.gpu.1);
            }
            k.draw(&entity);
            shapes.push(by_the_packs(&mut k, &mut packs, format, Part::Silhouettes).0);
        }
        let last = shapes.last().expect("four");
        let (drawn, far) = compared(&by_us(&mut k, format, Part::Silhouettes), last);
        assert!(drawn > 40 && far == 0, "{what}: {drawn} pixels, {far} differ");
        let changes = shapes.windows(2).filter(|two| two[0] != two[1]).count();
        assert!(changes > 0, "{what}: always the same");
    }
}

/// The wind that turns around a glowing breeze, drawn like the rest, is not in its silhouette.
#[test]
fn the_wind_of_a_breeze_does_not_glow() {
    let Some(mut k) = kit() else { return };
    let breeze = spawn(&k, "breeze", 7, |_| {});
    k.r.glow.insert(breeze.uuid, 0xff_ffff);
    k.draw(&breeze);
    let winds = |list: &[(u8, u32, u32, Instance)]| list.iter().filter(|i| i.3.light & LIGHT_SCROLL != 0).count();
    assert_eq!((winds(&k.r.instances.concat()), winds(&k.r.glow_list)), (1, 0));
    assert!(!k.r.glow_list.is_empty(), "the body glows");
}

/// Front of the head of a hurt zombie facing south, by hand: 8 pixels wide, its bottom 1.501 blocks high, in the corner
/// (8, 8) of an image of 64 by 64.
#[test]
fn a_face_goes_where_the_game_puts_it() {
    let Some(mut k) = kit() else { return };
    let zombie = spawn(&k, "zombie", 7, |e| e.hurt_time = 5);
    k.draw(&zombie);
    let (device, queue) = k.gpu.clone();
    k.r.hand_over(true, false);
    k.r.upload(&device, &queue, &mut crate::render::upload::Uploader::new(&device, false));
    let vertices = k.r.vertices_for_packs((&device, &queue), &view());
    let near = |a: &[f32], b: &[f32]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-4);
    // Its four corners are 4 pixels away from the middle of its place in the image.
    let on_its_face = |v: &Vertex| near(&v.uv.map(|c| (c * 64.0 - 12.0).abs()), &[4.0, 4.0]);
    let is_head = |face: &&[Vertex; 4]| near(&face[0].normal, &[0.0, 0.0, 1.0]) && face.iter().all(on_its_face);
    let faces: Vec<_> = vertices.as_chunks().0.iter().filter(is_head).collect();
    assert_eq!(faces.len(), 1);
    // The eye is at (0.5, 65, 5.5), the zombie at (0.5, 64, 0.5).
    for vertex in faces[0] {
        let [left, top] = vertex.uv.map(|c| c < 12.0 / 64.0);
        let expected = [if left { -0.25 } else { 0.25 }, if top { 1.001 } else { 0.501 }, -4.75];
        assert!(near(&vertex.position, &expected), "{vertex:?}: {expected:?}");
        assert_eq!((vertex.color, vertex.overlay, vertex.light), ([255; 4], [0, 3], [240, 240]));
    }
    let corners = faces[0].iter().map(|v| v.uv.map(|c| (c * 64.0) as u32)).collect::<BTreeSet<_>>();
    assert_eq!(corners, BTreeSet::from([[8, 8], [8, 16], [16, 8], [16, 16]]));
}

/// A shader that shows the size of the image it is given: the one that the entity has in the game, not our sheet.
#[test]
fn shaders_read_the_images_of_the_game() {
    if installed().is_none() {
        return;
    }
    let pack = rc_testdata::scratch(std::env::temp_dir().join("rc-pack-shaders-entity-sizes"));
    let shader = "#version 330\n#extension GL_ARB_separate_shader_objects : require\nuniform sampler2D Sampler0;\n\
                  layout(location = 0) out vec4 fragColor;\n\
                  void main() { fragColor = vec4(vec2(textureSize(Sampler0, 0)) / 1024.0, 0.0, 1.0); }\n";
    let programs = ["entity", "rendertype_outline"].map(|name| format!("assets/minecraft/shaders/core/{name}.fsh"));
    write(&pack, &programs.each_ref().map(|path| (path.as_str(), shader)));
    let Some(loaded) = accepted(&pack) else { return };
    let Some(mut k) = kit() else { return };
    ready(&mut k, &loaded.1);
    let format = wgpu::TextureFormat::Bgra8Unorm;
    let mut packs = on_card(&k, &loaded, format);
    let atlases = packs.atlases.as_ref().expect("atlases");
    let expected = [
        "banner_patterns",
        "blocks",
        "chests",
        "decorated_pot",
        "items",
        "paintings",
        "shield_patterns",
        "shulker_boxes",
    ];
    assert_eq!(atlases.names(), expected.map(|name| format!("minecraft:{name}")));
    let size = |name: &str| {
        let size = atlases.get(name).expect("atlas").1.texture().size();
        [size.width, size.height]
    };
    let (paintings, shields) = (size("minecraft:paintings"), size("minecraft:shield_patterns"));
    let (blocks, boxes) = (size("minecraft:blocks"), size("minecraft:shulker_boxes"));
    let mut shown = |k: &mut Kit, part: Part, expected: &[[u32; 2]]| {
        // The first number of a pixel is the width there, its third one elsewhere.
        let (format, across) = match part {
            Part::Silhouettes => (crate::entity_outline::TARGET_FORMAT, 0),
            _ => (format, 2),
        };
        let (image, _) = by_the_packs(k, &mut packs, format, part);
        let colors: BTreeSet<[u8; 4]> = image.as_chunks::<4>().0.iter().copied().filter(|p| *p != [255; 4]).collect();
        let level = |side: u32| (side as f32 / 1024.0 * 255.0).min(255.0);
        let near = |color: &[u8; 4], [width, height]: &[u32; 2]| {
            (f32::from(color[across]) - level(*width)).abs() < 1.0 && (f32::from(color[1]) - level(*height)).abs() < 1.0
        };
        let all = colors.len() == expected.len() && colors.iter().zip(expected).all(|(c, size)| near(c, size));
        assert!(all, "{colors:?} instead of {expected:?}");
    };

    // The book of an enchanting table is in the atlas of the blocks, that of its screen in a file: in the same frame,
    // the first one met does not give its image to the other.
    let nothing = spawn(&k, "marker", 6, |_| {});
    let root = Mat4::from_translation(Vec3::new(0.5, 65.0, 3.0)) * Mat4::from_rotation_y(0.4);
    k.draw(&nothing);
    assert!(k.r.push_book(root, 0xf0f0, 0.0, 0.1, 0.9, 1.0));
    // In the world, like what the placed blocks have.
    k.r.hand_from = std::array::from_fn(|i| k.r.instances[i].len());
    k.r.begin_gui();
    k.r.push_gui_book(root, 1.0, 0.1, 0.9);
    shown(&mut k, Part::World, &[blocks]);
    shown(&mut k, Part::Screen, &[[64, 32]]);

    // The silhouette of a box reads the atlas of the boxes, like the box; that of a shulker reads its file.
    let red = k.r.source.default_state_of("minecraft:red_shulker_box").expect("box");
    let dropped = stack(&k, "minecraft:red_shulker_box", &[]);
    let displayed = display(&k, 7, red);
    let on_the_ground = spawn(&k, "item", 8, |e| e.meta.insert(8, Meta::Item(dropped.clone())));
    let shulker = spawn(&k, "shulker", 9, |_| {});
    for (mut glowing, expected) in [(displayed, boxes), (on_the_ground, boxes), (shulker, [64, 64])] {
        (glowing.pos[2], glowing.pos_o[2]) = (3.0, 3.0);
        k.r.glow.insert(glowing.uuid, 0xff_8020);
        k.draw(&glowing);
        shown(&mut k, Part::Silhouettes, &[expected]);
    }
    k.r.glow.clear();

    let mut sizes = |k: &mut Kit, entity: &Entity, expected: &[[u32; 2]]| {
        k.draw(entity);
        shown(k, Part::World, expected);
    };

    let bat = spawn(&k, "bat", 1, |_| {});
    sizes(&mut k, &bat, &[[32, 32]]);
    let minecart = spawn(&k, "minecart", 2, |_| {});
    sizes(&mut k, &minecart, &[[64, 32]]);
    k.r.set_variants("minecraft:painting_variant", &[("minecraft:kebab".into(), None)]);
    let painting = spawn(&k, "painting", 3, |e| {
        e.meta.insert(8, Meta::Direction(3));
        e.meta.insert(9, Meta::Int(0));
    });
    sizes(&mut k, &painting, &[paintings]);
    let (base, cloth) = (stack(&k, "minecraft:shield", &[]), trim(false));
    let shield = spawn(&k, "armor_stand", 4, |e| {
        e.equipment[0] = base.clone();
        // Small, with arms: whatever, the shield alone is looked at.
        e.meta.insert(0, Meta::Byte(0x20));
    });
    sizes(&mut k, &shield, &[shields]);
    let trimmed = stack(&k, "minecraft:iron_chestplate", &[("minecraft:trim", &cloth)]);
    let trimmed = spawn(&k, "armor_stand", 5, |e| {
        e.equipment[4] = trimmed.clone();
        e.meta.insert(0, Meta::Byte(0x20));
    });
    // This shader hides nothing: the trim is over the whole piece.
    sizes(&mut k, &trimmed, &[[512, 512]]);
}

/// The models of a screen that the packs draw go to an image of their own: a program that asks where it draws is told of
/// the rows of that image, and what is recorded next of those of the frame.
#[test]
fn rows_are_those_of_the_image_drawn_in() {
    if installed().is_none() {
        return;
    }
    let pack = rc_testdata::scratch(std::env::temp_dir().join("rc-pack-shaders-entity-rows"));
    let shader = "#version 330\n#extension GL_ARB_separate_shader_objects : require\n\
                  layout(location = 0) out vec4 fragColor;\n\
                  void main() { fragColor = vec4(vec3(floor(gl_FragCoord.y) / 255.0), 1.0); }\n";
    write(&pack, &[("assets/minecraft/shaders/core/entity.fsh", shader)]);
    let Some(loaded) = accepted(&pack) else { return };
    let Some(mut k) = kit() else { return };
    let format = wgpu::TextureFormat::Bgra8Unorm;
    let mut packs = on_card(&k, &loaded, format);
    let zombie = spawn(&k, "zombie", 7, |_| {});
    k.draw(&zombie);
    let (device, queue) = k.gpu.clone();
    for rows in [None, Some(100)] {
        k.r.hand_over(true, false);
        let image = pass_drawn_by(&mut k, &[255; 64 * 64 * 4], format, |k, lightmap| {
            packs.begin(&FrameValues { size: (64, 64), ..Default::default() }, None);
            let views = [Some(View { target: rows.map(|rows| (64, rows)), ..view() }), None, None, None];
            k.r.record_for_packs((&device, &queue), &mut packs, lightmap, views, |_, _, _| {});
            packs.draws.upload(&queue, &mut crate::render::upload::Uploader::new(&device, false));
            let (r, packs) = (&k.r, &packs);
            move |camera: &wgpu::BindGroup, pass: &mut wgpu::RenderPass<'_>| {
                r.draw_with_packs(packs, (0, Half::Both), camera, pass)
            }
        });
        let drawn = image.as_chunks::<4>().0.iter().enumerate().filter(|(_, texel)| **texel != [255; 4]);
        let mut count = 0;
        for (i, texel) in drawn {
            let from_the_bottom = rows.unwrap_or(64) - 1 - i as u32 / 64;
            assert_eq!(u32::from(texel[0]), from_the_bottom, "{rows:?}, pixel {i}");
            count += 1;
        }
        assert!(count > 40, "{rows:?}: {count} pixels");
        k.draw(&zombie);
    }
}

/// The atlases are made again when the player changes what they are made with, and the entities read the new ones; those
/// that cannot be made give the entities back to ours.
#[test]
fn the_atlases_follow_the_choices_of_the_player() {
    let Some(install) = installed() else { return };
    let Some(loaded) = accepted(&witness_pack(&install, "entities-atlases")) else { return };
    let Some(mut k) = kit() else { return };
    let (device, queue) = k.gpu.clone();
    let mut packs = on_card(&k, &loaded, FORMAT);
    k.r.set_variants("minecraft:painting_variant", &[("minecraft:kebab".into(), None)]);
    let painting = spawn(&k, "painting", 3, |e| {
        e.meta.insert(8, Meta::Direction(3));
        e.meta.insert(9, Meta::Int(0));
    });
    // Twice: the entities stay handed over, and keep the images they met.
    k.draw(&painting);
    let first = by_the_packs(&mut k, &mut packs, FORMAT, Part::World).0;
    assert_eq!(by_the_packs(&mut k, &mut packs, FORMAT, Part::World).0, first);

    let mut options = crate::options::Options::default();
    let settings = atlas::settings(&options, 8192);
    let atlases = packs.atlases.as_mut().expect("atlases");
    let stamp = atlases.stamp;
    let old = atlases.get("minecraft:blocks").expect("blocks").1.clone();
    atlases.follow((&device, &queue), &loaded.1, settings).expect("nothing to do");
    assert_eq!((atlases.stamp, &old), (stamp, atlases.get("minecraft:blocks").expect("blocks").1));
    options.set("mipmapLevels", crate::options::Val::I(0));
    let fewer = atlas::settings(&options, 8192);
    assert_ne!(fewer, settings);
    atlases.follow((&device, &queue), &loaded.1, fewer).expect("made again");
    let new = atlases.get("minecraft:blocks").expect("blocks").1;
    assert_ne!(atlases.stamp, stamp);
    assert_eq!((old.texture().mip_level_count(), new.texture().mip_level_count()), (5, 1));
    assert_eq!(by_the_packs(&mut k, &mut packs, FORMAT, Part::World).0, first);

    // Too small for what goes in them.
    let small = rc_pack_shaders::AtlasSettings { max_size: 16, ..settings };
    assert!(atlas::read(&loaded.1, atlas::read_by(Family::Entities), small).is_err());
    let left_out = packs.load_atlases((&device, &queue), &loaded.0.replaced, Default::default(), small);
    assert!(packs.families.is_empty() && left_out.contains("minecraft:core/entity"), "{left_out:?}");
}

/// Without a pack that replaces their programs, the entities leave nothing to anybody, and nothing is kept; a pack that
/// is taken away leaves the frame as it was.
#[test]
fn nothing_changes_without_such_a_pack() {
    let Some(mut k) = kit() else { return };
    let zombie = spawn(&k, "zombie", 7, |_| {});
    k.draw(&zombie);
    let before = by_us(&mut k, FORMAT, Part::World);
    assert!(k.r.for_packs.is_none());
    let batches = k.r.batches.clone();
    assert!(!batches.is_empty());

    let (device, queue) = k.gpu.clone();
    let mut up = crate::render::upload::Uploader::new(&device, false);
    k.r.hand_over(true, false);
    k.draw(&zombie);
    k.r.upload(&device, &queue, &mut up);
    assert!(k.r.batches.is_empty(), "ours too: {:?}", k.r.batches);
    k.r.hand_over(false, false);
    k.draw(&zombie);
    assert_eq!(by_us(&mut k, FORMAT, Part::World), before);
    assert!(k.r.for_packs.is_none() && k.r.batches == batches);

    // Another program: neither families nor atlases.
    if installed().is_none() {
        return;
    }
    let pack = rc_testdata::scratch(std::env::temp_dir().join("rc-pack-shaders-no-entity"));
    let light = "#version 330\n#extension GL_ARB_separate_shader_objects : require\n\
                 layout(location = 0) out vec4 o;\nvoid main() { o = vec4(1); }\n";
    write(&pack, &[("assets/minecraft/shaders/core/lightmap.fsh", light)]);
    let Some((shaders, _)) = accepted(&pack) else { return };
    let (packs, left_out) = PackShaders::new(&device, &shaders, FORMAT, &[Family::Entities]);
    assert!(packs.is_none() && left_out.is_empty());
}

/// Models of blocks, placed and held: same image as ours, and the materials that the game gives them. A box has the
/// images of a shulker, not its place a little nearer to the eye.
#[test]
fn models_of_blocks_are_the_same_too() {
    use Material::*;
    let Some(install) = installed() else { return };
    let Some(loaded) = accepted(&witness_pack(&install, "entities-blocks")) else { return };
    let Some(mut k) = kit() else { return };
    ready(&mut k, &loaded.1);
    let mut packs = on_card(&k, &loaded, FORMAT);
    let mut wrong = Vec::new();
    let mut same = |k: &mut Kit, what: String, expected: &[Material]| {
        let ours = by_us(k, FORMAT, Part::World);
        let (theirs, materials) = by_the_packs(k, &mut packs, FORMAT, Part::World);
        let (drawn, far) = compared(&ours, &theirs);
        eprintln!("{what}: {drawn} pixels, {far} differ, {materials:?}");
        if drawn < 20 || far > 0 || materials != expected.iter().copied().collect() {
            wrong.push((what, drawn, far, materials));
        }
    };

    let shulker = spawn(&k, "shulker", 1, |e| (e.pos[2], e.pos_o[2]) = (3.0, 3.0));
    k.draw(&shulker);
    same(&mut k, "shulker".into(), &[CutoutNearer]);

    let nothing = spawn(&k, "marker", 2, |_| {});
    let root = Mat4::from_translation(Vec3::new(0.0, 64.5, 2.5));
    for (block, expected) in [
        ("shulker_box", &[Cutout][..]),
        ("red_shulker_box", &[Cutout]),
        ("chest", &[CutoutCulled]),
        ("bell", &[Solid]),
        ("white_banner", &[Solid, Pattern]),
        ("zombie_head", &[CutoutNearer]),
        // Of nobody.
        ("player_head", &[CutoutNearer]),
        ("decorated_pot", &[Solid]),
        ("conduit", &[Solid]),
        ("enchanting_table", &[Solid]),
        ("copper_golem_statue", &[Cutout]),
    ] {
        k.draw(&nothing);
        let state = k.r.source.default_state_of(&format!("minecraft:{block}")).expect(block);
        assert!(k.r.push_block(state, root, 0xf0f0, UNHURT));
        // In the world, like what the placed blocks have.
        k.r.hand_from = std::array::from_fn(|i| k.r.instances[i].len());
        same(&mut k, format!("{block}, placed"), expected);
    }

    // The zombie is of the first material.
    for (item, expected) in [
        ("shulker_box", &[Cutout][..]),
        ("red_shulker_box", &[Cutout]),
        ("chest", &[Cutout, CutoutCulled]),
        ("white_banner", &[Cutout, Solid, Pattern]),
        ("zombie_head", &[Cutout, CutoutNearer]),
        ("player_head", &[Cutout, Translucent]),
        ("decorated_pot", &[Cutout, Solid]),
        ("conduit", &[Cutout, Solid]),
        ("copper_golem_statue", &[Cutout]),
    ] {
        let held = stack(&k, &format!("minecraft:{item}"), &[]);
        let holder = spawn(&k, "zombie", 3, |e| {
            (e.pos[2], e.pos_o[2]) = (3.0, 3.0);
            e.equipment[0] = held.clone();
        });
        let bare = spawn(&k, "zombie", 3, |e| (e.pos[2], e.pos_o[2]) = (3.0, 3.0));
        k.draw(&bare);
        let without = by_us(&mut k, FORMAT, Part::World);
        k.draw(&holder);
        assert_ne!(by_us(&mut k, FORMAT, Part::World), without, "{item} is not seen");
        same(&mut k, format!("{item}, held"), expected);
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// A slime behind a stained glass that an entity shows is seen through it: the glass, drawn first, hid it.
#[test]
fn a_slime_is_seen_through_a_stained_glass() {
    let Some(mut k) = kit() else { return };
    let glass = k.r.source.default_state_of("minecraft:red_stained_glass").expect("glass");
    let slime = spawn(&k, "slime", 1, |e| {
        e.meta.insert(18, Meta::Int(3));
        (e.pos[2], e.pos_o[2]) = (1.5, 1.5);
    });
    let nothing = spawn(&k, "marker", 2, |_| {});
    let mut image = |seen: &Entity, glazed: bool| {
        k.draw(seen);
        if glazed {
            assert!(k.r.push_block(glass, Mat4::from_translation(Vec3::new(0.0, 64.0, 3.0)), 0xf0f0, UNHURT));
            k.r.hand_from = std::array::from_fn(|i| k.r.instances[i].len());
        }
        by_us(&mut k, FORMAT, Part::World)
    };
    let [slime_alone, glass_alone, both] = [image(&slime, false), image(&nothing, true), image(&slime, true)];
    let empty = [255; 4];
    let pixels = slime_alone.as_chunks().0.iter().zip(glass_alone.as_chunks().0).zip(both.as_chunks::<4>().0);
    let through: Vec<_> = pixels.filter(|((slime, glass), _)| **slime != empty && **glass != empty).collect();
    let hidden = through.iter().filter(|((_, glass), both)| glass == both).count();
    assert!(through.len() > 60 && hidden == 0, "{hidden} of {}", through.len());
}

/// A reload without the pack gives back all the memory that its programs, its atlases and its images took.
#[test]
fn a_reload_without_the_pack_keeps_nothing_of_it() {
    let Some(install) = installed() else { return };
    let Some(loaded) = accepted(&witness_pack(&install, "entities-released")) else { return };
    let Some(mut k) = kit() else { return };
    let (device, queue) = k.gpu.clone();
    let allocated = || {
        queue.submit([]);
        crate::render::wait_for_released_gpu_memory(&device);
        device.generate_allocator_report().map(|report| report.total_allocated_bytes)
    };
    let zombie = spawn(&k, "zombie", 7, |_| {});
    k.draw(&zombie);
    // Twice: our own buffers have their size.
    let before = [(); 2].map(|()| by_us(&mut k, FORMAT, Part::World));
    let Some(bare) = rc_testdata::need(allocated(), "GPU allocator report") else { return };
    let mut packs = on_card(&k, &loaded, FORMAT);
    k.draw(&zombie);
    by_the_packs(&mut k, &mut packs, FORMAT, Part::World);
    let (names, with) = (packs.atlases.as_ref().expect("atlases").names().len(), allocated().expect("report"));
    drop(packs);
    k.draw(&zombie);
    assert_eq!(by_us(&mut k, FORMAT, Part::World), before[1]);
    let after = allocated().expect("report");
    eprintln!("{names} atlases: {bare} bytes, {with} with the pack, {after} without");
    assert!(names == 8 && with > bare + (1 << 20) && after <= bare, "{bare} bytes, {with}, then {after}");
}
