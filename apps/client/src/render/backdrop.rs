//! What the terrain reads at its own pixel, drawn before it: the sky behind it (improved fog: the far end of the fog
//! lets it through), the clouds and their depth (improved transparency, where they are then put at each stage), and the
//! inside of the boats, that hides the water. Group 2 of the terrain's pipelines; `cam.eye.w` tells the shader which
//! images hold something this frame.

use crate::oit;

const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// The images a frame draws.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Reads {
    pub sky: bool,
    pub clouds: bool,
    pub boats: bool,
}

impl Reads {
    /// Flags of `terrain.wgsl`.
    pub fn flags(self) -> f32 {
        f32::from(u8::from(self.sky) | u8::from(self.clouds) << 1 | u8::from(self.boats) << 2)
    }
}

pub(crate) struct Backdrop {
    pub layout: wgpu::BindGroupLayout,
    format: wgpu::TextureFormat,
    size: (u32, u32),
    /// One pixel, for what the frame does not read: colour, depth.
    nothing: [wgpu::TextureView; 2],
    sky: Option<wgpu::TextureView>,
    clouds: Option<[wgpu::TextureView; 2]>,
    boats: Option<wgpu::TextureView>,
    pub bind: wgpu::BindGroup,
    /// The clouds put at each stage of improved transparency.
    clouds_oit: Option<oit::Set>,
}

fn image(
    device: &wgpu::Device,
    label: &str,
    format: wgpu::TextureFormat,
    (width, height): (u32, u32),
) -> wgpu::TextureView {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { width: width.max(1), height: height.max(1), depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    texture.create_view(&Default::default())
}

impl Backdrop {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Backdrop {
        let entry = |binding, sample_type| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type,
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let color = wgpu::TextureSampleType::Float { filterable: false };
        let depth = wgpu::TextureSampleType::Depth;
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("behind the terrain"),
            entries: &[entry(0, color), entry(1, color), entry(2, depth), entry(3, depth)],
        });
        let nothing = [format, DEPTH].map(|format| image(device, "nothing behind the terrain", format, (1, 1)));
        let bind = bind(device, &layout, [&nothing[0], &nothing[0], &nothing[1], &nothing[1]]);
        Backdrop {
            layout,
            format,
            size: (0, 0),
            nothing,
            sky: None,
            clouds: None,
            boats: None,
            bind,
            clouds_oit: None,
        }
    }

    /// Images of a frame of this size. Those of the sky and of the clouds go away with their option; that of the boats
    /// stays, one comes into view and leaves it at any moment.
    pub fn prepare(&mut self, device: &wgpu::Device, size: (u32, u32), reads: Reads) {
        let had = (self.sky.is_some(), self.clouds.is_some(), self.boats.is_some());
        let kept = self.size == size;
        self.size = size;
        self.sky = self.sky.take().filter(|_| kept && reads.sky);
        self.clouds = self.clouds.take().filter(|_| kept && reads.clouds);
        self.boats = self.boats.take().filter(|_| kept);
        if reads.sky && self.sky.is_none() {
            self.sky = Some(image(device, "sky behind the terrain", self.format, size));
        }
        if reads.clouds && self.clouds.is_none() {
            let images = [("clouds", self.format), ("depth of the clouds", DEPTH)];
            self.clouds = Some(images.map(|(label, format)| image(device, label, format, size)));
        }
        if reads.boats && self.boats.is_none() {
            self.boats = Some(image(device, "inside of the boats", DEPTH, size));
        }
        if !kept || had != (self.sky.is_some(), self.clouds.is_some(), self.boats.is_some()) {
            let [color, depth] = &self.nothing;
            let [clouds, clouds_depth] = self.clouds.as_ref().map_or([color, depth], |[color, depth]| [color, depth]);
            let views = [self.sky.as_ref().unwrap_or(color), clouds, clouds_depth, self.boats.as_ref().unwrap_or(depth)];
            self.bind = bind(device, &self.layout, views);
        }
    }

    /// Pass that draws the sky, over the colour of the fog. `depth`: the one of the world, that the sky's pipelines
    /// expect; the world clears it after.
    pub fn begin_sky<'e>(
        &self,
        encoder: &'e mut wgpu::CommandEncoder,
        fog: wgpu::Color,
        depth: &wgpu::TextureView,
        stamp: oit::Stamp<'_>,
    ) -> wgpu::RenderPass<'e> {
        let sky = self.sky.as_ref().expect("made by `prepare`");
        begin(encoder, "sky behind the terrain", Some((sky, fog)), (depth, wgpu::StoreOp::Discard), stamp)
    }

    /// Pass that draws the clouds, over nothing.
    pub fn begin_clouds<'e>(
        &self,
        encoder: &'e mut wgpu::CommandEncoder,
        stamp: oit::Stamp<'_>,
    ) -> wgpu::RenderPass<'e> {
        let [color, depth] = self.clouds.as_ref().expect("made by `prepare`");
        let color = Some((color, wgpu::Color::TRANSPARENT));
        begin(encoder, "clouds", color, (depth, wgpu::StoreOp::Store), stamp)
    }

    /// Pass that draws the inside of the boats: depth alone.
    pub fn begin_boats<'e>(
        &self,
        encoder: &'e mut wgpu::CommandEncoder,
        stamp: oit::Stamp<'_>,
    ) -> wgpu::RenderPass<'e> {
        let depth = self.boats.as_ref().expect("made by `prepare`");
        begin(encoder, "inside of the boats", None, (depth, wgpu::StoreOp::Store), stamp)
    }

    #[cfg(test)]
    pub fn clouds_for_tests(&self) -> &[wgpu::TextureView; 2] {
        self.clouds.as_ref().expect("made by `prepare`")
    }

    /// Pipelines of the clouds for improved transparency (once).
    pub fn ensure_oit(&mut self, device: &wgpu::Device, layouts: &oit::Layouts) {
        self.clouds_oit.get_or_insert_with(|| {
            let label = "clouds (transparency)";
            let module = layouts.module(device, label, "", include_str!("../clouds_oit.wgsl"));
            let groups = [None, None, Some(&self.layout)];
            layouts.set(device, &oit::Spec::new(label, &groups, &module, "vs_clouds", &[], "fs_cloud"))
        });
    }

    /// The clouds of the frame at stage `f`.
    pub fn draw_clouds_oit(&self, pass: &mut wgpu::RenderPass<'_>, f: oit::Frame<'_>) {
        if let Some(set) = self.clouds_oit.as_ref().filter(|_| self.clouds.is_some()) {
            f.set(pass, set);
            pass.set_bind_group(2, &self.bind, &[]);
            pass.draw(0..3, 0..1);
        }
    }
}

