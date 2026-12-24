//! Images in the texts of the world, which are copied into the pages of glyphs.

use super::*;
use crate::gui::tests_opt::{ALL, H, W, env, gui};
use crate::render::upload::Uploader;

/// An animated image, a skin that arrives, or a place given to another image: what was copied is replaced at the same place.
#[test]
fn an_image_that_changes_in_a_text_of_the_world_changes_in_its_page() {
    let Some(e) = env() else { return };
    let mut gui = gui(&e, ALL);
    let mut up = Uploader::new(&e.device, true);
    let name = "dyn/text_obj/0";
    let sprite = gui.atlas.sprites[name];
    let side = TEXT_OBJECT_SIZE;
    let mut shown = |rgba: Option<[u8; 4]>| {
        gui.begin(W, H);
        if let Some(rgba) = rgba {
            assert!(gui.write_object(&e.queue, name, side, rgba.repeat((side * side) as usize)));
        }
        let slot = gui.object_slot(&e.queue, &sprite).expect("place in the pages");
        gui.upload(&e.device, &e.queue, &mut up);
        ((slot.page, slot.x, slot.y), middle(&e, &gui, slot, &mut up))
    };
    let (red, green) = ([200, 10, 20, 255], [10, 220, 30, 255]);
    let (place, first) = shown(Some(red));
    assert_eq!(first, red);
    assert_eq!(shown(None), (place, red), "still the same");
    assert_eq!(shown(Some(green)), (place, green), "the other image, at the same place");
}

/// Texel in the middle of `slot`.
fn middle(e: &crate::gui::tests_opt::Env, gui: &Gui, slot: Slot, up: &mut Uploader) -> [u8; 4] {
    let buffer = e.device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: 256,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut from = gui.glyph_place(slot);
    from.origin.x += slot.w / 2;
    from.origin.y += slot.h / 2;
    let mut encoder = e.device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        from,
        wgpu::TexelCopyBufferInfo { buffer: &buffer, layout: wgpu::TexelCopyBufferLayout::default() },
        wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
    );
    up.submit(&e.queue, encoder.finish());
    buffer.slice(..).map_async(wgpu::MapMode::Read, |mapped| mapped.expect("mapped"));
    e.device.poll(wgpu::PollType::wait_indefinitely()).expect("copy");
    let texel = buffer.slice(..4).get_mapped_range().expect("mapped").to_vec();
    texel.try_into().expect("a texel")
}
