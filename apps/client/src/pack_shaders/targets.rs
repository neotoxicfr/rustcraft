//! Images that some programs of the game draw for others to read: the depths of the inside of the boats, that the water
//! keeps out of, and the clouds of improved transparency. Drawn before the world.

use super::draws::Layer;
use super::pipelines::{Family, PackShaders};

const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

pub(super) struct Targets {
    /// Format of the image of the frame.
    frame: wgpu::TextureFormat,
    size: (u32, u32),
    /// Depths of the inside of the boats, −1 elsewhere.
    boats: Option<wgpu::TextureView>,
    /// Colours of the clouds, multiplied by their opacity, and their depths.
    clouds: Option<(wgpu::TextureView, wgpu::TextureView)>,
    bridge: Option<Bridge>,
}

/// Lays the depths of the boats where our own water tests them.
struct Bridge {
    /// Among the world, then on the depth alone.
    pipelines: [wgpu::RenderPipeline; 2],
    group: Option<wgpu::BindGroup>,
}

const BRIDGE: &str = "
@group(0) @binding(0) var boats: texture_2d<f32>;

@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    return vec4f(vec2f(vec2u((i << 1u) & 2u, i & 2u)) * 2.0 - 1.0, 0.0, 1.0);
}

@fragment fn fs(@builtin(position) at: vec4f) -> @builtin(frag_depth) f32 {
    let depth = textureLoad(boats, vec2i(at.xy), 0).r;
    if depth < 0.0 { discard; }
    return depth;
}
";

impl Targets {
    pub fn new(frame: wgpu::TextureFormat) -> Targets {
        Targets { frame, size: (0, 0), boats: None, clouds: None, bridge: None }
    }

    /// Room for a frame of this size that draws `[the boats, the clouds]` this way; the images of the others go away.
    pub fn prepare(&mut self, device: &wgpu::Device, size: (u32, u32), [boats, clouds]: [bool; 2]) {
        if self.size != size {
            *self = Targets { bridge: self.bridge.take(), ..Targets::new(self.frame) };
            self.size = size;
        }
        let image = |label, format| {
            let desc = wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width: size.0.max(1), height: size.1.max(1), depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
                texture_binding_view_dimension: None,
            };
            device.create_texture(&desc).create_view(&Default::default())
        };
        if !boats {
            self.boats = None;
        } else if self.boats.is_none() {
            let view = image("inside of the boats, for a pack", wgpu::TextureFormat::R32Float);
            let bridge = self.bridge.get_or_insert_with(|| Bridge::new(device, self.frame));
            bridge.follow(device, &view);
            self.boats = Some(view);
        }
        if !clouds {
            self.clouds = None;
        } else if self.clouds.is_none() {
            self.clouds = Some((image("clouds of a pack", self.frame), image("depth of the clouds of a pack", DEPTH)));
        }
    }

    pub fn boats(&self) -> Option<wgpu::TextureView> {
        self.boats.clone()
    }

    pub fn clouds(&self) -> Option<(wgpu::TextureView, wgpu::TextureView)> {
        self.clouds.clone()
    }
}

impl Bridge {
    fn new(device: &wgpu::Device, frame: wgpu::TextureFormat) -> Bridge {
        let label = Some("inside of the boats, for our water");
        let source = wgpu::ShaderSource::Wgsl(BRIDGE.into());
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label, source });
        let entry = wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let group = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label, entries: &[entry] });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label,
            bind_group_layouts: &[Some(&group)],
            ..Default::default()
        });
        let untouched =
            [Some(wgpu::ColorTargetState { format: frame, blend: None, write_mask: wgpu::ColorWrites::empty() })];
        let pipeline = |targets| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label,
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs"),
                    compilation_options: Default::default(),
                    targets,
                }),
                primitive: Default::default(),
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        Bridge { pipelines: [pipeline(&untouched), pipeline(&[])], group: None }
    }

    fn follow(&mut self, device: &wgpu::Device, boats: &wgpu::TextureView) {
        self.group = Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("inside of the boats, for our water"),
            layout: &self.pipelines[0].get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(boats) }],
        }));
    }
}

impl PackShaders {
    /// Something of the packs hides the water, for it to be ours to hide: the terrain of the packs reads the image itself.
    pub fn hides_our_water(&self) -> bool {
        self.terrain.is_none() && self.draws.len(Family::Entities, Layer::Last) > 0
    }

    /// Hides our own water behind the boats that the packs draw, in the pass of the world. Changes the pipeline and the
    /// group 0.
    pub fn hide_water(&self, pass: &mut wgpu::RenderPass<'_>) {
        // With improved transparency, the pass has no colours.
        let which = usize::from(self.draws.in_stages());
        if let Some(Bridge { pipelines, group: Some(group) }) =
            self.targets.bridge.as_ref().filter(|_| self.hides_our_water())
        {
            pass.set_pipeline(&pipelines[which]);
            pass.set_bind_group(0, group, &[]);
            pass.draw(0..3, 0..1);
        }
    }

    /// Draws the images of the frame that others read, those that nothing was recorded for excepted.
    pub fn encode_apart(&self, encoder: &mut wgpu::CommandEncoder) {
        let store = wgpu::StoreOp::Store;
        let color = |view, clear| {
            let ops = wgpu::Operations { load: wgpu::LoadOp::Clear(clear), store };
            [Some(wgpu::RenderPassColorAttachment { view, depth_slice: None, resolve_target: None, ops })]
        };
        let recorded = |family, layer| self.draws.len(family, layer) > 0;
        if let Some(boats) = self.targets.boats.as_ref().filter(|_| recorded(Family::Entities, Layer::Last)) {
            let nowhere = wgpu::Color { r: -1.0, ..wgpu::Color::TRANSPARENT };
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("inside of the boats, for a pack"),
                color_attachments: &color(boats, nowhere),
                ..Default::default()
            });
            self.draws.replay(Family::Entities, Layer::Last, &mut pass);
        }
        if let Some((colors, depths)) = self.targets.clouds.as_ref().filter(|_| recorded(Family::Clouds, Layer::Apart))
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("clouds of a pack"),
                color_attachments: &color(colors, wgpu::Color::TRANSPARENT),
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: depths,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(0.0), store }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            self.draws.replay(Family::Clouds, Layer::Apart, &mut pass);
        }
    }
}
