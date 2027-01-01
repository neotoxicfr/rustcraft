//! Items and blocks outside the terrain drawn by the shaders of the packs: next to ours, the pack holding the shaders of
//! the game, and what no image of ours tells. 26.3 data and game, windowless GPU; without them, test skipped (failure
//! under `RUSTCRAFT_OPT_REQUIRE=1`).

use std::collections::BTreeSet;

use super::objects::MovingBlock;
use super::tests_ecarts_sh15::{
    FORMAT, Part, accepted, by_the_packs, by_us, compared, display, families_on_card, ready, stack, view,
};
use super::tests_g2f03::{Kit, kit};
use super::tests_g2f05::spawn;
use super::*;
use crate::item_atlas::ItemAtlas;
use crate::pack_shaders::entities::{LIKE_OURS, Material};
use crate::pack_shaders::pipelines::{Family, PackShaders};
use crate::pack_shaders::tests::{installed, witness_pack, write};
use crate::pack_shaders::uniforms::FrameValues;
use crate::pack_shaders::vertices::Vertex;
use rc_assets::item::ItemModels;
use rc_packets::entity::Meta;
use rc_packets::item::ItemStack;

const SHINING: (&str, &[u8]) = ("minecraft:enchantment_glint_override", &[1]);

/// Near enough for the texels to be seen.
fn close(entity: &mut Entity) {
    (entity.pos[2], entity.pos_o[2]) = (4.23, 4.23);
}

fn on_the_ground(k: &Kit, item: &str, added: &[(&str, &[u8])]) -> Entity {
    let stack = stack(k, item, added);
    spawn(k, "item", 20, |e| {
        close(e);
        e.meta.insert(8, Meta::Item(stack));
    })
}

fn state(k: &Kit, block: &str) -> u32 {
    k.r.source.default_state_of(&format!("minecraft:{block}")).expect(block)
}

fn falling(k: &Kit, state: u32) -> Entity {
    spawn(k, "falling_block", 21, |e| {
        close(e);
        e.data = state as i32;
    })
}

/// Same image as ours, but for the order of the faces that blend and the smaller images of the blocks. Gives what it is drawn with.
fn same(k: &mut Kit, packs: &mut PackShaders, what: &str, part: Part, wrong: &mut Vec<String>) -> BTreeSet<Material> {
    let ours = by_us(k, FORMAT, part);
    let (sorted, _) = by_the_packs(k, packs, FORMAT, part);
    LIKE_OURS.set(true);
    let (theirs, materials) = by_the_packs(k, packs, FORMAT, part);
    LIKE_OURS.set(false);
    let ((drawn, far), (covered, _)) = (compared(&ours, &theirs), compared(&sorted, &ours));
    eprintln!("{what}: {drawn} pixels, {far} differ, {materials:?}");
    // The holes of a smaller image are not those of the whole one.
    let covered = if materials.contains(&Material::BlockCutout) { drawn } else { covered };
    // The middle of a pixel may fall on the edge of a texel.
    if drawn < 40 || covered != drawn || far > drawn / 200 {
        wrong.push(format!("{what}: {drawn} pixels, {covered} once sorted, {far} differ"));
    }
    materials
}

