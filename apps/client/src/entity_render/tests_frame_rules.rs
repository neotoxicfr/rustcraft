//! Rules of a drawn frame that no single model carries: which texture and dye each layer of the
//! wings takes, what a new profile replaces, which arm of a left-handed mob strikes, what a special
//! item model or an unknown entity type may add, beams drawn without any model, storage kept from
//! one frame to the next. 26.3 data and game, windowless GPU; without them, test skipped (failure
//! under `RUSTCRAFT_OPT_REQUIRE=1`).

use super::tests_g2f03::{Kit, kit};
use super::*;
use rc_packets::entity::Meta;
use rc_packets::item::ItemStack;

/// Textures and shader colours of the instances that draw `layer`, in drawing order.
fn drawn_with(k: &Kit, layer: &str) -> Vec<([f32; 4], u32)> {
    let gl = &k.r.layers[k.r.layer_index[layer]];
    let of_layer = k.r.instances.iter().flatten().filter(|i| i.0 & 15 == 0 && (i.1, i.2) == (gl.first, gl.count));
    of_layer.map(|(_, _, _, instance)| (instance.rect, instance.color)).collect()
}

/// Pose parameters of `part` in the main layer (`layer`) of the entity drawn last.
fn posed_part(k: &Kit, layer: &str, part: &str) -> [f32; 9] {
    let baked = &k.r.layers[k.r.layer_index[layer]].baked;
    k.r.base_pose.0[baked.names.iter().position(|n| n == part).expect("known part")]
}

/// Wings of three layers: the first takes the wearer's shown cape, the second keeps its own
/// texture and its dye, the third (drawn dyed only) stays hidden until the stack is dyed, be it
/// black.
#[test]
fn wings_of_several_textures_keep_each_its_dye() {
    let Some(mut k) = kit() else { return };
    let vanilla: Vec<(&str, Option<u32>, bool)> =
        k.r.wings["minecraft:elytra"].iter().map(|l| (l.texture.as_str(), l.dye, l.player)).collect();
    assert_eq!(vanilla, [("entity/equipment/wings/elytra", None, true)], "wings of the game");
    let layer = |texture: &str, dye, player| WingTexture { texture: texture.into(), dye, player };
    let layers = [
        layer("entity/equipment/wings/elytra", None, true),
        layer("entity/zombie/zombie", Some(0xffff_8000), false),
        layer("entity/zombie/husk", Some(0), false),
    ];
    k.r.wings.insert("minecraft:elytra".into(), Arc::from(layers));
    let elytra = |added| ItemStack { item: k.item("minecraft:elytra"), count: 1, added, removed: vec![] };
    let dyed_color = k.r.ids.of("minecraft:dyed_color").expect("component type");
    let stacks = [elytra(vec![]), elytra(vec![(dyed_color, 0u32.to_be_bytes().into())])];
    let [undyed, dyed_black] = stacks.map(|stack| {
        Kit::entity("player", 3, |e| {
            e.equipment[4] = Some(stack);
            // Every skin part shown, cape included.
            e.meta.insert(16, Meta::Byte(0x7f));
        })
    });
    const WINGS: &str = "minecraft:elytra#main";
    const WHITE: u32 = 0xffff_ffff;
    let zombie = k.r.atlas.rect("entity/zombie/zombie").expect("texture");
    let husk = k.r.atlas.rect("entity/zombie/husk").expect("texture");
    let own_layer = k.r.atlas.rect("entity/equipment/wings/elytra").expect("texture");
    // Orange 0xff8000, as the shader reads it (ABGR).
    k.draw(&undyed);
    assert_eq!(drawn_with(&k, WINGS), [(own_layer, WHITE), (zombie, 0xff00_80ff)], "wearer without a cape");
    k.r.set_skin(undyed.uuid, None, Some((rc_assets::texture::Image::missing(64), "test/cape".into())), None);
    let cape = k.r.atlas.rect("test/cape").expect("cape placed");
    k.draw(&undyed);
    assert_eq!(drawn_with(&k, WINGS), [(cape, WHITE), (zombie, 0xff00_80ff)], "wearer with a shown cape");
    k.draw(&dyed_black);
    let black = 0xff00_0000;
    assert_eq!(drawn_with(&k, WINGS), [(cape, WHITE), (zombie, black), (husk, black)], "stack dyed black");
}

