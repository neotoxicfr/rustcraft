//! Sheets of textures written as PNG files (F3+S, `debug-f3.md` § 6): one file per detail level, the
//! layers of a sheet laid out in a grid. Each level is drawn into a texture of its own, so the sheets
//! need no usage of their own to be read back; the files are written by another thread, no frame
//! waits.

use std::path::{Path, PathBuf};
use std::thread::JoinHandle;

use wgpu::util::DeviceExt;

use super::Renderer;

/// A sheet to write, under its name in the game's folder of dumped textures.
pub(crate) struct Sheet<'a> {
    pub name: &'static str,
    pub texture: &'a wgpu::Texture,
    /// Transparent texels written opaque black (fonts).
    pub opaque_black: bool,
}

/// One level of a sheet, copied in a buffer the CPU can read.
struct Copy {
    buffer: wgpu::Buffer,
    /// Bytes from one row to the next.
    row: u32,
    width: u32,
    height: u32,
    file: PathBuf,
}

impl Copy {
    fn write(&self) -> Result<(), String> {
        let bytes = self.buffer.slice(..).get_mapped_range().map_err(|e| e.to_string())?;
        let mut pixels = Vec::with_capacity((self.width * self.height * 4) as usize);
        for row in bytes.chunks(self.row as usize) {
            pixels.extend_from_slice(&row[..(self.width * 4) as usize]);
        }
        crate::world_icon::write_png(&self.file, self.width, self.height, &pixels).map_err(|e| e.to_string())
    }
}

/// Columns of the grid holding `layers` layers: as square as possible, one column for a plain sheet.
fn columns(layers: u32) -> u32 {
    (1..).find(|c| c * c >= layers).unwrap_or(layers)
}

/// Name of the file of level `level` of the sheet `name`.
fn file_name(name: &str, level: u32) -> String {
    format!("minecraft_textures_atlas_{name}.png_{level}.png")
}

/// Writes the `sheets` in the folder `dir`; the thread returned ends once the files are written.
pub(crate) fn dump(device: &wgpu::Device, queue: &wgpu::Queue, dir: &Path, sheets: &[Sheet<'_>]) -> JoinHandle<()> {
    let pipeline = pipeline(device);
    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("texture dump") });
    let mut copies = Vec::new();
    for sheet in sheets {
        for level in 0..sheet.texture.mip_level_count() {
            let file = dir.join(file_name(sheet.name, level));
            copies.extend(record(device, &mut enc, &pipeline, sheet, level, file));
        }
    }
    queue.submit([enc.finish()]);
    let (mapped, ready) = std::sync::mpsc::channel();
    for (i, copy) in copies.iter().enumerate() {
        let mapped = mapped.clone();
        copy.buffer.slice(..).map_async(wgpu::MapMode::Read, move |result| {
            if result.is_ok() {
                let _ = mapped.send(i);
            }
        });
    }
    // The thread ends when every buffer is written or its mapping given up.
    drop(mapped);
    std::thread::spawn(move || {
        for i in ready {
            let _writing = crate::screenshot::Writing::start();
            if let Err(e) = copies[i].write() {
                eprintln!("texture dump {}: {e}", copies[i].file.display());
            }
        }
    })
}

fn pipeline(device: &wgpu::Device) -> wgpu::RenderPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("texture dump"),
        source: wgpu::ShaderSource::Wgsl(include_str!("texture_dump.wgsl").into()),
    });
    let target = wgpu::ColorTargetState { format: FORMAT, blend: None, write_mask: wgpu::ColorWrites::ALL };
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("texture dump"),
        layout: None,
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs"),
            compilation_options: Default::default(),
            targets: &[Some(target)],
        }),
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    })
}

/// Format of the files, and of every sheet.
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// Records the drawing of level `level` of `sheet` and its copy; `None` when the grid is larger than a
/// texture may be.
fn record(
    device: &wgpu::Device,
    enc: &mut wgpu::CommandEncoder,
    pipeline: &wgpu::RenderPipeline,
    sheet: &Sheet<'_>,
    level: u32,
    file: PathBuf,
) -> Option<Copy> {
    let layers = sheet.texture.depth_or_array_layers();
    let columns = columns(layers);
    let width = columns * (sheet.texture.width() >> level).max(1);
    let height = layers.div_ceil(columns) * (sheet.texture.height() >> level).max(1);
    if width.max(height) > device.limits().max_texture_dimension_2d {
        eprintln!("texture dump {}: {width} x {height} is too large", file.display());
        return None;
    }
    let size = wgpu::Extent3d { width, height, depth_or_array_layers: 1 };
    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("texture dump"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let grid = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("texture dump"),
        contents: bytemuck::cast_slice(&[columns, u32::from(sheet.opaque_black), 0, 0]),
        usage: wgpu::BufferUsages::UNIFORM,
    });
    let one_level = sheet.texture.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::D2Array),
        base_mip_level: level,
        mip_level_count: Some(1),
        ..Default::default()
    });
    let reads = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("texture dump"),
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: grid.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&one_level) },
        ],
    });
    {
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("texture dump"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &target.create_view(&Default::default()),
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &reads, &[]);
        pass.draw(0..3, 0..1);
    }
    let row = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("texture dump"),
        size: u64::from(row) * u64::from(height),
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    enc.copy_texture_to_buffer(
        target.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: Some(height) },
        },
        size,
    );
    Some(Copy { buffer, row, width, height, file })
}

