//! Improved fog on a real GPU: the colours of the terrain through the end of the fog, by the functions of
//! `terrain.wgsl` with the images of [`Backdrop`], against values worked out by hand from the game's formula.

use super::*;
use crate::render::backdrop::{Backdrop, Reads};

/// One pixel per case: distances of the two fogs, appearance of the section.
const CASES: &str = "
struct TestOut {
    @builtin(position) pos: vec4<f32>,
};

@vertex
fn t_vs(@builtin(vertex_index) v: u32, @builtin(instance_index) near: u32) -> TestOut {
    let at = vec2<f32>(f32((v << 1u) & 2u), f32(v & 2u)) * 2.0 - 1.0;
    return TestOut(vec4<f32>(at, select(0.25, 0.75, near == 1u), 1.0));
}

@fragment
fn t_fs(o: TestOut) -> @location(0) vec4<f32> {
    var cases = array<vec3<f32>, 5>(
        vec3(60.0, 0.0, 1.0), vec3(105.0, 0.0, 1.0), vec3(500.0, 0.0, 1.0), vec3(5.0, 250.0, 1.0), vec3(5.0, 5.0, 0.25),
    );
    let c = cases[u32(o.pos.x)];
    var i: Frag;
    i.pos = o.pos;
    i.fogd = c.xy;
    i.vis = c.z;
    if inside_a_boat(i.pos) {
        discard;
    }
    return vec4<f32>(fogged(vec3<f32>(0.2, 0.0, 0.0), i), 1.0);
}
";

/// Colours (of 255) of the five cases, drawn in front of the clouds or behind them. The images hold: a blue sky, clouds
/// half covering at depth 0.5, and the inside of a boat at no depth at all.
fn drawn(rig: &Rig, reads: Reads, near: bool) -> Vec<[u8; 3]> {
    let device = &rig.device;
    let mut backdrop = Backdrop::new(device, FORMAT);
    // The images of the frame are not read by the pass that draws one of them.
    let nothing = Backdrop::new(device, FORMAT);
    backdrop.prepare(device, rig.size, Reads { sky: true, clouds: true, boats: true });
    let source = format!("{}\n{CASES}", crate::terrain_shader::terrain(crate::terrain_shader::ShaderOpts::NEW));
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("cases of the fog"),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: None,
        bind_group_layouts: &[Some(&rig.camera_layout), None, Some(&backdrop.layout)],
        ..Default::default()
    });
    let pipeline = |fragment: Option<&str>| {
        let targets = [Some(wgpu::ColorTargetState { format: FORMAT, blend: None, write_mask: Default::default() })];
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("cases of the fog"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("t_vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: fragment.map(|entry| wgpu::FragmentState {
                module: &module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                targets: &targets,
            }),
            primitive: Default::default(),
            depth_stencil: Some(terrain_depth_state(true)),
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        })
    };
    let [cases, depth_alone] = [pipeline(Some("t_fs")), pipeline(None)];
    let camera = CameraUniform {
        fog_color: [0.6, 0.6, 0.6, 1.0],
        fog: [10.0, 110.0, 200.0, 300.0],
        eye: [0.0, 0.0, 0.0, reads.flags()],
        ..bytemuck::Zeroable::zeroed()
    };
    rig.queue.write_buffer(&rig.camera_buffer, 0, bytemuck::bytes_of(&camera));
    let mut enc = device.create_command_encoder(&Default::default());
    drop(backdrop.begin_sky(&mut enc, wgpu::Color { r: 0.0, g: 0.4, b: 1.0, a: 1.0 }, &rig.depth, None));
    let [colors, depths] = backdrop.clouds_for_tests();
    let clear = |enc: &mut wgpu::CommandEncoder, color: Option<&wgpu::TextureView>, depth: &wgpu::TextureView, at: f32| {
        let color = color.map(|view| wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color { r: 0.5, g: 0.0, b: 0.0, a: 0.5 }),
                store: wgpu::StoreOp::Store,
            },
        });
        drop(enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("images of the cases"),
            color_attachments: std::slice::from_ref(&color),
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth,
                depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(at), store: wgpu::StoreOp::Store }),
                stencil_ops: None,
            }),
            ..Default::default()
        }));
    };
    clear(&mut enc, Some(colors), depths, 0.5);
    {
        let mut pass = backdrop.begin_boats(&mut enc, None);
        pass.set_pipeline(&depth_alone);
        pass.set_bind_group(0, &rig.camera_bind, &[]);
        pass.set_bind_group(2, &nothing.bind, &[]);
        pass.draw(0..3, 0..1);
    }
    {
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("cases of the fog"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &rig.color_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::GREEN), store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &rig.depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(DEPTH_CLEAR),
                    store: wgpu::StoreOp::Discard,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        pass.set_pipeline(&cases);
        pass.set_bind_group(0, &rig.camera_bind, &[]);
        pass.set_bind_group(2, &backdrop.bind, &[]);
        let near = u32::from(near);
        pass.draw(0..3, near..near + 1);
    }
    enc.copy_texture_to_buffer(
        rig.color.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &rig.readback,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(rig.size.0 * 4),
                rows_per_image: Some(rig.size.1),
            },
        },
        rig.color.size(),
    );
    rig.queue.submit([enc.finish()]);
    let image = read(device, &rig.queue, &rig.readback);
    image.as_chunks::<4>().0[..5].iter().map(|[r, g, b, _]| [*r, *g, *b]).collect()
}