/// A profile received after another one replaces its skin, cape and elytra together: what it does
/// not carry goes back to the default instead of staying as it was.
#[test]
fn a_new_profile_forgets_the_textures_it_does_not_carry() {
    let Some(mut k) = kit() else { return };
    let player = Kit::entity("player", 3, |e| {
        e.meta.insert(16, Meta::Byte(0x7f));
    });
    let image = || rc_assets::texture::Image::missing(64);
    k.draw(&player);
    let default_skin: Vec<_> = k.r.instances.iter().flatten().map(|i| i.3.rect).collect();
    let skin = Some((image(), false, "test/skin".into()));
    k.r.set_skin(player.uuid, skin, Some((image(), "test/cape".into())), Some((image(), "test/elytra".into())));
    k.draw(&player);
    let rect = k.r.atlas.rect("test/skin").expect("skin placed");
    assert!(k.r.instances.iter().flatten().any(|i| i.3.rect == rect), "the downloaded skin is worn");
    assert!(k.r.avatar_extras(&player).0.is_some() && k.r.avatar_extras(&player).1.is_some());
    // The next profile has a cape alone.
    k.r.set_skin(player.uuid, None, Some((image(), "test/other_cape".into())), None);
    let other_cape = k.r.atlas.rect("test/other_cape");
    assert_eq!(k.r.avatar_extras(&player), (other_cape, None), "its cape, and the elytra of before forgotten");
    k.r.set_skin(player.uuid, None, None, None);
    assert_eq!(k.r.avatar_extras(&player), (None, None));
    k.draw(&player);
    let drawn: Vec<_> = k.r.instances.iter().flatten().map(|i| i.3.rect).collect();
    assert_eq!(drawn, default_skin, "back to the default skin, without a cape");
}

/// A mob strikes with its main arm: the left one for a left-handed skeleton swinging its main
/// hand, the mirror of a right-handed one.
#[test]
fn a_left_handed_mob_strikes_with_its_left_arm() {
    let Some(mut k) = kit() else { return };
    const LAYER: &str = "minecraft:skeleton#main";
    let mut arms = |left_handed: bool, hand: i32| {
        let skeleton = Kit::entity("skeleton", 5, |e| {
            e.meta.insert(15, Meta::Byte(if left_handed { 2 } else { 0 }));
            e.swing = Some((hand, 1, 6, 2));
            e.swing_anim = (0.3, 0.3);
        });
        k.draw(&skeleton);
        let body_yaw = posed_part(&k, LAYER, "body")[4];
        (body_yaw, posed_part(&k, LAYER, "right_arm")[3], posed_part(&k, LAYER, "left_arm")[3])
    };
    let (yaw, right, left) = arms(false, 0);
    assert!(yaw != 0.0 && right < left - 0.5, "right-handed: body {yaw}, arms {right} {left}");
    let (mirrored_yaw, right, left) = arms(true, 0);
    assert!(mirrored_yaw == -yaw && left < right - 0.5, "left-handed: body {mirrored_yaw}, arms {right} {left}");
    let (off_hand_yaw, ..) = arms(true, 1);
    assert_eq!(off_hand_yaw, yaw, "the off hand of a left-handed mob is its right arm");
}

/// The base model of a special item layer only places it: faces that a pack puts in it are not
/// drawn over the special model.
#[test]
fn a_special_layer_never_draws_the_faces_of_its_base_model() {
    let Some(mut k) = kit() else { return };
    let with_faces = |m: &u32| k.items.baked(*m).is_some_and(|b| !b.quads().is_empty());
    let model = (0..10_000u32).find(with_faces).expect("a model with faces");
    for v in &mut k.r.instances {
        v.clear();
    }
    let identity = Mat4::IDENTITY.to_cols_array_2d();
    let mut layer = rc_assets::item::Layer { model, tints: Vec::new().into(), local: identity, glint: 0, special: 0 };
    k.r.push_item_layer(&k.items, &layer, Mat4::IDENTITY, 0);
    assert!(k.r.instances.iter().flatten().next().is_some(), "an ordinary layer draws its model");
    for v in &mut k.r.instances {
        v.clear();
    }
    // Chest: the kit loads no special geometry, so that nothing at all is left to draw.
    layer.special = 5;
    let groups = k.r.special_mesh(layer.special, &layer.tints).len();
    k.r.push_item_layer(&k.items, &layer, Mat4::IDENTITY, 0);
    assert_eq!(k.r.instances.iter().flatten().count(), groups, "faces of the base model drawn");
}