impl Renderer {
    /// Writes in the folder `dir` every sheet of textures in use (F3+S).
    pub(crate) fn dump_textures(&self, dir: &Path) {
        let (blocks, large) = (self.block_views.0.texture(), self.block_views.1.texture());
        let sheets = [
            ("blocks", Some(blocks)),
            // One texel: no texture larger than the others.
            ("large_blocks", Some(large).filter(|t| t.width() > 1)),
            ("gui", Some(self.gui.sprite_sheet())),
            ("items", self.gui.items.as_ref().map(crate::item_atlas::ItemAtlas::sheet)),
            ("particles", self.particles.sheet()),
            ("celestials", Some(self.sky.sheet())),
            ("entities", self.entities.as_ref().and_then(crate::entity_render::EntityRenderer::sheet)),
            ("font", Some(self.gui.glyph_sheet())),
        ];
        let named = |(name, texture): (&'static str, Option<_>)| {
            texture.map(|texture| Sheet { name, texture, opaque_black: name == "font" })
        };
        let sheets: Vec<Sheet<'_>> = sheets.into_iter().filter_map(named).collect();
        dump(&self.device, &self.queue, dir, &sheets);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read_png(file: &Path) -> (u32, u32, Vec<u8>) {
        let file = std::io::BufReader::new(std::fs::File::open(file).expect("file written"));
        let mut reader = png::Decoder::new(file).read_info().expect("PNG");
        let mut pixels = vec![0; reader.output_buffer_size().expect("size")];
        let info = reader.next_frame(&mut pixels).expect("image");
        (info.width, info.height, pixels)
    }

    /// Three layers in two columns, their file names; a plain sheet keeps its shape.
    #[test]
    fn grid_and_names_of_the_files() {
        assert_eq!([1, 2, 3, 4, 5, 9, 10].map(columns), [1, 2, 2, 2, 3, 3, 4]);
        assert_eq!(file_name("blocks", 4), "minecraft_textures_atlas_blocks.png_4.png");
    }

    /// Every level of an array of three textures becomes a file: the layers side by side in two
    /// columns, texel for texel, nothing in the place left; transparent texels of a font come out
    /// black.
    #[test]
    fn every_level_of_a_sheet_becomes_a_file() {
        let Some((device, queue)) = crate::render::upload::tests::gpu() else { return };
        let dir = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-dump-{}", std::process::id())));
        std::fs::create_dir_all(&*dir).expect("folder");
        let texel =
            |layer: u32, level: u32, i: u32| [layer as u8 * 40 + 10, level as u8 * 60, i as u8, (i % 2) as u8 * 255];
        let level_of = |layer: u32, level: u32| -> Vec<u8> {
            let side = 4 >> level;
            (0..side * side).flat_map(|i| texel(layer, level, i)).collect()
        };
        let data: Vec<u8> = (0..3).flat_map(|layer| (0..3).flat_map(move |level| level_of(layer, level))).collect();
        let descriptor = wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: 4, height: 4, depth_or_array_layers: 3 },
            mip_level_count: 3,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        };
        let order = wgpu::util::TextureDataOrder::LayerMajor;
        let texture = device.create_texture_with_data(&queue, &descriptor, order, &data);
        let sheet = |name, opaque_black| Sheet { name, texture: &texture, opaque_black };
        let writer = dump(&device, &queue, &dir, &[sheet("blocks", false), sheet("font", true)]);
        device.poll(wgpu::PollType::Wait { submission_index: None, timeout: None }).expect("GPU");
        writer.join().expect("files written");
        for (name, black) in [("blocks", false), ("font", true)] {
            for level in 0..3 {
                let side = 4 >> level;
                let (width, height, pixels) = read_png(&dir.join(file_name(name, level)));
                assert_eq!((width, height), (2 * side, 2 * side), "{name} {level}");
                for (i, pixel) in (0u32..).zip(pixels.as_chunks::<4>().0) {
                    let (x, y) = (i % width, i / width);
                    let layer = y / side * 2 + x / side;
                    let own = (layer < 3).then(|| texel(layer, level, y % side * side + x % side));
                    let expected = match own {
                        Some(p) if black && p[3] == 0 => [0, 0, 0, 255],
                        Some(p) => p,
                        None => [0; 4],
                    };
                    assert_eq!(*pixel, expected, "{name} level {level} pixel {x},{y}");
                }
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
