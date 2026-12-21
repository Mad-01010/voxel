//! The sky pass: draws the sky behind everything else, before any terrain.
//!
//! One full-screen triangle, a small uniform and the sun and moon textures. There's no
//! geometry: the shader works out the colour of each pixel from the direction it looks in.

use cgmath::{Matrix4, SquareMatrix};
use wgpu::util::DeviceExt;

use crate::{render::depth::DEPTH_FORMAT, world::snapshot::FrameSnapshot};

/// The sun image, compiled into the binary. The path is relative to this file.
const SUN_PNG: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/assets/textures/sun.png"
));
/// The moon image, compiled into the binary. The path is relative to this file.
const MOON_PNG: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/assets/textures/moon.png"
));

/// What the sky shader reads. Must match `Sky` in `sky.wgsl`, field for field.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct SkyUniform {
    /// Inverse of the camera's view-projection matrix, to turn a pixel into a world direction.
    inv_view_proj: [[f32; 4]; 4],
    /// xyz: unit vector towards the sun. w: daylight, 0.0 to 1.0.
    sun: [f32; 4],
    /// xyz: the sky colour straight up, linear RGB. w: how clear the sky is, 0 to 1.
    zenith: [f32; 4],
    /// The horizon
    horizon: [f32; 4],
}

impl SkyUniform {
    /// * `view_proj`: The camera's combined view and projection matrix, the same one the
    ///   terrain uses (including the depth-range correction).
    /// * `sun_direction`: Unit vector towards the sun.
    /// * `daylight`: How much sky light there is, 0.0 to 1.0.
    /// * `zenith`, `horizon`: The sky colour straight up and at the horizon, linear RGB.
    /// * `clear`: How clear the sky is, 0 to 1.
    ///
    /// If the matrix can't be inverted (it always can, for a real camera), falls back
    /// to the identity so the sky is wrong for a frame instead of crashing.
    fn new(
        view_proj: Matrix4<f32>,
        sun_direction: [f32; 3],
        daylight: f32,
        zenith: [f32; 3],
        horizon: [f32; 3],
        clear: f32,
    ) -> Self {
        let inverse = view_proj.invert().unwrap_or_else(Matrix4::identity);
        Self {
            inv_view_proj: inverse.into(),
            sun: [
                sun_direction[0],
                sun_direction[1],
                sun_direction[2],
                daylight,
            ],
            zenith: [zenith[0], zenith[1], zenith[2], clear],
            horizon: [horizon[0], horizon[1], horizon[2], 0.0],
        }
    }
}

/// Decodes a PNG and uploads it as a single-level texture.
///
/// Stored as sRGB, so the shader samples linear values, like the block textures.
/// There are no mip levels: the sun and moon are always drawn at about the same size.
///
/// * `device`: The GPU device.
/// * `queue`: The GPU queue, to upload the pixels.
/// * `label`: A name for the texture, shown in GPU debugging tools.
/// * `png`: The encoded PNG file.
///
/// # Panics
/// If `png` can't be decoded.
fn load_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    png: &[u8],
) -> wgpu::Texture {
    let image = image::load_from_memory(png)
        .unwrap_or_else(|e| panic!("{label} should be a valid image: {e}"))
        .to_rgba8();
    let (width, height) = image.dimensions();

    device.create_texture_with_data(
        queue,
        &wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        },
        wgpu::util::TextureDataOrder::LayerMajor,
        &image,
    )
}

/// A bind group layout entry for a fragment-shader-only 2D float texture.
///
/// * `binding`: The binding index in group 0.
fn texture_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

/// The pipeline and GPU resources for drawing the sky.
pub struct SkyRenderer {
    /// Draws the full-screen triangle.
    pipeline: wgpu::RenderPipeline,
    /// Holds the [`SkyUniform`], rewritten every frame.
    uniform_buffer: wgpu::Buffer,
    /// Binds the uniform, the sun and moon textures, and their sampler to group 0.
    bind_group: wgpu::BindGroup,
}

impl SkyRenderer {
    /// Builds the pipeline, the uniform buffer and the sun and moon textures.
    ///
    /// There are no vertex buffers, no culling, and the depth state compares `Always`
    /// and never writes, so the sky paints over whatever was cleared and the terrain
    /// drawn after it paints over the sky.
    ///
    /// * `device`: The GPU device.
    /// * `queue`: The GPU queue, used to upload the textures.
    /// * `colour_format`: The format of the surface the sky is drawn onto.
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        colour_format: wgpu::TextureFormat,
    ) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Sky Shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/sky.wgsl").into()),
        });

        let uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Sky Uniform Buffer"),
            size: std::mem::size_of::<SkyUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let sun_view = load_texture(device, queue, "Sun Texture", SUN_PNG)
            .create_view(&wgpu::TextureViewDescriptor::default());
        let moon_view = load_texture(device, queue, "Moon Texture", MOON_PNG)
            .create_view(&wgpu::TextureViewDescriptor::default());

        // Nearest when magnified keeps pixel art crisp. If your sun or moon is a smooth
        // high-resolution image, change mag_filter to Linear.
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("Sky Sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Sky Bind Group Layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                texture_entry(1), // sun
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                texture_entry(3), // moon
            ],
        });

        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Sky Bind Group"),
            layout: &bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&sun_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&moon_view),
                },
            ],
        });

        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("Sky Pipeline Layout"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            immediate_size: 0,
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Sky Pipeline"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[], // the triangle is generated from the vertex index
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: colour_format,
                    blend: None, // opaque: the sky replaces what's there
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                strip_index_format: None,
                front_face: wgpu::FrontFace::Ccw,
                cull_mode: None,
                polygon_mode: wgpu::PolygonMode::Fill,
                unclipped_depth: false,
                conservative: false,
            },
            // Drawn first and never writes depth: everything after it covers it.
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState {
                count: 1,
                mask: !0,
                alpha_to_coverage_enabled: false,
            },
            multiview_mask: None,
            cache: None,
        });

        Self {
            pipeline,
            uniform_buffer,
            bind_group,
        }
    }

    /// Call once a frame, before drawing: uploads the sky values.
    ///
    /// * `queue`: The GPU queue.
    /// * `snapshot`: The frame: its camera matrix (the one the terrain uses), sun, colours, and
    ///   how far it's clouded over, which hides the sun, moon and stars.
    pub fn update(&self, queue: &wgpu::Queue, snapshot: &FrameSnapshot) {
        let uniform = SkyUniform::new(
            snapshot.view_proj,
            snapshot.sun_direction,
            snapshot.daylight,
            snapshot.sky_colour,
            snapshot.fog.colour,
            1.0 - snapshot.weather.level,
        );
        queue.write_buffer(&self.uniform_buffer, 0, bytemuck::bytes_of(&uniform));
    }

    /// Draws inside the main render pass, before the chunks.
    ///
    /// * `pass`: The render pass to draw into.
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.draw(0..3, 0..1);
    }
}