fn assert_like(found: &[[u8; 3]], expected: [[f32; 3]; 5], what: &str) {
    for (case, (found, expected)) in found.iter().zip(expected).enumerate() {
        let far = found.iter().zip(expected).any(|(f, e)| (f32::from(*f) - 255.0 * e).abs() > 1.6);
        assert!(!far, "{what}, case {case}: {found:?}, not {:?}", expected.map(|c| c * 255.0));
    }
}

#[test]
fn the_end_of_the_fog_lets_the_sky_and_the_clouds_through() {
    let Some((device, queue)) = gpu() else { return };
    let rig = Rig::new(device, queue, (256, 1));
    // Half of the fog of the surroundings, 95 % of it, all of it, half of the fog of the render distance, a section that
    // appears. The fog is grey, the blocks red, the sky blue.
    let plain = [[0.4, 0.3, 0.3], [0.58, 0.57, 0.57], [0.6, 0.6, 0.6], [0.4, 0.3, 0.3], [0.5, 0.45, 0.45]];
    assert_like(&drawn(&rig, Reads::default(), true), plain, "without the option");
    let sky = Reads { sky: true, ..Default::default() };
    let through = [[0.4, 0.3, 0.3], [0.295, 0.475, 0.76], [0.0, 0.4, 1.0], [0.25, 0.25, 0.4], [0.05, 0.3, 0.75]];
    assert_like(&drawn(&rig, sky, true), through, "sky");
    // The clouds, red, only where they are farther than the block.
    let clouds = Reads { clouds: true, ..sky };
    assert_like(&drawn(&rig, clouds, false), through, "in front of the block");
    let found = drawn(&rig, clouds, true);
    let of_the_clouds =
        [[0.4, 0.3, 0.3], [0.5335, 0.3795, 0.5216], [0.502, 0.199, 0.498], [0.3755, 0.1998, 0.2745], [0.4265, 0.1494, 0.3735]];
    assert_like(&found, of_the_clouds, "clouds behind the block");
}

/// The water of a pixel goes from the depth of the inside of the boat on, and only when there is a boat.
#[test]
fn the_inside_of_a_boat_hides_the_water_behind_it_alone() {
    let Some((device, queue)) = gpu() else { return };
    let rig = Rig::new(device, queue, (256, 1));
    let boats = Reads { boats: true, ..Default::default() };
    let green = |found: &[[u8; 3]]| found.iter().filter(|c| **c == [0, 255, 0]).count();
    // The boat is at 0.25, like the farther of the two surfaces.
    assert_eq!(green(&drawn(&rig, boats, false)), 5, "behind the boat");
    assert_eq!(green(&drawn(&rig, boats, true)), 0, "in front of the boat");
    assert_eq!(green(&drawn(&rig, Reads::default(), false)), 0, "without a boat");
}