/// An item model whose cutout and translucent faces share a tint: two groups, so that the cutout
/// ones keep writing their depth with the solids.
#[test]
fn cutout_and_translucent_faces_of_one_tint_stay_apart() {
    let Some(mut k) = kit() else { return };
    let root = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-mixed-item-{}", std::process::id())));
    let face = |texture: &str, x: u32| {
        format!(
            r##"{{"from": [{x}, 0, 0], "to": [{}, 8, 8], "faces": {{"north": {{"texture": "{texture}", "tintindex": 0}}}}}}"##,
            x + 8
        )
    };
    let textures = r#"{"solid": "minecraft:block/stone", "glass": "minecraft:block/red_stained_glass"}"#;
    let model = format!(
        r#"{{"textures": {textures}, "elements": [{}, {}, {}]}}"#,
        face("#glass", 0),
        face("#solid", 8),
        face("#glass", 4)
    );
    let files = [
        ("assets/rc/items/mixed.json", r#"{"model": {"type": "minecraft:model", "model": "rc:item/mixed"}}"#),
        ("assets/rc/models/item/mixed.json", model.as_str()),
    ];
    for (path, body) in files {
        let file = root.join(path);
        std::fs::create_dir_all(file.parent().expect("parent")).expect("folder");
        std::fs::write(file, body).expect("write");
    }
    let jar = rc_data::locate(rc_data::game::VERSION).expect("the kit found the game").client_jar;
    let assets = rc_assets::source::Assets::for_install(&jar, std::slice::from_ref(&root), None).expect("resources");
    let models = rc_assets::item::ItemModels::load(&assets, ["minecraft:stick"]);
    let mixed = (0..10_000u32).find(|&m| {
        let has = |translucent| {
            models.baked(m).is_some_and(|b| b.quads().iter().any(|q| q.tint == 0 && q.translucent == translucent))
        };
        has(false) && has(true)
    });
    let start = k.r.item_verts.len() as u32;
    let groups = k.r.item_mesh(&models, mixed.expect("the pack's model")).to_vec();
    assert_eq!(groups, [(0, start, 6, false), (0, start + 6, 12, true)]);
}

/// The type id of an entity comes from the server: one outside the registry has the shadow of its
/// kind but never sizes the cache.
#[test]
fn an_unknown_entity_type_does_not_grow_the_shadow_cache() {
    let Some(mut k) = kit() else { return };
    let types = k.r.source.registry("minecraft:entity_type").expect("registry").entries.len();
    assert_eq!(k.r.shadow_kinds.len(), types);
    let full_cube = k.r.full_cube.iter().position(|&full| full).expect("a full block") as u32;
    let state = |_: i32, _: i32, _: i32| full_cube;
    let bright = |_: i32, _: i32, _: i32| 15i32;
    let tints = |_: i32, _: i32, _: i32| [0xff_ffff; 4];
    let world = ShadowWorld { state: &state, brightness: &bright, ambient: 0.0, biome_tints: &tints, piglins_zombify: &|_| true };
    let mut shadow_of_type = |kind_id: i32| {
        let zombie = Kit::entity("zombie", 7, |e| e.kind_id = kind_id);
        k.r.shadow_verts.clear();
        k.r.push_shadow(&zombie, 0.0, [0, 0], [0.5, 65.0, 5.5], &world);
        assert_eq!(k.r.shadow_kinds.len(), types, "cache grown by type {kind_id}");
        k.r.shadow_verts.len()
    };
    let known = shadow_of_type(0);
    assert!(known > 0, "no shadow at all");
    for unknown in [types as i32, 40_000_000, -1] {
        assert_eq!(shadow_of_type(unknown), known, "type {unknown}");
    }
}

/// The rows of the frame's list live in the same storage from one frame to the next, sorted
/// through a second vector (default) or walked in place.
#[test]
fn the_entity_list_keeps_its_storage_between_frames() {
    let Some(mut k) = kit() else { return };
    let cow = Kit::entity("cow", 7, |_| {});
    for (entity_sort_key, vectors) in [(false, 2), (true, 1)] {
        k.r.opt = EntOpt { entity_sort_key, ..EntOpt::NEW };
        k.r.spare_rows = Default::default();
        let storage = |k: &mut Kit| {
            k.draw(&cow);
            assert!(k.r.spare_rows.iter().all(Vec::is_empty));
            let mut kept: Vec<_> = k.r.spare_rows.iter().map(|v| (v.as_ptr(), v.capacity())).collect();
            kept.retain(|&(_, capacity)| capacity > 0);
            // The two vectors swap roles at each sort.
            kept.sort_unstable();
            kept
        };
        // Both vectors have served once each from the second frame on.
        storage(&mut k);
        let first = storage(&mut k);
        assert_eq!(first.len(), vectors, "ENTITY_SORT_KEY={entity_sort_key}: storage lost");
        for _ in 0..3 {
            assert_eq!(storage(&mut k), first, "ENTITY_SORT_KEY={entity_sort_key}: storage allocated again");
        }
    }
}

/// 64 × 64 image (BGRA) of the world pass of the last prepared frame, over white, seen by the
/// kit's eye turned towards its entity. `lightmap`: its 64 × 64 texels (RGBA), black if shorter.
pub(super) fn world_pass(k: &mut Kit, lightmap: &[u8]) -> Vec<u8> {
    world_pass_over(k, lightmap, wgpu::Color::WHITE, &|_| {})
}

/// [`world_pass`] over `background`, and what `then` draws after the entities.
pub(super) fn world_pass_over(
    k: &mut Kit,
    lightmap: &[u8],
    background: wgpu::Color,
    then: &dyn Fn(&mut wgpu::RenderPass<'_>),
) -> Vec<u8> {
    pass_over(k, lightmap, (wgpu::TextureFormat::Bgra8UnormSrgb, background), |k, _| {
        let r = &k.r;
        move |_: &wgpu::BindGroup, pass: &mut wgpu::RenderPass<'_>| {
            r.draw(pass, Half::Both);
            then(pass);
        }
    })
}

/// [`world_pass`] with what `prepare`, once everything is sent to the card, gives to draw; it gets the lightmap, and the
/// drawing the bindings of the camera. In the format of the silhouettes, no depth, like their pass.
pub(super) fn pass_drawn_by<'a, D: FnOnce(&wgpu::BindGroup, &mut wgpu::RenderPass<'_>)>(
    k: &'a mut Kit,
    lightmap: &[u8],
    format: wgpu::TextureFormat,
    prepare: impl FnOnce(&'a mut Kit, &wgpu::Texture) -> D,
) -> Vec<u8> {
    pass_over(k, lightmap, (format, wgpu::Color::WHITE), prepare)
}

fn pass_over<'a, D: FnOnce(&wgpu::BindGroup, &mut wgpu::RenderPass<'_>)>(
    k: &'a mut Kit,
    lightmap: &[u8],
    (format, background): (wgpu::TextureFormat, wgpu::Color),
    prepare: impl FnOnce(&'a mut Kit, &wgpu::Texture) -> D,
) -> Vec<u8> {
    use wgpu::util::DeviceExt;
    const SIZE: wgpu::Extent3d = wgpu::Extent3d { width: 64, height: 64, depth_or_array_layers: 1 };
    let (device, queue) = k.gpu.clone();
    k.r.upload(&device, &queue, &mut crate::render::upload::Uploader::new(&device, false));
    let target = |format, usage| {
        device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: SIZE,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
            texture_binding_view_dimension: None,
        })
    };
    let attachment = wgpu::TextureUsages::RENDER_ATTACHMENT;
    let color = target(format, attachment | wgpu::TextureUsages::COPY_SRC);
    let depth = target(wgpu::TextureFormat::Depth32Float, attachment);
    // Camera uniform: projection (right angle, near plane at 0.05 and depth 1, far away at 0)
    // of what the eye sees towards -Z, no fog (its distances, words 36 to 39, out of reach; everything else at 0).
    let mut projection = Mat4::IDENTITY.to_cols_array_2d();
    (projection[2], projection[3]) = ([0.0, 0.0, 0.0, -1.0], [0.0, 0.0, 0.05, 0.0]);
    let view = Mat4::from_translation(-Vec3::new(0.5, 65.0, 5.5));
    let mut camera = (Mat4::from_cols_array_2d(&projection) * view).to_cols_array().to_vec();
    camera.resize(64, 0.0f32);
    camera[36..40].fill(1e9);
    let buffer = |contents: &[f32], usage| {
        let contents = bytemuck::cast_slice(contents);
        device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents, usage })
    };
    let uniform = buffer(&camera, wgpu::BufferUsages::UNIFORM);
    let storage = buffer(&[0.0; 64], wgpu::BufferUsages::STORAGE);
    let texels = wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST;
    let black = target(wgpu::TextureFormat::Rgba8Unorm, texels);
    if lightmap.len() == 64 * 64 * 4 {
        let layout = wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(256), rows_per_image: Some(64) };
        queue.write_texture(black.as_image_copy(), lightmap, layout, SIZE);
    }
    let seen_as = |dimension| {
        black.create_view(&wgpu::TextureViewDescriptor { dimension: Some(dimension), ..Default::default() })
    };
    let (array, flat) = (seen_as(wgpu::TextureViewDimension::D2Array), seen_as(wgpu::TextureViewDimension::D2));
    let sampler = device.create_sampler(&Default::default());
    let resource = |binding| match binding {
        0 => uniform.as_entire_binding(),
        2 | 5 => wgpu::BindingResource::TextureView(&array),
        7 => wgpu::BindingResource::TextureView(&flat),
        3 | 8 => wgpu::BindingResource::Sampler(&sampler),
        _ => storage.as_entire_binding(),
    };
    let entries: Vec<_> =
        (0..10).map(|binding| wgpu::BindGroupEntry { binding, resource: resource(binding) }).collect();
    let camera_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &crate::render::camera_layout(&device, false),
        entries: &entries,
    });
    let draw = prepare(k, &black);
    let silhouettes = format == crate::entity_outline::TARGET_FORMAT;
    // Without colours, the depths are the image.
    let depths = format == wgpu::TextureFormat::Depth32Float;
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let color_view = color.create_view(&Default::default());
        let depth_view = if depths { &color } else { &depth }.create_view(&Default::default());
        let colors = [Some(wgpu::RenderPassColorAttachment {
            view: &color_view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations { load: wgpu::LoadOp::Clear(background), store: wgpu::StoreOp::Store },
        })];
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            color_attachments: if depths { &[] } else { &colors },
            depth_stencil_attachment: (!silhouettes).then_some(wgpu::RenderPassDepthStencilAttachment {
                view: &depth_view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(crate::render::DEPTH_CLEAR),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        pass.set_bind_group(0, &camera_bind, &[]);
        draw(&camera_bind, &mut pass);
    }
    let copy = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: 64 * 64 * 4,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let layout = wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(256), rows_per_image: Some(64) };
    encoder.copy_texture_to_buffer(color.as_image_copy(), wgpu::TexelCopyBufferInfo { buffer: &copy, layout }, SIZE);
    queue.submit([encoder.finish()]);
    crate::render::upload::tests::read(&device, &queue, &copy)
}