/// `views`: the sky, the clouds, their depth, the inside of the boats.
fn bind(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, views: [&wgpu::TextureView; 4]) -> wgpu::BindGroup {
    let entry = |(binding, view)| wgpu::BindGroupEntry { binding, resource: wgpu::BindingResource::TextureView(view) };
    let [sky, clouds, clouds_depth, boats] = views;
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("behind the terrain"),
        layout,
        entries: &[(0, sky), (1, clouds), (2, clouds_depth), (3, boats)].map(entry),
    })
}

fn begin<'e>(
    encoder: &'e mut wgpu::CommandEncoder,
    label: &str,
    color: Option<(&wgpu::TextureView, wgpu::Color)>,
    (depth, store): (&wgpu::TextureView, wgpu::StoreOp),
    timestamp_writes: oit::Stamp<'_>,
) -> wgpu::RenderPass<'e> {
    let color = color.map(|(view, clear)| wgpu::RenderPassColorAttachment {
        view,
        depth_slice: None,
        resolve_target: None,
        ops: wgpu::Operations { load: wgpu::LoadOp::Clear(clear), store: wgpu::StoreOp::Store },
    });
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some(label),
        color_attachments: if color.is_some() { std::slice::from_ref(&color) } else { &[] },
        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
            view: depth,
            depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(super::DEPTH_CLEAR), store }),
            stencil_ops: None,
        }),
        timestamp_writes,
        ..Default::default()
    })
}