/// The pack holds the shaders of the game: the same image as ours, on the ground, in a hand, on its way, on a display.
/// The glint of an item follows its place in the atlas, not in our sheet: left out here, but for the one of the
/// compasses, which has its own places.
#[test]
fn the_shaders_of_the_game_draw_the_same_items_as_ours() {
    use Material::*;
    let Some(install) = installed() else { return };
    let Some(loaded) = accepted(&witness_pack(&install, "items")) else { return };
    let Some(mut k) = kit() else { return };
    ready(&mut k, &loaded.1);
    let strength = k.r.glint.1;
    let mut packs = families_on_card(&k, &loaded, FORMAT, &[Family::Entities, Family::Items]);
    let mut wrong = Vec::new();

    let glass = state(&k, "red_stained_glass");
    let mut scenes: Vec<(&str, Entity, bool, &[Material])> = vec![
        ("apple", on_the_ground(&k, "minecraft:apple", &[]), true, &[Item]),
        ("sword that shines", on_the_ground(&k, "minecraft:iron_sword", &[SHINING]), false, &[ItemGlint]),
        ("compass", on_the_ground(&k, "minecraft:compass", &[]), true, &[Item]),
        ("compass that shines", on_the_ground(&k, "minecraft:compass", &[SHINING]), true, &[ItemGlintSpecial]),
        ("clock that shines", on_the_ground(&k, "minecraft:clock", &[SHINING]), true, &[ItemGlintSpecial]),
        ("glass", on_the_ground(&k, "minecraft:red_stained_glass", &[]), true, &[ItemTranslucent]),
        ("ice that shines", on_the_ground(&k, "minecraft:ice", &[SHINING]), false, &[ItemTranslucentGlint]),
        ("grass block", on_the_ground(&k, "minecraft:grass_block", &[]), true, &[Item]),
        ("grass block on display", display(&k, 22, state(&k, "grass_block")), true, &[Item]),
        ("glass on display", display(&k, 22, glass), true, &[ItemTranslucent]),
        ("sand that falls", falling(&k, state(&k, "sand")), true, &[Block]),
        ("grass block that falls", falling(&k, state(&k, "grass_block")), true, &[Block, BlockCutout]),
        ("cobweb that falls", falling(&k, state(&k, "cobweb")), true, &[BlockCutout]),
        ("glass that falls", falling(&k, glass), true, &[BlockTranslucent]),
    ];
    let sword = stack(&k, "minecraft:iron_sword", &[]);
    let holder = |k: &Kit| {
        spawn(k, "zombie", 23, |e| {
            close(e);
            e.equipment[0] = sword.clone();
        })
    };
    scenes.push(("sword in a hand", holder(&k), true, &[Cutout, Item]));
    let tnt = spawn(&k, "tnt", 24, close);
    scenes.push(("tnt", tnt, true, &[Item]));
    for (_, entity, ..) in &mut scenes {
        close(entity);
    }
    for (what, entity, shines, expected) in &scenes {
        k.r.glint.1 = if *shines { strength } else { 0.0 };
        // Under the sun, then in the light of a torch.
        for light in [(0, 15), (13, 4)] {
            k.draw_lit(entity, light);
            let materials = same(&mut k, &mut packs, what, Part::World, &mut wrong);
            if materials != expected.iter().copied().collect() {
                wrong.push(format!("{what}: {materials:?}"));
            }
        }
    }

    // A head of piston out of its block, in the light of the world around. Leaves that nothing is seen through: ours have
    // black holes, where the atlas of the game has the darkest colour of the image.
    k.r.terrain_look.cutout_leaves = false;
    k.r.glint.1 = strength;
    let around = |x: i32, y: i32, z: i32| ((x * 3 + y).rem_euclid(16) as u8, (z * 5 + y).rem_euclid(16) as u8);
    let nothing = spawn(&k, "marker", 25, |_| {});
    for (what, block, expected) in [
        ("leaves", "oak_leaves", &[Block][..]),
        ("piston", "piston_head", &[Block]),
        ("ice pushed", "ice", &[BlockTranslucent]),
    ] {
        k.draw(&nothing);
        let block = MovingBlock {
            state: state(&k, block),
            pose: Mat4::from_translation(Vec3::new(0.1, 64.4, 3.6)) * Mat4::from_rotation_y(0.4),
            cell: [0, 64, 2],
            seed_cell: [0, 64, 2],
        };
        assert!(k.r.push_moving_block(&block, &around, || [0xff_ffff; 4]), "{what}");
        k.r.hand_from = std::array::from_fn(|i| k.r.instances[i].len());
        let materials = if what == "leaves" {
            by_the_packs(&mut k, &mut packs, FORMAT, Part::World).1
        } else {
            same(&mut k, &mut packs, what, Part::World, &mut wrong)
        };
        if materials != expected.iter().copied().collect() {
            wrong.push(format!("{what}: {materials:?}"));
        }
    }

    // In the hand of the player, then in a screen: the glint of the compass is not as large there.
    for (what, item, expected) in [
        ("sword in the hand", stack(&k, "minecraft:iron_sword", &[]), &[Item][..]),
        ("compass in the hand", stack(&k, "minecraft:compass", &[SHINING]), &[ItemGlintSpecial]),
        ("glass in the hand", stack(&k, "minecraft:red_stained_glass", &[]), &[ItemTranslucent]),
    ] {
        let item = item.expect("item");
        k.draw(&nothing);
        let root = Mat4::from_translation(Vec3::new(0.0, 65.0, 4.5));
        assert!(k.r.push_stack(&k.items, &item, Some(4), None, root, 0xf0f0), "{what}");
        let materials = same(&mut k, &mut packs, what, Part::Hand, &mut wrong);
        if materials != expected.iter().copied().collect() {
            wrong.push(format!("{what}: {materials:?}"));
        }
    }
    k.draw(&nothing);
    k.r.begin_gui();
    let root = Mat4::from_translation(Vec3::new(0.5, 64.0, 3.0)) * Mat4::from_rotation_y(0.4);
    k.r.push_gui_entity(&holder(&k), root, Some(&k.items));
    same(&mut k, &mut packs, "sword in a screen", Part::Screen, &mut wrong);
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A pack replaces the programs of the items without those of the entities, or the other way round: what it does not
/// replace stays ours, in the same frame, and nothing is lost between the two.
#[test]
fn one_family_goes_without_the_other() {
    let Some(install) = installed() else { return };
    let Some(loaded) = accepted(&witness_pack(&install, "items-alone")) else { return };
    let Some(mut k) = kit() else { return };
    ready(&mut k, &loaded.1);
    let sword = stack(&k, "minecraft:iron_sword", &[]);
    let glass = stack(&k, "minecraft:red_stained_glass", &[]);
    let holder = spawn(&k, "zombie", 23, |e| {
        close(e);
        (e.equipment[0], e.equipment[1]) = (sword.clone(), glass.clone());
    });
    // Its inside hides what is behind once all is drawn: the glass over there is not.
    let boat = spawn(&k, "oak_boat", 24, close);
    let mut wrong = Vec::new();
    for (families, theirs, ours) in [
        (&[Family::Items][..], &[Material::Item, Material::ItemTranslucent][..], true),
        (&[Family::Entities], &[Material::Cutout], true),
        (&[Family::Entities, Family::Items], &[Material::Cutout, Material::Item, Material::ItemTranslucent], false),
    ] {
        let mut packs = families_on_card(&k, &loaded, FORMAT, families);
        k.draw(&holder);
        k.r.shadow_verts.push(ShadowTile { pos: [0.0, 64.0, 2.0], center: [0.5, 2.6], inv: 0.5, alpha: 0.75 });
        let what = format!("held, {families:?}");
        let materials = same(&mut k, &mut packs, &what, Part::World, &mut wrong);
        assert_eq!(materials, theirs.iter().copied().collect(), "{what}");
        assert_eq!(!k.r.batches.is_empty(), ours, "{what}");

        k.draw(&boat);
        let pane = Mat4::from_translation(Vec3::new(0.0, 64.0, 1.5));
        assert!(k.r.push_stack(&k.items, glass.as_ref().expect("glass"), Some(0), None, pane, 0xf0f0));
        k.r.hand_from = std::array::from_fn(|i| k.r.instances[i].len());
        same(&mut k, &mut packs, &format!("boat, {families:?}"), Part::World, &mut wrong);
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The frame draws the entities by halves, the cracks of the models between the two: what hides the water in a boat, which
/// the game draws last, is in the second one. Drawn first here, it hides the inside of the boat.
#[test]
fn the_second_half_hides_the_water_in_a_boat() {
    let Some(mut k) = kit() else { return };
    let boat = spawn(&k, "oak_boat", 24, close);
    let mut drawn = |halves: &'static [Half]| {
        k.draw(&boat);
        super::tests_frame_rules::pass_drawn_by(&mut k, &[255; 64 * 64 * 4], FORMAT, |k, _| {
            let r = &k.r;
            move |_: &wgpu::BindGroup, pass: &mut wgpu::RenderPass<'_>| halves.iter().for_each(|&half| r.draw(pass, half))
        })
    };
    let whole = drawn(&[Half::Both]);
    assert_eq!(compared(&whole, &drawn(&[Half::Solid, Half::Blended])).1, 0);
    let (pixels, hidden) = compared(&whole, &drawn(&[Half::Blended, Half::Solid]));
    assert!(pixels > 40 && hidden > 40, "{pixels} pixels, {hidden} hidden");
}

/// The boat of a pack hides our own water as ours does, while the terrain is ours: its depths are laid in the frame.
#[test]
fn the_boat_of_a_pack_hides_our_water() {
    const DEPTHS: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
    let Some(install) = installed() else { return };
    let Some(loaded) = accepted(&witness_pack(&install, "boat")) else { return };
    let Some(mut k) = kit() else { return };
    ready(&mut k, &loaded.1);
    let mut packs = families_on_card(&k, &loaded, FORMAT, &[Family::Entities]);
    let boat = spawn(&k, "oak_boat", 24, close);
    let device = k.gpu.0.clone();
    k.r.keep_water_mask_apart(&device, true);
    k.draw(&boat);
    let ours = by_us(&mut k, DEPTHS, Part::Water);
    k.draw(&boat);
    let (theirs, _) = by_the_packs(&mut k, &mut packs, DEPTHS, Part::Water);
    let [ours, theirs] = [&ours, &theirs].map(|image| {
        image.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect::<Vec<_>>()
    });
    let hidden = ours.iter().filter(|depth| **depth > 0.0).count();
    let far = ours.iter().zip(&theirs).filter(|(a, b)| (*a - *b).abs() > 1e-4).count();
    assert!(hidden > 40 && far <= 4, "{far} pixels of {hidden}");
}

/// Places of the glint on the needle side of a compass, by hand: the place in the model, divided by what the item is
/// scaled by in the hand (0.75) or in a screen (0.5), over 128. The middle of the image is in the middle of the block.
#[test]
fn the_glint_of_a_compass_has_its_own_places() {
    let Some(mut k) = kit() else { return };
    let (device, queue) = k.gpu.clone();
    let compass = stack(&k, "minecraft:compass", &[SHINING]).expect("compass");
    let nothing = spawn(&k, "marker", 25, |_| {});
    k.r.hand_over(false, true);
    for (context, scale) in [(2, 1.0), (4, 0.75), (0, 0.5)] {
        k.draw(&nothing);
        // Its transforms are undone: the model is where it is made, from (0, 0) to (1, 1).
        k.r.mats.clear();
        assert!(k.r.push_stack(&k.items, &compass, Some(context), None, Mat4::IDENTITY, 0));
        k.r.mats.iter_mut().for_each(|m| *m = PartMat::new(&Mat4::IDENTITY));
        k.r.hand_from = std::array::from_fn(|i| k.r.instances[i].len());
        k.r.upload(&device, &queue, &mut crate::render::upload::Uploader::new(&device, false));
        let still = crate::pack_shaders::entities::View { eye: Vec3::ZERO, ..view() };
        let vertices = k.r.vertices_for_packs((&device, &queue), &still);
        let facing = |face: &&[Vertex; 4]| face[0].normal == [0.0, 0.0, 1.0];
        let faces: Vec<_> = vertices.as_chunks::<4>().0.iter().filter(facing).collect();
        assert!(!faces.is_empty(), "context {context}");
        for vertex in faces.into_iter().flatten() {
            let [x, y, _] = vertex.position;
            let expected = [x / scale / 128.0, -y / scale / 128.0];
            let near = vertex.glint_uv.iter().zip(expected).all(|(a, b)| (a - b).abs() < 1e-6);
            assert!(near && vertex.glint_uv != [0.0; 2] || x == 0.0 || y == 0.0, "{vertex:?}: {expected:?}");
        }
    }
}

/// A shader that shows the size of the image it is given: the atlas of the items, or that of the blocks. The corners of a
/// block on its way have the light of what is around it, and the glint makes an item brighter.
#[test]
fn items_read_the_atlases_of_the_game() {
    if installed().is_none() {
        return;
    }
    let pack = rc_testdata::scratch(std::env::temp_dir().join("rc-pack-shaders-item-sizes"));
    let shader = "#version 330\n#extension GL_ARB_separate_shader_objects : require\nuniform sampler2D Sampler0;\n\
                  layout(location = 0) out vec4 fragColor;\n\
                  void main() { fragColor = vec4(vec2(textureSize(Sampler0, 0)) / 4096.0, 0.0, 1.0); }\n";
    let programs = ["item", "block"].map(|name| format!("assets/minecraft/shaders/core/{name}.fsh"));
    write(&pack, &programs.each_ref().map(|path| (path.as_str(), shader)));
    let Some(loaded) = accepted(&pack) else { return };
    let Some(mut k) = kit() else { return };
    ready(&mut k, &loaded.1);
    let mut packs = families_on_card(&k, &loaded, FORMAT, &[Family::Entities, Family::Items]);
    // The entities are not replaced: they stay ours, and their atlases are not made.
    let atlases = packs.atlases.as_ref().expect("atlases");
    assert_eq!(atlases.names(), ["minecraft:blocks", "minecraft:items"]);
    let size = |name: &str| {
        let size = atlases.get(name).expect("atlas").1.texture().size();
        [size.width, size.height]
    };
    let (items, blocks) = (size("minecraft:items"), size("minecraft:blocks"));
    assert_ne!(items, blocks);
    // Both have a missing image: a model that names it has that of the blocks.
    for (sprite, atlas) in [("item/apple", "minecraft:items"), ("missingno", "minecraft:blocks")] {
        let image = crate::pack_shaders::entities::sprite_of_model(atlases, &format!("minecraft:{sprite}"));
        assert_eq!(&image.expect("image").view, atlases.get(atlas).expect("atlas").1, "{sprite}");
    }
    let stone = state(&k, "stone");
    k.r.shadows = false;
    for (what, entity, expected) in [
        ("apple", on_the_ground(&k, "minecraft:apple", &[]), items),
        ("compass", on_the_ground(&k, "minecraft:compass", &[SHINING]), items),
        ("stone", on_the_ground(&k, "minecraft:stone", &[]), blocks),
        ("torch", on_the_ground(&k, "minecraft:torch", &[]), blocks),
        ("falling stone", falling(&k, stone), blocks),
        ("displayed stone", display(&k, 22, stone), blocks),
    ] {
        k.draw(&entity);
        let (image, _) = by_the_packs(&mut k, &mut packs, FORMAT, Part::World);
        let colors: BTreeSet<[u8; 4]> = image.as_chunks::<4>().0.iter().copied().filter(|p| *p != [255; 4]).collect();
        // The image of the kit encodes what it is given.
        let level = |side: u32| ((1.055 * (side as f32 / 4096.0).powf(1.0 / 2.4) - 0.055) * 255.0).round() as u8;
        assert_eq!(colors, BTreeSet::from([[0, level(expected[1]), level(expected[0]), 255]]), "{what}");
    }
}

/// The glint of an item is added to it, wherever it falls: brighter, over the whole item and nowhere else.
#[test]
fn an_item_that_shines_is_brighter() {
    let Some(install) = installed() else { return };
    let Some(loaded) = accepted(&witness_pack(&install, "items-glint")) else { return };
    let Some(mut k) = kit() else { return };
    ready(&mut k, &loaded.1);
    let strength = k.r.glint.1;
    let mut packs = families_on_card(&k, &loaded, FORMAT, &[Family::Items]);
    for item in ["minecraft:iron_sword", "minecraft:ice", "minecraft:compass"] {
        k.draw(&on_the_ground(&k, item, &[SHINING]));
        let mut image = |k: &mut Kit, strength| {
            k.r.glint.1 = strength;
            by_the_packs(k, &mut packs, FORMAT, Part::World).0
        };
        let (without, with) = (image(&mut k, 0.0), image(&mut k, strength));
        let pixels = without.as_chunks::<4>().0.iter().zip(with.as_chunks::<4>().0);
        let (mut brighter, mut darker) = (0, 0);
        for (without, with) in pixels {
            let more = (0..3).any(|i| with[i] > without[i]);
            brighter += usize::from(more);
            darker += usize::from((0..3).any(|i| with[i] < without[i]));
            assert!(!more || *without != [255; 4], "{item}: beside it");
        }
        assert!(brighter > 40 && darker == 0, "{item}: {brighter} brighter, {darker} darker");
    }
}

/// Whole, with the id 7 and without a skin.
fn bare_profile() -> Vec<u8> {
    let mut profile = vec![1];
    profile.extend(7u128.to_be_bytes());
    profile.extend([1, b'x', 0, 0, 0, 0, 0]);
    profile
}

/// A profile of id 7 with this `textures` property.
fn profile_with(textures: &str) -> Vec<u8> {
    let mut profile = bare_profile();
    profile.truncate(19);
    profile.push(1);
    rc_proto::write_str(&mut profile, "textures");
    rc_proto::write_str(&mut profile, textures);
    // No signature, no patch.
    profile.extend([0, 0, 0, 0, 0]);
    profile
}

/// Rectangles that this head is drawn with: held, on a zombie, and in a sulfur cube. The one on the zombie blends, the one
/// in the cube has holes.
fn rects_of_a_head(k: &mut Kit, profile: &[u8]) -> Vec<[f32; 4]> {
    let words = crate::item_special::head_data(Some(profile));
    let mut rects: Vec<_> = k.r.special_mesh(2, &words).iter().map(|group| group.rect).collect();
    assert!(!rects.is_empty(), "no model of a head");
    let head = stack(k, "minecraft:player_head", &[("minecraft:profile", profile)]);
    let model = k.r.layer_index["minecraft:player_head#main"];
    let first = k.r.layers[model].first;
    for (kind, slot, pass) in [("zombie", 5, 1), ("sulfur_cube", 6, 0)] {
        let wearer = spawn(k, kind, 26, |e| {
            close(e);
            e.equipment[slot] = head.clone();
        });
        k.draw(&wearer);
        let of_head = |(pass, instances): (usize, &Vec<(u8, u32, u32, Instance)>)| {
            instances.iter().filter(|i| i.0 == 0 && i.1 == first).map(|i| (pass, i.3.rect)).collect::<Vec<_>>()
        };
        let drawn: Vec<_> = k.r.instances.iter().enumerate().flat_map(of_head).collect();
        assert_eq!(drawn.iter().map(|d| d.0).collect::<Vec<_>>(), [pass], "{kind}");
        rects.push(drawn[0].1);
    }
    rects
}

/// A head held or worn, whose profile has no skin, has the default one of its id, like its icon and the head once placed:
/// `sunny`, the eighth of the slim ones, for the id 7. It was drawn as Steve.
#[test]
fn a_head_without_a_skin_has_that_of_its_id() {
    let Some(mut k) = kit() else { return };
    k.r.special = crate::item_special::SpecialAssets::load(k.r.atlas.assets().expect("resources"), &k.r.source);
    assert_eq!(crate::item_special::head_data(Some(&bare_profile())), [0, 0, 0, 7]);
    let skin = k.r.atlas.rect("entity/player/slim/sunny").expect("skin");
    let rects = rects_of_a_head(&mut k, &bare_profile());
    assert!(rects.iter().all(|rect| *rect == skin), "{skin:?}: {rects:?}");
    // Nothing is asked for it.
    assert!(k.r.pending_heads.is_empty());
}

/// Until its skin arrives, a head has the default one of its profile, then the other one takes its place everywhere, in a
/// hand too. It was drawn as Steve meanwhile.
#[test]
fn a_head_waits_for_its_skin_in_that_of_its_id() {
    let Some(mut k) = kit() else { return };
    k.r.special = crate::item_special::SpecialAssets::load(k.r.atlas.assets().expect("resources"), &k.r.source);
    let profile = profile_with("d2FpdHM=");
    let default = k.r.atlas.rect("entity/player/slim/sunny").expect("skin");
    let rects = rects_of_a_head(&mut k, &profile);
    assert!(rects.iter().all(|rect| *rect == default), "{default:?}: {rects:?}");
    let asked = std::mem::take(&mut k.r.pending_heads);
    let [(key, _)] = asked[..] else { panic!("asked once: {asked:?}") };
    // A texture given by the resources may be larger than a downloaded skin.
    for (name, side) in [("test/arrived", 64), ("test/large", 128)] {
        k.r.set_skin(key, Some((rc_assets::texture::Image::missing(side), false, name.into())), None, None);
        let skin = k.r.atlas.rect(name).expect("skin");
        let rects = rects_of_a_head(&mut k, &profile);
        assert!(skin[2] == side as f32 && rects.iter().all(|rect| *rect == skin), "{skin:?}: {rects:?}");
    }
}

/// A pack with larger default skins: the head shows the whole image, not its corner.
#[test]
fn a_head_reads_the_whole_of_a_large_default_skin() {
    let pack = rc_testdata::scratch(std::env::temp_dir().join("rc-sh16-large-skin"));
    write(&pack, &[("pack.mcmeta", r#"{"pack": {"description": "large", "min_format": 104, "max_format": 104}}"#)]);
    let image = rc_assets::texture::Image::missing(128);
    let file = pack.join("assets/minecraft/textures/entity/player/slim/sunny.png");
    std::fs::create_dir_all(file.parent().expect("parent")).expect("folder");
    crate::world_icon::write_png(&file, 128, 128, &image.rgba).expect("image");
    let Some(mut k) = super::tests_g2f03::kit_with(std::slice::from_ref(&pack), Default::default()) else { return };
    k.r.special = crate::item_special::SpecialAssets::load(k.r.atlas.assets().expect("resources"), &k.r.source);
    let skin = k.r.atlas.rect("entity/player/slim/sunny").expect("skin");
    assert_eq!(skin[2..], [128.0, 128.0]);
    let rects = rects_of_a_head(&mut k, &bare_profile());
    assert!(rects.iter().all(|rect| *rect == skin), "{skin:?}: {rects:?}");
}

/// A pack that leaves no face to the frames, as those of the servers do: their mesh starts where the next one made does,
/// and that one was taken for a frame, too far and without its holes.
#[test]
fn what_is_made_after_a_frame_without_faces_is_no_frame() {
    let pack = rc_testdata::scratch(std::env::temp_dir().join("rc-sh16-bare-frames"));
    let bare = r#"{"elements": []}"#;
    write(
        &pack,
        &[
            ("pack.mcmeta", r#"{"pack": {"description": "bare", "min_format": 104, "max_format": 104}}"#),
            ("assets/minecraft/models/block/item_frame.json", bare),
            ("assets/minecraft/models/block/glow_item_frame.json", bare),
        ],
    );
    for entities in [true, false] {
        let Some(mut k) = super::tests_g2f03::kit_with(std::slice::from_ref(&pack), Default::default()) else { return };
        let (device, queue) = k.gpu.clone();
        k.r.hand_over(entities, true);
        let glass = state(&k, "red_stained_glass");
        // Neither was drawn before: each is made right after a frame.
        for (frame, what, next, expected) in [
            ("item_frame", "apple", on_the_ground(&k, "minecraft:apple", &[]), Material::Item),
            ("glow_item_frame", "glass on display", display(&k, 22, glass), Material::ItemTranslucent),
        ] {
            let frame = spawn(&k, frame, 27, |e| {
                e.meta.insert(8, Meta::Direction(3));
            });
            for (entity, expected) in [(&frame, None), (&next, Some(expected))] {
                let (drawn, ..) = k.draw(entity);
                // The pack is read: there is nothing in the frame.
                assert_eq!(drawn.iter().any(|d| d.1 > 0), expected.is_some(), "{what}, entities: {entities}");
                k.r.upload(&device, &queue, &mut crate::render::upload::Uploader::new(&device, false));
                let materials = k.r.for_packs.as_ref().expect("handed over").materials();
                assert_eq!(materials, expected.into_iter().collect(), "{what}, entities: {entities}");
                assert!(k.r.batches.is_empty(), "{what}, entities: {entities}: left to ours");
            }
        }
    }
}

/// Not the one of the kit: it is that of the frame that the icons follow. Its colours are what the programs give.
const ICONS: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8Unorm;

/// Pixels of a cell: twice sixteen.
const SCALE: u32 = 2;

/// Icons of the items of the game, on the card of `k`.
fn icon_atlas(k: &Kit, assets: &rc_assets::Assets) -> ItemAtlas {
    let models = ItemModels::load(assets, k.r.source.items.iter().map(|item| item.model.as_str()));
    assert_eq!(models.sprite_names, k.items.sprite_names);
    let special = crate::item_special::SpecialAssets::load(assets, &k.r.source);
    let mut atlas = ItemAtlas::new(&k.gpu.0, &k.gpu.1, ICONS, models, special);
    atlas.fake_now = Some(std::time::Duration::ZERO);
    atlas
}

/// Layers of the icon of a stack.
fn icon(k: &Kit, stack: &ItemStack) -> Vec<rc_assets::item::Layer> {
    let source = &k.r.source;
    let hold = crate::stack::Hold::NONE;
    let info = source.items.get(stack.item as usize);
    let view = crate::stack::StackRef { stack, info, ids: &k.r.ids, data: source, hold };
    let around = crate::stack::NoHolder(&k.r.world, "gui");
    let (mut layers, mut key) = (Vec::new(), Vec::new());
    let name = &k.item_names[stack.item as usize];
    k.items.layers(name, &view.model().expect("model"), &view, &around, 0, &mut layers, &mut key);
    layers
}

/// The default skin of a head is asked for once, even when its image has no place in the sheet of the icons: the file was
/// read again at each frame. The one downloaded later still takes its place.
#[test]
fn the_default_skin_of_a_head_is_read_once() {
    let Some(k) = kit() else { return };
    let mut atlas = icon_atlas(&k, k.r.atlas.assets().expect("resources"));
    assert!(atlas.wants_default_skin(7));
    atlas.set_head_skin(&k.gpu.1, 7, &rc_assets::texture::Image::missing(128));
    assert!(!atlas.wants_default_skin(7), "too large");
    atlas.set_head_skin(&k.gpu.1, 8, &rc_assets::texture::Image::missing(64));
    assert!(!atlas.wants_default_skin(8), "already dressed");
    assert!(atlas.wants_default_skin(9), "another head");
}

/// New resources make the icons again, without the skins they had: a head already seen asks for its own once more, and has
/// the default one of its profile meanwhile. It was drawn as Steve until the game was left.
#[test]
fn the_icon_of_a_head_is_dressed_again_after_a_reload() {
    let Some(k) = kit() else { return };
    let _alone = crate::item_special::tests::wanted_lock();
    let textures = "cmVsb2FkZWQ=";
    let head = stack(&k, "minecraft:player_head", &[("minecraft:profile", &profile_with(textures))]).expect("item");
    let key = rc_text::head_hash(textures);
    for resources in ["first", "second"] {
        icon_atlas(&k, k.r.atlas.assets().expect("resources"));
        // What the frame does with them: nothing is left of the previous one.
        crate::item_special::take_wanted();
        crate::item_special::take_default_heads();
        icon(&k, &head);
        assert!(crate::item_special::take_wanted().contains(&(key, textures.to_owned())), "{resources}: its skin");
        assert!(crate::item_special::take_default_heads().contains(&(key, default_skin(7))), "{resources}: the default");
    }
}

/// The packs that draw the special models read the skins in the sheet of the entities: one that has no place in that of
/// the icons is shown all the same, as soon as it arrives.
#[test]
fn an_icon_by_the_packs_shows_a_large_skin() {
    let Some(install) = installed() else { return };
    let Some(loaded) = accepted(&witness_pack(&install, "icons-large-skin")) else { return };
    let Some(mut k) = kit() else { return };
    ready(&mut k, &loaded.1);
    let textures = "bGFyZ2U=";
    let head = stack(&k, "minecraft:player_head", &[("minecraft:profile", &profile_with(textures))]).expect("item");
    let icons = [icon(&k, &head)];
    let mut atlas = icon_atlas(&k, &loaded.1);
    let mut packs = families_on_card(&k, &loaded, ICONS, &[Family::Entities]);
    let before = all_icons(&mut k, &mut atlas, Some(&mut packs), &icons);
    let (key, skin) = (rc_text::head_hash(textures), rc_assets::texture::Image::missing(128));
    atlas.set_head_skin(&k.gpu.1, key, &skin);
    k.r.set_skin(key, Some((skin, false, "test/large-icon".into())), None, None);
    // The very next frame: an icon that one frame leaves out is drawn again anyway.
    let after = icons_of_a_frame(&mut k, &mut atlas, Some(&mut packs), &icons);
    let (drawn, changed) = differ(&before[0], after[0].as_ref().expect("cell"));
    assert!(drawn > 300 && changed > drawn / 2, "{changed} of {drawn} pixels");
}

/// A frame that asks for these icons, by the shaders of `packs` if there are some. Gives the pixels of each: `None` for
/// those that had no room.
fn icons_of_a_frame(
    k: &mut Kit,
    atlas: &mut ItemAtlas,
    mut packs: Option<&mut PackShaders>,
    icons: &[Vec<rc_assets::item::Layer>],
) -> Vec<Option<Vec<[u8; 4]>>> {
    let gpu = k.gpu.clone();
    let (device, queue) = (&gpu.0, &gpu.1);
    let mut up = crate::render::upload::Uploader::new(device, false);
    atlas.begin(device, SCALE);
    let places: Vec<_> = (0..).zip(icons).map(|(key, layers)| atlas.cell_for(device, key, layers)).collect();
    let by_packs = |family| packs.as_ref().is_some_and(|packs| packs.families.contains_key(&family));
    let (entities, items) = (by_packs(Family::Entities), by_packs(Family::Items));
    k.r.hand_over(entities, items);
    k.r.upload(device, queue, &mut up);
    atlas.hand_over([entities, items]);
    if let Some(packs) = &mut packs {
        // The light of the world is out: the one of the interface has nothing to do with it.
        let night = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: 16, height: 16, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let values = FrameValues { size: (64, 64), glint_strength: atlas.glint.1, ..Default::default() };
        packs.begin(&values, None);
        k.r.record_for_packs((device, queue), packs, &night, [None; 4], |_, _, _| {});
        k.r.record_icons((device, queue), packs, atlas);
        packs.draws.upload(queue, &mut up);
    }
    let mut encoder = device.create_command_encoder(&Default::default());
    atlas.encode(device, queue, &mut up, &mut encoder, None, packs.as_deref());
    let (image, side) = (atlas.image().expect("icons"), atlas.size);
    let copy = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: u64::from(side * side * 4),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let layout = wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(side * 4), rows_per_image: Some(side) };
    let to = wgpu::TexelCopyBufferInfo { buffer: &copy, layout };
    encoder.copy_texture_to_buffer(image.as_image_copy(), to, image.size());
    up.submit(queue, encoder.finish());
    let pixels = crate::render::upload::tests::read(device, queue, &copy);
    let pixels = pixels.as_chunks::<4>().0;
    let cell = |[left, top, width, height]: [f32; 4]| {
        let [left, top, width, height] = [left, top, width, height].map(|c| (c * side as f32).round() as usize);
        let rows = (top..top + height).map(|y| y * side as usize + left);
        rows.flat_map(|start| pixels[start..start + width].iter().copied()).collect()
    };
    places.into_iter().map(|place| place.map(cell)).collect()
}

/// Icons once each has its place: as many frames as it takes.
fn all_icons(
    k: &mut Kit,
    atlas: &mut ItemAtlas,
    mut packs: Option<&mut PackShaders>,
    icons: &[Vec<rc_assets::item::Layer>],
) -> Vec<Vec<[u8; 4]>> {
    // Nothing is asked for before it is known who draws it.
    icons_of_a_frame(k, atlas, packs.as_deref_mut(), &[]);
    for _ in 0..5 {
        let drawn = icons_of_a_frame(k, atlas, packs.as_deref_mut(), icons);
        if let Some(drawn) = drawn.into_iter().collect() {
            return drawn;
        }
    }
    panic!("no room for {} icons", icons.len());
}

/// Pixels that something is drawn on, and those that differ by more than two levels.
fn differ(ours: &[[u8; 4]], theirs: &[[u8; 4]]) -> (usize, usize) {
    let far = |(a, b): &(&[u8; 4], &[u8; 4])| (0..4).any(|i| a[i].abs_diff(b[i]) > 2);
    (ours.iter().filter(|p| **p != [0; 4]).count(), ours.iter().zip(theirs).filter(far).count())
}

/// Every item of the game, then some with what they may carry: the pack holds the shaders of the game, and the icons are
/// the same as ours. The glint is left out: that of ours follows its own sheet.
#[test]
fn the_shaders_of_the_game_draw_the_same_icons_as_ours() {
    let Some(install) = installed() else { return };
    let Some(loaded) = accepted(&witness_pack(&install, "icons")) else { return };
    let Some(mut k) = kit() else { return };
    ready(&mut k, &loaded.1);
    let mut stacks: Vec<_> = k.item_names.clone().iter().map(|name| (name.clone(), stack(&k, name, &[]))).collect();
    for name in ["minecraft:shield", "minecraft:trident", "minecraft:compass", "minecraft:ice", "minecraft:chest"] {
        stacks.push((format!("{name} that shines"), stack(&k, name, &[SHINING])));
    }
    // A blue shield.
    stacks.push(("blue shield".into(), stack(&k, "minecraft:shield", &[("minecraft:base_color", &[11])])));
    stacks.push(("head".into(), stack(&k, "minecraft:player_head", &[("minecraft:profile", &bare_profile())])));
    let icons: Vec<_> = stacks.iter().map(|(_, stack)| icon(&k, stack.as_ref().expect("item"))).collect();
    let mut atlases = [(); 2].map(|()| icon_atlas(&k, &loaded.1));
    atlases.iter_mut().for_each(|atlas| atlas.glint.1 = 0.0);
    // Ours is given the skin of the head by the app.
    let skin = crate::item_special::default_skin_image(&loaded.1, default_skin(7)).expect("skin");
    atlases[0].set_head_skin(&k.gpu.1, 7, &skin);

    let ours = all_icons(&mut k, &mut atlases[0], None, &icons);
    let mut packs = families_on_card(&k, &loaded, ICONS, &[Family::Entities, Family::Items]);
    let theirs = all_icons(&mut k, &mut atlases[1], Some(&mut packs), &icons);
    let (mut wrong, mut empty) = (Vec::new(), 0);
    for (((what, _), ours), theirs) in stacks.iter().zip(&ours).zip(&theirs) {
        let (drawn, far) = differ(ours, theirs);
        empty += usize::from(drawn == 0);
        // The middle of a pixel may fall on the edge of a texel.
        if far > drawn / 200 {
            wrong.push(format!("{what}: {drawn} pixels, {far} differ"));
        }
    }
    eprintln!("{} icons, {empty} empty, {} differ", ours.len(), wrong.len());
    assert!(ours.len() > 1400 && empty < 3 && wrong.is_empty(), "{empty} empty, {wrong:#?}");
}

/// A pack whose programs of the items and of the entities write this instead of their colours.
fn painted(name: &str, item: &str, entity: &str, others: &[(&str, &str)]) -> std::path::PathBuf {
    let pack = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-pack-shaders-{name}")));
    let shader = |color: &str| {
        format!(
            "#version 330\n#extension GL_ARB_separate_shader_objects : require\n\
                 layout(location = 0) out vec4 fragColor;\nvoid main() {{ fragColor = {color}; }}\n"
        )
    };
    let (item, entity) = (shader(item), shader(entity));
    let mut files = vec![
        ("assets/minecraft/shaders/core/item.fsh", item.as_str()),
        ("assets/minecraft/shaders/core/entity.fsh", entity.as_str()),
    ];
    files.extend(others);
    write(&pack, &files);
    pack
}

const RED: [u8; 4] = [0, 0, 255, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];

/// Colours of what is drawn in a cell.
fn colors(cell: &[[u8; 4]]) -> BTreeSet<[u8; 4]> {
    cell.iter().copied().filter(|p| *p != [0; 4]).collect()
}

/// The programs find their pixels in the image of the icons, counted from its bottom, and draw nothing out of the cell:
/// neither beside it nor below, however large the model is made.
#[test]
fn an_icon_stays_in_its_cell() {
    if installed().is_none() {
        return;
    }
    let large = r#"{"parent": "minecraft:item/generated", "textures": {"layer0": "minecraft:item/apple"},
                    "display": {"gui": {"scale": [3, 3, 3]}}}"#;
    let place = "vec4(gl_FragCoord.xy / 1024.0, 0.0, 1.0)";
    let pack = painted("icon-places", place, place, &[("assets/minecraft/models/item/apple.json", large)]);
    let Some(loaded) = accepted(&pack) else { return };
    let Some(mut k) = kit() else { return };
    ready(&mut k, &loaded.1);
    let of = |name| icon(&k, &stack(&k, name, &[]).expect("item"));
    // Sixteen cells in a row: the last one is under the first.
    let mut icons = vec![of("minecraft:apple"), Vec::new(), of("minecraft:shield"), of("minecraft:stone")];
    icons.resize(17, Vec::new());
    let mut atlas = icon_atlas(&k, &loaded.1);
    let mut packs = families_on_card(&k, &loaded, ICONS, &[Family::Entities, Family::Items]);
    let cells = all_icons(&mut k, &mut atlas, Some(&mut packs), &icons);
    assert_eq!((atlas.size, atlas.cell), (512, 32));
    for (rank, cell) in cells.iter().enumerate() {
        let drawn = cell.iter().enumerate().filter(|(_, pixel)| **pixel != [0; 4]);
        let mut count = 0;
        for (i, pixel) in drawn {
            count += 1;
            let (x, y) = (rank as f32 % 16.0 * 32.0 + (i % 32) as f32, (rank / 16 * 32 + i / 32) as f32);
            let level = |c: f32| c / 1024.0 * 255.0;
            let expected = [level(511.5 - y), level(x + 0.5)];
            let near = [pixel[1], pixel[2]].iter().zip(expected).all(|(a, b)| (f32::from(*a) - b).abs() < 1.0);
            assert!(near && pixel[0] == 0, "cell {rank}, {x} {y}: {pixel:?} instead of {expected:?}");
        }
        let room = match rank {
            0 => 500..=1024,
            2 | 3 => 300..=1024,
            _ => 0..=0,
        };
        assert!(room.contains(&count), "cell {rank}: {count} pixels");
    }
}

/// The packs may replace the programs of the special models alone, or those of the other ones: the rest stays ours, even
/// when the packs come and go. What is asked in the frame of the change is drawn, and the icons already there follow.
#[test]
fn icons_change_hands_when_the_packs_do() {
    if installed().is_none() {
        return;
    }
    let pack = painted("icon-colors", "vec4(1.0, 0.0, 0.0, 1.0)", "vec4(0.0, 1.0, 0.0, 1.0)", &[]);
    let Some(loaded) = accepted(&pack) else { return };
    let Some(mut k) = kit() else { return };
    ready(&mut k, &loaded.1);
    let of = |name| icon(&k, &stack(&k, name, &[]).expect("item"));
    let [sword, shield, glass] = ["minecraft:iron_sword", "minecraft:shield", "minecraft:red_stained_glass"].map(of);
    let (two, three) = ([sword.clone(), shield.clone()], [sword, shield, glass]);
    let mut atlas = icon_atlas(&k, &loaded.1);
    let ours = all_icons(&mut k, &mut atlas, None, &three);
    assert!(ours.iter().all(|cell| colors(cell).len() > 3));
    for (families, theirs) in [
        (&[Family::Items][..], [Some(RED), None, Some(RED)]),
        (&[Family::Entities], [None, Some(GREEN), None]),
        (&[Family::Entities, Family::Items], [Some(RED), Some(GREEN), Some(RED)]),
    ] {
        let mut packs = families_on_card(&k, &loaded, ICONS, families);
        // Two of them are drawn by the packs, then a third is asked for in the frame that loses the packs.
        let mut atlas = icon_atlas(&k, &loaded.1);
        let first = icons_of_a_frame(&mut k, &mut atlas, Some(&mut packs), &two);
        let then = icons_of_a_frame(&mut k, &mut atlas, Some(&mut packs), &two);
        for (i, theirs) in theirs[..2].iter().enumerate() {
            assert_eq!(first[i].as_ref(), Some(&ours[i]), "{families:?}, first frame of {i}");
            let then = then[i].as_ref().expect("cell");
            match theirs {
                Some(color) => assert_eq!(colors(then), BTreeSet::from([*color]), "{families:?}, {i}"),
                None => assert_eq!(then, &ours[i], "{families:?}, {i}"),
            }
        }
        let leaving = icons_of_a_frame(&mut k, &mut atlas, None, &three);
        assert_eq!(leaving[..2], then[..], "{families:?}: as they were");
        assert_eq!(leaving[2].as_ref(), Some(&ours[2]), "{families:?}: asked while the packs leave");
        let after = icons_of_a_frame(&mut k, &mut atlas, None, &three);
        assert!(after.iter().flatten().eq(&ours), "{families:?}: all ours again");
        let all = all_icons(&mut k, &mut atlas, Some(&mut packs), &three);
        for (i, color) in theirs.iter().enumerate().filter_map(|(i, theirs)| Some((i, (*theirs)?))) {
            assert_eq!(colors(&all[i]), BTreeSet::from([color]), "{families:?}, {i}");
        }
    }
}

/// The glint of an icon is added to it and moves with the clock of the icons.
#[test]
fn an_icon_that_shines_is_brighter() {
    let Some(install) = installed() else { return };
    let Some(loaded) = accepted(&witness_pack(&install, "icons-glint")) else { return };
    let Some(mut k) = kit() else { return };
    ready(&mut k, &loaded.1);
    let names = ["minecraft:iron_sword", "minecraft:compass", "minecraft:ice", "minecraft:shield"];
    let icons = names.map(|name| icon(&k, &stack(&k, name, &[SHINING]).expect("item")));
    let mut packs = families_on_card(&k, &loaded, ICONS, &[Family::Entities, Family::Items]);
    let mut atlas = icon_atlas(&k, &loaded.1);
    let mut at = |k: &mut Kit, ms: u64, strength: f32| {
        atlas.glint.1 = strength;
        atlas.fake_now = Some(std::time::Duration::from_millis(ms));
        all_icons(k, &mut atlas, Some(&mut packs), &icons)
    };
    let (without, with, later) = (at(&mut k, 1000, 0.0), at(&mut k, 2000, 0.75), at(&mut k, 5000, 0.75));
    for (i, name) in names.iter().enumerate() {
        let pixels = || without[i].iter().zip(&with[i]);
        let count = |of: fn(u8, u8) -> bool| pixels().filter(|(a, b)| (0..3).any(|c| of(a[c], b[c]))).count();
        let (brighter, darker) = (count(|a, b| b > a), count(|a, b| b < a));
        let beside = pixels().filter(|(a, b)| **a == [0; 4] && **b != [0; 4]).count();
        assert!(brighter > 100 && darker == 0 && beside == 0, "{name}: {brighter}, {darker} darker, {beside} beside");
        assert_ne!(with[i], later[i], "{name}: it does not move");
    }
}