/// A crystal whose own texture a pack removed still draws its beam, the only geometry of a scene
/// without shadows: neither the upload nor the pass waits for a model.
#[test]
fn a_beam_is_drawn_without_any_model() {
    let Some(mut k) = kit() else { return };
    k.r.shadows = false;
    let crystal = Kit::entity("end_crystal", 7, |e| {
        e.meta.insert(8, Meta::BlockPos(Some([2, 65, 0])));
    });
    // Its layers, resolved once, then emptied as when the texture is missing.
    let layers = k.r.resolve(crystal.kind_id, "end_crystal", false, 0);
    assert!(!std::mem::take(&mut k.r.arena[layers]).is_empty(), "crystal without a model");
    k.draw(&crystal);
    assert!(k.r.mats.is_empty() && !k.r.free_verts[FREE_BEAM].is_empty(), "the beam alone");
    let marked = |image: &[u8]| image.as_chunks::<4>().0.iter().filter(|p| p[..3] != [255; 3]).count();
    let beam = marked(&world_pass(&mut k, &[]));
    assert!(beam > 20, "beam not drawn: {beam} pixels");
    // Nothing left in the next frame: nothing drawn, not even what was there before.
    k.draw(&Kit::entity("marker", 7, |_| {}));
    assert_eq!(marked(&world_pass(&mut k, &[])), 0);
}
